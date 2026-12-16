//! One background thread owns the screen: live values, page rotation, brightness, clock sync, and the
//! flash jobs (backup / push / restore). Port of the reviewed Python device manager; safety rules:
//!  * a verified factory backup of 0x0-0x9FFFF belonging to this screen is required before any write;
//!  * extra blocks (>= 0xA0000) are only written when they hold the empty stamp, lie in our marker or
//!    journal range, or match a block of a known image of ours; anything else is refused before writing;
//!  * push writes block 0 (the index) last, restore writes it first; each block: 3 tries, CRC-verified;
//!  * an interrupted job leaves a journal so it can be finished, even after a reconnect.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::compiler::{self as cc, LayoutMap, BLOCK, LAYOUT_SIZE, MAX_IMAGE};
use crate::flash::{crc32, scramble, Flash};
use crate::hid::{self, Error, Screen};
use crate::project::Project;
use crate::stats::{Readings, Stats};

const FACTORY_INDEX: [(usize, u32, u32); 4] = [(0x08, 0x1DDD0, 1), (0x20, 0x1DE8A, 1), (0x30, 0x8E696, 16), (0x58, 0x1DE84, 1)];
const UNTOUCHED: (u32, u32) = (0x38, 0x19DD0); // never written by Studio: proves a backup belongs to a screen

#[derive(Clone, Default, Debug)]
pub struct DevState {
    pub connected: bool,
    pub status: String,
    pub layout: String,
    pub layout_hash: Option<u32>,
    pub backup_id: Option<u32>,
    pub backup_known: bool,
    pub feeding: bool,
    pub page: i32,
    pub pages: i32,
    pub brightness: i32,
    pub job: Option<String>,
    pub progress: f32,
    pub message: String,
    pub error: String,
    pub stats: Readings,
    pub needs_replug: bool,
    /// (page, seconds) to cycle through; fewer than two entries = no rotation.
    pub rotation: Vec<(i32, u32)>,
}

pub enum Cmd {
    Brightness(i32),
    Page(i32),
    Rotation(Vec<(i32, u32)>),
    Clock,
    AssignBackup(u32),
    Push(Box<Project>, PathBuf),
    Restore,
    Backup,
    /// Read-only: compare every block of the screen with the saved image of its design.
    Verify,
    /// Read-only: look at the screen again (after data was imported).
    Refresh,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BackupInfo {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub block_crcs: Vec<u32>,
}

pub fn check_factory(data: &[u8]) -> Result<(), String> {
    if data.len() != LAYOUT_SIZE as usize {
        return Err("a backup must be exactly 0xA0000 bytes".into());
    }
    if &data[cc::MARKER_AT..cc::MARKER_AT + 8] == cc::MARKER_MAGIC || data[cc::ZERO_AREA.0..cc::ZERO_AREA.1].iter().any(|&b| b != 0) {
        return Err("this is not a factory layout (the screen already holds a custom design)".into());
    }
    for (off, a, n) in FACTORY_INDEX {
        let got = (u32::from_le_bytes(data[off..off + 4].try_into().unwrap()), u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()));
        if got != (a, n) {
            return Err(format!("unexpected layout index at 0x{off:02X}; this screen model is not supported"));
        }
    }
    Ok(())
}

fn sha_hex(d: &[u8]) -> String {
    Sha256::digest(d).iter().map(|b| format!("{b:02x}")).collect()
}

fn block_crcs_of(data: &[u8]) -> Vec<u32> {
    (0..LAYOUT_SIZE).step_by(BLOCK as usize)
        .map(|b| crc32(&scramble(&data[b as usize..(b + BLOCK) as usize], b))).collect()
}

pub struct Backups {
    pub dir: PathBuf,
}

impl Backups {
    pub fn all(&self) -> Vec<BackupInfo> {
        let mut v: Vec<BackupInfo> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    /// The backup's bytes, only if intact (length, crc32 = name, sha256 from its record).
    pub fn get(&self, id: u32) -> Result<Option<Vec<u8>>, String> {
        let p = self.dir.join(format!("{id:08x}.bin"));
        let Ok(data) = std::fs::read(&p) else { return Ok(None) };
        let rec = self.dir.join(format!("{id:08x}.json"));
        let sha = if rec.exists() {
            std::fs::read_to_string(&rec).ok().and_then(|s| serde_json::from_str::<BackupInfo>(&s).ok()).map(|b| b.sha256)
                .ok_or_else(|| format!("backup {id:08x} has a damaged record; do not use it"))?
        } else {
            String::new()
        };
        let digest = sha_hex(&data);
        if data.len() != LAYOUT_SIZE as usize || crc32(&data) != id || (!sha.is_empty() && digest != sha) {
            return Err(format!("backup {id:08x} is damaged; do not use it"));
        }
        Ok(Some(data))
    }

    pub fn add(&self, data: &[u8], note: &str) -> Result<u32, String> {
        check_factory(data)?;
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let id = crc32(data);
        std::fs::write(self.dir.join(format!("{id:08x}.bin")), data).map_err(|e| e.to_string())?;
        let t = crate::render::now();
        let info = BackupInfo { id, name: format!("{id:08x}"), note: note.into(),
            created: format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute),
            sha256: sha_hex(data), block_crcs: block_crcs_of(data) };
        std::fs::write(self.dir.join(format!("{id:08x}.json")), serde_json::to_string_pretty(&info).unwrap()).map_err(|e| e.to_string())?;
        Ok(id)
    }
}

pub struct Device {
    pub state: Arc<Mutex<DevState>>,
    pub tx: Sender<Cmd>,
    pub backups_dir: PathBuf,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Device {
    pub fn start(data: PathBuf, repaint: impl Fn() + Send + 'static) -> Device {
        let state = Arc::new(Mutex::new(DevState { status: "Starting…".into(), layout: "unknown".into(), pages: 1, brightness: 63, ..Default::default() }));
        let (tx, rx) = channel();
        let st = state.clone();
        let backups_dir = data.join("backups");
        let worker = std::thread::spawn(move || Worker::new(data, st, Box::new(repaint)).run(rx));
        Device { state, tx, backups_dir, worker: Some(worker) }
    }

    /// Close the link: the worker finishes its current command, releases the screen and ends.
    pub fn stop(&mut self) {
        let (dead, _) = channel();
        self.tx = dead; // dropping the old sender tells the worker to stop
        if let Some(w) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_secs(6);
            while !w.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(30));
            }
            if w.is_finished() {
                let _ = w.join();
            }
        }
    }

    pub fn snapshot(&self) -> DevState {
        self.state.lock().unwrap().clone()
    }

    /// Long jobs are reserved here so two clicks cannot queue two writes.
    pub fn submit(&self, cmd: Cmd) -> Result<(), String> {
        if let Some(name) = match &cmd { Cmd::Push(..) => Some("push"), Cmd::Restore => Some("restore"), Cmd::Backup => Some("backup"),
                                         Cmd::Verify => Some("check"), _ => None } {
            let mut s = self.state.lock().unwrap();
            if s.job.is_some() {
                return Err("another operation is running".into());
            }
            s.job = Some(name.into());
            s.progress = 0.0;
            s.message.clear();
            s.error.clear();
        }
        self.tx.send(cmd).map_err(|_| "the screen thread stopped".to_string())
    }
}

struct Worker {
    data: PathBuf,
    state: Arc<Mutex<DevState>>,
    repaint: Box<dyn Fn() + Send>,
    backups: Backups,
    maps: PathBuf,
    journal: PathBuf,
    map: Option<LayoutMap>,
    known_blocks: std::collections::HashSet<(u32, u32)>,
    written: usize,
    erasing: bool,
    rot_t: Instant,
}

enum JobErr {
    Plain(String),
    Usb(Error),
    /// A write stopped part-way; the bool says the USB link is gone (reconnect).
    Incomplete(String, bool),
}

impl JobErr {
    fn text(&self) -> String {
        match self {
            JobErr::Plain(m) | JobErr::Incomplete(m, _) => m.clone(),
            JobErr::Usb(e) => e.to_string(),
        }
    }
}

impl From<Error> for JobErr {
    fn from(e: Error) -> Self {
        JobErr::Usb(e)
    }
}
impl From<String> for JobErr {
    fn from(e: String) -> Self {
        JobErr::Plain(e)
    }
}

impl Worker {
    fn new(data: PathBuf, state: Arc<Mutex<DevState>>, repaint: Box<dyn Fn() + Send>) -> Worker {
        let mut known = std::collections::HashSet::new();
        for folder in [data.join("known_images"), data.join("images"), data.parent().map(|p| p.join("build")).unwrap_or_default()] {
            for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                if e.path().extension().is_some_and(|x| x == "bin") {
                    if let Ok(d) = std::fs::read(e.path()) {
                        if e.path().parent().is_some_and(|p| p.ends_with("images")) && cc::check_image(&d).is_err() {
                            continue; // only intact images of ours count as known data
                        }
                        let stamp = cc::stamp_block();
                        for b in (LAYOUT_SIZE as usize..d.len().min(MAX_IMAGE as usize)).step_by(BLOCK as usize) {
                            let blk = &d[b..(b + BLOCK as usize).min(d.len())];
                            if blk.len() == BLOCK as usize && blk != &stamp[..] {
                                known.insert((b as u32, crc32(&scramble(blk, b as u32))));
                            }
                        }
                    }
                }
            }
        }
        let _ = std::fs::create_dir_all(data.join("maps"));
        Worker { backups: Backups { dir: data.join("backups") }, maps: data.join("maps"), journal: data.join("write_journal.json"),
                 data, state, repaint, map: None, known_blocks: known, written: 0, erasing: false, rot_t: Instant::now() }
    }

    fn set(&self, f: impl FnOnce(&mut DevState)) {
        f(&mut self.state.lock().unwrap());
        (self.repaint)();
    }

    fn get<T>(&self, f: impl FnOnce(&DevState) -> T) -> T {
        f(&self.state.lock().unwrap())
    }

    fn progress(&self, frac: f32, msg: &str) {
        self.set(|s| {
            s.progress = frac;
            if !msg.is_empty() {
                s.message = msg.into();
            }
        });
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        let mut stats = Stats::new();
        std::thread::sleep(Duration::from_millis(500));
        loop {
            match Screen::open() {
                Ok(mut s) => {
                    if let Err(e) = self.on_connect(&mut s) {
                        drop(s);
                        self.forget_screen(&format!("Could not read the screen ({e}); retrying…"));
                        if self.drain(&rx, &e.to_string()) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(2));
                        continue;
                    }
                    let mut last_feed = Instant::now() - Duration::from_secs(2);
                    self.rot_t = Instant::now();
                    let res: Result<(), Error> = (|| loop {
                        match rx.recv_timeout(Duration::from_millis(200)) {
                            Ok(cmd) => {
                                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.handle(&mut s, cmd)));
                                match r {
                                    Ok(r) => r?,
                                    Err(_) => self.after_panic(),
                                }
                            }
                            Err(RecvTimeoutError::Timeout) => {}
                            Err(RecvTimeoutError::Disconnected) => return Ok(()),
                        }
                        if last_feed.elapsed() >= Duration::from_secs(1) {
                            last_feed = Instant::now();
                            let r = stats.read();
                            self.set(|st| st.stats = r.clone());
                            if let Some(map) = &self.map {
                                let vals = cc::encode_vars(map, &r);
                                for (i, chunk) in vals.chunks(100).enumerate() {
                                    s.write(map.var_first + (i * 100) as u16, chunk)?;
                                }
                                let (rot, pages, replug, page) = self.get(|st| (st.rotation.clone(), st.pages, st.needs_replug, st.page));
                                let live: Vec<(i32, u32)> = rot.into_iter().filter(|(p, _)| *p < pages).collect();
                                if live.len() >= 2 && !replug {
                                    let cur = live.iter().position(|(p, _)| *p == page);
                                    let due = cur.map(|k| self.rot_t.elapsed() >= Duration::from_secs(live[k].1 as u64)).unwrap_or(true);
                                    if due {
                                        let next = live[cur.map(|k| (k + 1) % live.len()).unwrap_or(0)].0;
                                        self.rot_t = Instant::now();
                                        s.write(hid::REG_PAGE, &[next as u16])?;
                                        self.set(|st| st.page = next);
                                    }
                                }
                            }
                        }
                    })();
                    drop(s);
                    match res {
                        Ok(()) => return,
                        Err(e) => {
                            let job = self.get(|st| st.job.clone());
                            self.forget_screen("Screen not connected");
                            if let Some(j) = job {
                                self.set(|st| st.error = format!("{j} stopped: {e}"));
                            }
                            if self.drain(&rx, &e.to_string()) {
                                return;
                            }
                        }
                    }
                }
                Err(Error::Busy) => {
                    let r = stats.read();
                    self.set(|st| {
                        st.stats = r;
                        st.connected = false;
                        st.feeding = false;
                        st.status = "The screen is in use by another program (close the other LCD tool).".into();
                    });
                    if self.drain(&rx, "the screen is busy") {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
                Err(e) => {
                    let r = stats.read();
                    self.set(|st| {
                        st.connected = false;
                        st.feeding = false;
                        st.status = if matches!(e, Error::NotFound) { "Screen not connected".into() } else { e.to_string() };
                        st.stats = r;
                    });
                    if self.drain(&rx, &e.to_string()) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }

    /// Commands that arrive while no screen is attached. Returns true when the window has closed.
    fn drain(&mut self, rx: &Receiver<Cmd>, why: &str) -> bool {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Push(..) | Cmd::Restore | Cmd::Backup | Cmd::Verify) => self.set(|s| s.error = format!("not started: {why}")),
                Ok(Cmd::Rotation(v)) => self.set(|s| s.rotation = v),
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return true,
            }
        }
        self.set(|s| s.job = None);
        false
    }

    /// Nothing known about the screen any more (it may be a different one next time).
    fn forget_screen(&mut self, status: &str) {
        self.map = None;
        self.set(|st| {
            st.connected = false;
            st.feeding = false;
            st.status = status.into();
            st.layout = "unknown".into();
            st.layout_hash = None;
            st.backup_id = None;
            st.backup_known = false;
            st.pages = 1;
            st.job = None;
        });
    }

    /// A bug inside a command: report it, and treat a write that had started as unfinished.
    fn after_panic(&mut self) {
        let touched = self.written > 0 || self.erasing;
        self.map = None;
        self.set(|st| {
            st.job = None;
            st.feeding = false;
            st.rotation.clear();
            st.error = if touched {
                "Internal error during a write. Keep the screen plugged in and run Push or Restore again.".into()
            } else {
                "Internal error; nothing was written to the screen.".into()
            };
            if touched {
                st.layout = "incomplete".into();
                st.layout_hash = None;
                st.pages = 1;
            }
        });
    }

    fn sync_clock(s: &mut Screen) -> Result<(), Error> {
        let t = crate::render::now();
        s.write(hid::REG_RTC, &[t.year % 100, t.month, t.day, t.hour, t.minute, t.second, t.weekday])
    }

    fn read_marker(f: &mut Flash) -> Result<Option<(u32, u32, u32)>, JobErr> {
        let mut raw = Vec::new();
        for a in (cc::MARKER_AT as u32..cc::MARKER_AT as u32 + 20).step_by(4) {
            raw.extend(scramble(&f.read4(a)?, a));
        }
        if &raw[..8] != cc::MARKER_MAGIC {
            return Ok(None);
        }
        let u = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let (h, size, bid) = (u(8), u(12), u(16));
        if size % BLOCK != 0 || !(LAYOUT_SIZE..=MAX_IMAGE).contains(&size) {
            return Err(JobErr::Plain(format!("layout marker has an impossible size 0x{size:X}; refusing to use it")));
        }
        Ok(Some((h, size, bid)))
    }

    fn journal(&self) -> Option<(u32, u32)> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&self.journal).ok()?).ok()?;
        let (id, top) = (v["backup_id"].as_u64()? as u32, v["top"].as_u64()? as u32);
        (LAYOUT_SIZE..=MAX_IMAGE).contains(&top).then_some((id, top))
    }

    fn journal_top(&self) -> u32 {
        match (self.journal(), self.get(|s| s.backup_id)) {
            (Some((id, top)), Some(b)) if id == b => top,
            _ => LAYOUT_SIZE,
        }
    }

    fn on_connect(&mut self, s: &mut Screen) -> Result<(), Error> {
        self.map = None;
        self.set(|st| {
            st.connected = true;
            st.status = "Connected".into();
            st.error.clear();
            st.needs_replug = false;
            st.message.clear();
            st.progress = 0.0;
            st.layout = "unknown".into();
            st.layout_hash = None;
            st.backup_id = None;
            st.backup_known = false;
            st.feeding = false;
            st.pages = 1;
        });
        Self::sync_clock(s)?;
        let b = s.read(hid::REG_BACKLIGHT, 1).ok().and_then(|v| v.first().copied()).unwrap_or(63);
        self.set(|st| st.brightness = b as i32);
        self.map = None;
        let mut f = Flash::new(s);
        let marker = match Self::read_marker(&mut f) {
            Ok(m) => m,
            Err(JobErr::Usb(e)) => return Err(e),
            Err(e) => {
                self.set(|st| st.error = e.text());
                None
            }
        };
        if let Some((h, _size, bid)) = marker {
            let known = match self.backups.get(bid) {
                Ok(d) => d.is_some(),
                Err(e) => {
                    self.set(|st| st.error = e);
                    false
                }
            };
            self.map = std::fs::read_to_string(self.maps.join(format!("{h:08x}.json"))).ok()
                .and_then(|t| serde_json::from_str::<LayoutMap>(&t).ok()).filter(|m| m.plausible(h));
            let has_map = self.map.is_some();
            let pages = self.map.as_ref().map(|m| m.pages as i32).unwrap_or(1);
            self.set(|st| {
                st.layout = "studio".into();
                st.layout_hash = Some(h);
                st.backup_id = Some(bid);
                st.backup_known = known;
                st.feeding = has_map;
                st.pages = pages;
                st.status = if has_map { "Connected: LCD Studio layout".into() } else { "Connected: LCD Studio layout from another PC (push again to update it)".into() };
            });
            return Ok(());
        }
        let mut crcs = Vec::new();
        for b in (0..LAYOUT_SIZE).step_by(BLOCK as usize) {
            crcs.push(f.crc_block(b, BLOCK)?);
        }
        if let Some(bk) = self.backups.all().into_iter().find(|b| b.block_crcs == crcs) {
            self.set(|st| {
                st.layout = "factory".into();
                st.layout_hash = None;
                st.backup_id = Some(bk.id);
                st.backup_known = true;
                st.feeding = false;
                st.pages = 1;
                st.status = "Connected: factory layout (backup on file)".into();
            });
            return Ok(());
        }
        if let Some((jid, _)) = self.journal() {
            // Adopt the unfinished write only for the screen it belongs to: the never-written region of
            // block 0 must match that backup, or block 0 must be the one left erased mid-write.
            let (lo, hi) = UNTOUCHED;
            let region = f.crc_block(lo, hi - lo)?;
            let ours = matches!(self.backups.get(jid), Ok(Some(ref d))
                if region == crc32(&scramble(&d[lo as usize..hi as usize], lo)) || region == crc32(&vec![0xFF; (hi - lo) as usize]));
            if ours {
                self.set(|st| {
                    st.layout = "incomplete".into();
                    st.layout_hash = None;
                    st.backup_id = Some(jid);
                    st.backup_known = true;
                    st.feeding = false;
                    st.pages = 1;
                    st.status = "An earlier write did not finish: run Push or Restore again.".into();
                });
                return Ok(());
            }
        }
        self.set(|st| {
            st.layout = "custom".into();
            st.layout_hash = None;
            st.backup_id = None;
            st.backup_known = false;
            st.feeding = false;
            st.status = "Connected: unknown layout. Make a backup first.".into();
        });
        Ok(())
    }

    /// Simple commands; long jobs report through the state. USB errors propagate (reconnect).
    fn handle(&mut self, s: &mut Screen, cmd: Cmd) -> Result<(), Error> {
        match cmd {
            Cmd::Brightness(v) => {
                let v = v.clamp(4, 63); // 0 turns the backlight off: the screen would look dead
                s.write(hid::REG_BACKLIGHT, &[v as u16])?;
                self.set(|st| st.brightness = v);
            }
            Cmd::Page(p) => {
                let pages = self.get(|st| st.pages.max(1));
                let p = p.clamp(0, pages - 1);
                s.write(hid::REG_PAGE, &[p as u16])?;
                self.rot_t = Instant::now(); // a page picked by hand stays up for its full time
                self.set(|st| st.page = p);
            }
            Cmd::Rotation(v) => {
                self.rot_t = Instant::now();
                self.set(|st| st.rotation = v);
            }
            Cmd::Clock => Self::sync_clock(s)?,
            Cmd::Refresh => self.on_connect(s)?,
            Cmd::AssignBackup(id) => {
                let res = (|| -> Result<(), String> {
                    let data = self.backups.get(id)?.ok_or("no such backup")?;
                    let (lo, hi) = UNTOUCHED;
                    let have = Flash::new(s).crc_block(lo, hi - lo).map_err(|e| e.to_string())?;
                    if have != crc32(&scramble(&data[lo as usize..hi as usize], lo)) {
                        return Err("that backup does not belong to this screen".into());
                    }
                    Ok(())
                })();
                match res {
                    Ok(()) => self.set(|st| {
                        st.backup_id = Some(id);
                        st.backup_known = true;
                        st.error.clear();
                    }),
                    Err(e) => self.set(|st| st.error = format!("Backup not assigned: {e}")),
                }
            }
            Cmd::Push(project, dir) => {
                let r = self.job_push(s, &project, &dir);
                self.finish("Push", r)?;
            }
            Cmd::Restore => {
                let r = self.job_restore(s);
                self.finish("Restore", r)?;
            }
            Cmd::Backup => {
                let r = self.job_backup(s);
                self.finish("Backup", r)?;
            }
            Cmd::Verify => {
                let r = self.job_verify(s);
                self.finish("Check", r)?;
            }
        }
        Ok(())
    }

    fn finish(&mut self, what: &str, r: Result<(), JobErr>) -> Result<(), Error> {
        match r {
            Ok(()) => self.set(|st| st.job = None),
            Err(JobErr::Incomplete(e, gone)) => {
                self.set(|st| {
                    st.error = e.clone();
                    st.job = None;
                });
                if gone {
                    return Err(Error::Io(e));
                }
            }
            Err(e) => {
                self.set(|st| {
                    st.error = format!("{what} failed: {}", e.text());
                    st.job = None;
                });
                if let JobErr::Usb(u @ (Error::Io(_) | Error::NotFound)) = e {
                    return Err(u); // the screen went away: reconnect
                }
            }
        }
        Ok(())
    }

    fn job_backup(&mut self, s: &mut Screen) -> Result<(), JobErr> {
        self.progress(0.0, "Reading the layout area (about 8 minutes)…");
        let st = self.state.clone();
        let rp = &self.repaint;
        let mut f = Flash::new(s);
        let plain = f.read_plain(0, LAYOUT_SIZE, &mut |d, t| {
            st.lock().unwrap().progress = 0.95 * d as f32 / t as f32;
            rp();
        })?;
        check_factory(&plain)?;
        let want = block_crcs_of(&plain);
        for (i, b) in (0..LAYOUT_SIZE).step_by(BLOCK as usize).enumerate() {
            if f.crc_block(b, BLOCK)? != want[i] {
                return Err(JobErr::Plain("backup verification failed; try again".into()));
            }
        }
        let id = self.backups.add(&plain, "read from the screen")?;
        self.set(|st| {
            st.backup_id = Some(id);
            st.backup_known = true;
            if st.layout != "studio" {
                st.layout = "factory".into();
            }
        });
        self.progress(1.0, &format!("Backup saved and verified ({id:08x})."));
        Ok(())
    }

    fn job_verify(&mut self, s: &mut Screen) -> Result<(), JobErr> {
        let Some(h) = self.get(|st| st.layout_hash) else {
            return Err(JobErr::Plain("the screen does not hold an LCD Studio design".into()));
        };
        let image = std::fs::read(self.data.join("images").join(format!("{h:08x}.bin")))
            .map_err(|_| JobErr::Plain(format!("no saved copy of this design ({h:08x}) to compare with; push it once from this PC")))?;
        if cc::check_image(&image) != Ok(h) {
            return Err(JobErr::Plain(format!("the saved copy of this design ({h:08x}) is damaged; push it again")));
        }
        let n = image.len() as u32 / BLOCK;
        let mut bad = Vec::new();
        let mut f = Flash::new(s);
        for i in 0..n {
            self.progress(i as f32 / n as f32, &format!("Comparing block {} of {n}…", i + 1));
            let b = i * BLOCK;
            if f.crc_block(b, BLOCK)? != crc32(&scramble(&image[b as usize..(b + BLOCK) as usize], b)) {
                bad.push(format!("0x{b:X}"));
            }
        }
        if bad.is_empty() {
            self.progress(1.0, &format!("All {n} blocks on the screen match the design."));
            Ok(())
        } else {
            Err(JobErr::Plain(format!("{} of {n} blocks differ from the design ({}). Push it again.", bad.len(), bad.join(", "))))
        }
    }

    fn present_known(&self, f: &mut Flash) -> Result<Vec<u32>, JobErr> {
        let mut addrs: Vec<u32> = self.known_blocks.iter().map(|(b, _)| *b).collect();
        addrs.sort();
        addrs.dedup();
        let mut out = Vec::new();
        for b in addrs {
            if self.known_blocks.contains(&(b, f.crc_block(b, BLOCK)?)) {
                out.push(b);
            }
        }
        Ok(out)
    }

    fn write_journal(&self, top: u32) -> Result<(), String> {
        use std::io::Write;
        let prev = self.journal_top();
        let id = self.get(|s| s.backup_id).ok_or("no backup assigned")?;
        let text = serde_json::json!({"backup_id": id, "top": top.max(prev)}).to_string();
        let tmp = self.journal.with_extension("json.tmp");
        let res = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, &self.journal)
        })();
        res.map_err(|e| format!("cannot save the write journal in the data folder ({e}); nothing was written"))
    }

    fn end_journal(&self) {
        if let Err(e) = std::fs::remove_file(&self.journal) {
            if e.kind() != std::io::ErrorKind::NotFound {
                self.set(|st| st.error = format!("Could not remove the write journal ({e}); delete write_journal.json by hand."));
            }
        }
    }

    /// Write the blocks of `image` that differ from the screen; see the module comment for the rules.
    fn write_image(&mut self, s: &mut Screen, image: &[u8], allowed: &std::collections::HashSet<u32>, zero_last: bool,
                   journal_top: u32) -> Result<usize, JobErr> {
        self.written = 0;
        self.erasing = false;
        let size = image.len() as u32;
        if size % BLOCK != 0 || !(LAYOUT_SIZE..=MAX_IMAGE).contains(&size) {
            return Err(JobErr::Plain("internal error: image size out of range".into()));
        }
        let stamp = cc::stamp_block();
        let mut todo = Vec::new();
        {
            let mut f = Flash::new(s);
            for (i, b) in (0..size).step_by(BLOCK as usize).enumerate() {
                self.progress(0.05 * i as f32 / (size / BLOCK) as f32, "Comparing with the screen…");
                let want = crc32(&scramble(&image[b as usize..(b + BLOCK) as usize], b));
                let have = f.crc_block(b, BLOCK)?;
                if have == want {
                    continue;
                }
                if b >= LAYOUT_SIZE && !allowed.contains(&b) && !self.known_blocks.contains(&(b, have))
                    && have != crc32(&scramble(&stamp, b)) {
                    return Err(JobErr::Plain(format!("flash block 0x{b:X} holds unknown data; refusing to overwrite it")));
                }
                todo.push(b);
            }
        }
        if todo.is_empty() {
            return Ok(0);
        }
        self.write_journal(journal_top)?; // every check passed: from here on the range may be half-written
        let mut rest: Vec<u32> = todo.iter().copied().filter(|&b| b != 0).collect();
        let order: Vec<u32> = if zero_last {
            rest.sort_by(|a, b| b.cmp(a));
            rest.into_iter().chain(todo.contains(&0).then_some(0)).collect()
        } else {
            rest.sort();
            todo.contains(&0).then_some(0).into_iter().chain(rest).collect()
        };
        let n = order.len();
        for (done, &b) in order.iter().enumerate() {
            if b >= MAX_IMAGE {
                return Err(JobErr::Plain(format!("internal error: block 0x{b:X} out of range")));
            }
            self.progress(0.05 + 0.95 * done as f32 / n as f32, &format!("Writing block 0x{b:X} ({} of {n})", done + 1));
            self.erasing = true;
            let mut attempt = 0;
            loop {
                let r = (|| -> Result<(), Error> {
                    let mut f = Flash::new(s);
                    for off in (0..BLOCK).step_by(2048) {
                        let a = (b + off) as usize;
                        if !f.write_page(b + off, &image[a..a + 2048], b == 0)? {
                            return Err(Error::Timeout(format!("write not acknowledged at 0x{:X}", b + off)));
                        }
                    }
                    let want = crc32(&scramble(&image[b as usize..(b + BLOCK) as usize], b));
                    if f.crc_block(b, BLOCK)? != want {
                        return Err(Error::Timeout(format!("verification failed at 0x{b:X}")));
                    }
                    Ok(())
                })();
                match r {
                    Ok(()) => {
                        self.written += 1;
                        break;
                    }
                    Err(Error::Timeout(_) | Error::Io(_)) if attempt < 2 => {
                        attempt += 1;
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    Err(e) => return Err(JobErr::Usb(e)),
                }
            }
        }
        Ok(n)
    }

    fn failed_write(&mut self, what: &str, e: JobErr) -> JobErr {
        if self.written == 0 && !self.erasing {
            return e; // refused or failed before touching the flash: keep any older journal
        }
        let msg = e.text();
        let gone = matches!(e, JobErr::Usb(Error::Io(_) | Error::NotFound));
        self.map = None;
        self.set(|st| {
            st.feeding = false;
            st.rotation.clear();
            st.needs_replug = false;
            st.layout = "incomplete".into();
            st.layout_hash = None;
            st.pages = 1;
        });
        JobErr::Incomplete(format!("{what} did not finish ({msg}). Keep the screen plugged in and run {} again, or Restore factory layout. \
                                    If the screen stays black after replugging, use Repair (rescue mode).", what.to_lowercase()), gone)
    }

    fn job_push(&mut self, s: &mut Screen, project: &Project, dir: &Path) -> Result<(), JobErr> {
        let bid = self.get(|st| st.backup_id).ok_or("no backup for this screen yet".to_string())?;
        let factory = self.backups.get(bid)?.ok_or("no backup for this screen yet".to_string())?;
        check_factory(&factory)?;
        self.progress(0.0, "Compiling…");
        let comp = cc::compile(project, &factory, Some(dir))?;
        let (old, known_tops) = {
            let mut f = Flash::new(s);
            let old = Self::read_marker(&mut f)?;
            let kt = self.present_known(&mut f)?;
            (old, kt)
        };
        let old_map = self.map.clone();
        let ours = old.map(|o| o.1).unwrap_or(LAYOUT_SIZE).max(self.journal_top());
        let top = known_tops.iter().map(|b| b + BLOCK).fold(ours, u32::max);
        let mut image = comp.image.clone();
        while (image.len() as u32) < top {
            image.extend(cc::stamp_block()); // clear what a bigger earlier layout left behind
        }
        // Keep the exact image: if the screen ever stops starting, Repair (rescue mode) writes it back.
        let images = self.data.join("images");
        let durable = |path: &Path, bytes: &[u8]| -> std::io::Result<()> {
            use std::io::Write;
            let tmp = path.with_extension("tmp");
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, path)
        };
        let saved = std::fs::create_dir_all(&images)
            .and_then(|_| durable(&images.join(format!("{:08x}.bin", comp.map.hash)), &comp.image))
            .and_then(|_| {
                let t = crate::render::now();
                let info = serde_json::json!({"name": project.name, "pages": comp.map.pages,
                    "pushed": format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)});
                std::fs::write(images.join(format!("{:08x}.json", comp.map.hash)), info.to_string())
            });
        if let Err(e) = saved {
            return Err(JobErr::Plain(format!("cannot save a copy of the design in the data folder ({e}); nothing was written")));
        }
        let allowed = (LAYOUT_SIZE..ours).step_by(BLOCK as usize).collect();
        let n = match self.write_image(s, &image, &allowed, true, image.len() as u32) {
            Ok(n) => n,
            Err(e) => return Err(self.failed_write("Push", e)),
        };
        self.end_journal();
        if let Err(e) = std::fs::write(self.maps.join(format!("{:08x}.json", comp.map.hash)), serde_json::to_string(&comp.map).unwrap_or_default()) {
            self.set(|st| st.error = format!("Pushed, but the value map could not be saved ({e}); live values need it."));
        }
        let (old_pages, cur) = self.get(|st| (st.pages, st.page));
        let new_pages = comp.map.pages as i32;
        let same_shape = old_map.as_ref().is_some_and(|m| m.glyphs == comp.map.glyphs) && old_pages == new_pages;
        let mut flipped = false;
        if n > 0 && new_pages >= 2 && old_pages >= 2 {
            // The screen redraws a page from flash when it switches to it (tested 2026-12-16).
            let cur = cur.min(new_pages - 1).min(old_pages - 1);
            flipped = s.write(hid::REG_PAGE, &[if cur == 0 { 1 } else { 0 }]).is_ok() && {
                std::thread::sleep(Duration::from_millis(400));
                s.write(hid::REG_PAGE, &[cur as u16]).is_ok()
            };
            self.set(|st| st.page = cur);
        }
        let replug = n > 0 && !(flipped && same_shape);
        self.map = Some(comp.map.clone());
        let h = comp.map.hash;
        self.set(|st| {
            st.layout = "studio".into();
            st.layout_hash = Some(h);
            st.feeding = true;
            st.needs_replug = replug;
            st.pages = if replug { new_pages.min(old_pages) } else { new_pages };
        });
        let msg = if n == 0 {
            "The screen already has this design.".to_string()
        } else if !replug {
            format!("Done: {n} block(s) written and verified, and shown on the screen.")
        } else {
            format!("Done: {n} block(s) written and verified. Unplug and replug the screen to load all of it.")
        };
        self.progress(1.0, &msg);
        Ok(())
    }

    fn job_restore(&mut self, s: &mut Screen) -> Result<(), JobErr> {
        let bid = self.get(|st| st.backup_id).ok_or("no backup for this screen".to_string())?;
        let factory = self.backups.get(bid)?.ok_or("no backup for this screen".to_string())?;
        check_factory(&factory)?;
        let old = match Self::read_marker(&mut Flash::new(s)) {
            Ok(m) => m,
            Err(JobErr::Plain(e)) if e.contains("impossible size") => None, // a damaged marker: restore anyway
            Err(e) => return Err(e),
        };
        let size = old.map(|o| o.1).unwrap_or(LAYOUT_SIZE).max(self.journal_top()).max(LAYOUT_SIZE);
        let mut image = factory.clone();
        while (image.len() as u32) < size {
            image.extend(cc::stamp_block());
        }
        let allowed = (LAYOUT_SIZE..size).step_by(BLOCK as usize).collect();
        let n = match self.write_image(s, &image, &allowed, false, size) {
            Ok(n) => n,
            Err(e) => return Err(self.failed_write("Restore", e)),
        };
        self.end_journal();
        self.map = None;
        self.set(|st| {
            st.layout = "factory".into();
            st.layout_hash = None;
            st.feeding = false;
            st.pages = 1;
            st.needs_replug = n > 0;
        });
        self.progress(1.0, if n > 0 { "Factory layout restored. Unplug and replug the screen." } else { "The screen already has its factory layout." });
        let _ = &self.data;
        Ok(())
    }
}
