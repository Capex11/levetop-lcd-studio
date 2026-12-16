//! PC readings: Windows performance counters (the ones Task Manager uses), memory, and NVIDIA NVML.

use std::collections::BTreeMap;

use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::hid::wide;

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

pub type Readings = BTreeMap<String, f64>;

pub struct Stats {
    q: isize,
    cpu: Option<isize>,
    disk_idle: Option<isize>,
    gpu: Option<isize>,
    cpu_perf: Option<isize>,
    cpu_base: Option<isize>,
    disk_bps: Option<isize>,
    net_rx: Option<isize>,
    net_tx: Option<isize>,
    nv: Option<NvGpu>,
}

// PDH handles are only used from the thread that owns Stats.
unsafe impl Send for Stats {}

impl Stats {
    pub fn new() -> Stats {
        let mut q: PDH_HQUERY = std::ptr::null_mut();
        unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) };
        let q = q as isize;
        let add = |path: &str| -> Option<isize> {
            let mut c: PDH_HCOUNTER = std::ptr::null_mut();
            let w = wide(path);
            (unsafe { PdhAddEnglishCounterW(q as PDH_HQUERY, w.as_ptr(), 0, &mut c) } == 0).then_some(c as isize)
        };
        let s = Stats {
            q,
            cpu: add(r"\Processor Information(_Total)\% Processor Utility"),
            disk_idle: add(r"\PhysicalDisk(_Total)\% Idle Time"),
            gpu: add(r"\GPU Engine(*engtype_3D)\Utilization Percentage"),
            cpu_perf: add(r"\Processor Information(_Total)\% Processor Performance"),
            cpu_base: add(r"\Processor Information(_Total)\Processor Frequency"),
            disk_bps: add(r"\PhysicalDisk(_Total)\Disk Bytes/sec"),
            net_rx: add(r"\Network Interface(*)\Bytes Received/sec"),
            net_tx: add(r"\Network Interface(*)\Bytes Sent/sec"),
            nv: NvGpu::open(),
        };
        unsafe { PdhCollectQueryData(q as PDH_HQUERY) };
        s
    }

    fn value(c: Option<isize>) -> f64 {
        let Some(c) = c else { return 0.0 };
        let mut v: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
        let r = unsafe {
            PdhGetFormattedCounterValue(c as PDH_HCOUNTER, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, std::ptr::null_mut(), &mut v)
        };
        if r != 0 {
            return 0.0;
        }
        unsafe { v.Anonymous.doubleValue }
    }

    /// Sum of a wildcard counter over all its instances.
    fn sum(c: Option<isize>) -> f64 {
        let Some(c) = c else { return 0.0 };
        let (mut size, mut count) = (0u32, 0u32);
        let r = unsafe { PdhGetFormattedCounterArrayW(c as PDH_HCOUNTER, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut()) };
        if r as u32 != PDH_MORE_DATA || size == 0 {
            return 0.0;
        }
        let mut buf = vec![0u64; (size as usize + 7) / 8];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if unsafe { PdhGetFormattedCounterArrayW(c as PDH_HCOUNTER, PDH_FMT_DOUBLE, &mut size, &mut count, items) } != 0 {
            return 0.0;
        }
        (0..count as usize)
            .map(|i| unsafe { &*items.add(i) })
            .filter(|it| it.FmtValue.CStatus == 0 || it.FmtValue.CStatus == 1)
            .map(|it| unsafe { it.FmtValue.Anonymous.doubleValue })
            .sum()
    }

    pub fn read(&mut self) -> Readings {
        unsafe { PdhCollectQueryData(self.q as PDH_HQUERY) };
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        unsafe { GlobalMemoryStatusEx(&mut m) };
        let clamp = |x: f64| x.clamp(0.0, 100.0).round();
        let mut out = Readings::new();
        out.insert("cpu".into(), clamp(Self::value(self.cpu)));
        out.insert("gpu".into(), clamp(Self::sum(self.gpu)));
        out.insert("ram".into(), clamp(m.dwMemoryLoad as f64));
        out.insert("disk".into(), clamp(100.0 - Self::value(self.disk_idle)));
        out.insert("cpu_ghz".into(), Self::value(self.cpu_base) * Self::value(self.cpu_perf) / 100.0 / 1000.0);
        out.insert("ram_gb".into(), (m.ullTotalPhys - m.ullAvailPhys) as f64 / 1073741824.0);
        out.insert("disk_mbs".into(), Self::value(self.disk_bps) / 1e6);
        out.insert("net_down_mbs".into(), Self::sum(self.net_rx) / 1e6);
        out.insert("net_up_mbs".into(), Self::sum(self.net_tx) / 1e6);
        if let Some(nv) = &self.nv {
            nv.read(&mut out);
        }
        out
    }
}

/// NVIDIA GPU via nvml.dll (ships with the driver). Absent on other GPUs: then nothing is added.
struct NvGpu {
    _lib: libloading::Library,
    dev: *mut std::ffi::c_void,
    util: unsafe extern "C" fn(*mut std::ffi::c_void, *mut [u32; 2]) -> i32,
    temp: unsafe extern "C" fn(*mut std::ffi::c_void, i32, *mut u32) -> i32,
    power: unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32,
    mem: unsafe extern "C" fn(*mut std::ffi::c_void, *mut [u64; 3]) -> i32,
}

impl NvGpu {
    fn open() -> Option<NvGpu> {
        unsafe {
            let lib = libloading::Library::new("nvml.dll").ok()?;
            let init: libloading::Symbol<unsafe extern "C" fn() -> i32> = lib.get(b"nvmlInit_v2").ok()?;
            if init() != 0 {
                return None;
            }
            let by_index: libloading::Symbol<unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32> =
                lib.get(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let mut dev = std::ptr::null_mut();
            if by_index(0, &mut dev) != 0 {
                return None;
            }
            let util = *lib.get(b"nvmlDeviceGetUtilizationRates").ok()?;
            let temp = *lib.get(b"nvmlDeviceGetTemperature").ok()?;
            let power = *lib.get(b"nvmlDeviceGetPowerUsage").ok()?;
            let mem = *lib.get(b"nvmlDeviceGetMemoryInfo").ok()?;
            Some(NvGpu { _lib: lib, dev, util, temp, power, mem })
        }
    }

    fn read(&self, out: &mut Readings) {
        unsafe {
            let mut u = [0u32; 2];
            if (self.util)(self.dev, &mut u) == 0 {
                out.insert("gpu".into(), (u[0] as f64).clamp(0.0, 100.0));
            }
            let mut t = 0u32;
            if (self.temp)(self.dev, 0, &mut t) == 0 {
                out.insert("gpu_temp".into(), t as f64);
            }
            let mut p = 0u32;
            if (self.power)(self.dev, &mut p) == 0 {
                out.insert("gpu_w".into(), p as f64 / 1000.0);
            }
            let mut m = [0u64; 3];
            if (self.mem)(self.dev, &mut m) == 0 {
                out.insert("vram_gb".into(), m[2] as f64 / 1073741824.0);
            }
        }
    }
}
