//! Drawing: page backgrounds, digit glyph sets, bars, previews. Text goes through a real shaper
//! (rustybuzz) with bidi ordering, so Arabic joins and runs right to left.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder, Tag};
use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

use crate::project::{Background, Element, Font, Page, Project};

pub const W: u32 = 480;
pub const H: u32 = 480;
const C: f32 = 240.0;

// ------------------------------------------------------------------ colours and pixels
pub type Rgb = [u8; 3];

pub fn hex(s: &str) -> Rgb {
    let s = s.trim_start_matches('#');
    let p = |i: usize| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(255);
    if s.len() >= 6 { [p(0), p(2), p(4)] } else { [255, 255, 255] }
}

fn paint(c: Rgb, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], a);
    p.anti_alias = true;
    p
}

pub fn blank(w: u32, h: u32) -> Pixmap {
    Pixmap::new(w.max(1), h.max(1)).unwrap()
}

/// Straight-alpha RGBA -> premultiplied pixmap.
pub fn pixmap_from_rgba(w: u32, h: u32, rgba: &[u8]) -> Pixmap {
    let mut data = rgba.to_vec();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w.max(1), h.max(1)).unwrap()).unwrap_or_else(|| blank(w, h))
}

/// Straight-alpha RGBA bytes of a pixmap.
pub fn straight(p: &Pixmap) -> Vec<u8> {
    let mut v = p.data().to_vec();
    for px in v.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    v
}

pub fn over(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    dst.draw_pixmap(x, y, src.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

/// Saturating RGB add of `layer` onto `img` (both opaque), like PIL ImageChops.add.
fn add(img: &mut Pixmap, layer: &Pixmap) {
    for (d, s) in img.data_mut().chunks_exact_mut(4).zip(layer.data().chunks_exact(4)) {
        for i in 0..3 {
            d[i] = d[i].saturating_add(s[i]);
        }
    }
}

fn black() -> Pixmap {
    let mut p = blank(W, H);
    p.fill(tiny_skia::Color::BLACK);
    p
}

/// Gaussian blur (three box passes) of the RGB channels of an opaque pixmap.
fn blur(p: &mut Pixmap, sigma: f32) {
    let n = 3.0;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0)).round() as i32;
    let (w, h) = (p.width() as usize, p.height() as usize);
    let mut ch: Vec<Vec<f32>> = (0..3).map(|c| p.data().chunks_exact(4).map(|px| px[c] as f32).collect()).collect();
    for i in 0..3 {
        let r = (if i < m { wl } else { wu } - 1) / 2;
        for c in ch.iter_mut() {
            box_pass(c, w, h, r as usize, true);
            box_pass(c, w, h, r as usize, false);
        }
    }
    for (k, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
        for c in 0..3 {
            px[c] = ch[c][k].round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn box_pass(v: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    if r == 0 {
        return;
    }
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let idx = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let mut buf = vec![0f32; len];
    let d = (2 * r + 1) as f32;
    for line in 0..lines {
        let mut acc = 0f32;
        for i in 0..=r.min(len - 1) {
            acc += v[idx(line, i)];
        }
        for i in 0..len {
            buf[i] = acc / d;
            if i + r + 1 < len {
                acc += v[idx(line, i + r + 1)];
            }
            if i >= r {
                acc -= v[idx(line, i - r)];
            }
        }
        for i in 0..len {
            v[idx(line, i)] = buf[i];
        }
    }
}

// ------------------------------------------------------------------ shapes (PIL semantics)
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.0 {
        return Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?));
    }
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Elliptical arc inside the box (x, y, w, h), angles in degrees clockwise from 3 o'clock, width inward.
fn arc_path(x: f32, y: f32, w: f32, h: f32, start: f32, end: f32, width: f32) -> Option<tiny_skia::Path> {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (rx, ry) = ((w - width) / 2.0, (h - width) / 2.0);
    let mut end = end;
    while end < start {
        end += 360.0;
    }
    let steps = (((end - start).abs() / 2.0).ceil() as usize).max(8);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = (start + (end - start) * i as f32 / steps as f32).to_radians();
        let (px, py) = (cx + rx * a.cos(), cy + ry * a.sin());
        if i == 0 { pb.move_to(px, py) } else { pb.line_to(px, py) }
    }
    if (end - start) >= 360.0 {
        pb.close();
    }
    pb.finish()
}

fn stroke(p: &mut Pixmap, path: &tiny_skia::Path, c: Rgb, width: f32) {
    let st = Stroke { width, line_cap: LineCap::Butt, ..Default::default() };
    p.stroke_path(path, &paint(c, 255), &st, Transform::identity(), None);
}

fn fill(p: &mut Pixmap, path: &tiny_skia::Path, c: Rgb, a: u8) {
    p.fill_path(path, &paint(c, a), FillRule::Winding, Transform::identity(), None);
}

fn line(p: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgb, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        stroke(p, &path, c, width);
    }
}

fn point(p: &mut Pixmap, x: i32, y: i32, c: Rgb) {
    if x >= 0 && y >= 0 && (x as u32) < p.width() && (y as u32) < p.height() {
        let i = (y as usize * p.width() as usize + x as usize) * 4;
        let d = p.data_mut();
        d[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
    }
}

fn ellipse_fill(p: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgb) {
    if let Some(r) = tiny_skia::Rect::from_ltrb(x0, y0, x1 + 1.0, y1 + 1.0) {
        if let Some(path) = PathBuilder::from_oval(r) {
            fill(p, &path, c, 255);
        }
    }
}

// ------------------------------------------------------------------ fonts and text
pub fn font_dirs(project_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = project_dir {
        v.push(d.join("fonts"));
    }
    v.push(PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts"));
    v
}

pub fn safe_name(f: &str) -> Result<String, String> {
    let n = f.replace('\\', "/");
    let name = n.rsplit('/').next().unwrap_or("");
    if name.is_empty() || name == "." || name == ".." || name.contains(':') || name != n {
        return Err(format!("bad file name {f:?}"));
    }
    Ok(name.to_string())
}

static FONT_DATA: OnceLock<Mutex<HashMap<PathBuf, Arc<Vec<u8>>>>> = OnceLock::new();

fn font_bytes(file: &str, project_dir: Option<&Path>) -> Arc<Vec<u8>> {
    let cache = FONT_DATA.get_or_init(|| Mutex::new(HashMap::new()));
    let name = safe_name(file).unwrap_or_else(|_| "bahnschrift.ttf".into());
    let dirs = font_dirs(project_dir);
    let mut path = dirs.iter().map(|d| d.join(&name)).find(|p| p.exists());
    if path.is_none() {
        path = ["bahnschrift.ttf", "segoeui.ttf", "arial.ttf"].iter()
            .flat_map(|f| dirs.iter().map(move |d| d.join(f))).find(|p| p.exists());
    }
    let path = path.unwrap_or_default();
    let mut c = cache.lock().unwrap();
    c.entry(path.clone()).or_insert_with(|| Arc::new(std::fs::read(&path).unwrap_or_default())).clone()
}

fn weight_value(w: Option<&str>) -> Option<f32> {
    Some(match w?.to_ascii_lowercase().as_str() {
        "thin" => 100.0,
        "light" | "semilight" => 300.0,
        "regular" | "normal" => 400.0,
        "semibold" => 600.0,
        "bold" => 700.0,
        "black" => 900.0,
        _ => return None,
    })
}

pub struct FontFace {
    data: Arc<Vec<u8>>,
    weight: Option<f32>,
}

impl FontFace {
    pub fn load(file: &str, weight: Option<&str>, project_dir: Option<&Path>) -> FontFace {
        FontFace { data: font_bytes(file, project_dir), weight: weight_value(weight) }
    }
    pub fn face(&self) -> Option<rustybuzz::Face<'_>> {
        let mut f = rustybuzz::Face::from_slice(&self.data, 0)?;
        if let Some(w) = self.weight {
            if f.variation_axes().into_iter().any(|a| a.tag == Tag::from_bytes(b"wght")) {
                f.set_variation(Tag::from_bytes(b"wght"), w);
            }
        }
        Some(f)
    }
    pub fn has_char(&self, ch: char) -> bool {
        self.face().and_then(|f| f.glyph_index(ch)).is_some()
    }
}

pub fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

/// The font to draw `text` with: one without Arabic letters falls back to Segoe UI.
pub fn text_face(file: &str, weight: Option<&str>, project_dir: Option<&Path>, text: &str) -> FontFace {
    let f = FontFace::load(file, weight, project_dir);
    if has_arabic(text) && !f.has_char('\u{0628}') {
        let bold = matches!(weight.map(|w| w.to_ascii_lowercase()).as_deref(), Some("semibold" | "bold" | "black"));
        return FontFace::load(if bold { "segoeuib.ttf" } else { "segoeui.ttf" }, None, project_dir);
    }
    f
}

struct Builder<'a> {
    pb: &'a mut PathBuilder,
    x: f32,
    y: f32,
    s: f32,
}
impl OutlineBuilder for Builder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(self.x + x * self.s, self.y - y * self.s);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(self.x + x * self.s, self.y - y * self.s);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(self.x + x1 * self.s, self.y - y1 * self.s, self.x + x * self.s, self.y - y * self.s);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(self.x + x1 * self.s, self.y - y1 * self.s, self.x + x2 * self.s, self.y - y2 * self.s,
                         self.x + x * self.s, self.y - y * self.s);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// One shaped line: glyphs with pen offsets (px) relative to the line start, in visual order.
pub struct Line {
    pub glyphs: Vec<(u16, f32, f32)>,
    pub width: f32,
    pub ascender: f32,
    pub descender: f32,
    pub scale: f32,
}

pub fn shape(face: &FontFace, size: f32, text: &str, spacing: f32) -> Line {
    let Some(f) = face.face() else {
        return Line { glyphs: vec![], width: 0.0, ascender: size * 0.8, descender: -size * 0.2, scale: 0.0 };
    };
    let scale = size / f.units_per_em() as f32;
    let mut glyphs = Vec::new();
    let mut pen = 0f32;
    let bidi = unicode_bidi::BidiInfo::new(text, None);
    for para in &bidi.paragraphs {
        let line = para.range.clone();
        let (levels, runs) = bidi.visual_runs(para, line);
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(&text[run.clone()]);
            buf.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
            buf.guess_segment_properties();
            let out = rustybuzz::shape(&f, &[], buf);
            for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
                glyphs.push((info.glyph_id as u16, pen + pos.x_offset as f32 * scale, -pos.y_offset as f32 * scale));
                pen += pos.x_advance as f32 * scale + spacing;
            }
        }
    }
    if !glyphs.is_empty() {
        pen -= spacing;
    }
    Line { glyphs, width: pen.max(0.0), ascender: f.ascender() as f32 * scale, descender: f.descender() as f32 * scale, scale }
}

/// Top-left of the line box and the baseline y for a PIL-style anchor ("la", "ms", "mm", "rs", ...).
pub fn anchor_origin(l: &Line, x: f32, y: f32, anchor: &str) -> (f32, f32) {
    let mut a = anchor.chars();
    let h = a.next().unwrap_or('l');
    let v = a.next().unwrap_or('a');
    let x0 = match h {
        'm' => x - l.width / 2.0,
        'r' => x - l.width,
        _ => x,
    };
    let base = match v {
        'm' => y + (l.ascender + l.descender) / 2.0,
        's' => y,
        'd' | 'b' => y + l.descender,
        _ => y + l.ascender,
    };
    (x0, base)
}

pub fn draw_line(p: &mut Pixmap, face: &FontFace, l: &Line, x0: f32, base: f32, c: Rgb, a: u8) {
    let Some(f) = face.face() else { return };
    let mut pb = PathBuilder::new();
    for &(gid, dx, dy) in &l.glyphs {
        let mut b = Builder { pb: &mut pb, x: x0 + dx, y: base + dy, s: l.scale };
        f.outline_glyph(GlyphId(gid), &mut b);
    }
    if let Some(path) = pb.finish() {
        fill(p, &path, c, a);
    }
}

pub fn text_box(face: &FontFace, size: f32, text: &str, x: f32, y: f32, anchor: &str, spacing: f32) -> [i32; 4] {
    let l = shape(face, size, text, spacing);
    let (x0, base) = anchor_origin(&l, x, y, anchor);
    [x0 as i32, (base - l.ascender) as i32, l.width.ceil() as i32, (l.ascender - l.descender).ceil() as i32]
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text(p: &mut Pixmap, file: &str, weight: Option<&str>, size: f32, text: &str, x: f32, y: f32,
                 anchor: &str, color: Rgb, spacing: f32, project_dir: Option<&Path>) {
    let face = text_face(file, weight, project_dir, text);
    let l = shape(&face, size, text, spacing);
    let (x0, base) = anchor_origin(&l, x, y, anchor);
    draw_line(p, &face, &l, x0, base, color, 255);
}

// ------------------------------------------------------------------ digit glyph sets
pub const AM_INDEX: usize = 15; // 0 blank, 1-10 digits 0-9, 11-14 colon frames, 15 AM, 16 PM

pub struct GlyphSet {
    pub images: Vec<Pixmap>,
    pub cell_w: i32,
    pub cell_h: i32,
    pub colon_w: i32,
    pub base: usize,
    pub color: Rgb,
}

impl GlyphSet {
    pub fn make(spec: &Font, project_dir: Option<&Path>) -> GlyphSet {
        let face = FontFace::load(&spec.file, spec.weight.as_deref(), project_dir);
        let size = spec.size.max(1) as f32;
        let color = hex(&spec.color);
        let f = face.face();
        let scale = f.as_ref().map(|f| size / f.units_per_em() as f32).unwrap_or(1.0);
        // Pillow metrics: a cell is the widest digit's advance + 2; height spans the digits' ink + 4.
        // (bbox from the outline itself, so variable-font weights are measured as drawn)
        let metrics = |ch: char| -> (f32, f32, f32, u16) {
            let Some(f) = f.as_ref() else { return (size * 0.5, -size * 0.7, 0.0, 0) };
            let gid = f.glyph_index(ch).unwrap_or(GlyphId(0));
            let adv = f.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale;
            match f.outline_glyph(gid, &mut NullOutline) {
                Some(r) => (adv, -(r.y_max as f32) * scale, -(r.y_min as f32) * scale, gid.0),
                None => (adv, -size * 0.7, 0.0, gid.0),
            }
        };
        let digits: Vec<_> = "0123456789".chars().map(metrics).collect();
        let top = digits.iter().map(|d| d.1).fold(f32::MAX, f32::min).floor();
        let bot = digits.iter().map(|d| d.2).fold(f32::MIN, f32::max).ceil();
        let cw = digits.iter().map(|d| d.0.round()).fold(0.0, f32::max) as i32 + 2;
        let ch = (bot - top) as i32 + 4;
        let colon = metrics(':');
        let colw = colon.0.round() as i32 + 6;
        let glyph = |w: i32, gid: u16, ox: f32, base: f32| -> Pixmap {
            let mut p = blank(w as u32, ch as u32);
            if let Some(f) = face.face() {
                let mut pb = PathBuilder::new();
                f.outline_glyph(GlyphId(gid), &mut Builder { pb: &mut pb, x: ox, y: base, s: scale });
                if let Some(path) = pb.finish() {
                    fill(&mut p, &path, color, 255);
                }
            }
            p
        };
        let mut images = vec![blank(cw as u32, ch as u32)];
        for d in &digits {
            images.push(glyph(cw, d.3, (cw as f32 - d.0.round()) / 2.0, 2.0 - top));
        }
        for _ in 0..4 {
            images.push(glyph(colw, colon.3, (colw as f32 - colon.0.round()) / 2.0, 2.0 - top));
        }
        let small = ((size * 0.42) as i32).max(9) as f32;
        for word in ["AM", "PM"] {
            let l = shape(&face, small, word, 0.0);
            let (it, ib) = ink_rows(&face, &l);
            let w = l.width.round() as u32 + 2;
            let h = (ib - it).ceil().max(1.0) as u32 + 2;
            let mut p = blank(w, h);
            draw_line(&mut p, &face, &l, 1.0, 1.0 - it, color, 255);
            images.push(p);
        }
        GlyphSet { images, cell_w: cw, cell_h: ch, colon_w: colw, base: 0, color }
    }
}

struct NullOutline;
impl OutlineBuilder for NullOutline {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// Top and bottom of a shaped line's ink, relative to its baseline (px, y down).
fn ink_rows(face: &FontFace, l: &Line) -> (f32, f32) {
    let Some(f) = face.face() else { return (-l.ascender, -l.descender) };
    let (mut top, mut bot) = (f32::MAX, f32::MIN);
    for &(gid, _, dy) in &l.glyphs {
        if let Some(r) = f.outline_glyph(GlyphId(gid), &mut NullOutline) {
            top = top.min(dy - r.y_max as f32 * l.scale);
            bot = bot.max(dy - r.y_min as f32 * l.scale);
        }
    }
    if top > bot { (-l.ascender, -l.descender) } else { (top.floor(), bot.ceil()) }
}

pub fn make_glyphs(project: &Project, project_dir: Option<&Path>) -> Vec<(String, GlyphSet)> {
    project.fonts.0.iter().map(|(id, spec)| (id.clone(), GlyphSet::make(spec, project_dir))).collect()
}

pub fn glyphs_for<'a>(g: &'a [(String, GlyphSet)], id: &str) -> Option<&'a GlyphSet> {
    g.iter().find(|(k, _)| k == id).map(|(_, v)| v)
}

// ------------------------------------------------------------------ value cells and clocks
pub fn point_gap(gs: &GlyphSet) -> i32 {
    (gs.cell_w / 3).max(5)
}

pub fn value_cells(x: i32, y: i32, digits: i32, decimals: i32, gs: &GlyphSet) -> Vec<(i32, i32)> {
    let mut xs = Vec::new();
    let mut cx = x;
    for i in 0..digits.max(1) {
        cx -= gs.cell_w;
        xs.push(cx);
        cx -= 1;
        if decimals > 0 && i == decimals - 1 {
            cx -= point_gap(gs);
        }
    }
    xs.into_iter().rev().map(|xx| (xx, y)).collect()
}

/// Glyph offsets per cell: 0 blank, d+1 digit d.
pub fn encode_digits(value: Option<f64>, digits: i32, decimals: i32, zero_pad: bool) -> Vec<u16> {
    let digits = digits.max(1) as usize;
    let Some(v) = value else { return vec![0; digits] };
    let n = (v * 10f64.powi(decimals)).round().max(0.0).min(10f64.powi(digits as i32) - 1.0) as u64;
    let s = format!("{:0>width$}", n, width = digits);
    let mut out = Vec::new();
    let mut lead = !zero_pad;
    for (i, ch) in s.chars().enumerate() {
        if lead && ch == '0' && (digits - i) as i32 > decimals + 1 {
            out.push(0);
        } else {
            lead = false;
            out.push(ch.to_digit(10).unwrap() as u16 + 1);
        }
    }
    out
}

pub struct Clock12 {
    pub hours: [(i32, i32); 2],
    pub colon: (i32, i32),
    pub mins: [(i32, i32); 2],
    pub mark: (i32, i32),
    pub w: i32,
    pub h: i32,
}

pub fn clock12_layout(x: i32, y: i32, gs: &GlyphSet) -> Clock12 {
    let (cw, colw) = (gs.cell_w, gs.colon_w);
    let mark_w = gs.images[AM_INDEX].width().max(gs.images[AM_INDEX + 1].width()) as i32;
    Clock12 {
        hours: [(x, y), (x + cw, y)],
        colon: (x + 2 * cw, y),
        mins: [(x + 2 * cw + colw, y), (x + 3 * cw + colw, y)],
        mark: (x + 4 * cw + colw + 4, y + (gs.cell_h / 8).max(0)),
        w: 4 * cw + colw + 4 + mark_w,
        h: gs.cell_h,
    }
}

pub fn clock_size(hours: &str, gs: &GlyphSet) -> (i32, i32) {
    if hours == "12" {
        let l = clock12_layout(0, 0, gs);
        (l.w, l.h)
    } else {
        (4 * gs.cell_w + gs.colon_w, gs.cell_h)
    }
}

// ------------------------------------------------------------------ backgrounds
fn gradient(bg: &Background) -> Pixmap {
    let c1 = hex(if bg.color.is_empty() { "#0a0e1e" } else { &bg.color });
    let c2 = hex(if bg.color2.is_empty() { if bg.color.is_empty() { "#0a0e1e" } else { &bg.color } } else { &bg.color2 });
    let mut p = blank(W, H);
    let d = p.data_mut();
    for y in 0..H {
        for x in 0..W {
            let t = match bg.style.as_str() {
                "solid" => 0.0,
                "linear" => y as f32 / (H - 1) as f32,
                _ => (((x as f32 - C).powi(2) + (y as f32 - C).powi(2)).sqrt() / C).clamp(0.0, 1.0),
            };
            let i = ((y * W + x) * 4) as usize;
            for k in 0..3 {
                d[i + k] = (c1[k] as f32 + (c2[k] as f32 - c1[k] as f32) * t) as u8;
            }
            d[i + 3] = 255;
        }
    }
    p
}

fn glow(img: &mut Pixmap, sigma: f32, draw: impl Fn(&mut Pixmap)) {
    let mut layer = black();
    draw(&mut layer);
    let mut blurred = layer.clone();
    blur(&mut blurred, sigma);
    add(img, &blurred);
    add(img, &layer);
}

fn neon(img: &mut Pixmap) {
    let mut grid = black();
    for y in (12..H as i32).step_by(16) {
        for x in (12..W as i32).step_by(16) {
            if (((x as f32 - C).powi(2) + (y as f32 - C).powi(2)).sqrt()) < 205.0 {
                point(&mut grid, x, y, [24, 30, 50]);
            }
        }
    }
    add(img, &grid);
    let mut ticks = black();
    for i in 0..120 {
        let a = ((i * 3) as f32).to_radians();
        let long = i % 10 == 0;
        let (r1, r2) = if long { (212.0, 226.0) } else { (219.0, 226.0) };
        line(&mut ticks, C + r1 * a.cos(), C + r1 * a.sin(), C + r2 * a.cos(), C + r2 * a.sin(),
             if long { [70, 80, 115] } else { [38, 44, 66] }, if long { 2.0 } else { 1.0 });
    }
    add(img, &ticks);
    glow(img, 7.0, |l| {
        for (col, a0, a1) in [([53, 214, 255], 180.0, 270.0), ([124, 255, 107], 270.0, 360.0),
                              ([255, 181, 71], 90.0, 180.0), ([255, 95, 210], 0.0, 90.0)] {
            if let Some(p) = arc_path(C - 232.0, C - 232.0, 465.0, 465.0, a0 + 4.0, a1 - 4.0, 5.0) {
                stroke(l, &p, col, 5.0);
            }
        }
    });
    glow(img, 2.0, |l| {
        if let Some(p) = arc_path(C - 200.0, C - 200.0, 401.0, 401.0, 0.0, 360.0, 1.0) {
            stroke(l, &p, [40, 60, 110], 1.0);
        }
    });
    let mut cross = black();
    for s in -150i32..=150 {
        if s.abs() < 22 {
            continue;
        }
        let k = 1.0 - (s.abs() - 22) as f32 / 140.0;
        let col = [(55.0 * k) as u8, (100.0 * k) as u8, (175.0 * k) as u8];
        point(&mut cross, C as i32 + s, C as i32, col);
        if -120 < s && s < 135 {
            point(&mut cross, C as i32, C as i32 + s, col);
        }
    }
    add(img, &cross);
    glow(img, 5.0, |l| {
        if let Some(p) = arc_path(C - 14.0, C - 14.0, 29.0, 29.0, 0.0, 360.0, 2.0) {
            stroke(l, &p, [90, 160, 255], 2.0);
        }
        ellipse_fill(l, C - 4.0, C - 4.0, C + 4.0, C + 4.0, [140, 200, 255]);
    });
}

fn scanlines(img: &mut Pixmap) {
    let d = img.data_mut();
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = (y * W as usize + x) * 4;
            let v = (((x as f32 - C).powi(2) + (y as f32 - C).powi(2)).sqrt()) / C;
            let k = (1.15 - 0.45 * v).clamp(0.0, 1.0) * if y % 3 == 0 { 0.55 } else { 1.0 };
            for c in 0..3 {
                d[i + c] = (d[i + c] as f32 * k) as u8;
            }
        }
    }
}

fn dots(img: &mut Pixmap, col: Rgb) {
    for y in (10..H as i32).step_by(20) {
        for x in (10..W as i32).step_by(20) {
            if (((x as f32 - C).powi(2) + (y as f32 - C).powi(2)).sqrt()) < 228.0 {
                ellipse_fill(img, x as f32 - 1.0, y as f32 - 1.0, x as f32 + 1.0, y as f32 + 1.0, col);
            }
        }
    }
}

fn rings(img: &mut Pixmap, col: Rgb, inner: bool) {
    glow(img, 3.0, |l| {
        for (r, w) in [(236.0, 3.0), (222.0, 1.0), (150.0, 1.0)].into_iter().take(if inner { 3 } else { 2 }) {
            if let Some(p) = arc_path(C - r, C - r, 2.0 * r + 1.0, 2.0 * r + 1.0, 0.0, 360.0, w) {
                stroke(l, &p, col, w);
            }
        }
        for i in 0..60 {
            let a = ((i * 6) as f32).to_radians();
            let r1 = if i % 5 != 0 { 226.0 } else { 214.0 };
            line(l, C + r1 * a.cos(), C + r1 * a.sin(), C + 232.0 * a.cos(), C + 232.0 * a.sin(), col,
                 if i % 5 == 0 { 2.0 } else { 1.0 });
        }
    });
}

pub fn asset_path(file: &str, project_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = project_dir?.join("assets");
    let rel = file.replace('\\', "/");
    let rel = rel.strip_prefix("assets/").unwrap_or(&rel);
    let name = safe_name(rel).ok()?;
    let p = dir.join(name);
    p.is_file().then_some(p)
}

pub fn load_picture(path: &Path) -> Option<image::RgbaImage> {
    image::open(path).ok().map(|i| i.to_rgba8())
}

fn picture_pixmap(img: &image::RgbaImage, w: u32, h: u32) -> Pixmap {
    let r = image::imageops::resize(img, w.max(1), h.max(1), image::imageops::FilterType::Lanczos3);
    pixmap_from_rgba(r.width(), r.height(), r.as_raw())
}

pub fn page_background(page: &Page, glyphs: &[(String, GlyphSet)], project_dir: Option<&Path>) -> Pixmap {
    let mut img = base_background(&page.background, project_dir);
    draw_statics(&mut img, page, glyphs, project_dir);
    img
}

/// Gradient or picture plus the decoration preset (the slow part; the editor caches it).
pub fn base_background(bg: &Background, project_dir: Option<&Path>) -> Pixmap {
    let pic = (bg.kind == "image").then(|| bg.file.as_deref().and_then(|f| asset_path(f, project_dir))).flatten()
        .and_then(|p| load_picture(&p));
    if let Some(src) = pic {
        let s = (W as f32 / src.width() as f32).max(H as f32 / src.height() as f32);
        let (nw, nh) = ((src.width() as f32 * s).ceil() as u32, (src.height() as f32 * s).ceil() as u32);
        let big = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Lanczos3);
        let (l, t) = ((nw - W) / 2, (nh - H) / 2);
        let crop = image::imageops::crop_imm(&big, l, t, W, H).to_image();
        let mut p = black();
        over(&mut p, &pixmap_from_rgba(W, H, crop.as_raw()), 0, 0);
        p
    } else {
        let mut p = gradient(bg);
        let accent = hex(bg.accent.as_deref().unwrap_or("#3a4a6a"));
        match bg.preset.as_str() {
            "neon" => neon(&mut p),
            "scanlines" => scanlines(&mut p),
            "dots" => dots(&mut p, accent),
            "rings" => rings(&mut p, accent, true),
            "rim" => rings(&mut p, accent, false),
            "fire" => crate::decor::fire(&mut p, 0.5),
            "hellfire" => {
                crate::decor::fire(&mut p, 0.6);
                crate::decor::embers(&mut p, [255, 120, 30]);
            }
            "lava" => crate::decor::lava(&mut p),
            "embers" => crate::decor::embers(&mut p, accent),
            "metal" => crate::decor::metal(&mut p),
            "plates" => crate::decor::plates(&mut p),
            "bunker" => {
                crate::decor::plates(&mut p);
                crate::decor::hazard(&mut p, accent);
            }
            "synthwave" => crate::decor::synthwave(&mut p, accent, [255, 60, 200]),
            "aurora" => crate::decor::aurora(&mut p, accent, [70, 110, 255]),
            "carbon" => crate::decor::carbon(&mut p),
            _ => {}
        }
        p
    }
}

pub fn draw_statics(img: &mut Pixmap, page: &Page, glyphs: &[(String, GlyphSet)], project_dir: Option<&Path>) {
    for el in &page.elements {
        draw_static(img, el, glyphs, project_dir);
    }
}

/// Everything that is painted into the page picture (not driven live by the screen).
fn draw_static(img: &mut Pixmap, el: &Element, glyphs: &[(String, GlyphSet)], project_dir: Option<&Path>) {
    match el {
        Element::Text { text, x, y, size, color, file, weight, anchor, spacing } => {
            draw_text(img, file, weight.as_deref(), *size as f32, text, *x as f32, *y as f32, anchor, hex(color),
                      *spacing as f32, project_dir);
        }
        Element::Shape { kind, x, y, w, h, color, width, radius, start, end } => {
            let (x, y, w, h) = (*x as f32, *y as f32, (*w).max(1) as f32, (*h).max(1) as f32);
            let c = hex(color);
            let lw = (*width).max(0) as f32;
            match kind.as_str() {
                "ellipse" if lw == 0.0 => ellipse_fill(img, x, y, x + w - 1.0, y + h - 1.0, c),
                "ellipse" | "ring" => {
                    if let Some(p) = arc_path(x, y, w, h, 0.0, 360.0, lw.max(1.0)) {
                        stroke(img, &p, c, lw.max(1.0));
                    }
                }
                "arc" => {
                    if let Some(p) = arc_path(x, y, w, h, *start as f32, *end as f32, lw.max(1.0)) {
                        stroke(img, &p, c, lw.max(1.0));
                    }
                }
                _ => {
                    if lw > 0.0 {
                        if let Some(p) = rounded_rect(x + lw / 2.0, y + lw / 2.0, w - lw, h - lw, *radius as f32) {
                            stroke(img, &p, c, lw);
                        }
                    } else if let Some(p) = rounded_rect(x, y, w, h, *radius as f32) {
                        fill(img, &p, c, 255);
                    }
                }
            }
        }
        Element::Image { file, x, y, w, h } => {
            if let Some(src) = asset_path(file, project_dir).and_then(|p| load_picture(&p)) {
                over(img, &picture_pixmap(&src, (*w).max(1) as u32, (*h).max(1) as u32), *x, *y);
            }
        }
        Element::Value { font, x, y, digits, decimals, unit, unit_size, unit_color, well, .. } => {
            let Some(gs) = glyphs_for(glyphs, font) else { return };
            let cells = value_cells(*x, *y, *digits, *decimals, gs);
            let (x0, x1) = (cells[0].0, cells[cells.len() - 1].0 + gs.cell_w);
            if *well {
                if let Some(p) = rounded_rect(x0 as f32 - 3.0, *y as f32 - 3.0, (x1 - x0) as f32 + 7.0,
                                              gs.cell_h as f32 + 7.0, 6.0) {
                    fill(img, &p, [0, 0, 0], 255);
                }
            }
            if *decimals > 0 {
                let i = (*digits - *decimals) as usize;
                if i >= 1 && i < cells.len() {
                    let px = (cells[i - 1].0 + gs.cell_w + cells[i].0) as f32 / 2.0;
                    let py = (*y + gs.cell_h - 6) as f32;
                    let r = (gs.cell_w / 9).max(2) as f32;
                    ellipse_fill(img, px - r, py - r, px + r, py + r, gs.color);
                }
            }
            if !unit.is_empty() {
                draw_text(img, "bahnschrift.ttf", Some("SemiBold"), *unit_size as f32, unit, (x1 + 5) as f32,
                          (*y + gs.cell_h - 4) as f32, "ls", hex(unit_color), 0.0, project_dir);
            }
        }
        Element::Clock { font, x, y, hours } if hours == "12" => {
            if let Some(gs) = glyphs_for(glyphs, font) {
                let l = clock12_layout(*x, *y, gs);
                over(img, &gs.images[11], l.colon.0, l.colon.1);
            }
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ bars
pub fn bar_images(w: i32, h: i32, color: &str, color2: &str, track: &str) -> (Pixmap, Pixmap) {
    let (w, h) = (w.max(2) as u32, h.max(2) as u32);
    let (c1, c2) = (hex(color), hex(if color2.is_empty() { color } else { color2 }));
    let r = (h / 2) as f32;
    let mut grad = blank(w, h);
    {
        let d = grad.data_mut();
        for x in 0..w {
            let t = x as f32 / (w - 1).max(1) as f32;
            for y in 0..h {
                let i = ((y * w + x) * 4) as usize;
                for k in 0..3 {
                    d[i + k] = (c1[k] as f32 + (c2[k] as f32 - c1[k] as f32) * t) as u8;
                }
                d[i + 3] = 255;
            }
        }
    }
    let mut fill_img = blank(w, h);
    if let Some(path) = rounded_rect(0.0, 0.0, w as f32, h as f32, r) {
        let pattern = tiny_skia::Pattern::new(grad.as_ref(), tiny_skia::SpreadMode::Pad, tiny_skia::FilterQuality::Nearest,
                                              1.0, Transform::identity());
        let mut p = Paint::default();
        p.shader = pattern;
        p.anti_alias = true;
        fill_img.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
    let mut track_img = blank(w, h);
    if let Some(path) = rounded_rect(0.0, 0.0, w as f32, h as f32, r) {
        fill(&mut track_img, &path, hex(if track.is_empty() { "#283250" } else { track }), 255);
    }
    (fill_img, track_img)
}

// ------------------------------------------------------------------ preview
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub weekday: u16,
}

pub fn now() -> LocalTime {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    LocalTime { year: t.wYear, month: t.wMonth, day: t.wDay, hour: t.wHour, minute: t.wMinute, second: t.wSecond,
                weekday: t.wDayOfWeek }
}

pub fn stat_value(stats: &crate::stats::Readings, key: &str, t: &LocalTime) -> Option<f64> {
    Some(match key {
        "time_h" => t.hour as f64,
        "time_h12" => (if t.hour % 12 == 0 { 12 } else { t.hour % 12 }) as f64,
        "time_m" => t.minute as f64,
        "time_s" => t.second as f64,
        "date_d" => t.day as f64,
        "date_mo" => t.month as f64,
        _ => return stats.get(key).copied(),
    })
}

pub fn sample_stats() -> crate::stats::Readings {
    [("cpu", 23.0), ("gpu", 9.0), ("ram", 57.0), ("disk", 100.0), ("cpu_ghz", 5.4), ("gpu_temp", 49.0), ("gpu_w", 148.0),
     ("vram_gb", 6.2), ("ram_gb", 18.3), ("disk_mbs", 120.0), ("net_down_mbs", 12.4), ("net_up_mbs", 1.2)]
        .into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// The page as the round screen will show it (live parts filled with `stats`).
pub fn preview(page: &Page, background: &Pixmap, glyphs: &[(String, GlyphSet)], stats: &crate::stats::Readings) -> Pixmap {
    let mut img = background.clone();
    let t = now();
    for el in &page.elements {
        match el {
            Element::Value { stat, font, x, y, digits, decimals, zero_pad, .. } => {
                let Some(gs) = glyphs_for(glyphs, font) else { continue };
                let cells = value_cells(*x, *y, *digits, *decimals, gs);
                let vals = encode_digits(stat_value(stats, stat, &t), *digits, *decimals, *zero_pad);
                for ((cx, cy), g) in cells.into_iter().zip(vals) {
                    over(&mut img, &gs.images[g as usize], cx, cy);
                }
            }
            Element::Bar { stat, x, y, w, h, color, color2, track, max } => {
                let (fill_img, track_img) = bar_images(*w, *h, color, color2, track);
                over(&mut img, &track_img, *x, *y);
                let v = stat_value(stats, stat, &t).unwrap_or(0.0);
                let frac = (v / if *max > 0.0 { *max } else { 100.0 }).clamp(0.0, 1.0);
                let wpx = (fill_img.width() as f64 * frac).round() as u32;
                if wpx > 0 {
                    if let Some(part) = fill_img.clone_rect(tiny_skia::IntRect::from_xywh(0, 0, wpx, fill_img.height()).unwrap()) {
                        over(&mut img, &part, *x, *y);
                    }
                }
            }
            Element::Clock { font, x, y, hours } => {
                let Some(gs) = glyphs_for(glyphs, font) else { continue };
                if hours == "12" {
                    let l = clock12_layout(*x, *y, gs);
                    let h12 = encode_digits(Some(if t.hour % 12 == 0 { 12.0 } else { (t.hour % 12) as f64 }), 2, 0, false);
                    let mm = encode_digits(Some(t.minute as f64), 2, 0, true);
                    for (p, g) in l.hours.iter().zip(h12).chain(l.mins.iter().zip(mm)) {
                        over(&mut img, &gs.images[g as usize], p.0, p.1);
                    }
                    over(&mut img, &gs.images[AM_INDEX + usize::from(t.hour >= 12)], l.mark.0, l.mark.1);
                } else {
                    let mut cx = *x;
                    for ch in format!("{:02}:{:02}", t.hour, t.minute).chars() {
                        let im = if ch == ':' { &gs.images[11] } else { &gs.images[ch.to_digit(10).unwrap() as usize + 1] };
                        over(&mut img, im, cx, *y);
                        cx += im.width() as i32;
                    }
                }
            }
            _ => {}
        }
    }
    // the round screen: outside the circle is transparent
    let d = img.data_mut();
    for y in 0..H {
        for x in 0..W {
            let r = ((x as f32 + 0.5 - C).powi(2) + (y as f32 + 0.5 - C).powi(2)).sqrt();
            let a = (C - r + 0.5).clamp(0.0, 1.0);
            if a < 1.0 {
                let i = ((y * W + x) * 4) as usize; // premultiplied: fade every channel
                for k in 0..4 {
                    d[i + k] = (d[i + k] as f32 * a) as u8;
                }
            }
        }
    }
    img
}

/// Bounding box (x, y, w, h) of every element on a page, for the editor.
pub fn element_boxes(page: &Page, glyphs: &[(String, GlyphSet)], project_dir: Option<&Path>) -> Vec<[i32; 4]> {
    page.elements.iter().map(|el| match el {
        Element::Value { font, x, y, digits, decimals, unit, unit_size, .. } => {
            let Some(gs) = glyphs_for(glyphs, font) else { return [*x - 40, *y, 40, 30] };
            let cells = value_cells(*x, *y, *digits, *decimals, gs);
            let x0 = cells[0].0;
            let mut w = *x - x0;
            if !unit.is_empty() {
                let f = text_face("bahnschrift.ttf", Some("SemiBold"), project_dir, unit);
                w += shape(&f, *unit_size as f32, unit, 0.0).width.ceil() as i32 + 5;
            }
            [x0, *y, w, gs.cell_h]
        }
        Element::Clock { font, x, y, hours } => {
            let Some(gs) = glyphs_for(glyphs, font) else { return [*x, *y, 80, 30] };
            let (w, h) = clock_size(hours, gs);
            [*x, *y, w, h]
        }
        Element::Text { text, x, y, size, file, weight, anchor, spacing, .. } => {
            let t = if text.is_empty() { " " } else { text };
            let f = text_face(file, weight.as_deref(), project_dir, t);
            text_box(&f, *size as f32, t, *x as f32, *y as f32, anchor, *spacing as f32)
        }
        Element::Image { x, y, w, h, .. } | Element::Shape { x, y, w, h, .. } | Element::Bar { x, y, w, h, .. } => [*x, *y, *w, *h],
    }).collect()
}
