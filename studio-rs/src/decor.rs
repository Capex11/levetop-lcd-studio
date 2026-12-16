//! Procedural page decorations: fire, lava, embers, brushed metal plates, hazard stripes, synthwave,
//! aurora and carbon fibre. All deterministic (same design -> same picture -> same flash bytes).

use tiny_skia::Pixmap;

use crate::render::{Rgb, H, W};

const C: f32 = 240.0;

// ------------------------------------------------------------------ noise
fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263) ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (s(fx), s(fy));
    let a = hash(xi, yi, seed);
    let b = hash(xi + 1, yi, seed);
    let c = hash(xi, yi + 1, seed);
    let d = hash(xi + 1, yi + 1, seed);
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

fn fbm(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp * value_noise(x * freq, y * freq, seed + o * 17);
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm
}

// ------------------------------------------------------------------ pixel helpers (opaque pixmaps)
fn get(p: &Pixmap, x: u32, y: u32) -> [f32; 3] {
    let i = ((y * W + x) * 4) as usize;
    let d = p.data();
    [d[i] as f32, d[i + 1] as f32, d[i + 2] as f32]
}

fn put(p: &mut Pixmap, x: u32, y: u32, c: [f32; 3]) {
    let i = ((y * W + x) * 4) as usize;
    let d = p.data_mut();
    for k in 0..3 {
        d[i + k] = c[k].round().clamp(0.0, 255.0) as u8;
    }
    d[i + 3] = 255;
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn rgb(c: Rgb) -> [f32; 3] {
    [c[0] as f32, c[1] as f32, c[2] as f32]
}

/// Fire palette: black -> deep red -> red -> orange -> yellow -> white.
fn fire_color(t: f32) -> [f32; 3] {
    let stops: [(f32, [f32; 3]); 6] = [(0.0, [0.0, 0.0, 0.0]), (0.25, [90.0, 6.0, 0.0]), (0.45, [200.0, 30.0, 4.0]),
                                       (0.65, [255.0, 110.0, 10.0]), (0.85, [255.0, 200.0, 60.0]), (1.0, [255.0, 250.0, 210.0])];
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            return mix(w[0].1, w[1].1, (t - w[0].0) / (w[1].0 - w[0].0));
        }
    }
    stops[5].1
}

fn screen_add(p: &mut Pixmap, x: u32, y: u32, c: [f32; 3]) {
    let b = get(p, x, y);
    put(p, x, y, [b[0] + c[0], b[1] + c[1], b[2] + c[2]]);
}

// ------------------------------------------------------------------ presets
/// Flames rising from the bottom edge, licking up to about `height` of the screen.
pub fn fire(p: &mut Pixmap, height: f32) {
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            let up = (H as f32 - fy) / (H as f32 * height); // 0 at the bottom, 1 at the flame top
            let n = fbm(fx * 0.018, fy * 0.010 - fx * 0.002, 7, 5);
            let tongues = fbm(fx * 0.045, fy * 0.022, 31, 3);
            let heat = (0.95 - up) * 0.85 + (n - 0.5) * 0.9 + (tongues - 0.5) * 0.5 - up * up * 0.35;
            if heat > 0.0 {
                let c = fire_color(heat * 0.72); // stays red-orange: digits must stay readable on top
                let b = get(p, x, y);
                put(p, x, y, [b[0].max(c[0]), b[1].max(c[1]), b[2].max(c[2])]);
            }
        }
    }
}

/// Dark cracked rock with glowing molten veins.
pub fn lava(p: &mut Pixmap) {
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            let warp = fbm(fx * 0.006, fy * 0.006, 3, 3) * 6.0;
            let n = fbm(fx * 0.011 + warp, fy * 0.011 - warp, 11, 4);
            let vein = (-((n - 0.5).abs() * 38.0)).exp();
            let wide = (-((n - 0.5).abs() * 10.0)).exp() * 0.35;
            let rock = fbm(fx * 0.05, fy * 0.05, 5, 3);
            let b = get(p, x, y);
            let base = [b[0] * (0.7 + rock * 0.6), b[1] * (0.7 + rock * 0.6), b[2] * (0.7 + rock * 0.6)];
            let glow = fire_color(0.42 + vein * 0.5);
            let t = (vein + wide).min(1.0);
            put(p, x, y, [base[0] + glow[0] * t, base[1] + glow[1] * t, base[2] + glow[2] * t]);
        }
    }
}

/// Glowing sparks drifting up, denser near the bottom.
pub fn embers(p: &mut Pixmap, col: Rgb) {
    let mut layer = vec![[0f32; 3]; (W * H) as usize];
    let c = rgb(col);
    for k in 0..260u32 {
        let x = hash(k as i32, 1, 99) * W as f32;
        let y = H as f32 * (1.0 - hash(k as i32, 2, 99).powf(1.8));
        let r = 0.8 + hash(k as i32, 3, 99) * 2.2;
        let bright = 0.35 + hash(k as i32, 4, 99) * 0.65;
        let reach = (r * 6.0) as i32;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (px, py) = (x as i32 + dx, y as i32 + dy);
                if px < 0 || py < 0 || px >= W as i32 || py >= H as i32 {
                    continue;
                }
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                let core = (1.0 - d / r).clamp(0.0, 1.0);
                let halo = (-(d / (r * 2.2)).powi(2)).exp() * 0.45;
                let a = (core + halo) * bright;
                let o = &mut layer[(py as u32 * W + px as u32) as usize];
                let hot = mix(c, [255.0, 235.0, 170.0], core);
                for i in 0..3 {
                    o[i] += hot[i] * a;
                }
            }
        }
    }
    for y in 0..H {
        for x in 0..W {
            screen_add(p, x, y, layer[(y * W + x) as usize]);
        }
    }
}

/// Brushed metal: the background colour streaked horizontally, with a soft top light.
pub fn metal(p: &mut Pixmap) {
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            let streak = fbm(fx * 0.004, fy * 0.9, 21, 3) - 0.5;
            let grain = hash(x as i32, y as i32, 77) - 0.5;
            let light = 1.0 + 0.18 * (1.0 - fy / H as f32);
            let b = get(p, x, y);
            let k = light * (1.0 + streak * 0.35 + grain * 0.08);
            put(p, x, y, [b[0] * k, b[1] * k, b[2] * k]);
        }
    }
}

fn rivet(p: &mut Pixmap, cx: f32, cy: f32) {
    for dy in -5i32..=5 {
        for dx in -5i32..=5 {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            let (x, y) = (cx as i32 + dx, cy as i32 + dy);
            if d > 4.6 || x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            let shade = 1.0 + (-(dx + dy) as f32) * 0.09; // lit from the top left
            let b = get(p, x as u32, y as u32);
            let rim = if d > 3.4 { 0.55 } else { 1.0 };
            put(p, x as u32, y as u32, [b[0] * shade * rim + 18.0, b[1] * shade * rim + 18.0, b[2] * shade * rim + 18.0]);
        }
    }
}

/// Metal plates: brushed metal with bevelled seams every 120 px and rivets at the joints.
pub fn plates(p: &mut Pixmap) {
    metal(p);
    for seam in [120u32, 240, 360] {
        for x in 0..W {
            for (dy, k) in [(0i32, 0.45f32), (1, 0.6), (2, 1.25), (3, 1.12)] {
                let y = (seam as i32 + dy) as u32;
                let b = get(p, x, y);
                put(p, x, y, [b[0] * k, b[1] * k, b[2] * k]);
            }
        }
    }
    for seam in [120.0f32, 240.0, 360.0] {
        let mut x = 22.0;
        while x < W as f32 {
            if ((x - C).powi(2) + (seam - C).powi(2)).sqrt() < 232.0 {
                rivet(p, x, seam - 9.0);
                rivet(p, x, seam + 12.0);
            }
            x += 72.0;
        }
    }
}

/// Yellow and black warning stripes across the top and bottom of the circle.
pub fn hazard(p: &mut Pixmap, col: Rgb) {
    let c = rgb(col);
    for y in 0..H {
        let band = y < 58 || y >= H - 58;
        let edge = y == 58 || y == H - 59 || y == 57 || y == H - 58;
        if !band && !edge {
            continue;
        }
        for x in 0..W {
            if edge {
                put(p, x, y, [10.0, 10.0, 10.0]);
                continue;
            }
            let stripe = ((x as f32 + y as f32) / 22.0).floor() as i32 % 2 == 0;
            let wear = fbm(x as f32 * 0.05, y as f32 * 0.05, 41, 3);
            let base = if stripe { c } else { [18.0, 16.0, 14.0] };
            let k = 0.75 + wear * 0.4;
            put(p, x, y, [base[0] * k, base[1] * k, base[2] * k]);
        }
    }
}

/// Retro sunset: a striped sun on the horizon and a glowing perspective grid below.
pub fn synthwave(p: &mut Pixmap, sun: Rgb, grid: Rgb) {
    let horizon = 290.0;
    let (sc, gc) = (rgb(sun), rgb(grid));
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            let b = get(p, x, y);
            if fy < horizon {
                // sun: radius 110, centred on the horizon, stripes cut into its lower half
                let d = ((fx - C).powi(2) + (fy - horizon + 10.0).powi(2)).sqrt();
                let cut = fy > horizon - 70.0 && ((fy - (horizon - 70.0)) as i32 / 7) % 2 == 1 && (horizon - fy) < 70.0 * (1.0 - (horizon - fy) / 140.0) + 20.0;
                if d < 110.0 && !cut {
                    let t = (horizon - fy) / 120.0;
                    put(p, x, y, mix(sc, [255.0, 230.0, 90.0], t));
                } else {
                    let glow = (-(d - 110.0).max(0.0) / 45.0).exp() * 0.45;
                    put(p, x, y, [b[0] + sc[0] * glow, b[1] + sc[1] * glow, b[2] + sc[2] * glow]);
                }
            } else {
                let depth = fy - horizon + 1.0;
                let b = mix([14.0, 4.0, 30.0], b, 0.18 + 0.25 * (1.0 - depth / 190.0).max(0.0)); // a dark floor
                let z = 1800.0 / depth; // distance into the floor
                let gx = ((fx - C) * z / 30.0).rem_euclid(40.0);
                let gz = (z * 4.0).rem_euclid(40.0);
                let line = |v: f32, w: f32| (1.0 - (v.min(40.0 - v) / w)).clamp(0.0, 1.0);
                let wx = (1.4 * z / 30.0).max(0.01); // ~1.4 px wide, in grid units
                let wz = (1.4 * 7200.0 / (depth * depth)).max(0.01);
                let fade = 0.35 + 0.65 * (depth / 190.0).clamp(0.0, 1.0);
                let a = line(gx, wx).max(line(gz, wz).min(1.0)) * fade * if wz > 20.0 { 0.3 } else { 1.0 };
                put(p, x, y, mix(b, gc, a));
            }
        }
    }
    for x in 0..W {
        let y = horizon as u32;
        put(p, x, y, mix(gc, [255.0, 255.0, 255.0], 0.4));
    }
}

/// Soft drifting colour clouds.
pub fn aurora(p: &mut Pixmap, a: Rgb, b: Rgb) {
    let (ca, cb) = (rgb(a), rgb(b));
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            let band = |phase: f32, width: f32| {
                let centre = 170.0 + phase + 60.0 * (fx * 0.011 + phase * 0.02).sin() + 40.0 * fbm(fx * 0.006, phase, 9, 3);
                (-((fy - centre) / width).powi(2)).exp()
            };
            let curtain = 0.6 + 0.4 * fbm(fx * 0.05, fy * 0.004, 13, 3);
            let t1 = band(0.0, 55.0) * curtain;
            let t2 = band(110.0, 70.0) * (1.6 - curtain);
            let base = get(p, x, y);
            put(p, x, y, [base[0] + ca[0] * t1 * 0.8 + cb[0] * t2 * 0.6, base[1] + ca[1] * t1 * 0.8 + cb[1] * t2 * 0.6,
                          base[2] + ca[2] * t1 * 0.8 + cb[2] * t2 * 0.6]);
        }
    }
}

/// Carbon fibre weave.
pub fn carbon(p: &mut Pixmap) {
    for y in 0..H {
        for x in 0..W {
            let (cx, cy) = (x / 8, y / 8);
            let (u, v) = ((x % 8) as f32 / 8.0, (y % 8) as f32 / 8.0);
            let along = if (cx + cy) % 2 == 0 { u } else { v };
            let across = if (cx + cy) % 2 == 0 { v } else { u };
            let shade = 0.55 + 0.6 * (along * std::f32::consts::PI).sin() * (0.75 + 0.25 * (across * std::f32::consts::PI).sin());
            let b = get(p, x, y);
            put(p, x, y, [b[0] * shade + 6.0, b[1] * shade + 6.0, b[2] * shade + 7.0]);
        }
    }
}
