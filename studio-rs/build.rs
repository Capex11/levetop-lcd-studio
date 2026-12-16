// Import libraries the self-contained gnullvm kit lacks (made by tools/mkimplib.py) live in lib/.
// Also embeds the app icon (the same ring as the window icon, ui::icon) as a Windows .res, so the exe shows it.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-search=native={dir}/lib");
    println!("cargo:rerun-if-changed=lib");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icon.res");
        std::fs::write(&out, icon_res(&[16, 24, 32, 48, 64, 128, 256])).unwrap();
        println!("cargo:rustc-link-arg-bins={}", out.display());
    }
}

/// RGBA of the app icon at n×n: a cyan ring on a dark disc (scaled from the 64 px design in ui::icon).
fn draw(n: u32) -> Vec<u8> {
    let k = n as f32 / 64.0;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            // sample 4×4 points per pixel for smooth edges at small sizes
            let (mut acc, mut cov) = ([0f32; 3], 0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = (x as f32 + (sx as f32 + 0.5) / 4.0) / k;
                    let py = (y as f32 + (sy as f32 + 0.5) / 4.0) / k;
                    let r = ((px - 32.0).powi(2) + (py - 32.0).powi(2)).sqrt();
                    if r < 29.5 {
                        let c = if r > 23.0 { [53.0, 214.0, 255.0] } else { [12.0, 18.0, 34.0] };
                        for i in 0..3 {
                            acc[i] += c[i];
                        }
                        cov += 1.0;
                    }
                }
            }
            let i = ((y * n + x) * 4) as usize;
            if cov > 0.0 {
                for c in 0..3 {
                    rgba[i + c] = (acc[c] / cov) as u8;
                }
                rgba[i + 3] = (cov / 16.0 * 255.0) as u8;
            }
        }
    }
    rgba
}

/// One RT_ICON image: a 32-bit DIB (height doubled for the AND mask, rows bottom-up, BGRA).
fn dib(n: u32) -> Vec<u8> {
    let rgba = draw(n);
    let mask_row = ((n + 31) / 32 * 4) as usize;
    let mut d = Vec::new();
    for v in [40u32, n, n * 2] {
        d.extend(v.to_le_bytes());
    }
    d.extend(1u16.to_le_bytes());
    d.extend(32u16.to_le_bytes());
    for v in [0u32, n * n * 4 + (mask_row * n as usize) as u32, 0, 0, 0, 0] {
        d.extend(v.to_le_bytes());
    }
    for y in (0..n).rev() {
        for x in 0..n {
            let i = ((y * n + x) * 4) as usize;
            d.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    d.extend(std::iter::repeat_n(0u8, mask_row * n as usize));
    d
}

/// A .res file: RT_ICON entries 1..n plus RT_GROUP_ICON 1 that lists them.
fn icon_res(sizes: &[u32]) -> Vec<u8> {
    fn entry(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        out.extend([0xFF, 0xFF]);
        out.extend(kind.to_le_bytes());
        out.extend([0xFF, 0xFF]);
        out.extend(id.to_le_bytes());
        out.extend(0u32.to_le_bytes()); // data version
        out.extend(flags.to_le_bytes());
        out.extend(0x0409u16.to_le_bytes()); // English (US)
        out.extend(0u32.to_le_bytes()); // version
        out.extend(0u32.to_le_bytes()); // characteristics
        out.extend(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let mut out = vec![0u8, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    out.extend([0u8; 16]);
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes());
    group.extend((sizes.len() as u16).to_le_bytes());
    for (k, &n) in sizes.iter().enumerate() {
        let img = dib(n);
        let id = k as u16 + 1;
        entry(&mut out, 3, id, 0x1010, &img);
        let b = if n >= 256 { 0 } else { n as u8 };
        group.extend([b, b, 0, 0]);
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((img.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    entry(&mut out, 14, 1, 0x1030, &group);
    out
}
