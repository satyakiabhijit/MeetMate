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

fn main() -> eframe::Result<()> {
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
