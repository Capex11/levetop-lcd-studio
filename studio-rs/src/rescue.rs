//! Rescue mode: the screen's own USB bootloader, for a screen that no longer starts.
//!
//! Enter it by holding the button on the back while plugging the screen in (the backlight comes on). The
//! screen then appears as a USB serial port (VID EEEF, PID 268A). Its controller is a LEVETOP LT168B; the
//! protocol below was read from LEVETOP's LT_Uart_GUI V3.53B (static analysis) and tested on the real screen
//! on 2026-12-16 (see docs/RECOVERY.md). CRC0 = standard CRC-32 table, start 0, no final XOR.
//!
//!   K  4B sub "LT" nonce32 crc0(0..12 with chip 0x1971168B in 8..12) E8 17 .. 7F .. len32@20 .. crc0(0..32)@32
//!      sub 0x30 = identify, 0x32 = flash programming. Reply 'K' + crc0(4B sub "LT" nonce 8B 16 71 19 "POTL").
//!   m  6D 01 sel        flash id; reply 7D id24 (sel 1 = NAND read id; W25N01GV = 21 AA EF)
//!   o  6F 02            NAND addressing; reply 7F
//!   l  6C addr32 toggle len16 data crc0   one 2 KB page; reply 7C status (status <= 1 = ok)
//!   n  6E addr32 len32 expect32 crc0       device CRC0 of a range; reply 7E '0' progress / '1' match / '2' differs
//!
//! Only these commands exist in this file. The bootloader also has commands that rewrite the controller's own
//! program (K/0x31, 'L', 'J', 'N', 'H', 'I') or erase the whole chip ('h'); they are never sent.
//! Writes follow LEVETOP's tool: K/0x32 with the length, then every page from address 0 up to that length.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Devices::Communication::*;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;

use crate::hid::wide;

pub const BLOCK: u32 = 0x20000;
const PAGE: usize = 0x800;
const CHIP: u32 = 0x1971_168B;
const NAND_ID: [u8; 4] = [0x7D, 0x21, 0xAA, 0xEF];

pub fn crc0(d: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new_with_initial(0xFFFF_FFFF);
    h.update(d);
    h.finalize() ^ 0xFFFF_FFFF
}

/// COM port name of a screen in rescue mode, if one is plugged in.
pub fn find_port() -> Option<String> {
    unsafe {
        let en = wide("USB\\VID_EEEF&PID_268A");
        let set = SetupDiGetClassDevsW(std::ptr::null(), en.as_ptr(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if set as isize == -1 {
            return None;
        }
        let mut found = None;
        let mut i = 0;
        loop {
            let mut d: SP_DEVINFO_DATA = std::mem::zeroed();
            d.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut d) == 0 {
                break;
            }
            i += 1;
            let key = SetupDiOpenDevRegKey(set, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
            if key as isize == -1 || key.is_null() {
                continue;
            }
            let mut buf = [0u16; 64];
            let mut len = (buf.len() * 2) as u32;
            let name = wide("PortName");
            let ok = RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut len) == 0;
            RegCloseKey(key);
            if ok {
                let s = String::from_utf16_lossy(&buf[..(len as usize / 2)]).trim_end_matches('\0').to_string();
                if s.starts_with("COM") {
                    found = Some(s);
                    break;
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        found
    }
}

struct Port {
    h: HANDLE,
    lock: HANDLE,
}

impl Port {
    fn open(name: &str) -> Result<Port, String> {
        unsafe {
            let m = CreateMutexW(std::ptr::null(), 0, wide("Local\\LevetopLCD.Screen").as_ptr());
            if m.is_null() {
                return Err("cannot create the screen lock".into());
            }
            // LCD Studio's own screen thread takes this lock briefly every 2 s while it looks for the screen.
            let r = WaitForSingleObject(m, 3000);
            if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
                CloseHandle(m);
                return Err("the screen lock is held (another LCD tool, or a second screen connected normally); close it first".into());
            }
            let path = wide(&format!("\\\\.\\{name}"));
            let h = CreateFileW(path.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                let e = GetLastError();
                ReleaseMutex(m);
                CloseHandle(m);
                return Err(format!("cannot open {name} (Windows error {e})"));
            }
            // Reads return at once with whatever has arrived; writes give up after 2 s.
            let to = COMMTIMEOUTS { ReadIntervalTimeout: u32::MAX, ReadTotalTimeoutMultiplier: 0, ReadTotalTimeoutConstant: 0,
                                    WriteTotalTimeoutMultiplier: 0, WriteTotalTimeoutConstant: 2000 };
            if SetCommTimeouts(h, &to) == 0 {
                CloseHandle(h);
                ReleaseMutex(m);
                CloseHandle(m);
                return Err(format!("cannot set up {name}"));
            }
            PurgeComm(h, PURGE_RXCLEAR | PURGE_TXCLEAR | PURGE_RXABORT | PURGE_TXABORT);
            Ok(Port { h, lock: m })
        }
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        let mut n = 0u32;
        let ok = unsafe { WriteFile(self.h, data.as_ptr(), data.len() as u32, &mut n, std::ptr::null_mut()) };
        if ok == 0 || n as usize != data.len() {
            return Err("the screen stopped answering (unplugged?)".into());
        }
        Ok(())
    }

    /// One reply: whatever arrives until nothing more comes for 50 ms, or nothing at all within `timeout`.
    fn reply(&mut self, timeout: Duration) -> Result<Vec<u8>, String> {
        let end = Instant::now() + timeout;
        let mut out = Vec::new();
        let mut last = Instant::now();
        let mut buf = [0u8; 4096];
        while Instant::now() < end {
            let mut n = 0u32;
            if unsafe { ReadFile(self.h, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) } == 0 {
                return Err("the screen stopped answering (unplugged?)".into());
            }
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
                last = Instant::now();
            } else if !out.is_empty() && last.elapsed() >= Duration::from_millis(50) {
                break;
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(out)
    }

    fn drain(&mut self) {
        let _ = self.reply(Duration::from_millis(30));
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.h);
            ReleaseMutex(self.lock);
            CloseHandle(self.lock);
        }
    }
}

fn pad64(b: &[u8]) -> Vec<u8> {
    let mut v = b.to_vec();
    v.resize(64, 0);
    v
}

pub struct Boot {
    port: Port,
    pub boot_version: u32,
}

impl Boot {
    /// Open the rescue port and check that it really is an LT168B bootloader (read-only).
    pub fn open() -> Result<Boot, String> {
        let name = find_port().ok_or("no screen in rescue mode (hold the button on the back while plugging it in)")?;
        let port = Port::open(&name)?; // `name` only used here
        let mut b = Boot { port, boot_version: 0 };
        b.connect(0x30, 0)?;
        Ok(b)
    }

    fn connect(&mut self, sub: u8, len: u32) -> Result<(), String> {
        let nonce = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)) as u32;
        let p = k_packet(sub, len, nonce);
        self.port.drain();
        self.port.write(&p)?;
        let r = self.port.reply(Duration::from_secs(2))?;
        let mut proof = vec![0x4B, sub, b'L', b'T'];
        proof.extend_from_slice(&nonce.to_le_bytes());
        proof.extend_from_slice(&CHIP.to_le_bytes());
        proof.extend_from_slice(b"POTL");
        if r.len() < 13 || r[0] != b'K' || u32::from_le_bytes(r[1..5].try_into().unwrap()) != crc0(&proof) {
            return Err(if r.is_empty() { "the screen does not answer in rescue mode; unplug it and enter rescue mode again".into() }
                       else { "this is not an LT168B screen; the repair tool only supports that controller".into() });
        }
        self.boot_version = u32::from_le_bytes(r[9..13].try_into().unwrap());
        Ok(())
    }
}

/// K packet. Only sub 0x30 (identify) and 0x32 (flash programming) exist here; 0x31 would update the controller's program.
fn k_packet(sub: u8, len: u32, nonce: u32) -> Vec<u8> {
    assert!(matches!(sub, 0x30 | 0x32), "K/{sub:#x} is never sent");
    {
        let mut p = vec![0u8; 64];
        p[0] = 0x4B;
        p[1] = sub;
        p[2..4].copy_from_slice(b"LT");
        p[4..8].copy_from_slice(&nonce.to_le_bytes());
        p[8..12].copy_from_slice(&CHIP.to_le_bytes());
        let c = crc0(&p[..12]);
        p[8..12].copy_from_slice(&c.to_le_bytes());
        p[12] = 0xE8;
        p[13] = 0x17;
        p[16] = 0x7F;
        p[20..24].copy_from_slice(&len.to_le_bytes());
        let c = crc0(&p[..32]);
        p[32..36].copy_from_slice(&c.to_le_bytes());
        p
    }
}

fn l_packet(addr: u32, toggle: u8, page: &[u8]) -> Vec<u8> {
    let mut p = vec![0x6C];
    p.extend_from_slice(&addr.to_le_bytes());
    p.push(toggle);
    p.extend_from_slice(&(page.len() as u16).to_le_bytes());
    p.extend_from_slice(page);
    let c = crc0(&p);
    p.extend_from_slice(&c.to_le_bytes());
    p
}

fn n_packet(addr: u32, len: u32, expect: u32) -> Vec<u8> {
    let mut p = vec![0x6E];
    p.extend_from_slice(&addr.to_le_bytes());
    p.extend_from_slice(&len.to_le_bytes());
    p.extend_from_slice(&expect.to_le_bytes());
    let c = crc0(&p);
    p.extend_from_slice(&c.to_le_bytes());
    p
}

/// The final answer to a checksum request inside whatever arrived: replies are one USB packet each
/// (63 or 64 bytes), so a progress reply and the final one can arrive together.
fn crc_result(buf: &[u8]) -> Option<u32> {
    (0..buf.len().saturating_sub(5))
        .filter(|&i| i == 0 || i % 63 == 0 || i % 64 == 0)
        .filter(|&i| buf[i] == 0x7E && matches!(buf[i + 1], b'1' | b'2'))
        .map(|i| u32::from_le_bytes(buf[i + 2..i + 6].try_into().unwrap()))
        .last()
}

impl Boot {

    /// Flash chip check and NAND mode (read-only). Only the W25N01GV NAND these screens use is accepted.
    fn prepare(&mut self) -> Result<(), String> {
        let mut id = Vec::new();
        for sel in [0u8, 1] {
            self.port.write(&pad64(&[0x6D, 0x01, sel]))?;
            id = self.port.reply(Duration::from_secs(4))?;
            if id.starts_with(&NAND_ID) {
                break;
            }
        }
        if !id.starts_with(&NAND_ID) {
            return Err(format!("unexpected flash chip ({}); not touching it", hex(&id[..id.len().min(4)])));
        }
        self.port.write(&pad64(&[0x6F, 0x02]))?;
        let r = self.port.reply(Duration::from_secs(3))?;
        if r.first() != Some(&0x7F) {
            return Err("the screen did not accept NAND mode".into());
        }
        Ok(())
    }

    /// The device's CRC0 of [addr, addr+len).
    fn crc(&mut self, addr: u32, len: u32, expect: u32) -> Result<u32, String> {
        self.port.write(&pad64(&n_packet(addr, len, expect)))?;
        let end = Instant::now() + Duration::from_secs(30 + len as u64 / 30_000);
        while Instant::now() < end {
            let r = self.port.reply(Duration::from_secs(5))?;
            if let Some(v) = crc_result(&r) {
                return Ok(v);
            }
            if !r.is_empty() && r[0] != 0x7E {
                return Err(format!("unexpected answer to a flash check ({})", hex(&r[..r.len().min(6)])));
            }
        }
        Err("the flash check timed out".into())
    }

    /// Device CRC of each 128 KB block in [0, len) (read-only).
    pub fn block_crcs(&mut self, len: u32, progress: &mut dyn FnMut(f32)) -> Result<Vec<u32>, String> {
        if len > crate::flash::WRITE_LIMIT {
            return Err("internal error: check range too large".into());
        }
        self.prepare()?;
        let n = len.div_ceil(BLOCK);
        let mut v = Vec::new();
        for i in 0..n {
            progress(i as f32 / n as f32);
            v.push(self.crc(i * BLOCK, BLOCK, 0)?);
        }
        Ok(v)
    }

    /// Write image[0..len) page by page from address 0, then check every block's CRC.
    pub fn write(&mut self, image: &[u8], progress: &mut dyn FnMut(f32)) -> Result<(), String> {
        let len = image.len() as u32;
        if len == 0 || len % BLOCK != 0 || len > crate::flash::WRITE_LIMIT {
            return Err("internal error: bad repair length".into());
        }
        self.connect(0x30, len)?;
        self.connect(0x32, len)?;
        self.prepare()?;
        let pages = image.len() / PAGE;
        let mut toggle = 0u8;
        for (i, page) in image.chunks(PAGE).enumerate() {
            progress(0.9 * i as f32 / pages as f32);
            let addr = (i * PAGE) as u32;
            let p = l_packet(addr, toggle, page);
            let mut ok = false;
            for _ in 0..3 {
                self.port.write(&p)?;
                let r = self.port.reply(Duration::from_secs(3))?;
                if r.len() >= 2 && r[0] == 0x7C && (r[1] as i8) <= 1 {
                    ok = true;
                    break;
                }
            }
            if !ok {
                return Err(format!("the screen did not accept the page at 0x{addr:X}"));
            }
            toggle ^= 1;
        }
        for (i, blk) in image.chunks(BLOCK as usize).enumerate() {
            progress(0.9 + 0.1 * i as f32 / (len / BLOCK) as f32);
            let want = crc0(blk);
            let got = self.crc(i as u32 * BLOCK, BLOCK, want)?;
            if got != want {
                return Err(format!("block 0x{:X} did not verify after writing; try Repair again", i as u32 * BLOCK));
            }
        }
        progress(1.0);
        Ok(())
    }
}

impl Boot {
    /// Check every block of `image` against the screen (read-only); returns the differing block addresses.
    pub fn verify(&mut self, image: &[u8]) -> Result<Vec<u32>, String> {
        let mut bad = Vec::new();
        for (i, blk) in image.chunks(BLOCK as usize).enumerate() {
            let want = crc0(blk);
            if self.crc(i as u32 * BLOCK, BLOCK, want)? != want {
                bad.push(i as u32 * BLOCK);
            }
        }
        Ok(bad)
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// A design or factory layout the repair can write back.
#[derive(Clone)]
pub struct Candidate {
    pub name: String,
    pub data: Arc<Vec<u8>>,
}

#[derive(Clone, Default)]
pub struct Diagnosis {
    /// The designs compared, as they were at check time; repair picks from these.
    pub cands: Vec<Candidate>,
    /// per candidate: indices of blocks that differ from the screen
    pub differ: Vec<Vec<u32>>,
    pub best: Option<usize>,
    /// Counts checks, so the window applies `best` once per check.
    pub id: u64,
}

#[derive(Clone, Default)]
pub struct RescueState {
    pub port: Option<String>,
    pub busy: Option<String>,
    pub progress: f32,
    pub message: String,
    pub error: String,
    pub boot_version: u32,
    pub diagnosis: Option<Diagnosis>,
    pub done: bool,
}

pub struct Rescue {
    pub state: Arc<Mutex<RescueState>>,
    last_poll: Instant,
}

impl Default for Rescue {
    fn default() -> Self {
        Rescue { state: Arc::default(), last_poll: Instant::now() - Duration::from_secs(10) }
    }
}

impl Rescue {
    /// Cheap check for a screen in rescue mode, at most every 2 s.
    pub fn poll(&mut self) {
        if self.last_poll.elapsed() < Duration::from_secs(2) || self.state.lock().unwrap().busy.is_some() {
            return;
        }
        self.last_poll = Instant::now();
        let p = find_port();
        let mut s = self.state.lock().unwrap();
        if p.is_none() {
            s.diagnosis = None;
        }
        s.port = p;
    }

    fn spawn(&self, what: &str, repaint: impl Fn() + Send + 'static, job: impl FnOnce(&Arc<Mutex<RescueState>>, &dyn Fn()) -> Result<String, String> + Send + 'static) {
        {
            let mut s = self.state.lock().unwrap();
            if s.busy.is_some() {
                return;
            }
            s.busy = Some(what.into());
            s.progress = 0.0;
            s.error.clear();
            s.message.clear();
            s.done = false;
        }
        let st = self.state.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&st, &repaint)))
                .unwrap_or_else(|_| Err("internal error".into()));
            let mut s = st.lock().unwrap();
            s.busy = None;
            match r {
                Ok(m) => s.message = m,
                Err(e) => s.error = e,
            }
            drop(s);
            repaint();
        });
    }

    /// Read-only: compare every candidate with the screen block by block.
    pub fn check(&self, cands: Vec<Candidate>, repaint: impl Fn() + Send + 'static) {
        self.spawn("Checking the flash", repaint, move |st, rp| {
            let mut boot = Boot::open()?;
            st.lock().unwrap().boot_version = boot.boot_version;
            let len = cands.iter().map(|c| c.data.len() as u32).max().unwrap_or(BLOCK).min(crate::flash::WRITE_LIMIT);
            let dev = boot.block_crcs(len, &mut |f| {
                st.lock().unwrap().progress = f;
                rp();
            })?;
            let differ: Vec<Vec<u32>> = cands.iter().map(|c| {
                c.data.chunks(BLOCK as usize).enumerate().filter(|(i, b)| dev[*i] != crc0(b)).map(|(i, _)| i as u32).collect()
            }).collect();
            // best = the design whose blocks mostly match (fewest differing, relative to its size)
            let best = (0..cands.len()).filter(|&i| differ[i].len() * 2 < cands[i].data.len() / BLOCK as usize)
                .min_by_key(|&i| differ[i].len());
            let msg = match best {
                Some(i) if differ[i].is_empty() => format!("The flash holds \"{}\" intact. The problem is not the flash.", cands[i].name),
                Some(i) => format!("The flash holds \"{}\" with {} damaged block(s). Repair can fix it.", cands[i].name, differ[i].len()),
                None => "None of the saved designs matches the flash. Pick one to write back.".into(),
            };
            let mut s = st.lock().unwrap();
            let id = s.diagnosis.as_ref().map(|d| d.id).unwrap_or(0) + 1;
            s.diagnosis = Some(Diagnosis { cands, differ, best, id });
            Ok(msg)
        });
    }

    /// Write image[0..up_to) and verify it.
    /// Write cand[0..up_to), then verify every block of the candidate.
    pub fn repair(&self, cand: Candidate, up_to: u32, repaint: impl Fn() + Send + 'static) {
        self.state.lock().unwrap().diagnosis = None; // a new check is needed after any write attempt
        self.spawn("Repairing", repaint, move |st, rp| {
            let mut boot = Boot::open()?;
            let n = (up_to as usize).min(cand.data.len());
            if n == 0 {
                return Err("nothing to repair".into());
            }
            boot.write(&cand.data[..n], &mut |f| {
                st.lock().unwrap().progress = 0.9 * f;
                rp();
            })?;
            let bad = boot.verify(&cand.data)?;
            if !bad.is_empty() {
                return Err(format!("written, but {} block(s) of \"{}\" still differ (first at 0x{:X}); run Check again", bad.len(), cand.name, bad[0]));
            }
            st.lock().unwrap().done = true;
            Ok(format!("Repaired and verified: all of \"{}\" matches. Unplug the screen and plug it in normally.", cand.name))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc0_matches_the_bootloader() {
        assert_eq!(crc0(b"123456789"), 0x2DFD2D88);
        // identify proof seen on the real screen (restore.log): sub 0x30, chip LT168B
        let mut p = vec![0x4B, 0x30, b'L', b'T'];
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&CHIP.to_le_bytes());
        p.extend_from_slice(b"POTL");
        assert_eq!(p.len(), 16);
    }

    fn hx(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn packets_match_the_tool_that_fixed_the_screen() {
        // from tools/lt168_boot.py (nonce 0x12345678, length 0x20000)
        assert_eq!(&k_packet(0x32, 0x20000, 0x12345678)[..36],
                   &hx("4b324c547856341209cf0850e81700007f0000000000020000000000000000000c8cb7ef")[..]);
        let data: Vec<u8> = (0..16).collect();
        assert_eq!(l_packet(0x800, 1, &data), hx("6c00080000011000000102030405060708090a0b0c0d0e0fb3f57601"));
        assert_eq!(n_packet(0x20000, 0x20000, 0xdeadbeef), hx("6e0000020000000200efbeaddedb183686"));
    }

    #[test]
    #[should_panic]
    fn mcu_update_is_never_built() {
        k_packet(0x31, 0, 0);
    }

    #[test]
    fn checksum_reply_found_after_progress() {
        let mut buf = vec![0x7E, b'0', 1, 2, 3, 4];
        buf.resize(64, 0);
        buf.extend_from_slice(&[0x7E, b'1', 0x89, 0x21, 0xBE, 0x1B]);
        buf.resize(128, 0);
        assert_eq!(crc_result(&buf), Some(0x1BBE2189));
        assert_eq!(crc_result(&[0x7E, b'0', 0, 0, 0, 0]), None);
    }
}
