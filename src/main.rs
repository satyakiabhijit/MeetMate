#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod brain;
mod config;
mod platform;
mod stt;
mod ui;

use eframe::egui;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use crate::config::{AppConfig, HotkeyAction};
use crate::ui::overlay::OverlayApp;

fn wait_for_previous_process_if_updating() {
    #[cfg(windows)]
    {
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--after-update-pid"
                && let Some(pid_str) = args.next()
                && let Ok(pid) = pid_str.parse::<u32>()
            {
                use windows::Win32::Foundation::CloseHandle;
                use windows::Win32::System::Threading::{
                    OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
                };
                // SAFETY: `pid` is the previous MeetMate process that spawned us; wait up to 5s for exit.
                if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                    let _ = unsafe { WaitForSingleObject(handle, 5_000) };
                    let _ = unsafe { CloseHandle(handle) };
                }
                break;
            }
        }
    }
}

fn cleanup_stale_update_files() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Some(name) = exe.file_name().and_then(|n| n.to_str())
    {
        let _ = std::fs::remove_file(dir.join(format!("{name}.old")));
        let _ = std::fs::remove_file(dir.join(format!("{name}.new")));
    }
}

fn main() -> eframe::Result<()> {
    wait_for_previous_process_if_updating();
    cleanup_stale_update_files();
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("meetmate-tokio")
        .build()
        .expect("Failed to initialize Tokio runtime");

    let tokio_handle = tokio_rt.handle().clone();
    let config = AppConfig::load();
    let (hotkey_tx, hotkey_rx) = mpsc::channel::<HotkeyAction>(32);

    let app_icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/meetmate-256.png"))
        .ok();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("MeetMate")
        .with_inner_size([config.default_width, config.default_height])
        .with_min_inner_size([360.0, 240.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(true)
        .with_taskbar(config.show_in_taskbar)
        .with_window_level(egui::WindowLevel::AlwaysOnTop);
    if let Some(icon) = app_icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "MeetMate",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(OverlayApp::new(
                cc,
                config,
                tokio_handle,
                hotkey_tx,
                hotkey_rx,
            )))
        }),
    )
}
