// SPDX-License-Identifier: GPL-3.0-or-later
// Repix — pixel downscaler with CPU background removal. Copyright (C) 2026 Repix.
// This program is free software under the GNU GPL v3 or later; see LICENSE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chrome;
mod cli;
mod clipboard;
mod icons;
mod processor;
mod quantize;

use eframe::egui;

fn load_window_icon() -> Option<egui::IconData> {
    let png = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(cli::run(&args));
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([560.0, 640.0])
        .with_min_inner_size([420.0, 480.0])
        .with_drag_and_drop(true)
        .with_title("Repix");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Repix",
        options,
        Box::new(|cc| Ok(Box::new(app::RepixApp::new(cc)))),
    )
}
