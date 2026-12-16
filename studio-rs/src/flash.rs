//! Flash access over the extended frame: 5A A5 00 LEN16 | CMD ADDR32 DATA | CRC16-MODBUS LE.
//!   0x66 addr len  -> zlib CRC32 of the raw (scrambled) bytes; over 4 bytes it inverts, giving a reader.
//!   0x64 addr data -> write up to 2048 plain bytes (the device scrambles); a 128 KiB-aligned
//!                     address erases that whole block first.
//! The firmware copies, the NAND tables and (unless asked) block 0 are refused here.

use std::time::Duration;

use crate::hid::{crc16_modbus, Error, Res, Screen};

pub const CMD_CRC: u8 = 0x66;
pub const CMD_WRITE: u8 = 0x64;
pub const KEY: [u8; 4] = [0x9D, 0x0A, 0xD9, 0x6D];

const PROTECTED: [(u32, u32); 3] = [(0x0000_0000, 0x0002_0000), (0x01AA_0000, 0x022A_0000), (0x075E_0000, 0x0800_0000)];
/// LCD Studio only ever writes the layout area and its extra blocks.
pub const WRITE_LIMIT: u32 = 0x0040_0000;

/// Every rule a page write must pass before anything is sent to the screen.
pub fn check_write_range(addr: u32, len: usize, allow_block0: bool) -> Res<()> {
    if len == 0 || len > 2048 {
        return Err(Error::Refused("1..2048 bytes per page".into()));
    }
    let span = if addr % 0x20000 == 0 { 0x20000 } else { len as u32 };
    let end = match addr.checked_add(span) {
        Some(end) if end <= WRITE_LIMIT => end,
        _ => return Err(Error::Refused(format!("refusing to write outside 0x0-0x{WRITE_LIMIT:X} (at 0x{addr:X})"))),
    };
    if addr % 0x20000 != 0 && addr / 0x20000 != (addr + len as u32 - 1) / 0x20000 {
        return Err(Error::Refused(format!("a page at 0x{addr:X} may not cross a block boundary")));
    }
    for (lo, hi) in PROTECTED {
        if allow_block0 && lo == 0 {
            continue;
        }
        if addr < hi && end > lo {
            return Err(Error::Refused(format!("refusing to write protected flash 0x{lo:08X}-0x{hi:08X}")));
        }
    }
    Ok(())
}

/// Plain <-> stored bytes (XOR with the key, indexed by absolute address).
pub fn scramble(data: &[u8], addr: u32) -> Vec<u8> {
    data.iter().enumerate().map(|(i, b)| b ^ KEY[(addr as usize + i) % 4]).collect()
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

pub fn ext_frame(cmd: u8, addr: u32, data: &[u8]) -> Vec<u8> {
    let mut body = vec![cmd];
    body.extend_from_slice(&addr.to_be_bytes());
    body.extend_from_slice(data);
    let mut v = vec![0x5A, 0xA5, 0x00];
    v.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(&body);
    v.extend_from_slice(&crc16_modbus(&body).to_le_bytes());
    v
}

pub fn parse_ext_frames(raw: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 <= raw.len() {
        if raw[i] != 0x5A || raw[i + 1] != 0xA5 || raw[i + 2] != 0x00 {
            i += 1;
            continue;
        }
        if i + 5 > raw.len() {
            break;
        }
        let ln = u16::from_be_bytes([raw[i + 3], raw[i + 4]]) as usize;
        if ln >= 3 && i + 5 + ln <= raw.len() {
            let pkt = &raw[i + 5..i + 5 + ln];
            let (body, crc) = pkt.split_at(ln - 2);
            if crc16_modbus(body) == u16::from_le_bytes([crc[0], crc[1]]) {
                out.push(body.to_vec());
                i += 5 + ln;
                continue;
            }
        }
        i += 3;
    }
    out
}

/// CRC32 over exactly 4 bytes is an affine bijection over GF(2); invert it.
pub fn bytes_from_crc4(crc: u32) -> Option<[u8; 4]> {
    let c0 = crc32(&[0, 0, 0, 0]);
    let cols: Vec<u32> = (0..32).map(|b| crc32(&(1u32 << b).to_le_bytes()) ^ c0).collect();
    // rows[r] = (mask of input bits influencing output bit r, output bit)
    let y = crc ^ c0;
    let mut rows: Vec<(u32, u32)> = (0..32)
        .map(|r| ((0..32).fold(0u32, |m, b| m | (((cols[b] >> r) & 1) << b)), (y >> r) & 1))
        .collect();
    let mut used = [false; 32];
    let mut piv = Vec::new();
    for col in 0..32 {
        let p = (0..32).find(|&k| !used[k] && (rows[k].0 >> col) & 1 == 1)?;
        used[p] = true;
        for k in 0..32 {
            if k != p && (rows[k].0 >> col) & 1 == 1 {
                rows[k] = (rows[k].0 ^ rows[p].0, rows[k].1 ^ rows[p].1);
            }
        }
        piv.push((p, col));
    }
    let mut x = 0u32;
    for (p, col) in piv {
        if rows[p].1 == 1 {
            x |= 1 << col;
        }
    }
    let out = x.to_le_bytes();
    (crc32(&out) == crc).then_some(out)
}

pub struct Flash<'a> {
    pub s: &'a mut Screen,
}

impl<'a> Flash<'a> {
    pub fn new(s: &'a mut Screen) -> Self {
        Flash { s }
    }

    /// CRC32 of the raw bytes [addr, addr+len), or None when the screen does not answer in time.
    pub fn crc(&mut self, addr: u32, len: u32, wait: Duration) -> Res<Option<u32>> {
        let want = addr.to_be_bytes();
        let find = |raw: &[u8]| -> Option<u32> {
            parse_ext_frames(raw).into_iter().find_map(|b| {
                (b.len() >= 9 && b[0] == CMD_CRC && b[1..5] == want).then(|| u32::from_be_bytes([b[5], b[6], b[7], b[8]]))
            })
        };
        let raw = self.s.exchange_raw(&ext_frame(CMD_CRC, addr, &len.to_be_bytes()), wait, &|r| find(r).is_some())?;
        Ok(find(&raw))
    }

    pub fn crc_block(&mut self, addr: u32, len: u32) -> Res<u32> {
        self.crc(addr, len, Duration::from_secs(5))?
            .ok_or_else(|| Error::Timeout(format!("no checksum from the screen at 0x{addr:X}")))
    }

    /// 4 raw (still scrambled) bytes.
    pub fn read4(&mut self, addr: u32) -> Res<[u8; 4]> {
        let c = self.crc(addr, 4, Duration::from_secs(1))?
            .ok_or_else(|| Error::Timeout(format!("no answer reading 0x{addr:X}")))?;
        bytes_from_crc4(c).ok_or_else(|| Error::Io("checksum inversion failed".into()))
    }

    /// Plain bytes, read 4 at a time (slow: about 1.3 KB/s).
    pub fn read_plain(&mut self, addr: u32, len: u32, progress: &mut dyn FnMut(u32, u32)) -> Res<Vec<u8>> {
        let mut out = Vec::with_capacity(len as usize);
        let mut a = addr;
        while a < addr + len {
            out.extend_from_slice(&self.read4(a)?);
            a += 4;
            if (a - addr) % 1024 == 0 {
                progress(a - addr, len);
            }
        }
        out.truncate(len as usize);
        Ok(scramble(&out, addr))
    }

    pub fn is_erased(&mut self, addr: u32, len: u32) -> Res<bool> {
        Ok(self.crc_block(addr, len)? == crc32(&vec![0xFF; len as usize]))
    }

    /// Write up to 2048 plain bytes. A 128 KiB-aligned address erases that block first.
    pub fn write_page(&mut self, addr: u32, data: &[u8], allow_block0: bool) -> Res<bool> {
        check_write_range(addr, data.len(), allow_block0)?;
        let want = addr.to_be_bytes();
        let ok = |raw: &[u8]| -> Option<bool> {
            parse_ext_frames(raw).into_iter().find_map(|b| {
                (b.len() >= 7 && b[0] == CMD_WRITE && b[1..5] == want).then(|| &b[5..7] == b"OK")
            })
        };
        let raw = self.s.exchange_raw(&ext_frame(CMD_WRITE, addr, data), Duration::from_secs(3), &|r| ok(r).is_some())?;
        Ok(ok(&raw).unwrap_or(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_ranges() {
        let bad = |a: u32, n: usize, b0: bool| check_write_range(a, n, b0).is_err();
        assert!(bad(0, 2048, false)); // block 0 needs explicit permission
        assert!(!bad(0, 2048, true));
        assert!(!bad(0x20000, 2048, false));
        assert!(!bad(0x20800, 2048, false));
        assert!(!bad(0x3E0000, 2048, false)); // last allowed block
        assert!(!bad(0x3FF800, 2048, false)); // last page
        assert!(bad(0x400000, 2048, false)); // past the layout area
        assert!(bad(0x01AA0000, 2048, false)); // firmware
        assert!(bad(0x0800_0000, 2048, false)); // wraps onto the firmware
        assert!(bad(0xFFFF_F800, 2048, false)); // overflow
        assert!(bad(0x3FFC00, 2048, false)); // runs past the end
        assert!(bad(0x3FC00, 2048, false)); // crosses a block boundary
        assert!(bad(0x20000, 0, false));
        assert!(bad(0x20000, 2049, false));
    }
    #[test]
    fn crc4_roundtrip() {
        for v in [[0u8, 0, 0, 0], [0x9D, 0x0A, 0xD9, 0x6D], [1, 2, 3, 4], [0xFF; 4]] {
            assert_eq!(bytes_from_crc4(crc32(&v)), Some(v));
        }
    }
    #[test]
    fn frames() {
        let f = ext_frame(CMD_CRC, 0x1234, &[0, 0, 0, 4]);
        assert_eq!(parse_ext_frames(&f), vec![f[5..f.len() - 2].to_vec()]);
    }
}
