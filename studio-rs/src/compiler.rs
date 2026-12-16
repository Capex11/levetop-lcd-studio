//! Project -> flash image (0x0 .. up to 0x400000) + variable map. Same layout and map format as the
//! Python LCD Studio, so either app can feed a layout the other one pushed.
//!
//!   0x08 / 0x20 / 0x30  index: page table, background table, glyph table (addr u32, count u32)
//!   0x19E00             marker "LCDSTUD1" + layout hash, image size, backup id
//!   0x19F00             background table;  0x1A000.. display lists;  0x1DDD0 page table
//!   0x1DE96             page-1 background (RGB565);  0x8E696 glyph table (12 B per entry)
//!   0xA0000 + 460800*k  background of page k+2 (packed), then glyph / bar pixels (ARGB4444)

use std::path::Path;

use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

use crate::flash::crc32;
use crate::project::{stat, Element, Project};
use crate::render::{self, AM_INDEX, H, W};

pub const BLOCK: u32 = 0x20000;
pub const LAYOUT_SIZE: u32 = 0xA0000;
pub const MAX_IMAGE: u32 = 0x400000;
pub const STAMP: [u8; 12] = [0x19, 0x85, 0x20, 0x03, 0x00, 0x00, 0x08, 0x00, 0x31, 0x0f, 0x1a, 0xbb];
const IDX_PAGES: usize = 0x08;
const IDX_BG: usize = 0x20;
const IDX_GLYPHS: usize = 0x30;
pub const ZERO_AREA: (usize, usize) = (0x19DD0, 0x1DDD0);
pub const MARKER_AT: usize = 0x19E00;
pub const MARKER_MAGIC: &[u8; 8] = b"LCDSTUD1";
const BG_TABLE_AT: usize = 0x19F00;
const LISTS_AT: usize = 0x1A000;
pub const PAGE_TABLE: usize = 0x1DDD0;
const TOUCH_EMPTY: u32 = 0x1DE84;
/// Pages a design may have. The screen's firmware draws numbers and clocks only on pages 1-3 (a 5-page
/// design verified byte for byte on 2026-12-16 showed backgrounds but no values on pages 4 and 5).
pub const MAX_PAGES: usize = 3;
/// Older layouts on a screen may still have up to 7 pages; their value maps stay usable.
const MAP_MAX_PAGES: usize = 7;
const BG0_AT: usize = 0x1DE96;
pub const GLYPH_TABLE: usize = 0x8E696;
const EXTRA_AT: usize = 0xA0000;
const BG_BYTES: usize = (W * H * 2) as usize; // pages 2+ are packed back to back from EXTRA_AT
pub const VAR_BASE: u16 = 0x0100;
const RTC_HOUR: u16 = 0x7005;
const RTC_MIN: u16 = 0x7006;

pub fn stamp_block() -> Vec<u8> {
    let mut v = vec![0xFF; BLOCK as usize];
    v[..12].copy_from_slice(&STAMP);
    v
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ValueMap {
    pub stat: String,
    pub digits: i32,
    pub decimals: i32,
    pub zero_pad: bool,
    pub vars: Vec<u16>,
    #[serde(default)]
    pub page: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BarMap {
    pub stat: String,
    pub var: u16,
    pub max: f64,
    #[serde(default)]
    pub page: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LayoutMap {
    pub version: u32,
    pub hash: u32,
    pub size: u32,
    #[serde(default)]
    pub backup_id: u32,
    pub pages: usize,
    #[serde(default)]
    pub glyphs: usize,
    pub values: Vec<ValueMap>,
    pub bars: Vec<BarMap>,
    #[serde(default)]
    pub flags: Vec<serde_json::Value>,
    pub var_first: u16,
    pub var_count: u16,
}

pub struct Compiled {
    pub image: Vec<u8>,
    pub map: LayoutMap,
}

// ------------------------------------------------------------------ pixels
pub fn rgb565(p: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity((p.width() * p.height() * 2) as usize);
    for px in p.data().chunks_exact(4) {
        let v = ((px[0] as u16 >> 3) << 11) | ((px[1] as u16 >> 2) << 5) | (px[2] as u16 >> 3);
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn argb4444(p: &Pixmap) -> Vec<u8> {
    let s = render::straight(p);
    let mut out = Vec::with_capacity(s.len() / 2);
    for px in s.chunks_exact(4) {
        let v = ((px[3] as u16 >> 4) << 12) | ((px[0] as u16 >> 4) << 8) | ((px[1] as u16 >> 4) << 4) | (px[2] as u16 >> 4);
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

// ------------------------------------------------------------------ records
fn rec(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(5 + payload.len());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&0xFFFFu16.to_le_bytes());
    v.push(payload.len() as u8);
    v.extend_from_slice(payload);
    v
}

fn words(ws: &[u16]) -> Vec<u8> {
    ws.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn icon_rec(var: u16, x: i32, y: i32, first: usize, vmin: u16, vmax: u16) -> Vec<u8> {
    rec(3, &words(&[var, x as u16, y as u16, first as u16, 0xFFFF, vmin, vmax, 0xFFFF]))
}

fn bar_rec(var: u16, x: i32, y: i32, fill: usize, vmax: u8, track: usize) -> Vec<u8> {
    let mut p = words(&[var, x as u16, y as u16, fill as u16]);
    p.extend_from_slice(&[0, vmax, 0, 0, 0]);
    p.extend(words(&[x as u16, y as u16, track as u16, 0xFFFF]));
    rec(11, &p)
}

fn clock_rec(x: i32, y: i32, first: usize, last: usize, fmt: u8) -> Vec<u8> {
    let mut p = words(&[x as u16, y as u16, first as u16, last as u16]);
    p.push(fmt);
    p.extend_from_slice(&[0xFF, 0xFF]);
    rec(6, &p)
}

// ------------------------------------------------------------------ checks
pub fn validate(p: &Project) -> Result<(), String> {
    if p.pages.is_empty() || p.pages.len() > MAX_PAGES {
        return Err(format!("a design has 1 to {MAX_PAGES} pages (the screen shows live values only on pages 1-{MAX_PAGES}); remove the extra pages"));
    }
    for (id, f) in &p.fonts.0 {
        if !(6..=240).contains(&f.size) {
            return Err(format!("digit font {id}: size must be 6-240"));
        }
        render::safe_name(&f.file)?;
    }
    for (pi, page) in p.pages.iter().enumerate() {
        for el in &page.elements {
            if let Some(f) = el.font_id() {
                if !p.fonts.contains(f) {
                    return Err(format!("page {}: unknown digit font {f:?}", pi + 1));
                }
            }
            match el {
                Element::Value { digits, decimals, .. } if !(1..=8).contains(digits) || *decimals < 0 || decimals >= digits => {
                    return Err(format!("page {}: a value needs 1-8 digits and fewer decimals than digits", pi + 1));
                }
                Element::Bar { max, w, h, .. } => {
                    if *max <= 0.0 {
                        return Err(format!("page {}: a bar's 'full at' must be above 0", pi + 1));
                    }
                    if !(2..=480).contains(w) || !(2..=480).contains(h) {
                        return Err(format!("page {}: bar size must be 2-480", pi + 1));
                    }
                }
                Element::Text { size, .. } if !(4..=300).contains(size) => {
                    return Err(format!("page {}: text size must be 4-300", pi + 1));
                }
                Element::Shape { w, h, .. } | Element::Image { w, h, .. } if !(1..=2000).contains(w) || !(1..=2000).contains(h) => {
                    return Err(format!("page {}: size must be 1-2000", pi + 1));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// A saved LCD Studio image is intact: size in range, marker present, marker size and hash match the bytes.
pub fn check_image(img: &[u8]) -> Result<u32, String> {
    let n = img.len();
    if n % BLOCK as usize != 0 || !(LAYOUT_SIZE as usize..=MAX_IMAGE as usize).contains(&n) || &img[MARKER_AT..MARKER_AT + 8] != MARKER_MAGIC {
        return Err("not an LCD Studio image".into());
    }
    let u = |i: usize| u32::from_le_bytes(img[i..i + 4].try_into().unwrap());
    let mut hashed = img[..MARKER_AT].to_vec();
    hashed.extend_from_slice(&img[MARKER_AT + 20..]);
    if u(MARKER_AT + 12) as usize != n || crc32(&hashed) != u(MARKER_AT + 8) {
        return Err("the image is damaged".into());
    }
    Ok(u(MARKER_AT + 8))
}

fn on_panel(what: &str, page: usize, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    if x < 0 || y < 0 || x + w > W as i32 || y + h > H as i32 {
        return Err(format!("{what} on page {} goes off the screen (x {x}, y {y}, {w}×{h})", page + 1));
    }
    Ok(())
}

enum Entry {
    Empty,
    Pix(Pixmap),
    Alias(usize),
}

// ------------------------------------------------------------------ space
/// (values, 12-hour clocks, 24-hour clocks) drawn with digit font `id`.
fn font_uses(project: &Project, id: &str) -> (bool, bool, bool) {
    let els = || project.pages.iter().flat_map(|p| p.elements.iter());
    (els().any(|e| matches!(e, Element::Value { font, .. } if font == id)),
     els().any(|e| matches!(e, Element::Clock { font, hours, .. } if font == id && hours == "12")),
     els().any(|e| matches!(e, Element::Clock { font, hours, .. } if font == id && hours != "12")))
}

/// Picture k of a glyph set (0 blank, 1-10 digits, 11-14 colon, 15-16 AM/PM) is stored only if used.
fn glyph_needed((value, c12, c24): (bool, bool, bool), k: usize) -> bool {
    match k {
        0 => value || c12,
        1..=10 => value || c12 || c24,
        11..=14 => c12 || c24,
        _ => c12,
    }
}

/// Bytes of layout space the design needs, and the most there is.
pub fn space(project: &Project, glyphs: &[(String, render::GlyphSet)]) -> (usize, usize) {
    let size = |w: u32, h: u32| ((w * h * 2 + 3) & !3) as usize;
    let mut need = EXTRA_AT + (project.pages.len().max(1) - 1) * BG_BYTES;
    for (id, gs) in glyphs {
        let uses = font_uses(project, id);
        for (k, im) in gs.images.iter().enumerate() {
            if glyph_needed(uses, k) && !(12..=14).contains(&k) {
                need += size(im.width(), im.height());
            }
        }
    }
    for el in project.pages.iter().flat_map(|p| p.elements.iter()) {
        if let Element::Bar { w, h, .. } = el {
            need += 2 * size((*w).max(2) as u32, (*h).max(2) as u32);
        }
    }
    (need, MAX_IMAGE as usize)
}

// ------------------------------------------------------------------ compile
pub fn compile(project: &Project, factory: &[u8], project_dir: Option<&Path>) -> Result<Compiled, String> {
    if factory.len() != LAYOUT_SIZE as usize {
        return Err("the factory backup must be 0xA0000 bytes".into());
    }
    if factory[ZERO_AREA.0..ZERO_AREA.1].iter().any(|&b| b != 0) {
        return Err("this screen's layout area is not the expected factory format".into());
    }
    validate(project)?;
    let mut glyphs = render::make_glyphs(project, project_dir);
    let mut entries: Vec<Entry> = vec![Entry::Empty, Entry::Empty];
    for (id, gs) in glyphs.iter_mut() {
        gs.base = entries.len();
        // store only the pictures this font is used for (flash space is tight with many pages)
        let uses = font_uses(project, id);
        for (k, im) in gs.images.iter().enumerate() {
            entries.push(if !glyph_needed(uses, k) {
                Entry::Empty
            } else if (12..=14).contains(&k) {
                Entry::Alias(gs.base + 11) // the four colon frames are the same picture: store it once
            } else {
                Entry::Pix(im.clone())
            });
        }
    }
    let mut var = VAR_BASE as u32;
    let (mut lists, mut values, mut bars) = (Vec::new(), Vec::new(), Vec::new());
    for (pi, page) in project.pages.iter().enumerate() {
        let mut recs = Vec::new();
        for el in &page.elements {
            match el {
                Element::Value { stat: st, font, x, y, digits, decimals, zero_pad, .. } => {
                    let gs = render::glyphs_for(&glyphs, font).unwrap();
                    let label = stat(st).map(|s| s.label).unwrap_or(st.as_str());
                    let mut vs = Vec::new();
                    for (cx, cy) in render::value_cells(*x, *y, *digits, *decimals, gs) {
                        on_panel(&format!("{label} value"), pi, cx, cy, gs.cell_w, gs.cell_h)?;
                        recs.extend(icon_rec(var as u16, cx, cy, gs.base, 0, 10));
                        vs.push(var as u16);
                        var += 1;
                    }
                    values.push(ValueMap { stat: st.clone(), digits: *digits, decimals: *decimals, zero_pad: *zero_pad, vars: vs, page: pi });
                }
                Element::Bar { stat: st, x, y, w, h, color, color2, track, max } => {
                    let (fill, tr) = render::bar_images(*w, *h, color, color2, track);
                    on_panel("a bar", pi, *x, *y, fill.width() as i32, fill.height() as i32)?;
                    let fi = entries.len();
                    entries.push(Entry::Pix(fill));
                    entries.push(Entry::Pix(tr));
                    recs.extend(bar_rec(var as u16, *x, *y, fi, 100, fi + 1));
                    bars.push(BarMap { stat: st.clone(), var: var as u16, max: *max, page: pi });
                    var += 1;
                }
                Element::Clock { font, x, y, hours } if hours == "12" => {
                    // Runs on the screen: icons bound to the RTC hour/minute registers, through lookup
                    // tables of aliases to the font's digit pictures.
                    let gs = render::glyphs_for(&glyphs, font).unwrap();
                    let l = render::clock12_layout(*x, *y, gs);
                    on_panel("the clock", pi, *x, *y, l.w, l.h)?;
                    let h12: Vec<usize> = (0..24).map(|h| if h % 12 == 0 { 12 } else { h % 12 }).collect();
                    let b = gs.base;
                    let tables: [(&str, Vec<usize>); 6] = [
                        ("ht", h12.iter().map(|v| if v / 10 == 0 { b } else { b + v / 10 + 1 }).collect()),
                        ("hu", h12.iter().map(|v| b + v % 10 + 1).collect()),
                        ("mt", (0..60).map(|m| b + m / 10 + 1).collect()),
                        ("mu", (0..60).map(|m| b + m % 10 + 1).collect()),
                        ("am", vec![b + AM_INDEX; 12]),
                        ("pm", vec![b + AM_INDEX + 1; 12]),
                    ];
                    let mut start = std::collections::HashMap::new();
                    for (name, targets) in tables {
                        start.insert(name, entries.len());
                        entries.extend(targets.into_iter().map(Entry::Alias));
                    }
                    recs.extend(icon_rec(RTC_HOUR, l.hours[0].0, l.hours[0].1, start["ht"], 0, 23));
                    recs.extend(icon_rec(RTC_HOUR, l.hours[1].0, l.hours[1].1, start["hu"], 0, 23));
                    recs.extend(icon_rec(RTC_MIN, l.mins[0].0, l.mins[0].1, start["mt"], 0, 59));
                    recs.extend(icon_rec(RTC_MIN, l.mins[1].0, l.mins[1].1, start["mu"], 0, 59));
                    recs.extend(icon_rec(RTC_HOUR, l.mark.0, l.mark.1, start["am"], 0, 11));
                    recs.extend(icon_rec(RTC_HOUR, l.mark.0, l.mark.1, start["pm"], 12, 23));
                }
                Element::Clock { font, x, y, .. } => {
                    let gs = render::glyphs_for(&glyphs, font).unwrap();
                    on_panel("the clock", pi, *x, *y, 4 * gs.cell_w + gs.colon_w, gs.cell_h)?;
                    recs.extend(clock_rec(*x, *y, gs.base + 1, gs.base + 14, 5));
                }
                _ => {}
            }
        }
        lists.push(recs);
    }
    if var > 0x3FFF {
        return Err("too many digits".into());
    }
    let backgrounds: Vec<Pixmap> = project.pages.iter().map(|p| render::page_background(p, &glyphs, project_dir)).collect();

    let data_at = EXTRA_AT + (project.pages.len() - 1) * BG_BYTES;
    let mut img = factory.to_vec();
    img.resize(MAX_IMAGE as usize, 0);
    for b in (LAYOUT_SIZE as usize..MAX_IMAGE as usize).step_by(BLOCK as usize) {
        img[b..b + BLOCK as usize].copy_from_slice(&stamp_block());
    }

    // glyph pixels and table: check the whole design fits before placing anything
    let need = data_at + entries.iter().map(|e| match e { Entry::Pix(p) => ((p.width() * p.height() * 2 + 3) & !3) as usize, _ => 0 }).sum::<usize>();
    if need > MAX_IMAGE as usize {
        return Err(format!("This design needs {:.2} MB but the screen's layout space holds {:.2} MB ({:.0} KB too much). \
                            Use fewer different digit fonts (or smaller ones), or fewer pages.",
                           need as f64 / 1048576.0, MAX_IMAGE as f64 / 1048576.0, (need - MAX_IMAGE as usize) as f64 / 1024.0));
    }
    let mut cursor = data_at;
    let mut descs: Vec<[u8; 12]> = Vec::with_capacity(entries.len());
    for e in &entries {
        let d = match e {
            Entry::Empty => desc(0, 0, 0, 0xFF00_0000),
            Entry::Alias(i) => descs[*i],
            Entry::Pix(p) => {
                let pix = argb4444(p);
                if cursor + pix.len() > MAX_IMAGE as usize {
                    return Err("the design is too big for the screen's layout space".into());
                }
                img[cursor..cursor + pix.len()].copy_from_slice(&pix);
                let d = desc(cursor as u32, p.width() as u16, p.height() as u16, pix.len() as u32 | (2 << 24));
                cursor = (cursor + pix.len() + 3) & !3;
                d
            }
        };
        descs.push(d);
    }
    if GLYPH_TABLE + descs.len() * 12 > LAYOUT_SIZE as usize {
        return Err("too many glyphs".into());
    }
    let tail = desc(0, 0, 0, 0xFF00_0000);
    let n_tail = (LAYOUT_SIZE as usize - GLYPH_TABLE) / 12;
    for i in 0..n_tail {
        img[GLYPH_TABLE + 12 * i..GLYPH_TABLE + 12 * i + 12].copy_from_slice(descs.get(i).unwrap_or(&tail));
    }
    put_u32s(&mut img, IDX_GLYPHS, &[GLYPH_TABLE as u32, descs.len() as u32]);

    // backgrounds
    for (i, bg) in backgrounds.iter().enumerate() {
        let at = if i == 0 { BG0_AT } else { EXTRA_AT + (i - 1) * BG_BYTES };
        let px = rgb565(bg);
        img[at..at + px.len()].copy_from_slice(&px);
        img[BG_TABLE_AT + 12 * i..BG_TABLE_AT + 12 * i + 12].copy_from_slice(&desc(at as u32, W as u16, H as u16, px.len() as u32));
    }
    put_u32s(&mut img, IDX_BG, &[BG_TABLE_AT as u32, project.pages.len() as u32]);

    // display lists and page table
    let mut at = LISTS_AT;
    for (i, lst) in lists.iter().enumerate() {
        if at + lst.len() > ZERO_AREA.1 {
            return Err("too many elements".into());
        }
        img[at..at + lst.len()].copy_from_slice(lst);
        let e = PAGE_TABLE + 12 * i;
        img[e..e + 4].copy_from_slice(&(at as u32).to_le_bytes());
        img[e + 4..e + 6].copy_from_slice(&(lst.len() as u16).to_le_bytes());
        img[e + 6..e + 10].copy_from_slice(&TOUCH_EMPTY.to_le_bytes());
        img[e + 10..e + 12].copy_from_slice(&0u16.to_le_bytes());
        at = (at + lst.len() + 3) & !3;
    }
    put_u32s(&mut img, IDX_PAGES, &[PAGE_TABLE as u32, project.pages.len() as u32]);

    let size = (LAYOUT_SIZE as usize).max((cursor + BLOCK as usize - 1) / BLOCK as usize * BLOCK as usize);
    img.truncate(size);
    let mut hashed = img[..MARKER_AT].to_vec();
    hashed.extend_from_slice(&img[MARKER_AT + 20..]);
    let hash = crc32(&hashed);
    let backup_id = crc32(factory);
    img[MARKER_AT..MARKER_AT + 8].copy_from_slice(MARKER_MAGIC);
    put_u32s(&mut img, MARKER_AT + 8, &[hash, size as u32, backup_id]);
    let map = LayoutMap { version: 1, hash, size: size as u32, backup_id, pages: project.pages.len(), glyphs: descs.len(),
                          values, bars, flags: vec![], var_first: VAR_BASE, var_count: (var - VAR_BASE as u32) as u16 };
    Ok(Compiled { image: img, map })
}

fn desc(addr: u32, w: u16, h: u16, size_fmt: u32) -> [u8; 12] {
    let mut d = [0u8; 12];
    d[..4].copy_from_slice(&addr.to_le_bytes());
    d[4..6].copy_from_slice(&w.to_le_bytes());
    d[6..8].copy_from_slice(&h.to_le_bytes());
    d[8..].copy_from_slice(&size_fmt.to_le_bytes());
    d
}

fn put_u32s(img: &mut [u8], at: usize, vals: &[u32]) {
    for (i, v) in vals.iter().enumerate() {
        img[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
}

impl LayoutMap {
    /// A map read from disk must describe a layout we could have made for this marker.
    pub fn plausible(&self, hash: u32) -> bool {
        let end = self.var_first as u32 + self.var_count as u32;
        self.hash == hash && self.var_first == VAR_BASE && end <= 0x4000 && (1..=MAP_MAX_PAGES).contains(&self.pages)
            && self.values.iter().all(|v| (1..=8).contains(&v.digits) && v.vars.iter().all(|&x| (x as u32) >= VAR_BASE as u32 && (x as u32) < end))
            && self.bars.iter().all(|b| (b.var as u32) >= VAR_BASE as u32 && (b.var as u32) < end)
    }
}

/// Words to write at var_first.. for the current readings.
pub fn encode_vars(map: &LayoutMap, stats: &crate::stats::Readings) -> Vec<u16> {
    let mut out = vec![0u16; map.var_count as usize];
    let t = render::now();
    let first = map.var_first as usize;
    for v in &map.values {
        let digits = render::encode_digits(render::stat_value(stats, &v.stat, &t), v.digits, v.decimals, v.zero_pad);
        for (var, g) in v.vars.iter().zip(digits) {
            if let Some(slot) = (*var as usize).checked_sub(first).and_then(|i| out.get_mut(i)) {
                *slot = g;
            }
        }
    }
    for b in &map.bars {
        let val = render::stat_value(stats, &b.stat, &t).unwrap_or(0.0);
        let max = if b.max > 0.0 { b.max } else { 100.0 };
        if let Some(slot) = (b.var as usize).checked_sub(first).and_then(|i| out.get_mut(i)) {
            *slot = (100.0 * val / max).round().clamp(0.0, 100.0) as u16;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(img: &[u8], at: usize) -> usize {
        u32::from_le_bytes(img[at..at + 4].try_into().unwrap()) as usize
    }

    /// Every template, compiled against the real factory backup when it is present.
    #[test]
    fn images_keep_their_promises() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../backups/flash_000000-0A0000_descrambled.bin");
        let Ok(factory) = std::fs::read(path) else { return };
        use crate::project::{Project, SETS, TEMPLATES};
        let mut designs: Vec<(String, Project)> = TEMPLATES.iter().map(|t| (t.id.to_string(), Project::from_json(t.json).unwrap())).collect();
        designs.extend(SETS.iter().map(|s| (s.name.to_string(), Project::from_set(s))));
        let full = |ids: &[&str]| {
            let mut p = Project::from_json(TEMPLATES[crate::project::template(ids[0]).unwrap()].json).unwrap();
            p.pages.truncate(1);
            for id in &ids[1..] {
                let n = p.pages.len();
                p.apply_template(&TEMPLATES[crate::project::template(id).unwrap()], n);
            }
            assert_eq!(p.pages.len(), MAX_PAGES);
            p
        };
        designs.push(("three busy pages".into(), full(&["ember", "bunker", "carbon"])));
        let mut four = full(&["bunker", "carbon", "net"]);
        four.pages.push(four.pages[0].clone());
        assert!(compile(&four, &factory, None).is_err(), "a fourth page must be refused");
        for (name, p) in &designs {
            let c = compile(p, &factory, None).unwrap_or_else(|e| panic!("{name}: {e}"));
            let img = &c.image;
            let n = img.len();
            assert!(n % BLOCK as usize == 0 && n <= MAX_IMAGE as usize && n >= LAYOUT_SIZE as usize, "{} size", name);
            assert_eq!(&img[0x38..0x19DD0], &factory[0x38..0x19DD0], "{}: untouched region changed", name);
            let (pt, pages) = (u32_at(img, IDX_PAGES), u32_at(img, IDX_PAGES + 4));
            let (bt, bgs) = (u32_at(img, IDX_BG), u32_at(img, IDX_BG + 4));
            let (gt, gn) = (u32_at(img, IDX_GLYPHS), u32_at(img, IDX_GLYPHS + 4));
            assert_eq!((pages, bgs), (p.pages.len(), p.pages.len()));
            eprintln!("{:<20} {} pages  0x{:X} bytes", name, pages, n);
            assert!(gt + 12 * gn <= LAYOUT_SIZE as usize);
            for i in 0..pages {
                let (a, len) = (u32_at(img, pt + 12 * i), u16::from_le_bytes([img[pt + 12 * i + 4], img[pt + 12 * i + 5]]) as usize);
                assert!(a >= ZERO_AREA.0 && a + len <= ZERO_AREA.1, "{}: display list outside its area", name);
            }
            for i in 0..bgs {
                let (a, sz) = (u32_at(img, bt + 12 * i), u32_at(img, bt + 12 * i + 8));
                assert!(a + sz <= n, "{}: background {i} past the image", name);
            }
            for i in 0..gn {
                let (a, sz) = (u32_at(img, gt + 12 * i), u32_at(img, gt + 12 * i + 8) & 0xFF_FFFF);
                assert!(a + sz <= n, "{}: glyph {i} past the image", name);
                assert!(sz == 0 || a >= 0x1DE96, "{}: glyph {i} inside the index area", name);
            }
        }
    }
}
