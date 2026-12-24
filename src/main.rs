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
        .thread_name("copilot-tokio")
        .build()
        .expect("Failed to initialize Tokio runtime");

    let tokio_handle = tokio_rt.handle().clone();
    let config = AppConfig::default();
    let (hotkey_tx, hotkey_rx) = mpsc::channel::<HotkeyAction>(32);

    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("Meeting Copilot")
            .with_inner_size([config.default_width, config.default_height])
            .with_min_inner_size([360.0, 240.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(true)
            .with_window_level(egui::WindowLevel::AlwaysOnTop),
        ..Default::default()
    };

    eframe::run_native(
        "Meeting Copilot",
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
