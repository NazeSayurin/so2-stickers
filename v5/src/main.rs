#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod engine;
#[cfg(windows)] mod win;
#[cfg(windows)] mod capture;
#[cfg(windows)] mod ui;
#[cfg(windows)] fn main()->eframe::Result<()> {
    use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    let _=unsafe{SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)};
    let opts=eframe::NativeOptions{viewport:eframe::egui::ViewportBuilder::default().with_inner_size([1260.,820.]).with_min_inner_size([850.,620.]),..Default::default()};
    eframe::run_native("Sticker PC V5 Native",opts,Box::new(|cc|Ok(Box::new(ui::App::new(cc)))))
}
#[cfg(not(windows))] fn main(){eprintln!("Windows only; run cargo test for the pure engine.");}
