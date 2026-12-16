//! The design document: the same JSON as the Python LCD Studio (project.json), so designs move freely.

use indexmap_like::OrderedFonts;
use serde::{Deserialize, Deserializer, Serialize};

/// Integers that may arrive as 12 or 12.0.
fn de_i32<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_f64().map(|f| f.round() as i32).unwrap_or(0))
}

fn de_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str().map(|s| s.to_string()).filter(|s| !s.is_empty()))
}

fn de_hours<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Number(n) if n.as_f64() == Some(12.0) => "12".into(),
        serde_json::Value::String(s) if s == "12" => "12".into(),
        _ => "24".into(),
    })
}

fn white() -> String {
    "#ffffff".into()
}
fn bahn() -> String {
    "bahnschrift.ttf".into()
}
fn twenty() -> i32 {
    20
}
fn hundred() -> f64 {
    100.0
}
fn la() -> String {
    "la".into()
}
fn h24() -> String {
    "24".into()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Font {
    #[serde(default = "bahn")]
    pub file: String,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub weight: Option<String>,
    #[serde(default = "twenty", deserialize_with = "de_i32")]
    pub size: i32,
    #[serde(default = "white")]
    pub color: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Background {
    #[serde(rename = "type", default)]
    pub kind: String, // "gradient" | "image"
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub color2: String,
    #[serde(default)]
    pub style: String, // radial | linear | solid
    #[serde(default)]
    pub preset: String, // none | neon | rings | dots | scanlines
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Element {
    Text {
        #[serde(default)]
        text: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(default = "twenty", deserialize_with = "de_i32")]
        size: i32,
        #[serde(default = "white")]
        color: String,
        #[serde(default = "bahn")]
        file: String,
        #[serde(default, deserialize_with = "de_opt_string")]
        weight: Option<String>,
        #[serde(default = "la")]
        anchor: String,
        #[serde(default, deserialize_with = "de_i32")]
        spacing: i32,
    },
    Image {
        #[serde(default)]
        file: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(deserialize_with = "de_i32")]
        w: i32,
        #[serde(deserialize_with = "de_i32")]
        h: i32,
    },
    Shape {
        #[serde(default)]
        kind: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(deserialize_with = "de_i32")]
        w: i32,
        #[serde(deserialize_with = "de_i32")]
        h: i32,
        #[serde(default = "white")]
        color: String,
        #[serde(default, deserialize_with = "de_i32")]
        width: i32,
        #[serde(default, deserialize_with = "de_i32")]
        radius: i32,
        #[serde(default, deserialize_with = "de_i32")]
        start: i32,
        #[serde(default, deserialize_with = "de_i32")]
        end: i32,
    },
    Value {
        stat: String,
        font: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(deserialize_with = "de_i32")]
        digits: i32,
        #[serde(default, deserialize_with = "de_i32")]
        decimals: i32,
        #[serde(default)]
        zero_pad: bool,
        #[serde(default)]
        unit: String,
        #[serde(default = "twenty", deserialize_with = "de_i32")]
        unit_size: i32,
        #[serde(default = "white")]
        unit_color: String,
        #[serde(default)]
        well: bool,
    },
    Bar {
        stat: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(deserialize_with = "de_i32")]
        w: i32,
        #[serde(deserialize_with = "de_i32")]
        h: i32,
        #[serde(default = "white")]
        color: String,
        #[serde(default = "white")]
        color2: String,
        #[serde(default)]
        track: String,
        #[serde(default = "hundred")]
        max: f64,
    },
    Clock {
        font: String,
        #[serde(deserialize_with = "de_i32")]
        x: i32,
        #[serde(deserialize_with = "de_i32")]
        y: i32,
        #[serde(default = "h24", deserialize_with = "de_hours")]
        hours: String,
    },
}

impl Element {
    pub fn kind(&self) -> &'static str {
        match self {
            Element::Text { .. } => "Text",
            Element::Image { .. } => "Image",
            Element::Shape { .. } => "Shape",
            Element::Value { .. } => "Value",
            Element::Bar { .. } => "Bar",
            Element::Clock { .. } => "Clock",
        }
    }
    pub fn pos(&self) -> (i32, i32) {
        match self {
            Element::Text { x, y, .. } | Element::Image { x, y, .. } | Element::Shape { x, y, .. }
            | Element::Value { x, y, .. } | Element::Bar { x, y, .. } | Element::Clock { x, y, .. } => (*x, *y),
        }
    }
    pub fn set_pos(&mut self, nx: i32, ny: i32) {
        match self {
            Element::Text { x, y, .. } | Element::Image { x, y, .. } | Element::Shape { x, y, .. }
            | Element::Value { x, y, .. } | Element::Bar { x, y, .. } | Element::Clock { x, y, .. } => {
                *x = nx;
                *y = ny;
            }
        }
    }
    pub fn font_id(&self) -> Option<&str> {
        match self {
            Element::Value { font, .. } | Element::Clock { font, .. } => Some(font),
            _ => None,
        }
    }
}

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_zero(v: &i32) -> bool {
    *v == 0
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Page {
    #[serde(default)]
    pub name: String,
    /// Part of the automatic page rotation.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub rotate: bool,
    /// Seconds this page stays up during rotation; 0 = the design's default.
    #[serde(default, skip_serializing_if = "is_zero", deserialize_with = "de_i32")]
    pub seconds: i32,
    #[serde(default)]
    pub background: Background,
    #[serde(default)]
    pub elements: Vec<Element>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Settings {
    #[serde(default = "brightness")]
    pub brightness: i32,
    #[serde(default)]
    pub rotate_seconds: i32,
}
fn brightness() -> i32 {
    63
}
impl Default for Settings {
    fn default() -> Self {
        Settings { brightness: 63, rotate_seconds: 0 }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Project {
    #[serde(default)]
    pub name: String,
    pub fonts: OrderedFonts,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub settings: Settings,
}

impl Project {
    /// (page, seconds) for every page in the rotation; empty when rotation is off.
    pub fn rotation(&self) -> Vec<(i32, u32)> {
        let d = self.settings.rotate_seconds;
        if d <= 0 {
            return vec![];
        }
        self.pages.iter().enumerate().filter(|(_, p)| p.rotate)
            .map(|(i, p)| (i as i32, if p.seconds > 0 { p.seconds } else { d }.clamp(2, 3600) as u32)).collect()
    }

    pub fn from_json(s: &str) -> Result<Project, String> {
        serde_json::from_str(s).map_err(|e| format!("design file: {e}"))
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// Fonts keep the order they were written in (the glyph table follows it).
pub mod indexmap_like {
    use super::Font;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Clone, PartialEq, Debug, Default)]
    pub struct OrderedFonts(pub Vec<(String, Font)>);

    impl OrderedFonts {
        pub fn get(&self, id: &str) -> Option<&Font> {
            self.0.iter().find(|(k, _)| k == id).map(|(_, f)| f)
        }
        pub fn contains(&self, id: &str) -> bool {
            self.get(id).is_some()
        }
        pub fn ids(&self) -> Vec<String> {
            self.0.iter().map(|(k, _)| k.clone()).collect()
        }
    }

    impl Serialize for OrderedFonts {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeMap;
            let mut m = s.serialize_map(Some(self.0.len()))?;
            for (k, v) in &self.0 {
                m.serialize_entry(k, v)?;
            }
            m.end()
        }
    }

    impl<'de> Deserialize<'de> for OrderedFonts {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            let m = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
            let mut v = Vec::new();
            for (k, val) in m {
                v.push((k, serde_json::from_value(val).map_err(serde::de::Error::custom)?));
            }
            Ok(OrderedFonts(v))
        }
    }
}

pub struct StatInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub max: f64,
    pub decimals: i32,
}

pub const STATS: &[StatInfo] = &[
    StatInfo { key: "cpu", label: "CPU usage", unit: "%", max: 100.0, decimals: 0 },
    StatInfo { key: "gpu", label: "GPU usage", unit: "%", max: 100.0, decimals: 0 },
    StatInfo { key: "ram", label: "RAM usage", unit: "%", max: 100.0, decimals: 0 },
    StatInfo { key: "disk", label: "Disk activity", unit: "%", max: 100.0, decimals: 0 },
    StatInfo { key: "cpu_ghz", label: "CPU clock", unit: "GHz", max: 6.0, decimals: 1 },
    StatInfo { key: "gpu_temp", label: "GPU temperature", unit: "°C", max: 100.0, decimals: 0 },
    StatInfo { key: "gpu_w", label: "GPU power", unit: "W", max: 450.0, decimals: 0 },
    StatInfo { key: "vram_gb", label: "GPU memory used", unit: "GB", max: 24.0, decimals: 1 },
    StatInfo { key: "ram_gb", label: "RAM used", unit: "GB", max: 64.0, decimals: 1 },
    StatInfo { key: "disk_mbs", label: "Disk throughput", unit: "MB/s", max: 2000.0, decimals: 0 },
    StatInfo { key: "net_down_mbs", label: "Network download", unit: "MB/s", max: 125.0, decimals: 1 },
    StatInfo { key: "net_up_mbs", label: "Network upload", unit: "MB/s", max: 125.0, decimals: 1 },
    StatInfo { key: "time_h", label: "PC time: hour", unit: "", max: 23.0, decimals: 0 },
    StatInfo { key: "time_h12", label: "PC time: hour (1-12)", unit: "", max: 12.0, decimals: 0 },
    StatInfo { key: "time_m", label: "PC time: minute", unit: "", max: 59.0, decimals: 0 },
    StatInfo { key: "time_s", label: "PC time: second", unit: "", max: 59.0, decimals: 0 },
    StatInfo { key: "date_d", label: "PC date: day", unit: "", max: 31.0, decimals: 0 },
    StatInfo { key: "date_mo", label: "PC date: month", unit: "", max: 12.0, decimals: 0 },
];

pub fn stat(key: &str) -> Option<&'static StatInfo> {
    STATS.iter().find(|s| s.key == key)
}

/// Picking a stat sets the matching unit, decimals and digit count (values) or range (bars).
pub fn apply_stat_defaults(e: &mut Element) {
    match e {
        Element::Value { stat: k, unit, decimals, digits, .. } => {
            if let Some(s) = stat(k) {
                *unit = s.unit.to_string();
                *decimals = s.decimals;
                let whole = format!("{}", s.max.round() as i64).len() as i32;
                *digits = (whole + s.decimals).min(8);
            }
        }
        Element::Bar { stat: k, max, .. } => {
            if let Some(s) = stat(k) {
                *max = s.max;
            }
        }
        _ => {}
    }
}

pub fn new_element(kind: &str, font: &str) -> Element {
    match kind {
        "value" => Element::Value { stat: "cpu".into(), font: font.into(), x: 280, y: 218, digits: 3, decimals: 0,
            zero_pad: false, unit: "%".into(), unit_size: 24, unit_color: "#35d6ff".into(), well: false },
        "bar" => Element::Bar { stat: "cpu".into(), x: 140, y: 232, w: 200, h: 16, color: "#35d6ff".into(),
            color2: "#ff5fd2".into(), track: "#283250".into(), max: 100.0 },
        "clock" => Element::Clock { font: font.into(), x: 190, y: 220, hours: "24".into() },
        "shape" => Element::Shape { kind: "rect".into(), x: 180, y: 200, w: 120, h: 80, color: "#35d6ff".into(),
            width: 0, radius: 8, start: 0, end: 270 },
        "image" => Element::Image { file: String::new(), x: 190, y: 190, w: 100, h: 100 },
        _ => Element::Text { text: "Label".into(), x: 240, y: 240, size: 20, color: "#ffffff".into(),
            file: "bahnschrift.ttf".into(), weight: Some("SemiBold".into()), anchor: "mm".into(), spacing: 0 },
    }
}

/// A one-page design to put on a page. `page` picks the page inside its JSON file.
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub json: &'static str,
    pub page: usize,
}

macro_rules! tpl {
    ($id:literal, $name:literal, $cat:literal) => {
        tpl!($id, $name, $cat, $id, 0)
    };
    ($id:literal, $name:literal, $cat:literal, $file:literal, $page:literal) => {
        Template { id: $id, name: $name, category: $cat, json: include_str!(concat!("../templates/", $file, ".json")), page: $page }
    };
}

pub const CATEGORIES: &[&str] = &["All", "Stats", "Clocks", "Themes", "Hellfire", "Sets"];

pub const TEMPLATES: &[Template] = &[
    tpl!("neon", "Neon quadrants", "Stats"),
    tpl!("inferno", "Inferno HUD", "Hellfire"),
    tpl!("synthwave", "Synthwave", "Themes"),
    tpl!("twin", "Twin rings", "Stats"),
    tpl!("hellgate", "Hell Gate", "Hellfire"),
    tpl!("clock", "Minimal clock", "Clocks"),
    tpl!("carbon", "Carbon", "Stats"),
    tpl!("lavacore", "Lava Core", "Hellfire"),
    tpl!("aurora", "Aurora", "Themes"),
    tpl!("bars", "Clean bars", "Stats"),
    tpl!("bunker", "Bunker", "Hellfire"),
    tpl!("datetime", "Date & time", "Clocks"),
    tpl!("gpu", "GPU focus", "Stats"),
    tpl!("ember", "Ember clock", "Hellfire"),
    tpl!("sunset", "Sunset", "Themes"),
    tpl!("bigcpu", "Big CPU", "Stats"),
    tpl!("neonbars", "Neon bars", "Stats", "neon", 1),
    tpl!("daylight", "Daylight", "Themes"),
    tpl!("net", "Network", "Stats"),
    tpl!("retro", "Retro terminal", "Themes"),
    tpl!("allstats", "All stats", "Stats"),
    tpl!("photo", "Photo + clock", "Clocks"),
];

/// A ready-made multi-page design built from page templates.
pub struct Set {
    pub name: &'static str,
    pub pages: &'static [&'static str],
    pub rotate_seconds: i32,
}

pub const SETS: &[Set] = &[
    Set { name: "Hellfire trio", pages: &["inferno", "hellgate", "lavacore"], rotate_seconds: 10 },
    Set { name: "Rotating dashboard", pages: &["neon", "gpu", "net"], rotate_seconds: 10 },
    Set { name: "Neon pair", pages: &["neon", "neonbars"], rotate_seconds: 15 },
    Set { name: "Bunker watch", pages: &["bunker", "ember"], rotate_seconds: 15 },
    Set { name: "Clock & stats", pages: &["clock", "allstats"], rotate_seconds: 15 },
    Set { name: "Night drive", pages: &["synthwave", "aurora", "carbon"], rotate_seconds: 10 },
];

pub fn template(id: &str) -> Option<usize> {
    TEMPLATES.iter().position(|t| t.id == id)
}

impl Template {
    pub fn project(&self) -> Option<Project> {
        Project::from_json(self.json).ok()
    }
}

impl Element {
    pub fn font_id_mut(&mut self) -> Option<&mut String> {
        match self {
            Element::Value { font, .. } | Element::Clock { font, .. } => Some(font),
            _ => None,
        }
    }
}

impl Project {
    fn fonts_used(&self) -> std::collections::HashSet<String> {
        self.pages.iter().flat_map(|p| p.elements.iter()).filter_map(|e| e.font_id().map(str::to_string)).collect()
    }

    /// A copy of template `t`'s page, with its digit fonts added to this design (an identical font is
    /// shared; a different one with a taken name gets a new name).
    pub fn import_template_page(&mut self, t: &Template) -> Option<Page> {
        let src = t.project()?;
        let mut page = src.pages.get(t.page)?.clone();
        let mut renamed: Vec<(String, String)> = Vec::new();
        for el in page.elements.iter_mut() {
            let Some(fid) = el.font_id_mut() else { continue };
            if let Some((_, to)) = renamed.iter().find(|(from, _)| from == fid) {
                *fid = to.clone();
                continue;
            }
            let Some(spec) = src.fonts.get(fid).cloned() else { continue };
            let to = match self.fonts.0.iter().find(|(_, f)| *f == spec) {
                Some((k, _)) => k.clone(),
                None => {
                    let base = format!("{}_{}", t.id, fid);
                    let mut name = base.clone();
                    let mut n = 2;
                    while self.fonts.contains(&name) {
                        name = format!("{base}{n}");
                        n += 1;
                    }
                    self.fonts.0.push((name.clone(), spec));
                    name
                }
            };
            renamed.push((fid.clone(), to.clone()));
            *fid = to;
        }
        Some(page)
    }

    /// Put template `t` on page `index` (or add it as a new page when `index` == pages.len()).
    pub fn apply_template(&mut self, t: &Template, index: usize) -> bool {
        let before = self.fonts_used();
        let Some(page) = self.import_template_page(t) else { return false };
        if index < self.pages.len() {
            self.pages[index] = page;
        } else {
            self.pages.push(page);
        }
        // fonts only the replaced page used are no longer needed (they would cost flash space)
        // (a spare font nothing used before is the user's own: keep it)
        let now = self.fonts_used();
        self.fonts.0.retain(|(k, _)| now.contains(k) || !before.contains(k));
        true
    }

    /// A whole design made from a set.
    pub fn from_set(set: &Set) -> Project {
        let mut p = Project { name: set.name.to_string(), fonts: indexmap_like::OrderedFonts::default(), pages: vec![],
                              settings: Settings { brightness: 63, rotate_seconds: set.rotate_seconds } };
        for id in set.pages {
            if let Some(t) = template(id).map(|i| &TEMPLATES[i]) {
                let n = p.pages.len();
                p.apply_template(t, n);
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_templates_and_sets() {
        for t in TEMPLATES {
            let p = t.project().unwrap_or_else(|| panic!("{} does not load", t.id));
            assert!(t.page < p.pages.len(), "{}", t.id);
        }
        for set in SETS {
            let p = Project::from_set(set);
            assert_eq!(p.pages.len(), set.pages.len(), "{}", set.name);
            for el in p.pages.iter().flat_map(|pg| pg.elements.iter()) {
                if let Some(f) = el.font_id() {
                    assert!(p.fonts.contains(f), "{}: missing font {f}", set.name);
                }
            }
        }
        // replacing a page drops fonts nothing uses any more, keeps the rest
        let mut p = Project::from_set(&SETS[0]);
        let n = p.fonts.0.len();
        p.apply_template(&TEMPLATES[template("clock").unwrap()], 1);
        assert!(p.fonts.0.len() <= n + 3);
        for el in p.pages.iter().flat_map(|pg| pg.elements.iter()) {
            if let Some(f) = el.font_id() {
                assert!(p.fonts.contains(f));
            }
        }
        assert!(p.fonts.0.iter().all(|(k, _)| p.pages.iter().flat_map(|pg| pg.elements.iter()).any(|e| e.font_id() == Some(k))));
    }

    #[test]
    fn templates_load() {
        for t in TEMPLATES {
            let p = Project::from_json(t.json).unwrap_or_else(|e| panic!("{}: {e}", t.id));
            if t.page > 0 {
                continue;
            }
            assert!(!p.pages.is_empty());
            let back = Project::from_json(&p.to_json()).unwrap();
            assert_eq!(p, back, "{} round trip", t.id);
        }
    }
}
