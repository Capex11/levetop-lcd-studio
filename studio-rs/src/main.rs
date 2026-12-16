#![windows_subsystem = "windows"]
mod compiler;
mod decor;
mod device;
mod flash;
mod hid;
mod project;
mod render;
mod rescue;
mod stats;
mod tray;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--preview") {
        // --preview design.json out_dir: render every page as PNG
        let p = project::Project::from_json(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
        let g = render::make_glyphs(&p, None);
        for (i, page) in p.pages.iter().enumerate() {
            let t0 = std::time::Instant::now();
            let bg = render::page_background(page, &g, None);
            let pv = render::preview(page, &bg, &g, &render::sample_stats());
            let s = render::straight(&pv);
            image::save_buffer(std::path::Path::new(&args[3]).join(format!("page{i}.png")), &s, 480, 480, image::ExtendedColorType::Rgba8).unwrap();
            println!("page {i} {:?}", t0.elapsed());
        }
        return;
    }
    if args.get(1).map(|s| s.as_str()) == Some("--selftest") {
        selftest(&args[2..]);
        return;
    }
    if !single_instance() {
        return;
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("LCD Studio")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([980.0, 640.0])
            .with_icon(ui::icon()),
        ..Default::default()
    };
    let _ = eframe::run_native("LCD Studio", options, Box::new(|cc| Ok(Box::new(ui::StudioApp::new(cc)))));
}

/// One window at a time: a second start just shows a note.
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let name = hid::wide("Local\\LCDStudio.App");
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if !h.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let t = hid::wide("LCD Studio is already open.");
        let c = hid::wide("LCD Studio");
        unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), MB_OK | MB_ICONINFORMATION) };
        return false;
    }
    true
}

/// Offline checks: compile every template against a backup, write previews.
fn selftest(a: &[String]) {
    let fac = std::fs::read(&a[0]).expect("backup");
    if a.len() == 4 {
        // --selftest backup project.json out.bin: compile one design
        let p = project::Project::from_json(&std::fs::read_to_string(&a[2]).unwrap()).unwrap();
        let dir = std::path::Path::new(&a[2]).parent().map(|d| d.to_path_buf());
        let c = compiler::compile(&p, &fac, dir.as_deref()).unwrap();
        std::fs::write(&a[3], &c.image).unwrap();
        std::fs::write(format!("{}.json", a[3]), serde_json::to_string_pretty(&c.map).unwrap()).unwrap();
        return;
    }
    let out = std::path::Path::new(&a[1]);
    let mut log = String::new();
    for t in project::TEMPLATES {
        let p = project::Project::from_json(t.json).unwrap();
        let t0 = std::time::Instant::now();
        match compiler::compile(&p, &fac, None) {
            Ok(c) => {
                log += &format!("{} ok size {:#x} vars {} glyphs {} in {:?}\n", t.id, c.map.size, c.map.var_count, c.map.glyphs, t0.elapsed());
                let g = render::make_glyphs(&p, None);
                for (i, page) in p.pages.iter().enumerate() {
                    let bg = render::page_background(page, &g, None);
                    let pv = render::preview(page, &bg, &g, &render::sample_stats());
                    let s = render::straight(&pv);
                    image::save_buffer(out.join(format!("{}_{}.png", t.id, i)), &s, 480, 480, image::ExtendedColorType::Rgba8).unwrap();
                }
            }
            Err(e) => log += &format!("{} FAIL {e}\n", t.id),
        }
    }
    std::fs::write(out.join("selftest.txt"), log).unwrap();
}
