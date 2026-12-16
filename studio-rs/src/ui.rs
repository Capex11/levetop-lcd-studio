//! The designer window (egui): pages and elements on the left, the round screen in the middle (drag to
//! move, corner handle to resize), properties on the right, the screen controls at the bottom.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Id, Key, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Vec2};
use tiny_skia::Pixmap;

use crate::compiler;
use crate::device::{Backups, Cmd, DevState, Device};
use crate::project::{self, apply_stat_defaults, Element, Project, CATEGORIES, SETS, STATS, TEMPLATES};
use crate::render::{self, GlyphSet};

const ACCENT: Color32 = Color32::from_rgb(53, 214, 255);
const WEIGHTS: &[&str] = &["", "Light", "Regular", "SemiBold", "Bold"];
const ANCHORS: &[(&str, &str)] = &[("la", "left, top"), ("ma", "centre, top"), ("ra", "right, top"), ("lm", "left, middle"),
    ("mm", "centre, middle"), ("rm", "right, middle"), ("ls", "left, baseline"), ("ms", "centre, baseline"), ("rs", "right, baseline")];

enum Drag {
    /// dx/dy: pointer to element position; ox/oy, bw/bh: the element's box relative to its position
    Move { dx: f32, dy: f32, ox: f32, oy: f32, bw: f32, bh: f32 },
    Resize { x0: f32, y0: f32, w0: i32, h0: i32, size0: i32, box_h0: i32 },
}

enum Choice {
    ThisPage,
    NewPage,
    Set,
    Back,
}

enum Ask {
    Template(usize),
    Set(usize),
    Restore,
    Backup,
    DeletePage,
}

pub struct StudioApp {
    data: PathBuf,
    dir: PathBuf,
    file: PathBuf,
    project: Project,
    saved: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    last_change: Option<Instant>,
    page: usize,
    sel: Option<usize>,
    glyph_key: String,
    glyphs: Vec<(String, GlyphSet)>,
    base_cache: Vec<(String, Pixmap)>,
    tex: Option<TextureHandle>,
    tex_key: String,
    tex_time: Instant,
    boxes: Vec<[i32; 4]>,
    drag: Option<Drag>,
    device: Device,
    dev: DevState,
    templates_open: bool,
    thumbs: Vec<Option<TextureHandle>>,
    ask: Option<Ask>,
    fonts: Vec<String>,
    note: String,
    live_preview: bool,
    hover_layer: Option<usize>,
    guides: (bool, bool),
    help_open: bool,
    hidden_error: String,
    tpl_cat: usize,
    sent_rotation: Vec<(i32, u32)>,
    sent_at: Instant,
    big_preview: Vec<TextureHandle>,
    preview_page: usize,
    rescue: crate::rescue::Rescue,
    repair_open: bool,
    repair_pick: usize,
    repair_seen: u64,
    repair_pending: Option<(crate::rescue::Candidate, u32)>,
}

/// (kind, icon, label, tooltip)
const ADD: &[(&str, &str, &str, &str)] = &[
    ("value", "🔢", "Value", "A live number: CPU, GPU, RAM, temperature, network…"),
    ("bar", "📊", "Bar", "A progress bar that fills with a reading"),
    ("clock", "🕑", "Clock", "Time from the screen's own clock (keeps running without the PC)"),
    ("text", "🔤", "Text", "A label; Arabic works too"),
    ("shape", "⬛", "Shape", "Rectangle, ellipse, ring or arc"),
    ("image", "🖼", "Picture", "A PNG/JPG placed on the page"),
];

fn icon_of(el: &Element) -> &'static str {
    match el {
        Element::Value { .. } => "🔢",
        Element::Bar { .. } => "📊",
        Element::Clock { .. } => "🕑",
        Element::Text { .. } => "🔤",
        Element::Shape { .. } => "⬛",
        Element::Image { .. } => "🖼",
    }
}

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("LCD_STUDIO_DATA") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    // Portable mode: an `LCDStudio-data` folder next to the exe. Otherwise one folder per Windows user, shared by every
    // copy and version of the app, so a new download finds the backup, design and number maps of the screen.
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("LCDStudio-data")));
    if let Some(b) = beside.as_ref().filter(|b| b.join("backups").is_dir()) {
        return b.clone();
    }
    match std::env::var("LOCALAPPDATA") {
        Ok(l) if !l.is_empty() => PathBuf::from(l).join("LCDStudio"),
        _ => beside.unwrap_or_else(|| "LCDStudio-data".into()),
    }
}

/// Copy backups, number maps and saved images from another LCD Studio data folder (never overwrites a file).
fn import_data_folder(from: &Path, to: &Path) -> Result<usize, String> {
    let mut n = 0;
    for sub in ["backups", "maps", "images"] {
        let Ok(rd) = std::fs::read_dir(from.join(sub)) else { continue };
        std::fs::create_dir_all(to.join(sub)).map_err(|e| e.to_string())?;
        for e in rd.flatten() {
            let p = e.path();
            let ok = matches!(p.extension().and_then(|x| x.to_str()), Some("bin" | "json"));
            let dst = to.join(sub).join(e.file_name());
            if ok && p.is_file() && !dst.exists() {
                std::fs::copy(&p, &dst).map_err(|e| e.to_string())?;
                n += 1;
            }
        }
    }
    if n == 0 {
        return Err("nothing new there: pick the LCDStudio-data folder of the other copy (it holds backups, maps, images)".into());
    }
    Ok(n)
}

fn font_list(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = render::font_dirs(Some(dir)).iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| { let l = n.to_ascii_lowercase(); l.ends_with(".ttf") || l.ends_with(".otf") })
        .collect();
    v.sort_by_key(|n| n.to_ascii_lowercase());
    v.dedup();
    v
}

fn to_texture(ctx: &egui::Context, name: &str, p: &Pixmap) -> TextureHandle {
    let img = egui::ColorImage::from_rgba_premultiplied([p.width() as usize, p.height() as usize], p.data());
    ctx.load_texture(name, img, egui::TextureOptions::LINEAR)
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> StudioApp {
        setup_fonts(&cc.egui_ctx);
        apply_style(&cc.egui_ctx);

        let data = data_dir();
        let dir = data.join("project");
        let _ = std::fs::create_dir_all(dir.join("assets"));
        let _ = std::fs::create_dir_all(data.join("backups"));
        let file = dir.join("project.json");
        let (project, note) = match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Project::from_json(&t)) {
            Ok(p) => (p, String::new()),
            Err(e) => {
                let p = Project::from_json(TEMPLATES[0].json).unwrap();
                let note = if file.exists() {
                    let _ = std::fs::copy(&file, dir.join("project.unreadable.json"));
                    format!("The saved design could not be read ({e}); it was kept as project.unreadable.json.")
                } else {
                    String::new()
                };
                (p, note)
            }
        };
        let ctx = cc.egui_ctx.clone();
        let device = Device::start(data.clone(), move || ctx.request_repaint());
        let fonts = font_list(&dir);
        StudioApp {
            data, dir, file, saved: project.clone(), project, undo: vec![], redo: vec![], last_change: None, page: 0, sel: None,
            glyph_key: String::new(), glyphs: vec![], base_cache: vec![], tex: None, tex_key: String::new(),
            tex_time: Instant::now(), boxes: vec![], drag: None, dev: device.snapshot(), device, templates_open: false,
            thumbs: vec![None; TEMPLATES.len()], ask: None, fonts, note, live_preview: true,
            hover_layer: None, guides: (false, false), help_open: false, hidden_error: String::new(),
            tpl_cat: 0, big_preview: vec![], preview_page: 0, sent_rotation: vec![(-1, 0)], sent_at: Instant::now(),
            rescue: Default::default(), repair_open: false, repair_pick: 0, repair_seen: 0, repair_pending: None,
        }
    }

    fn glyphs(&mut self) -> &[(String, GlyphSet)] {
        let key = serde_json::to_string(&self.project.fonts).unwrap_or_default();
        if key != self.glyph_key {
            self.glyphs = render::make_glyphs(&self.project, Some(&self.dir));
            self.glyph_key = key;
        }
        &self.glyphs
    }

    fn base(&mut self, page: usize) -> Pixmap {
        let bg = &self.project.pages[page].background;
        let key = serde_json::to_string(bg).unwrap_or_default();
        if let Some((_, p)) = self.base_cache.iter().find(|(k, _)| *k == key) {
            return p.clone();
        }
        let p = render::base_background(bg, Some(&self.dir));
        self.base_cache.insert(0, (key, p.clone()));
        self.base_cache.truncate(8);
        p
    }

    /// Rebuild the preview texture when the design (or, once a second, the readings) changed.
    fn refresh_preview(&mut self, ctx: &egui::Context) {
        let page = self.page.min(self.project.pages.len() - 1);
        let key = serde_json::to_string(&self.project.pages[page]).unwrap_or_default() + &self.glyph_key + &page.to_string();
        let stale = self.live_preview && self.tex_time.elapsed() >= Duration::from_secs(1);
        if key == self.tex_key && self.tex.is_some() && !stale {
            return;
        }
        let mut bg = self.base(page);
        self.glyphs();
        let pg = &self.project.pages[page];
        render::draw_statics(&mut bg, pg, &self.glyphs, Some(&self.dir));
        let stats = if self.dev.stats.is_empty() { render::sample_stats() } else { self.dev.stats.clone() };
        let pv = render::preview(pg, &bg, &self.glyphs, &stats);
        self.boxes = render::element_boxes(pg, &self.glyphs, Some(&self.dir));
        match &mut self.tex {
            Some(t) => t.set(egui::ColorImage::from_rgba_premultiplied([480, 480], pv.data()), egui::TextureOptions::LINEAR),
            None => self.tex = Some(to_texture(ctx, "preview", &pv)),
        }
        self.tex_key = key;
        self.tex_time = Instant::now();
    }

    // -------------------------------------------------------------- history and saving
    fn snapshot(&mut self) {
        self.undo.push(self.project.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.fix_selection();
        }
    }

    fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, p));
            self.fix_selection();
        }
    }

    fn fix_selection(&mut self) {
        self.page = self.page.min(self.project.pages.len().saturating_sub(1));
        let n = self.project.pages[self.page].elements.len();
        if self.sel.is_some_and(|i| i >= n) {
            self.sel = None;
        }
    }

    /// Edits made with widgets this frame: one undo step per burst of typing / dragging.
    fn track(&mut self, before: Project) {
        if before != self.project {
            let fresh = self.last_change.is_none_or(|t| t.elapsed() > Duration::from_millis(900));
            if fresh && self.drag.is_none() {
                self.undo.push(before);
                self.redo.clear();
            }
            self.last_change = Some(Instant::now());
        }
    }

    fn autosave(&mut self) {
        if self.project == self.saved || self.last_change.is_some_and(|t| t.elapsed() < Duration::from_millis(600)) {
            return;
        }
        let tmp = self.file.with_extension("json.tmp");
        let ok = std::fs::write(&tmp, self.project.to_json()).and_then(|_| std::fs::rename(&tmp, &self.file));
        match ok {
            Ok(()) => self.saved = self.project.clone(),
            Err(e) => self.note = format!("Could not save the design: {e}"),
        }
    }

    // -------------------------------------------------------------- files
    fn import(&mut self, folder: &str, filters: &[&str]) -> Option<String> {
        let path = rfd::FileDialog::new().add_filter("Files", filters).pick_file()?;
        let name = path.file_name()?.to_string_lossy().replace([' ', '#', '%', '?'], "_");
        let name = render::safe_name(&name).ok()?;
        let dest_dir = self.dir.join(folder);
        let _ = std::fs::create_dir_all(&dest_dir);
        let dest = dest_dir.join(&name);
        if dest != path {
            if let Err(e) = std::fs::copy(&path, &dest) {
                self.note = format!("Could not copy the file: {e}");
                return None;
            }
        }
        self.base_cache.clear();
        Some(if folder == "assets" { format!("assets/{name}") } else { name })
    }

    // -------------------------------------------------------------- canvas
    fn page_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("PAGES").small().strong().color(Color32::from_gray(150)));
            let n = self.project.pages.len();
            for i in 0..n {
                let name = &self.project.pages[i].name;
                let text = if name.is_empty() { format!("{}", i + 1) } else { format!("{}  {name}", i + 1) };
                let selected = self.page == i;
                let label = if selected { RichText::new(text).strong().color(Color32::WHITE) } else { RichText::new(text) };
                let r = ui.selectable_label(selected, label).on_hover_text("Right-click for page options");
                if r.clicked() {
                    self.page = i;
                    self.sel = None;
                }
                r.context_menu(|ui| {
                    self.page = i;
                    self.page_menu(ui);
                });
            }
            if ui.add_enabled(n < compiler::MAX_PAGES, egui::Button::new("+ Page"))
                .on_hover_text("Add an empty page with this page's background (up to 3 pages)")
                .on_disabled_hover_text("The screen shows live values on up to 3 pages").clicked() {
                self.snapshot();
                let mut p = self.project.pages[self.page].clone();
                p.name = format!("Page {}", n + 1);
                p.elements.clear();
                self.project.pages.push(p);
                self.page = n;
                self.sel = None;
            }
            ui.menu_button("Page ▾", |ui| self.page_menu(ui)).response.on_hover_text("Duplicate, move or delete this page");
        });
    }

    fn page_menu(&mut self, ui: &mut egui::Ui) {
        let n = self.project.pages.len();
        if ui.add_enabled(n < compiler::MAX_PAGES, egui::Button::new("Duplicate page")).clicked() {
            self.snapshot();
            let mut p = self.project.pages[self.page].clone();
            p.name = format!("{} copy", p.name);
            self.project.pages.insert(self.page + 1, p);
            self.page += 1;
            ui.close();
        }
        if ui.add_enabled(self.page > 0, egui::Button::new("Move left")).clicked() {
            self.snapshot();
            self.project.pages.swap(self.page, self.page - 1);
            self.page -= 1;
            ui.close();
        }
        if ui.add_enabled(self.page + 1 < n, egui::Button::new("Move right")).clicked() {
            self.snapshot();
            self.project.pages.swap(self.page, self.page + 1);
            self.page += 1;
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(n > 1, egui::Button::new(RichText::new("Delete page").color(Color32::from_rgb(255, 130, 130)))).clicked() {
            self.ask = Some(Ask::DeletePage);
            ui.close();
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        self.refresh_preview(ui.ctx());
        let avail = ui.available_size();
        let side = (avail.x.min(avail.y - 30.0) - 8.0).clamp(240.0, 960.0);
        let s = side / 480.0;
        let (outer, resp) = ui.allocate_exact_size(Vec2::new(avail.x, side), Sense::click_and_drag());
        let rect = Rect::from_center_size(outer.center(), Vec2::splat(side));
        let painter = ui.painter_at(outer);
        if let Some(t) = &self.tex {
            painter.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        painter.circle_stroke(rect.center(), side / 2.0 + 1.0, Stroke::new(1.5, Color32::from_gray(70)));
        let to_screen = |x: f32, y: f32| Pos2::new(rect.min.x + x * s, rect.min.y + y * s);
        let to_design = |p: Pos2| ((p.x - rect.min.x) / s, (p.y - rect.min.y) / s);
        let n = self.project.pages[self.page].elements.len();
        let box_rect = |b: [i32; 4]| Rect::from_min_max(to_screen(b[0] as f32, b[1] as f32), to_screen((b[0] + b[2]) as f32, (b[1] + b[3]) as f32));

        // outlines: hovered (canvas or layer list) in white, selected in accent with a resize handle
        let hovered = resp.hover_pos().and_then(|hp| { let (x, y) = to_design(hp); self.hit(x, y) }).or(self.hover_layer);
        if let Some(i) = hovered.filter(|&i| Some(i) != self.sel && i < self.boxes.len()) {
            painter.rect_stroke(box_rect(self.boxes[i]).expand(2.0), 3.0, Stroke::new(1.0, Color32::from_white_alpha(140)), egui::StrokeKind::Outside);
        }
        if let Some(i) = self.sel.filter(|&i| i < n && i < self.boxes.len()) {
            let r = box_rect(self.boxes[i]).expand(2.0);
            painter.rect_stroke(r, 3.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Outside);
            if resizable(&self.project.pages[self.page].elements[i]) {
                let h = Rect::from_center_size(r.max, Vec2::splat(12.0));
                painter.rect_filled(h, 3.0, ACCENT);
                painter.rect_stroke(h, 3.0, Stroke::new(1.5, Color32::from_rgb(10, 30, 40)), egui::StrokeKind::Inside);
                if resp.hover_pos().is_some_and(|hp| h.expand(4.0).contains(hp)) || matches!(self.drag, Some(Drag::Resize { .. })) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
            }
        }
        if resp.hover_pos().is_some() && hovered.is_some() && self.drag.is_none() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }

        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_design(p);
                let on_handle = self.sel.filter(|&i| i < self.boxes.len()).filter(|&i| {
                    resizable(&self.project.pages[self.page].elements[i]) && box_rect(self.boxes[i]).expand(2.0).max.distance(p) < 14.0
                });
                self.snapshot();
                if let Some(i) = on_handle {
                    let b = self.boxes[i];
                    let el = &self.project.pages[self.page].elements[i];
                    let (w0, h0, size0) = match el {
                        Element::Shape { w, h, .. } | Element::Image { w, h, .. } | Element::Bar { w, h, .. } => (*w, *h, 0),
                        Element::Text { size, .. } => (0, 0, *size),
                        _ => (0, 0, 0),
                    };
                    self.drag = Some(Drag::Resize { x0: x, y0: y, w0, h0, size0, box_h0: b[3].max(1) });
                } else if let Some(i) = self.hit(x, y) {
                    self.sel = Some(i);
                    let (ex, ey) = self.project.pages[self.page].elements[i].pos();
                    let b = self.boxes[i];
                    self.drag = Some(Drag::Move { dx: x - ex as f32, dy: y - ey as f32, ox: (b[0] - ex) as f32, oy: (b[1] - ey) as f32,
                                                  bw: b[2] as f32, bh: b[3] as f32 });
                } else {
                    self.undo.pop();
                    self.sel = None;
                }
            }
        }
        self.guides = (false, false);
        if resp.dragged() {
            if let (Some(p), Some(i), Some(d)) = (resp.interact_pointer_pos(), self.sel, &self.drag) {
                let (x, y) = to_design(p);
                let (shift, alt) = ui.input(|inp| (inp.modifiers.shift, inp.modifiers.alt));
                let el = &mut self.project.pages[self.page].elements[i];
                match *d {
                    Drag::Move { dx, dy, ox, oy, bw, bh } => {
                        let (mut nx, mut ny) = (x - dx, y - dy);
                        if !alt {
                            // snap the box centre to the screen's centre lines
                            let (cx, cy) = (nx + ox + bw / 2.0, ny + oy + bh / 2.0);
                            if (cx - 240.0).abs() < 6.0 {
                                nx += 240.0 - cx;
                                self.guides.0 = true;
                            }
                            if (cy - 240.0).abs() < 6.0 {
                                ny += 240.0 - cy;
                                self.guides.1 = true;
                            }
                        }
                        let (nx, ny) = ((nx.round() as i32).clamp(-200, 680), (ny.round() as i32).clamp(-200, 680));
                        el.set_pos(nx, ny);
                        painter.text(p + Vec2::new(16.0, 14.0), egui::Align2::LEFT_TOP, format!("x {nx}  y {ny}"),
                                     egui::FontId::proportional(13.0), Color32::WHITE);
                    }
                    Drag::Resize { x0, y0, w0, h0, size0, box_h0 } => {
                        let (mut nw, mut nh) = (w0 as f32 + x - x0, h0 as f32 + y - y0);
                        if shift && w0 > 0 && h0 > 0 {
                            let k = (nw / w0 as f32).max(nh / h0 as f32);
                            nw = w0 as f32 * k;
                            nh = h0 as f32 * k;
                        }
                        let label = match el {
                            Element::Shape { w, h, .. } | Element::Image { w, h, .. } => {
                                *w = (nw.round() as i32).clamp(1, 2000);
                                *h = (nh.round() as i32).clamp(1, 2000);
                                format!("{w} × {h}")
                            }
                            Element::Bar { w, h, .. } => {
                                *w = (nw.round() as i32).clamp(2, 480);
                                *h = (nh.round() as i32).clamp(2, 480);
                                format!("{w} × {h}")
                            }
                            Element::Text { size, .. } => {
                                let k = (box_h0 as f32 + y - y0) / box_h0 as f32;
                                *size = ((size0 as f32 * k).round() as i32).clamp(4, 300);
                                format!("size {size}")
                            }
                            _ => String::new(),
                        };
                        painter.text(p + Vec2::new(16.0, 14.0), egui::Align2::LEFT_TOP, label, egui::FontId::proportional(13.0), Color32::WHITE);
                    }
                }
                self.last_change = Some(Instant::now());
            }
        }
        let guide = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 90, 200, 200));
        if self.guides.0 {
            painter.line_segment([to_screen(240.0, 0.0), to_screen(240.0, 480.0)], guide);
        }
        if self.guides.1 {
            painter.line_segment([to_screen(0.0, 240.0), to_screen(480.0, 240.0)], guide);
        }
        if resp.drag_stopped() {
            self.drag = None;
            if self.undo.last() == Some(&self.project) {
                self.undo.pop();
            }
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (x, y) = to_design(p);
                self.sel = self.hit(x, y);
            }
        }
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Click to select  ·  drag to move (snaps to the centre; Alt = free)  ·  corner handle resizes (Shift keeps shape)  ·  arrows nudge  ·  Del removes")
                .small().color(Color32::from_gray(150)));
        });
    }

    /// Topmost element under a point.
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let n = self.project.pages[self.page].elements.len();
        (0..n.min(self.boxes.len())).rev().find(|&i| {
            let b = self.boxes[i];
            x >= b[0] as f32 - 3.0 && x <= (b[0] + b[2]) as f32 + 3.0 && y >= b[1] as f32 - 3.0 && y <= (b[1] + b[3]) as f32 + 3.0
        })
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo, del, mv) = ctx.input(|i| {
            let step = if i.modifiers.shift { 10 } else { 1 };
            let mut mv = (0, 0);
            if i.key_pressed(Key::ArrowLeft) { mv.0 -= step }
            if i.key_pressed(Key::ArrowRight) { mv.0 += step }
            if i.key_pressed(Key::ArrowUp) { mv.1 -= step }
            if i.key_pressed(Key::ArrowDown) { mv.1 += step }
            (i.modifiers.command && i.key_pressed(Key::Z) && !i.modifiers.shift,
             i.modifiers.command && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
             i.key_pressed(Key::Delete),
             mv)
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if let Some(i) = self.sel {
            if del {
                self.snapshot();
                self.project.pages[self.page].elements.remove(i);
                self.sel = None;
            } else if mv != (0, 0) {
                let before = self.project.clone();
                let el = &mut self.project.pages[self.page].elements[i];
                let (x, y) = el.pos();
                el.set_pos(x + mv.0, y + mv.1);
                self.track(before);
            }
        }
    }

    // -------------------------------------------------------------- left: add and layers
    fn left(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("ADD TO THIS PAGE").small().strong().color(Color32::from_gray(150)));
        let mut add = None;
        egui::Grid::new("add").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
            for (k, (kind, icon, label, tip)) in ADD.iter().enumerate() {
                let b = egui::Button::new(RichText::new(format!("{icon}  {label}")).size(15.0)).min_size(Vec2::new(108.0, 34.0));
                if ui.add(b).on_hover_text(*tip).clicked() {
                    add = Some(*kind);
                }
                if k % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        if let Some(kind) = add {
            self.add_element(kind);
        }
        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("LAYERS").small().strong().color(Color32::from_gray(150)));
            ui.label(RichText::new("top = in front").small().weak());
        });
        self.hover_layer = None;
        let n = self.project.pages[self.page].elements.len();
        if n == 0 {
            ui.label(RichText::new("This page is empty. Add something above, or pick a template.").weak());
        }
        let list_h = (ui.available_height() - if self.sel.is_some() { 48.0 } else { 6.0 }).max(60.0);
        egui::ScrollArea::vertical().id_salt("els").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
          ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
            let mut pick = None;
            for i in (0..n).rev() {
                let el = &self.project.pages[self.page].elements[i];
                let text = format!("{}  {}", icon_of(el), describe(el));
                let selected = self.sel == Some(i);
                let label = if selected { RichText::new(text).color(Color32::WHITE) } else { RichText::new(text) };
                let r = ui.selectable_label(selected, label);
                if r.hovered() {
                    self.hover_layer = Some(i);
                }
                if r.clicked() {
                    pick = Some(i);
                }
            }
            if let Some(i) = pick {
                self.sel = Some(i);
            }
          });
        });
        if let Some(i) = self.sel {
            ui.horizontal(|ui| {
                if ui.add_enabled(i + 1 < n, egui::Button::new("▲")).on_hover_text("Bring forward").clicked() {
                    self.snapshot();
                    self.project.pages[self.page].elements.swap(i, i + 1);
                    self.sel = Some(i + 1);
                }
                if ui.add_enabled(i > 0, egui::Button::new("▼")).on_hover_text("Send backward").clicked() {
                    self.snapshot();
                    self.project.pages[self.page].elements.swap(i, i - 1);
                    self.sel = Some(i - 1);
                }
                if ui.button("Copy").on_hover_text("Duplicate this element").clicked() {
                    self.snapshot();
                    let mut el = self.project.pages[self.page].elements[i].clone();
                    let (x, y) = el.pos();
                    el.set_pos(x + 12, y + 12);
                    self.project.pages[self.page].elements.push(el);
                    self.sel = Some(n);
                }
                if ui.button(RichText::new("Delete").color(Color32::from_rgb(255, 130, 130))).on_hover_text("Delete (Del key); Undo brings it back").clicked() {
                    self.snapshot();
                    self.project.pages[self.page].elements.remove(i);
                    self.sel = None;
                }
            });
        }
    }

    fn add_element(&mut self, kind: &str) {
        let font = self.project.fonts.0.first().map(|(k, _)| k.clone()).unwrap_or_default();
        if font.is_empty() && matches!(kind, "value" | "clock") {
            self.project.fonts.0.push(("big".into(), project::Font { file: "bahnschrift.ttf".into(), weight: Some("SemiBold".into()),
                                                                   size: 40, color: "#ffffff".into() }));
            return self.add_element(kind);
        }
        let mut el = project::new_element(kind, &font);
        if kind == "image" {
            let Some(f) = self.import("assets", &["png", "jpg", "jpeg", "bmp", "gif", "webp"]) else { return };
            if let Element::Image { file, w, h, .. } = &mut el {
                if let Some(pic) = render::asset_path(&f, Some(&self.dir)).and_then(|p| render::load_picture(&p)) {
                    let k = (160.0 / pic.width().max(pic.height()) as f32).min(1.0);
                    *w = ((pic.width() as f32 * k) as i32).max(1);
                    *h = ((pic.height() as f32 * k) as i32).max(1);
                }
                *file = f;
            }
        }
        self.snapshot();
        self.project.pages[self.page].elements.push(el);
        self.sel = Some(self.project.pages[self.page].elements.len() - 1);
    }

    // -------------------------------------------------------------- right: properties
    fn right(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("props").show(ui, |ui| {
            let font_ids = self.project.fonts.ids();
            let fonts = self.fonts.clone();
            let mut pick_image = false;
            if let Some(i) = self.sel {
                let el = &mut self.project.pages[self.page].elements[i];
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{}  {}", icon_of(el), el.kind())).heading().color(ACCENT));
                egui::Grid::new("props").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    element_props(ui, el, &font_ids, &fonts, &mut pick_image);
                });
                ui.separator();
            } else {
                ui.add_space(6.0);
                ui.label(RichText::new("Nothing selected").heading().color(Color32::from_gray(200)));
                ui.label(RichText::new("Click an element on the screen or in Layers to change it.").weak());
                ui.separator();
            }
            if pick_image {
                if let Some(f) = self.import("assets", &["png", "jpg", "jpeg", "bmp", "gif", "webp"]) {
                    if let Some(Element::Image { file, .. }) = self.sel.map(|i| &mut self.project.pages[self.page].elements[i]) {
                        *file = f;
                    }
                }
            }
            egui::CollapsingHeader::new(RichText::new("Page background").strong()).default_open(self.sel.is_none()).show(ui, |ui| {
                let mut pick_bg = false;
                let page = &mut self.project.pages[self.page];
                egui::Grid::new("bg").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut page.name);
                    ui.end_row();
                    let bg = &mut page.background;
                    ui.label("Kind");
                    ui.horizontal(|ui| {
                        if ui.selectable_label(bg.kind != "image", "Colours").clicked() {
                            bg.kind = "gradient".into();
                        }
                        if ui.selectable_label(bg.kind == "image", "Picture").clicked() {
                            bg.kind = "image".into();
                        }
                    });
                    ui.end_row();
                    if bg.kind == "image" {
                        ui.label("Picture");
                        ui.horizontal(|ui| {
                            ui.label(bg.file.as_deref().unwrap_or("none"));
                            if ui.button("Choose…").clicked() {
                                pick_bg = true;
                            }
                        });
                        ui.end_row();
                    } else {
                        ui.label("Style");
                        combo(ui, "bgstyle", &mut bg.style, &[("radial", "Radial"), ("linear", "Top to bottom"), ("solid", "Solid")]);
                        ui.end_row();
                        ui.label("Colour");
                        color(ui, &mut bg.color);
                        ui.end_row();
                        if bg.style != "solid" {
                            ui.label("Colour 2");
                            color(ui, &mut bg.color2);
                            ui.end_row();
                        }
                        ui.label("Decoration");
                        combo(ui, "preset", &mut bg.preset, &[("none", "None"), ("neon", "Neon quadrants"), ("rings", "Rings"), ("rim", "Rim + ticks"),
                                                              ("fire", "Fire"), ("hellfire", "Hellfire + embers"), ("lava", "Lava"),
                                                              ("embers", "Embers"), ("metal", "Brushed metal"), ("plates", "Metal plates"),
                                                              ("bunker", "Plates + hazard stripes"), ("synthwave", "Synthwave"),
                                                              ("aurora", "Aurora"), ("carbon", "Carbon fibre"),
                                                              ("dots", "Dot grid"), ("scanlines", "Scanlines")]);
                        ui.end_row();
                        if matches!(bg.preset.as_str(), "rings" | "rim" | "dots" | "embers" | "bunker" | "synthwave" | "aurora") {
                            ui.label("Accent");
                            let mut a = bg.accent.clone().unwrap_or_else(|| "#3a4a6a".into());
                            color(ui, &mut a);
                            bg.accent = Some(a);
                            ui.end_row();
                        }
                    }
                });
                if pick_bg {
                    if let Some(f) = self.import("assets", &["png", "jpg", "jpeg", "bmp", "gif", "webp"]) {
                        self.project.pages[self.page].background.file = Some(f);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new("Digit fonts").strong()).show(ui, |ui| {
                ui.label(RichText::new("Values and clocks draw their digits from these.").weak());
                let mut add_file = false;
                for (id, f) in self.project.fonts.0.iter_mut() {
                    ui.label(RichText::new(id.as_str()).strong());
                    egui::Grid::new(format!("font-{id}")).num_columns(2).show(ui, |ui| {
                        ui.label("File");
                        font_combo(ui, &format!("ff-{id}"), &mut f.file, &fonts);
                        ui.end_row();
                        ui.label("Weight");
                        weight_combo(ui, &format!("fw-{id}"), &mut f.weight);
                        ui.end_row();
                        ui.label("Size");
                        ui.add(egui::DragValue::new(&mut f.size).range(6..=240));
                        ui.end_row();
                        ui.label("Colour");
                        color(ui, &mut f.color);
                        ui.end_row();
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("+ Digit font").clicked() {
                        let n = self.project.fonts.0.len();
                        let mut id = format!("font{}", n + 1);
                        while self.project.fonts.contains(&id) {
                            id.push('_');
                        }
                        self.project.fonts.0.push((id, project::Font { file: "bahnschrift.ttf".into(), weight: Some("SemiBold".into()),
                                                                      size: 40, color: "#ffffff".into() }));
                    }
                    if ui.button("Add font file…").on_hover_text("Copy a .ttf/.otf into this design").clicked() {
                        add_file = true;
                    }
                });
                if add_file && self.import("fonts", &["ttf", "otf"]).is_some() {
                    self.fonts = font_list(&self.dir);
                }
            });
            egui::CollapsingHeader::new(RichText::new("Pages & rotation").strong()).default_open(true).show(ui, |ui| {
                self.pages_panel(ui);
            });
        });
    }

    /// Every page at a glance: show it on the screen, include it in the rotation, set its time.
    fn pages_panel(&mut self, ui: &mut egui::Ui) {
        let d = self.dev.clone();
        let mut on = self.project.settings.rotate_seconds > 0;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, "Rotate pages").on_hover_text("Cycle through the ticked pages (needs LCD Studio running)").changed() {
                self.project.settings.rotate_seconds = if on { 10 } else { 0 };
            }
            if on {
                ui.label("every");
                ui.add(egui::DragValue::new(&mut self.project.settings.rotate_seconds).range(2..=3600).suffix(" s"));
            }
        });
        let n = self.project.pages.len();
        egui::Grid::new("pages").num_columns(4).spacing([8.0, 6.0]).show(ui, |ui| {
            for i in 0..n {
                let on_screen = d.connected && i as i32 == d.page && (i as i32) < d.pages;
                let name = if self.project.pages[i].name.is_empty() { format!("Page {}", i + 1) } else { self.project.pages[i].name.clone() };
                let mut label = RichText::new(format!("{}  {}", i + 1, name));
                if i == self.page {
                    label = label.strong().color(Color32::WHITE);
                }
                if ui.selectable_label(i == self.page, label).on_hover_text("Edit this page").clicked() {
                    self.page = i;
                    self.sel = None;
                }
                let pg = &mut self.project.pages[i];
                ui.add_enabled(on, egui::Checkbox::new(&mut pg.rotate, "")).on_hover_text("Include in the rotation");
                let default = if self.project.settings.rotate_seconds > 0 { self.project.settings.rotate_seconds } else { 10 };
                let mut secs = if pg.seconds > 0 { pg.seconds } else { default };
                if ui.add_enabled(on && pg.rotate, egui::DragValue::new(&mut secs).range(2..=3600).suffix(" s"))
                    .on_hover_text("How long this page stays up").changed() {
                    pg.seconds = if secs == default { 0 } else { secs };
                }
                let can_show = d.connected && (i as i32) < d.pages;
                let tip = if !d.connected { "Connect the screen".to_string() }
                          else { format!("The screen has {} page(s) now: push this design first", d.pages) };
                let show = egui::Button::new(if on_screen { RichText::new("● On screen").color(Color32::from_rgb(110, 215, 140)) } else { RichText::new("Show") });
                if ui.add_enabled(can_show && !on_screen, show).on_disabled_hover_text(tip).clicked() {
                    let _ = self.device.tx.send(Cmd::Page(i as i32));
                }
                ui.end_row();
            }
        });
        self.glyphs();
        let (need, have) = compiler::space(&self.project, &self.glyphs);
        let frac = need as f32 / have as f32;
        let colour = if frac > 1.0 { Color32::from_rgb(230, 80, 80) } else if frac > 0.9 { Color32::from_rgb(255, 190, 70) } else { ACCENT };
        ui.add(egui::ProgressBar::new(frac.min(1.0)).fill(colour.gamma_multiply(0.8))
            .text(RichText::new(format!("Screen space {:.0}% used", frac * 100.0)).color(Color32::WHITE)))
            .on_hover_text(format!("{:.2} of {:.2} MB. Each page and each different digit font takes space.",
                                   need as f64 / 1048576.0, have as f64 / 1048576.0));
        if frac > 1.0 {
            ui.label(RichText::new("Too big to push: use fewer different digit fonts (or smaller ones), or fewer pages.")
                .color(Color32::from_rgb(255, 120, 120)));
        }
        if d.connected && d.pages as usize != n {
            ui.label(RichText::new(format!("The screen shows {} page(s); this design has {}. Push it, then unplug and replug the screen once.",
                                           d.pages, n)).color(Color32::from_rgb(255, 205, 90)));
        }
        if self.dev.needs_replug && self.project.rotation().len() >= 2 {
            ui.label(RichText::new("Rotation is paused: unplug the screen and plug it back in once to load the new design. \
                                    It resumes by itself.").color(Color32::from_rgb(255, 205, 90)));
        }
        ui.label(RichText::new("Rotation runs while LCD Studio is open. The screen keeps showing the last page when it is closed.").weak());
    }

    // -------------------------------------------------------------- top and bottom bars
    fn top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("◯ LCD Studio").strong().size(19.0).color(ACCENT));
            ui.add_space(10.0);
            if ui.button("🗂  Templates").on_hover_text("Start from a ready-made design").clicked() {
                self.templates_open = true;
            }
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("↶ Undo")).on_hover_text("Ctrl+Z").clicked() {
                self.undo();
            }
            if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("↷ Redo")).on_hover_text("Ctrl+Y").clicked() {
                self.redo();
            }
            ui.separator();
            ui.label(RichText::new("Design").color(Color32::from_gray(160)));
            ui.add(egui::TextEdit::singleline(&mut self.project.name).desired_width(170.0).hint_text("name"));
            ui.checkbox(&mut self.live_preview, "Live values").on_hover_text("Fill the preview with this PC's readings");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(" ? ").on_hover_text("Help and shortcuts").clicked() {
                    self.help_open = !self.help_open;
                }
                if ui.button("🛠 Repair").on_hover_text("Check the screen, or bring back a screen that stays black").clicked() {
                    self.repair_open = !self.repair_open;
                }
                ui.add_space(4.0);
                let d = &self.dev;
                enum Act { Push, Backup }
                let (label, tip, act): (&str, &str, Option<Act>) = if !d.connected && d.status.contains("in use") {
                    ("Screen in use", "Another program is using the screen. Close it; LCD Studio connects by itself.", None)
                } else if !d.connected {
                    ("Connect the screen", "Plug the screen in by USB; it is found automatically.", None)
                } else if d.job.is_some() {
                    ("Working…", "Keep the screen plugged in.", None)
                } else if !d.backup_known && matches!(d.layout.as_str(), "factory" | "custom") {
                    ("Back up the screen first", "A one-time copy of the screen's own layout, so it can always be restored (about 8 minutes).", Some(Act::Backup))
                } else if !d.backup_known {
                    ("Needs this screen's backup", "Use or import the backup made for this screen (bottom bar).", None)
                } else {
                    ("⬆  Push to screen", "Write this design to the screen. Only changed parts are written.", Some(Act::Push))
                };
                let b = egui::Button::new(RichText::new(label).strong().size(16.0).color(Color32::WHITE))
                    .fill(if act.is_some() { Color32::from_rgb(16, 122, 152) } else { Color32::from_rgb(52, 58, 70) })
                    .min_size(Vec2::new(200.0, 34.0));
                let r = ui.add_enabled(act.is_some(), b).on_hover_text(tip).on_disabled_hover_text(tip);
                if r.clicked() {
                    match act {
                        Some(Act::Backup) => self.ask = Some(Ask::Backup),
                        Some(Act::Push) => match compiler::validate(&self.project) {
                            Err(e) => self.note = e,
                            Ok(()) => {
                                self.last_change = None;
                                self.autosave();
                                if let Err(e) = self.device.submit(Cmd::Push(Box::new(self.project.clone()), self.dir.clone())) {
                                    self.note = e;
                                }
                            }
                        },
                        None => {}
                    }
                }
            });
        });
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let d = self.dev.clone();
        ui.horizontal(|ui| {
            let busy = !d.connected && d.status.contains("in use");
            let (dot, state) = if d.connected { (Color32::from_rgb(90, 220, 120), "Connected") }
                               else if busy { (Color32::from_rgb(255, 190, 70), "In use") }
                               else { (Color32::from_rgb(230, 90, 90), "Not connected") };
            ui.label(RichText::new("●").size(16.0).color(dot));
            ui.label(RichText::new(state).strong());
            ui.label(RichText::new(&d.status).color(Color32::from_gray(175)));
            ui.separator();
            step(ui, "1 Screen", d.connected);
            step(ui, "2 Backup", d.backup_known);
            step(ui, "3 Design on screen", d.layout == "studio");
            if d.connected {
                ui.separator();
                ui.label("☀");
                let mut b = d.brightness;
                if ui.add(egui::Slider::new(&mut b, 4..=63).show_value(false)).on_hover_text("Screen brightness (never fully off, so the screen can't look dead)").changed() {
                    self.dev.brightness = b;
                    let _ = self.device.tx.send(Cmd::Brightness(b));
                }
                ui.separator();
                if ui.button("🕑 Sync clock").on_hover_text("Set the screen's clock to this PC's time").clicked() {
                    let _ = self.device.tx.send(Cmd::Clock);
                }
                if d.job.is_none() {
                    if !d.backup_known {
                        let backups = Backups { dir: self.device.backups_dir.clone() }.all();
                        if ui.button("Import from another copy…")
                            .on_hover_text("Pick the LCDStudio-data folder of the LCD Studio copy that made this screen's backup \
                                            (usually next to its LCDStudio.exe). Copies its backups, number maps and saved designs.")
                            .clicked() {
                            if let Some(dir) = rfd::FileDialog::new().set_title("The other copy's LCDStudio-data folder").pick_folder() {
                                let dir = if dir.join("LCDStudio-data").is_dir() { dir.join("LCDStudio-data") } else { dir };
                                match import_data_folder(&dir, &self.data) {
                                    Ok(n) => {
                                        self.note = format!("Imported {n} files. Replug the screen if live values do not start.");
                                        let _ = self.device.tx.send(Cmd::Refresh);
                                    }
                                    Err(e) => self.note = format!("Not imported: {e}"),
                                }
                            }
                        }
                        if ui.small_button("…or a backup file")
                            .on_hover_text("A backup .bin of this screen's original layout (0xA0000 bytes), from another LCDStudio-data\\backups")
                            .clicked() {
                            if let Some(path) = rfd::FileDialog::new().add_filter("Backup", &["bin"]).pick_file() {
                                let res = std::fs::read(&path).map_err(|e| e.to_string())
                                    .and_then(|data| Backups { dir: self.device.backups_dir.clone() }.add(&data, "imported"));
                                match res {
                                    Ok(id) => { let _ = self.device.tx.send(Cmd::AssignBackup(id)); }
                                    Err(e) => self.note = format!("Not imported: {e}"),
                                }
                            }
                        }
                        if !backups.is_empty() {
                            ui.menu_button("Use a saved backup", |ui| {
                                for b in backups {
                                    if ui.button(format!("{}  {}", b.name, b.created)).clicked() {
                                        let _ = self.device.tx.send(Cmd::AssignBackup(b.id));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    } else if d.layout != "factory" && ui.button("Restore factory layout").clicked() {
                        self.ask = Some(Ask::Restore);
                    }
                }
            }
        });
        if let Some(job) = &d.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.add(egui::ProgressBar::new(d.progress).desired_width(320.0).show_percentage());
                ui.label(RichText::new(format!("{}: {}", capitalize(job), d.message)).strong());
            });
        } else if !d.message.is_empty() {
            let c = if d.needs_replug { Color32::from_rgb(255, 205, 90) } else { Color32::from_rgb(130, 225, 150) };
            ui.label(RichText::new(&d.message).strong().color(c));
        }
        if !d.error.is_empty() && d.error != self.hidden_error {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("⚠ {}", d.error)).color(Color32::from_rgb(255, 120, 120)));
                if ui.small_button("Dismiss").clicked() {
                    self.hidden_error = d.error.clone();
                }
            });
        }
        if !self.note.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("⚠ {}", self.note)).color(Color32::from_rgb(255, 205, 90)));
                if ui.small_button("OK").clicked() {
                    self.note.clear();
                }
            });
        }
    }

    /// Saved designs and factory backups that Repair can write back, newest design first.
    fn repair_candidates(&self) -> Vec<crate::rescue::Candidate> {
        use crate::rescue::Candidate;
        use std::sync::Arc;
        let mut v: Vec<(String, Candidate)> = Vec::new();
        for e in std::fs::read_dir(self.data.join("images")).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "bin") {
                let Ok(data) = std::fs::read(&p) else { continue };
                let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                if compiler::check_image(&data).map(|h| format!("{h:08x}")).ok().as_deref() != Some(stem.as_str()) {
                    continue; // only intact LCD Studio images, named by their own hash
                }
                let info: serde_json::Value = std::fs::read_to_string(p.with_extension("json")).ok()
                    .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
                let when = info["pushed"].as_str().unwrap_or("").to_string();
                let name = format!("{} · {} page(s) · {}", info["name"].as_str().unwrap_or(&stem), info["pages"].as_u64().unwrap_or(1), 
                                   if when.is_empty() { stem.clone() } else { when.clone() });
                v.push((when, Candidate { name, data: Arc::new(data) }));
            }
        }
        v.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out: Vec<Candidate> = v.into_iter().map(|x| x.1).collect();
        for b in (Backups { dir: self.device.backups_dir.clone() }).all() {
            if let Ok(Some(data)) = (Backups { dir: self.device.backups_dir.clone() }).get(b.id) {
                out.push(Candidate { name: format!("Factory layout (backup {})", b.name), data: Arc::new(data) });
            }
        }
        out
    }

    fn repair(&mut self, ctx: &egui::Context) {
        self.rescue.poll();
        let r = self.rescue.state.lock().unwrap().clone();
        if r.port.is_some() && !self.repair_open && !r.done {
            self.repair_open = true; // a screen in rescue mode: show the tools straight away
        }
        if !self.repair_open {
            return;
        }
        if r.busy.is_some() || r.port.is_some() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        let mut open = true;
        // A pending confirmation is only valid for the check it came from, on a still-connected idle screen.
        if r.port.is_none() || r.diagnosis.is_none() || r.busy.is_some() {
            self.repair_pending = None;
        }
        egui::Window::new(RichText::new("🛠 Repair & check").size(18.0).strong()).open(&mut open).collapsible(false)
            .resizable(false).default_width(520.0).show(ctx, |ui| {
            // ---- normal mode
            ui.label(RichText::new("Screen working").strong().color(ACCENT));
            let d = &self.dev;
            if d.connected && d.layout == "studio" {
                let busy = d.job.is_some();
                if ui.add_enabled(!busy, egui::Button::new("Check the screen against its design"))
                    .on_hover_text("Read-only: compares every flash block with the design pushed from this PC").clicked() {
                    if let Err(e) = self.device.submit(Cmd::Verify) {
                        self.note = e;
                    }
                }
            } else if d.connected {
                ui.label("The screen does not hold an LCD Studio design; nothing to compare.");
            } else {
                ui.label("Connect the screen normally to check it.");
            }
            ui.add_space(8.0);
            ui.separator();
            // ---- rescue mode
            ui.label(RichText::new("Screen stays black (rescue mode)").strong().color(ACCENT));
            match &r.port {
                None => {
                    ui.label("If a write was interrupted and the screen no longer starts:");
                    ui.label("1. Unplug the screen.   2. Hold the button on the back.   3. Plug it in while holding it.");
                    ui.label("The backlight comes on and this window detects it.");
                    ui.label(RichText::new("Waiting for a screen in rescue mode…").color(Color32::from_gray(150)));
                }
                Some(port) => {
                    ui.label(RichText::new(format!("● Screen in rescue mode on {port}")).color(Color32::from_rgb(90, 220, 120)).strong());
                    let idle = r.busy.is_none();
                    if ui.add_enabled(idle, egui::Button::new("1  Check the flash (read-only)")).clicked() {
                        let cands = self.repair_candidates();
                        if cands.is_empty() {
                            self.note = "No saved design or backup on this PC to compare with.".into();
                        } else {
                            let c = ctx.clone();
                            self.rescue.check(cands, move || c.request_repaint());
                        }
                    }
                    if let Some(dg) = r.diagnosis.as_ref().filter(|d| !d.cands.is_empty()) {
                        if self.repair_seen != dg.id {
                            self.repair_seen = dg.id; // suggest the best match once per check; the user may change it
                            self.repair_pick = dg.best.unwrap_or(0);
                        }
                        self.repair_pick = self.repair_pick.min(dg.cands.len() - 1);
                        let locked = self.repair_pending.is_some();
                        ui.horizontal(|ui| {
                            ui.label("Design to write back:");
                            ui.add_enabled_ui(idle && !locked, |ui| {
                                egui::ComboBox::from_id_salt("repair-pick").width(330.0)
                                    .selected_text(dg.cands[self.repair_pick].name.clone()).show_ui(ui, |ui| {
                                    for (i, c) in dg.cands.iter().enumerate() {
                                        let d = &dg.differ[i];
                                        let tag = if d.is_empty() { "  ✔ matches".to_string() } else { format!("  ({} block(s) differ)", d.len()) };
                                        ui.selectable_value(&mut self.repair_pick, i, format!("{}{tag}", c.name));
                                    }
                                });
                            });
                        });
                        let d = &dg.differ[self.repair_pick];
                        let up_to = d.iter().max().map(|m| (m + 1) * crate::rescue::BLOCK).unwrap_or(0);
                        let label = if up_to == 0 { "2  Nothing to repair: it matches".to_string() }
                                    else { format!("2  Repair (writes {} KB, about {} s)", up_to / 1024, up_to / 1024 * 27 / 128 + 5) };
                        if ui.add_enabled(idle && !locked && up_to > 0, egui::Button::new(RichText::new(label).strong())).clicked() {
                            self.repair_pending = Some((dg.cands[self.repair_pick].clone(), up_to));
                        }
                    } else if idle {
                        ui.label(RichText::new("Run the check first; it finds the design on the screen and its damaged blocks.")
                            .color(Color32::from_gray(150)));
                    }
                    if let Some((cand, up_to)) = self.repair_pending.clone() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("Write \"{}\" ({} KB) to the screen?", cand.name, up_to / 1024))
                                .color(Color32::from_rgb(255, 205, 90)));
                            if ui.button("Yes, repair").clicked() {
                                let c = ctx.clone();
                                self.rescue.repair(cand, up_to, move || c.request_repaint());
                                self.repair_pending = None;
                            }
                            if ui.button("Cancel").clicked() {
                                self.repair_pending = None;
                            }
                        });
                    }
                }
            }
            if let Some(b) = &r.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.add(egui::ProgressBar::new(r.progress).desired_width(300.0).show_percentage());
                    ui.label(format!("{b}… keep the screen plugged in"));
                });
            }
            if !r.message.is_empty() {
                ui.label(RichText::new(&r.message).strong().color(Color32::from_rgb(130, 225, 150)));
            }
            if !r.error.is_empty() {
                ui.label(RichText::new(format!("⚠ {}", r.error)).color(Color32::from_rgb(255, 120, 120)));
            }
            if r.boot_version != 0 {
                ui.label(RichText::new(format!("LT168B bootloader {:08x}", r.boot_version)).small().color(Color32::from_gray(130)));
            }
        });
        if !open && r.busy.is_none() {
            self.repair_open = false;
            self.repair_pending = None;
        }
    }

    fn help(&mut self, ctx: &egui::Context) {
        let mut open = self.help_open;
        egui::Window::new("Help").open(&mut open).collapsible(false).resizable(false).default_width(460.0).show(ctx, |ui| {
            ui.label(RichText::new("How it works").strong());
            ui.label("1. Plug in the screen. 2. Back it up once (the button at the top right does it). 3. Design, then Push to screen.");
            ui.label("The design is saved automatically. Clocks run on the screen's own clock, also when LCD Studio is closed; \
                      live numbers and bars (CPU, GPU…) update while LCD Studio is open.");
            ui.add_space(6.0);
            ui.label(RichText::new("Mouse and keys").strong());
            egui::Grid::new("keys").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                for (k, v) in [("Click", "select an element"), ("Drag", "move it (snaps to the centre lines)"), ("Alt + drag", "move freely"),
                               ("Corner handle", "resize (Shift keeps proportions)"), ("Arrow keys", "nudge 1 px (Shift: 10 px)"),
                               ("Delete", "remove the selected element"), ("Ctrl+Z / Ctrl+Y", "undo / redo"),
                               ("Ctrl + / Ctrl −", "make the whole window bigger / smaller"), ("Right-click a page tab", "page options")] {
                    ui.label(RichText::new(k).strong());
                    ui.label(v);
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(format!("LCD Studio {} · github.com/Capex11/levetop-lcd-studio", env!("CARGO_PKG_VERSION")))
                .weak());
            ui.collapsing("Licenses", |ui| {
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    ui.label(RichText::new(include_str!("../../LICENSE")).monospace().small());
                    ui.separator();
                    ui.label(RichText::new(include_str!("../../THIRD-PARTY-LICENSES.md")).monospace().small());
                });
            });
        });
        self.help_open = open;
    }

    // -------------------------------------------------------------- dialogs
    /// Render template `i` as a texture of `side` pixels.
    fn template_texture(&self, ctx: &egui::Context, i: usize, side: u32) -> Option<TextureHandle> {
        let t = &TEMPLATES[i];
        let p = t.project()?;
        let pg = p.pages.get(t.page)?;
        let g = render::make_glyphs(&p, Some(&self.dir));
        let bg = render::page_background(pg, &g, Some(&self.dir));
        let pv = render::preview(pg, &bg, &g, &render::sample_stats());
        let img = image::RgbaImage::from_raw(480, 480, pv.data().to_vec())?;
        let img = if side == 480 { img } else { image::imageops::resize(&img, side, side, image::imageops::FilterType::Triangle) };
        let tex = egui::ColorImage::from_rgba_premultiplied([side as usize, side as usize], img.as_raw());
        Some(ctx.load_texture(format!("{}-{side}", t.id), tex, egui::TextureOptions::LINEAR))
    }

    fn card(&self, ui: &mut egui::Ui, name: &str, thumbs: &[Option<&TextureHandle>], badge: Option<String>) -> egui::Response {
        let card = Vec2::new(236.0, 284.0);
        let (rect, r) = ui.allocate_exact_size(card, Sense::click());
        let hover = r.hovered();
        let p = ui.painter();
        p.rect_filled(rect, 16.0, if hover { Color32::from_rgb(40, 47, 60) } else { Color32::from_rgb(30, 35, 45) });
        if hover {
            p.rect_stroke(rect, 16.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let centre = Pos2::new(rect.center().x, rect.min.y + 12.0 + 105.0);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if thumbs.len() <= 1 {
            let img = Rect::from_center_size(centre, Vec2::splat(210.0));
            match thumbs.first().copied().flatten() {
                Some(t) => { p.image(t.id(), img, uv, Color32::WHITE); }
                None => { p.circle_filled(centre, 105.0, Color32::from_rgb(22, 26, 34)); }
            }
        } else {
            // a set: its pages fanned out, first page in front
            let n = thumbs.len() as f32;
            for (k, t) in thumbs.iter().enumerate().rev() {
                let dx = (k as f32 - (n - 1.0) / 2.0) * 54.0;
                let size = 150.0 - k as f32 * 8.0;
                let img = Rect::from_center_size(centre + Vec2::new(dx, 0.0), Vec2::splat(size));
                p.circle_filled(img.center(), size / 2.0 + 3.0, Color32::from_rgb(30, 35, 45));
                match t {
                    Some(t) => { p.image(t.id(), img, uv, Color32::WHITE); }
                    None => { p.circle_filled(img.center(), size / 2.0, Color32::from_rgb(22, 26, 34)); }
                }
            }
        }
        p.text(Pos2::new(rect.center().x, rect.max.y - 34.0), egui::Align2::CENTER_CENTER, name,
               egui::FontId::proportional(18.0), if hover { Color32::WHITE } else { Color32::from_gray(225) });
        if let Some(b) = badge {
            let pill = Rect::from_center_size(Pos2::new(rect.max.x - 46.0, rect.min.y + 22.0), Vec2::new(76.0, 24.0));
            p.rect_filled(pill, 12.0, Color32::from_rgb(20, 112, 142));
            p.text(pill.center(), egui::Align2::CENTER_CENTER, b, egui::FontId::proportional(14.0), Color32::WHITE);
        }
        r
    }

    fn templates(&mut self, ctx: &egui::Context) {
        if !self.templates_open {
            return;
        }
        // thumbnails appear progressively: two per frame keeps the window responsive
        let mut budget = 2;
        let area = ctx.content_rect();
        let mut open = true;
        let sets_tab = CATEGORIES.len() - 1;
        egui::Window::new(RichText::new(format!("Templates for page {}", self.page + 1)).size(20.0).strong())
            .open(&mut open).collapsible(false).resizable(false)
            .fixed_size([area.width() - 120.0, area.height() - 110.0])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (k, cat) in CATEGORIES.iter().enumerate() {
                        let n = if k == sets_tab { SETS.len() } else { TEMPLATES.iter().filter(|t| k == 0 || t.category == *cat).count() };
                        let sel = self.tpl_cat == k;
                        let label = RichText::new(format!("{cat}  {n}")).size(17.0);
                        if ui.add(egui::Button::selectable(sel, if sel { label.strong().color(Color32::WHITE) } else { label })
                            .min_size(Vec2::new(0.0, 34.0))).clicked() {
                            self.tpl_cat = k;
                        }
                    }
                });
                ui.add_space(8.0);
                let cols = ((ui.available_width() + 16.0) / (236.0 + 16.0)).floor().max(1.0) as usize;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if self.tpl_cat == sets_tab {
                        for row in (0..SETS.len()).collect::<Vec<_>>().chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 16.0;
                                for &k in row {
                                    let ids: Vec<usize> = SETS[k].pages.iter().filter_map(|id| project::template(id)).collect();
                                    for &i in &ids {
                                        if self.thumbs[i].is_none() && budget > 0 {
                                            budget -= 1;
                                            self.thumbs[i] = self.template_texture(ui.ctx(), i, 220);
                                        }
                                    }
                                    let th: Vec<Option<&TextureHandle>> = ids.iter().map(|&i| self.thumbs[i].as_ref()).collect();
                                    if self.card(ui, SETS[k].name, &th, Some(format!("{} pages", ids.len()))).clicked() {
                                        self.preview_page = 0;
                                        self.big_preview = ids.iter().filter_map(|&i| self.template_texture(ui.ctx(), i, 480)).collect();
                                        self.ask = Some(Ask::Set(k));
                                    }
                                }
                            });
                            ui.add_space(16.0);
                        }
                        return;
                    }
                    let list: Vec<usize> = (0..TEMPLATES.len())
                        .filter(|&i| self.tpl_cat == 0 || TEMPLATES[i].category == CATEGORIES[self.tpl_cat]).collect();
                    for row in list.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            for &i in row {
                                if self.thumbs[i].is_none() && budget > 0 {
                                    budget -= 1;
                                    self.thumbs[i] = self.template_texture(ui.ctx(), i, 220);
                                }
                                if self.card(ui, TEMPLATES[i].name, &[self.thumbs[i].as_ref()], None).clicked() {
                                    self.preview_page = 0;
                                    self.big_preview = self.template_texture(ui.ctx(), i, 480).into_iter().collect();
                                    self.ask = Some(Ask::Template(i));
                                }
                            }
                        });
                        ui.add_space(16.0);
                    }
                });
            });
        if self.thumbs.iter().any(|t| t.is_none()) {
            ctx.request_repaint();
        }
        self.templates_open = open;
    }

    /// The large preview shown before a template is used. Returns the choice.
    fn template_confirm(&mut self, ctx: &egui::Context, title: &str, set: bool) -> Option<Choice> {
        let mut result = None;
        let pages = self.project.pages.len();
        egui::Modal::new(Id::unique("tpl-confirm")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(title).size(24.0).strong().color(Color32::WHITE));
                ui.add_space(6.0);
                if let Some(t) = self.big_preview.get(self.preview_page) {
                    ui.add(egui::Image::new((t.id(), Vec2::splat(400.0))));
                }
                if self.big_preview.len() > 1 {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let w = self.big_preview.len() as f32 * 78.0;
                        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                        for (k, t) in self.big_preview.iter().enumerate() {
                            let r = ui.add(egui::Button::image(egui::Image::new((t.id(), Vec2::splat(64.0))))
                                .frame(true).selected(k == self.preview_page)).on_hover_text(format!("Page {}", k + 1));
                            if r.clicked() {
                                self.preview_page = k;
                            }
                        }
                    });
                }
                ui.add_space(10.0);
                let primary = |text: String| egui::Button::new(RichText::new(text).size(17.0).strong().color(Color32::WHITE))
                    .fill(Color32::from_rgb(16, 122, 152)).min_size(Vec2::new(210.0, 38.0));
                let plain = |text: &str| egui::Button::new(RichText::new(text).size(17.0)).min_size(Vec2::new(150.0, 38.0));
                if set {
                    if ui.add(primary(format!("Use all {} pages", self.big_preview.len()))).clicked() {
                        result = Some(Choice::Set);
                    }
                    ui.label(RichText::new("Replaces every page of your design. Undo brings it back.").color(Color32::from_gray(170)));
                } else {
                    ui.horizontal(|ui| {
                        ui.add_space(30.0);
                        if ui.add(primary(format!("Use on page {}", self.page + 1))).clicked() {
                            result = Some(Choice::ThisPage);
                        }
                        let add = ui.add_enabled(pages < compiler::MAX_PAGES, plain("Add as new page"))
                            .on_disabled_hover_text("The screen shows live values on up to 3 pages");
                        if add.clicked() {
                            result = Some(Choice::NewPage);
                        }
                    });
                    ui.label(RichText::new("Other pages stay as they are. Undo brings the old page back.").color(Color32::from_gray(170)));
                }
                ui.add_space(4.0);
                if ui.add(plain("Back")).clicked() {
                    result = Some(Choice::Back);
                }
            });
        });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            result = Some(Choice::Back);
        }
        result
    }

    fn template_dialogs(&mut self, ctx: &egui::Context) -> bool {
        let (title, set) = match self.ask {
            Some(Ask::Template(i)) => (TEMPLATES[i].name, false),
            Some(Ask::Set(k)) => (SETS[k].name, true),
            _ => return false,
        };
        let Some(choice) = self.template_confirm(ctx, title, set) else { return true };
        if !matches!(choice, Choice::Back) {
            self.snapshot();
            match (self.ask.take(), choice) {
                (Some(Ask::Template(i)), Choice::ThisPage) => {
                    self.project.apply_template(&TEMPLATES[i], self.page);
                }
                (Some(Ask::Template(i)), Choice::NewPage) => {
                    let n = self.project.pages.len();
                    if self.project.apply_template(&TEMPLATES[i], n) {
                        self.page = n;
                    }
                }
                (Some(Ask::Set(k)), Choice::Set) => {
                    self.project = Project::from_set(&SETS[k]);
                    self.page = 0;
                }
                _ => {}
            }
            self.sel = None;
            self.templates_open = false;
            self.last_change = Some(Instant::now());
        }
        self.ask = None;
        self.big_preview.clear();
        true
    }

    fn asks(&mut self, ctx: &egui::Context) {
        if self.template_dialogs(ctx) {
            return;
        }
        let Some(ask) = &self.ask else { return };
        let (title, text, ok) = match ask {
            Ask::Template(_) | Ask::Set(_) => return,
            Ask::Restore => ("Restore factory layout?", "Write the screen's original layout back from the backup. Your design stays saved here.".to_string(), "Restore"),
            Ask::Backup => ("Back up the screen?", "Read the screen's layout area and keep it as the backup (about 8 minutes). Keep the screen plugged in.".to_string(), "Start backup"),
            Ask::DeletePage => ("Delete page?", format!("Delete page {}? Undo brings it back.", self.page + 1), "Delete"),
        };
        let mut result = None;
        egui::Modal::new(Id::unique("ask")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(title);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new(ok).strong()).clicked() {
                    result = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    result = Some(false);
                }
            });
        });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            result = Some(false);
        }
        let Some(yes) = result else { return };
        let ask = self.ask.take().unwrap();
        if !yes {
            return;
        }
        match ask {
            Ask::Template(_) | Ask::Set(_) => {}
            Ask::Restore => {
                if let Err(e) = self.device.submit(Cmd::Restore) {
                    self.note = e;
                }
            }
            Ask::Backup => {
                if let Err(e) = self.device.submit(Cmd::Backup) {
                    self.note = e;
                }
            }
            Ask::DeletePage => {
                self.snapshot();
                self.project.pages.remove(self.page);
                self.page = self.page.saturating_sub(1);
                self.sel = None;
            }
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.dev = self.device.snapshot();
        // Keep the screen thread's rotation equal to the design's. Compare with what the thread actually has (it clears
        // its rotation after a failed write), and resend at most every 2 s while they differ.
        let rotation = self.project.rotation();
        if rotation != self.dev.rotation && (rotation != self.sent_rotation || self.sent_at.elapsed() > Duration::from_secs(2)) {
            let _ = self.device.tx.send(Cmd::Rotation(rotation.clone()));
            self.sent_rotation = rotation;
            self.sent_at = Instant::now();
        }
        let rescuing = self.rescue.state.lock().unwrap().busy.is_some();
        if ctx.input(|i| i.viewport().close_requested()) && (self.dev.job.is_some() || rescuing) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.note = "Writing to the screen: wait until it finishes before closing LCD Studio.".into();
        } else if ctx.input(|i| i.viewport().close_requested()) && !crate::tray::quitting() && self.dev.connected
            && (self.dev.feeding || self.project.rotation().len() >= 2) {
            // The screen depends on us (live values, rotation): keep running in the notification area.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.last_change = None;
            self.autosave();
            let ic = icon();
            crate::tray::hide(&ic.rgba, ic.width, ic.height);
        }
        let before = self.project.clone();
        self.keys(&ctx);
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            self.top(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(3.0);
            self.bottom(ui);
            ui.add_space(3.0);
        });
        egui::Panel::left("left").default_size(240.0).resizable(true).show(ui, |ui| self.left(ui));
        egui::Panel::right("right").default_size(330.0).resizable(true).show(ui, |ui| self.right(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            self.page_tabs(ui);
            ui.add_space(4.0);
            self.canvas(ui);
        });
        self.templates(&ctx);
        self.help(&ctx);
        self.repair(&ctx);
        self.asks(&ctx);
        if self.drag.is_none() {
            self.track(before);
        }
        self.fix_selection();
        self.autosave();
        if self.project != self.saved {
            ctx.request_repaint_after(Duration::from_millis(700));
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.last_change = None;
        self.autosave();
        self.device.stop();
        crate::tray::remove();
        let _ = &self.data;
    }
}

// ------------------------------------------------------------------ property widgets
fn resizable(el: &Element) -> bool {
    matches!(el, Element::Shape { .. } | Element::Image { .. } | Element::Bar { .. } | Element::Text { .. })
}

fn describe(el: &Element) -> String {
    match el {
        Element::Text { text, .. } => format!("“{}”", text.lines().next().unwrap_or("").chars().take(22).collect::<String>()),
        Element::Value { stat, .. } => project::stat(stat).map(|s| s.label).unwrap_or(stat).to_string(),
        Element::Bar { stat, .. } => format!("{} bar", project::stat(stat).map(|s| s.label).unwrap_or(stat)),
        Element::Clock { hours, .. } => format!("Clock, {}-hour", hours),
        Element::Shape { kind, .. } => match kind.as_str() { "ellipse" => "Ellipse", "ring" => "Ring", "arc" => "Arc", _ => "Rectangle" }.to_string(),
        Element::Image { file, .. } => file.rsplit('/').next().unwrap_or("Picture").to_string(),
    }
}

fn xy(ui: &mut egui::Ui, x: &mut i32, y: &mut i32) {
    ui.label("Position");
    ui.horizontal(|ui| {
        ui.add(egui::DragValue::new(x).prefix("x ").range(-200..=680));
        ui.add(egui::DragValue::new(y).prefix("y ").range(-200..=680));
    });
    ui.end_row();
}

fn wh(ui: &mut egui::Ui, w: &mut i32, h: &mut i32, max: i32) {
    ui.label("Size");
    ui.horizontal(|ui| {
        ui.add(egui::DragValue::new(w).prefix("w ").range(1..=max));
        ui.add(egui::DragValue::new(h).prefix("h ").range(1..=max));
    });
    ui.end_row();
}

fn color(ui: &mut egui::Ui, c: &mut String) {
    let mut rgb = render::hex(if c.is_empty() { "#ffffff" } else { c });
    ui.horizontal(|ui| {
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            *c = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        }
        ui.add(egui::TextEdit::singleline(c).desired_width(70.0));
    });
}

fn combo(ui: &mut egui::Ui, id: &str, v: &mut String, opts: &[(&str, &str)]) {
    let shown = opts.iter().find(|(k, _)| k == v).map(|(_, l)| *l).unwrap_or(v.as_str()).to_string();
    egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
        for (k, l) in opts {
            ui.selectable_value(v, k.to_string(), *l);
        }
    });
}

fn font_combo(ui: &mut egui::Ui, id: &str, v: &mut String, fonts: &[String]) {
    egui::ComboBox::from_id_salt(id).selected_text(v.as_str()).height(400.0).show_ui(ui, |ui| {
        for f in fonts {
            ui.selectable_value(v, f.clone(), f);
        }
    });
}

fn weight_combo(ui: &mut egui::Ui, id: &str, w: &mut Option<String>) {
    let mut cur = w.clone().unwrap_or_default();
    egui::ComboBox::from_id_salt(id).selected_text(if cur.is_empty() { "Font default" } else { &cur }).show_ui(ui, |ui| {
        for k in WEIGHTS {
            ui.selectable_value(&mut cur, k.to_string(), if k.is_empty() { "Font default" } else { k });
        }
    });
    *w = (!cur.is_empty()).then_some(cur);
}

fn stat_combo(ui: &mut egui::Ui, id: &str, stat: &mut String) -> bool {
    let before = stat.clone();
    let shown = project::stat(stat).map(|s| s.label).unwrap_or(stat.as_str()).to_string();
    egui::ComboBox::from_id_salt(id).selected_text(shown).height(400.0).show_ui(ui, |ui| {
        for s in STATS {
            ui.selectable_value(stat, s.key.to_string(), s.label);
        }
    });
    *stat != before
}

fn id_combo(ui: &mut egui::Ui, id: &str, v: &mut String, ids: &[String]) {
    egui::ComboBox::from_id_salt(id).selected_text(v.as_str()).show_ui(ui, |ui| {
        for f in ids {
            ui.selectable_value(v, f.clone(), f);
        }
    });
}

fn element_props(ui: &mut egui::Ui, el: &mut Element, font_ids: &[String], fonts: &[String], pick_image: &mut bool) {
    let mut stat_changed = false;
    match el {
        Element::Text { text, x, y, size, color: c, file, weight, anchor, spacing } => {
            ui.label("Text");
            ui.add(egui::TextEdit::multiline(text).desired_rows(1).desired_width(190.0));
            ui.end_row();
            xy(ui, x, y);
            ui.label("Size");
            ui.add(egui::DragValue::new(size).range(4..=300));
            ui.end_row();
            ui.label("Colour");
            color(ui, c);
            ui.end_row();
            ui.label("Font");
            font_combo(ui, "tfont", file, fonts);
            ui.end_row();
            ui.label("Weight");
            weight_combo(ui, "tweight", weight);
            ui.end_row();
            ui.label("Anchor");
            combo(ui, "anchor", anchor, ANCHORS);
            ui.end_row();
            ui.label("Letter spacing");
            ui.add(egui::DragValue::new(spacing).range(-20..=60));
            ui.end_row();
        }
        Element::Value { stat, font, x, y, digits, decimals, zero_pad, unit, unit_size, unit_color, .. } => {
            ui.label("Shows");
            stat_changed = stat_combo(ui, "vstat", stat);
            ui.end_row();
            ui.label("Digit font");
            id_combo(ui, "vfont", font, font_ids);
            ui.end_row();
            xy(ui, x, y);
            ui.label(""); ui.label(RichText::new("x is the right edge of the number").weak().small()); ui.end_row();
            ui.label("Digits");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(digits).range(1..=8));
                let top = 10i64.pow(*digits as u32) - 1;
                let top = if *decimals > 0 { format!("{:.1}", top as f64 / 10.0) } else { top.to_string() };
                ui.label(RichText::new(format!("shows up to {top}")).weak().small());
            });
            ui.end_row();
            let mut dec = *decimals > 0;
            ui.label("Decimal");
            ui.add_enabled(*digits >= 2, egui::Checkbox::new(&mut dec, "one decimal, like 4.2"))
                .on_disabled_hover_text("needs at least 2 digits");
            ui.end_row();
            *decimals = if dec && *digits >= 2 { 1 } else { 0 };
            ui.label("Leading zeros");
            ui.checkbox(zero_pad, "007 instead of 7");
            ui.end_row();
            ui.label("Unit");
            ui.add(egui::TextEdit::singleline(unit).desired_width(80.0).hint_text("%, °C, MB/s…"));
            ui.end_row();
            if !unit.is_empty() {
                ui.label("Unit text size");
                ui.add(egui::DragValue::new(unit_size).range(6..=120)).on_hover_text("Size of the unit text drawn next to the number");
                ui.end_row();
                ui.label("Unit colour");
                color(ui, unit_color);
                ui.end_row();
            }
        }
        Element::Bar { stat, x, y, w, h, color: c, color2, track, max } => {
            ui.label("Shows");
            stat_changed = stat_combo(ui, "bstat", stat);
            ui.end_row();
            xy(ui, x, y);
            wh(ui, w, h, 480);
            ui.label("Full at");
            ui.add(egui::DragValue::new(max).range(0.1..=100000.0).speed(1.0));
            ui.end_row();
            ui.label("Colour");
            color(ui, c);
            ui.end_row();
            ui.label("Fades to");
            color(ui, color2);
            ui.end_row();
            ui.label("Track");
            color(ui, track);
            ui.end_row();
        }
        Element::Clock { font, x, y, hours } => {
            ui.label("Digit font");
            id_combo(ui, "cfont", font, font_ids);
            ui.end_row();
            xy(ui, x, y);
            ui.label("Format");
            combo(ui, "hours", hours, &[("24", "24-hour"), ("12", "12-hour AM/PM")]);
            ui.end_row();
            ui.label("");
            ui.label(RichText::new("Runs on the screen's own clock, also when LCD Studio is closed.").weak().small());
            ui.end_row();
        }
        Element::Shape { kind, x, y, w, h, color: c, width, radius, start, end } => {
            ui.label("Kind");
            combo(ui, "kind", kind, &[("rect", "Rectangle"), ("ellipse", "Ellipse"), ("ring", "Ring"), ("arc", "Arc")]);
            ui.end_row();
            xy(ui, x, y);
            wh(ui, w, h, 2000);
            ui.label("Colour");
            color(ui, c);
            ui.end_row();
            ui.label(if kind == "rect" || kind == "ellipse" { "Outline (0 = filled)" } else { "Line width" });
            ui.add(egui::DragValue::new(width).range(0..=200));
            ui.end_row();
            if kind == "rect" {
                ui.label("Corner radius");
                ui.add(egui::DragValue::new(radius).range(0..=500));
                ui.end_row();
            }
            if kind == "arc" {
                ui.label("From / to (°)");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(start).range(-360..=720));
                    ui.add(egui::DragValue::new(end).range(-360..=720));
                });
                ui.end_row();
            }
        }
        Element::Image { file, x, y, w, h } => {
            ui.label("Picture");
            ui.horizontal(|ui| {
                ui.label(file.rsplit('/').next().unwrap_or(""));
                if ui.button("Change…").clicked() {
                    *pick_image = true;
                }
            });
            ui.end_row();
            xy(ui, x, y);
            wh(ui, w, h, 2000);
        }
    }
    if stat_changed {
        apply_stat_defaults(el);
    }
}

fn step(ui: &mut egui::Ui, text: &str, done: bool) {
    let (fg, bg) = if done { (Color32::from_rgb(10, 40, 20), Color32::from_rgb(110, 215, 140)) } else { (Color32::from_gray(200), Color32::from_rgb(52, 58, 70)) };
    egui::Frame::new().fill(bg).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(format!("{} {text}", if done { "✔" } else { "○" })).small().strong().color(fg));
    });
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn apply_style(ctx: &egui::Context) {
    use egui::{CornerRadius, FontFamily, FontId, TextStyle};
    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgb(23, 26, 33);
    v.window_fill = Color32::from_rgb(29, 33, 42);
    v.extreme_bg_color = Color32::from_rgb(13, 15, 21);
    v.faint_bg_color = Color32::from_rgb(30, 34, 43);
    v.selection.bg_fill = Color32::from_rgb(20, 112, 142);
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    v.window_corner_radius = CornerRadius::same(10);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_gray(222));
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(46, 52, 64));
    v.widgets.inactive.bg_fill = Color32::from_rgb(42, 48, 61);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(42, 48, 61);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::from_gray(238));
    v.widgets.hovered.bg_fill = Color32::from_rgb(56, 66, 84);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 66, 84);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 150, 180));
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    v.widgets.active.bg_fill = Color32::from_rgb(24, 118, 148);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(24, 118, 148);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
    }
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.text_styles = [
            (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
        ].into();
        s.spacing.item_spacing = Vec2::new(8.0, 7.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.combo_width = 150.0;
    });
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-symbol", "seguisym.ttf")] {
        if let Ok(bytes) = std::fs::read(Path::new(&windir).join("Fonts").join(file)) {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push(name.into());
            }
        }
    }
    ctx.set_fonts(fonts);
}

pub fn icon() -> egui::IconData {
    let n = 64u32;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
            let r = (dx * dx + dy * dy).sqrt();
            let i = ((y * n + x) * 4) as usize;
            let (c, a): ([u8; 3], f32) = if r < 29.0 {
                if r > 23.0 { ([53, 214, 255], 1.0) } else { ([12, 18, 34], 1.0) }
            } else {
                ([53, 214, 255], (30.0 - r).clamp(0.0, 1.0))
            };
            rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], (a * 255.0) as u8]);
        }
    }
    egui::IconData { rgba, width: n, height: n }
}
