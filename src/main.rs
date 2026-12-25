#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() -> eframe::Result {
    // Both keep a margin around the picture: Mac icons by convention, and title bars
    // on Linux scale the icon to their full height.
    let icon: &[u8] = if cfg!(target_os = "macos") { include_bytes!("../assets/logo-mac.png") } else { include_bytes!("../assets/logo-window.png") };
    let icon = eframe::icon_data::from_png_bytes(icon).expect("the icon is part of the program");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1360.0, 860.0]).with_min_inner_size([980.0, 620.0]).with_title("justCNC").with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("justCNC", options, Box::new(|cc| {
        let mut app = justcnc::app::App::new(cc);
        // An STL or project file can be given on the command line.
        if let Some(f) = std::env::args_os().nth(1).map(std::path::PathBuf::from) {
            if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("stl")) { app.load_model(&f) } else { app.open(&f) }
        }
        Ok(Box::new(app))
    }))
}
