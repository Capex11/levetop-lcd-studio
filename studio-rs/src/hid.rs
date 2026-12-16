//! USB-HID transport for the LEVETOP UartTFT-II screen (VID EEEF, PID 1616).
//!
//! Short frame: 5A A5 LEN | BODY | CRC16-MODBUS(BODY) LE, inside 64-byte HID reports.
//!   BODY 03 ADDR16 CNT16 reads words, 10 ADDR16 WORD... writes words (big-endian).
//! Only one program may use the screen at a time: the named mutex Local\LevetopLCD.Screen
//! (shared with the Python tools) guards it. Register 0x7011 (firmware update mode) is refused.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::HumanInterfaceDevice::HidD_GetHidGuid;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::CancelIoEx;

pub const REPORT: usize = 64;
pub const REG_PAGE: u16 = 0x7000;
pub const REG_BACKLIGHT: u16 = 0x7001;
pub const REG_RTC: u16 = 0x7002;
const REG_UPDATE_MODE: u16 = 0x7011; // 0xAA55 here = firmware update mode. Never written.

#[derive(Debug, Clone)]
pub enum Error {
    Busy,
    NotFound,
    Io(String),
    Timeout(String),
    Refused(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Busy => write!(f, "the screen is in use by another program"),
            Error::NotFound => write!(f, "screen not connected"),
            Error::Io(s) | Error::Timeout(s) | Error::Refused(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Res<T> = Result<T, Error>;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc
}

pub fn frame(body: &[u8]) -> Vec<u8> {
    let mut v = vec![0x5A, 0xA5, (body.len() + 2) as u8];
    v.extend_from_slice(body);
    v.extend_from_slice(&crc16_modbus(body).to_le_bytes());
    v
}

/// Device paths of every connected screen.
pub fn find_devices() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut g: GUID = std::mem::zeroed();
        HidD_GetHidGuid(&mut g);
        let h = SetupDiGetClassDevsW(&g, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if h as isize == -1 {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut d: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            d.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(h, std::ptr::null(), &g, i, &mut d) == 0 {
                break;
            }
            i += 1;
            let mut need = 0u32;
            SetupDiGetDeviceInterfaceDetailW(h, &d, std::ptr::null_mut(), 0, &mut need, std::ptr::null_mut());
            if need < 8 {
                continue;
            }
            let mut buf = vec![0u32; (need as usize + 3) / 4];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(h, &d, det, need, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                continue;
            }
            let p = (*det).DevicePath.as_ptr();
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            if path.to_lowercase().contains("vid_eeef&pid_1616") {
                out.push(path);
            }
        }
        SetupDiDestroyDeviceInfoList(h);
    }
    out
}

/// A raw Windows handle that can cross threads (the handle itself is just a number).
#[derive(Clone, Copy)]
struct H(usize);
impl H {
    fn get(self) -> HANDLE {
        self.0 as HANDLE
    }
}

pub struct Screen {
    hr: H,
    hw: H,
    mutex: H,
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    alive: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
}

impl Screen {
    pub fn open() -> Res<Screen> {
        unsafe {
            let name = wide("Local\\LevetopLCD.Screen");
            let m = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if m.is_null() {
                return Err(Error::Io("cannot create the screen lock".into()));
            }
            let r = WaitForSingleObject(m, 0);
            if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
                CloseHandle(m);
                return Err(Error::Busy);
            }
            let release = |m: HANDLE| {
                ReleaseMutex(m);
                CloseHandle(m);
            };
            let paths = find_devices();
            let Some(path) = paths.first() else {
                release(m);
                return Err(Error::NotFound);
            };
            let wpath = wide(path);
            let open = |access: u32| -> Res<H> {
                let h = CreateFileW(wpath.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(),
                                    OPEN_EXISTING, 0, std::ptr::null_mut());
                if h == INVALID_HANDLE_VALUE || h.is_null() {
                    Err(Error::Io(format!("cannot open the screen (Windows error {})", GetLastError())))
                } else {
                    Ok(H(h as usize))
                }
            };
            // Separate handles: synchronous I/O serialises per handle, so a pending ReadFile would block writes.
            let hr = match open(GENERIC_READ) {
                Ok(h) => h,
                Err(e) => {
                    release(m);
                    return Err(e);
                }
            };
            let hw = match open(GENERIC_WRITE) {
                Ok(h) => h,
                Err(e) => {
                    CloseHandle(hr.get());
                    release(m);
                    return Err(e);
                }
            };
            let (tx, rx) = channel();
            let alive = Arc::new(AtomicBool::new(true));
            let a2 = alive.clone();
            let reader = std::thread::spawn(move || {
                let mut b = [0u8; REPORT + 1];
                while a2.load(Ordering::Relaxed) {
                    let mut n = 0u32;
                    if ReadFile(hr.get(), b.as_mut_ptr(), b.len() as u32, &mut n, std::ptr::null_mut()) == 0 {
                        break;
                    }
                    if n > 1 && tx.send(b[1..n as usize].to_vec()).is_err() {
                        break;
                    }
                }
            });
            Ok(Screen { hr, hw, mutex: H(m as usize), rx, buf: Vec::new(), alive, reader: Some(reader) })
        }
    }

    fn send_raw(&mut self, data: &[u8]) -> Res<()> {
        for chunk in data.chunks(REPORT) {
            let mut report = [0u8; REPORT + 1];
            report[1..1 + chunk.len()].copy_from_slice(chunk);
            let mut n = 0u32;
            let ok = unsafe {
                WriteFile(self.hw.get(), report.as_ptr(), report.len() as u32, &mut n, std::ptr::null_mut())
            };
            if ok == 0 {
                return Err(Error::Io(format!("USB write failed (Windows error {})", unsafe { GetLastError() })));
            }
        }
        Ok(())
    }

    fn drain(&mut self) {
        while self.rx.try_recv().is_ok() {}
        self.buf.clear();
    }

    /// Next CRC-valid short-frame body.
    fn next_frame(&mut self, deadline: Instant) -> Res<Vec<u8>> {
        loop {
            loop {
                let Some(i) = self.buf.windows(2).position(|w| w == [0x5A, 0xA5]) else {
                    let keep = self.buf.last() == Some(&0x5A);
                    self.buf.clear();
                    if keep {
                        self.buf.push(0x5A);
                    }
                    break;
                };
                self.buf.drain(..i);
                if self.buf.len() < 3 {
                    break;
                }
                let ln = self.buf[2] as usize;
                if ln < 3 {
                    self.buf.drain(..2);
                    continue;
                }
                if self.buf.len() < 3 + ln {
                    break;
                }
                let pkt: Vec<u8> = self.buf.drain(..3 + ln).skip(3).collect();
                let (body, crc) = pkt.split_at(ln - 2);
                if crc16_modbus(body) == u16::from_le_bytes([crc[0], crc[1]]) {
                    return Ok(body.to_vec());
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout("no reply from the screen".into()));
            }
            match self.rx.recv_timeout(left) {
                Ok(d) => self.buf.extend_from_slice(&d),
                Err(RecvTimeoutError::Timeout) => return Err(Error::Timeout("no reply from the screen".into())),
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Io("the screen was disconnected".into())),
            }
        }
    }

    /// Send frame bytes, collect every byte received for `wait` or until `until(received)` is true.
    pub fn exchange_raw(&mut self, data: &[u8], wait: Duration, until: &dyn Fn(&[u8]) -> bool) -> Res<Vec<u8>> {
        self.drain();
        self.send_raw(data)?;
        let mut out = Vec::new();
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.rx.recv_timeout(left) {
                Ok(d) => out.extend_from_slice(&d),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Io("the screen was disconnected".into())),
            }
            if until(&out) {
                break;
            }
        }
        Ok(out)
    }

    pub fn read(&mut self, addr: u16, count: u16) -> Res<Vec<u16>> {
        if !(1..=124).contains(&count) {
            return Err(Error::Refused("count must be 1..124".into()));
        }
        self.drain();
        let mut body = vec![0x03];
        body.extend_from_slice(&addr.to_be_bytes());
        body.extend_from_slice(&count.to_be_bytes());
        self.send_raw(&frame(&body))?;
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let r = self.next_frame(deadline)?;
            if r.len() >= 2 && r[0] == 0x03 && r[1] == 0xFF {
                continue; // ack
            }
            if r.len() >= 5 && r[..5] == body[..] {
                return Ok(r[5..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect());
            }
        }
    }

    pub fn write(&mut self, addr: u16, words: &[u16]) -> Res<()> {
        if words.is_empty() {
            return Ok(());
        }
        if words.len() > 120 {
            return Err(Error::Refused("at most 120 words per write".into()));
        }
        let end = addr as u32 + words.len() as u32;
        if (addr as u32) <= REG_UPDATE_MODE as u32 && (REG_UPDATE_MODE as u32) < end {
            return Err(Error::Refused("refusing to touch 0x7011 (firmware update mode)".into()));
        }
        let mut body = vec![0x10];
        body.extend_from_slice(&addr.to_be_bytes());
        for w in words {
            body.extend_from_slice(&w.to_be_bytes());
        }
        self.drain();
        self.send_raw(&frame(&body))?;
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match self.next_frame(deadline) {
                Ok(r) if r.first() == Some(&0x10) => return Ok(()),
                Ok(_) => continue,
                Err(Error::Timeout(_)) => return Ok(()), // some firmware applies writes silently
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        unsafe {
            // The reader sits in a blocking ReadFile: cancel it or CloseHandle waits forever.
            CancelIoEx(self.hr.get(), std::ptr::null());
        }
        if let Some(t) = self.reader.take() {
            // keep cancelling until the reader is out of ReadFile (a cancel can land just before it enters)
            let deadline = Instant::now() + Duration::from_secs(2);
            while !t.is_finished() && Instant::now() < deadline {
                unsafe { CancelIoEx(self.hr.get(), std::ptr::null()) };
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
        unsafe {
            CloseHandle(self.hw.get());
            CloseHandle(self.hr.get());
            ReleaseMutex(self.mutex.get());
            CloseHandle(self.mutex.get());
        }
    }
}

#[allow(dead_code)]
fn _assert_send(_: &c_void) {}
