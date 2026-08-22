// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

use eframe::egui;
use image::RgbaImage;

use crate::clipboard;
use crate::icons::{self, Icon};
use crate::processor::{self, Job, JobResult, ProcSettings};

const RESOLUTIONS: [u32; 5] = [16, 32, 64, 128, 256];

#[derive(serde::Serialize, serde::Deserialize)]
struct Settings {
    target_size: u32,
    remove_bg: bool,
    threshold: f32,
    export_dir: PathBuf,
    #[serde(default)]
    limit_colors: bool,
    #[serde(default = "default_color_count")]
    color_count: u32,
    #[serde(default)]
    dither: bool,
    #[serde(default = "default_true")]
    show_grid: bool,
    #[serde(default = "default_fill_tolerance")]
    fill_tolerance: u32,
}

fn default_color_count() -> u32 {
    16
}

fn default_fill_tolerance() -> u32 {
    12
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_size: 64,
            remove_bg: true,
            threshold: 0.5,
            export_dir: default_export_dir(),
            limit_colors: false,
            color_count: default_color_count(),
            dither: false,
            show_grid: true,
            fill_tolerance: default_fill_tolerance(),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tool {
    Draw,
    Erase,
    Fill,
    Pick,
    Select,
}

fn default_export_dir() -> PathBuf {
    dirs_pictures().unwrap_or_else(|| PathBuf::from("."))
}

fn dirs_pictures() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Pictures"))
}

/// Where the current image came from — drives output file naming.
enum Source {
    File(String),
    Clipboard,
}

pub struct RepixApp {
    settings: Settings,
    source: Option<Source>,
    result: Option<RgbaImage>,
    preview: Option<egui::TextureHandle>,
    processing: bool,
    status: String,
    job_tx: Sender<Job>,
    result_rx: Receiver<JobResult>,
    // --- pixel editor state ---
    tool: Tool,
    draw_color: egui::Color32,
    /// Inclusive pixel-space selection: [min_x, min_y, max_x, max_y].
    selection: Option<[u32; 4]>,
    sel_anchor: Option<(u32, u32)>,
    undo_stack: Vec<RgbaImage>,
    edited: bool,
    warn_discarded: bool,
    last_paint: Option<(i32, i32)>,
    swatches: Vec<egui::Color32>,
    paste_was_down: bool,
    /// User-chosen output base name; empty = auto from source.
    custom_name: String,
    // --- canvas view ---
    /// 1.0 = the sprite fits the preview square; higher zooms in.
    zoom: f32,
    /// Offset of the zoomed view from the centered fit, in points.
    pan: egui::Vec2,
    /// True while the middle button is dragging the view.
    panning: bool,
}

impl RepixApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = cc
            .storage
            .and_then(|s| eframe::get_value::<Settings>(s, eframe::APP_KEY))
            .unwrap_or_default();

        let (job_tx, job_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || processor::worker_loop(job_rx, result_tx, ctx));

        // The canvas colors below are hand-picked dark grays, so pin the theme
        // instead of following the system — and paint the window frame in the
        // same gray, which only works once the theme is known.
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let style = cc.egui_ctx.style();
        crate::chrome::tint_titlebar(
            cc,
            style.visuals.panel_fill,
            style.visuals.strong_text_color(),
        );

        Self {
            settings,
            source: None,
            result: None,
            preview: None,
            processing: false,
            status: "Drop an image or press Ctrl+V".into(),
            job_tx,
            result_rx,
            tool: Tool::Draw,
            draw_color: egui::Color32::WHITE,
            selection: None,
            sel_anchor: None,
            undo_stack: Vec::new(),
            edited: false,
            warn_discarded: false,
            last_paint: None,
            swatches: Vec::new(),
            paste_was_down: false,
            custom_name: String::new(),
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            panning: false,
        }
    }

    /// Back to the centered fit — a new image invalidates any zoomed view.
    fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = egui::Vec2::ZERO;
    }

    fn proc_settings(&self) -> ProcSettings {
        ProcSettings {
            target_size: self.settings.target_size,
            remove_bg: self.settings.remove_bg,
            threshold: self.settings.threshold,
            limit_colors: self.settings.limit_colors,
            color_count: self.settings.color_count,
            dither: self.settings.dither,
            flood: true,
            bg_color: None,
            bg_tolerance: processor::DEFAULT_BG_TOLERANCE,
            bg_uniformity: processor::DEFAULT_BG_UNIFORMITY,
        }
    }

    fn submit_image(&mut self, img: RgbaImage, source: Source) {
        self.source = Some(source);
        self.custom_name.clear();
        self.reset_view();
        self.processing = true;
        self.warn_discarded = self.edited;
        self.status = "Processing...".into();
        let _ = self.job_tx.send(Job::NewImage {
            img,
            settings: self.proc_settings(),
        });
    }

    fn retune(&mut self) {
        if self.source.is_some() {
            self.processing = true;
            self.warn_discarded = self.edited;
            self.status = "Processing...".into();
            let _ = self.job_tx.send(Job::Retune {
                settings: self.proc_settings(),
            });
        }
    }

    fn load_file(&mut self, path: &std::path::Path) {
        match image::open(path) {
            Ok(img) => {
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image".into());
                self.submit_image(img.to_rgba8(), Source::File(stem));
            }
            Err(e) => self.status = format!("Failed to open image: {e}"),
        }
    }

    fn paste_from_clipboard(&mut self) {
        match clipboard::get_clipboard_image() {
            Ok(img) => self.submit_image(img, Source::Clipboard),
            Err(e) => self.status = e,
        }
    }

    fn poll_results(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.result_rx.try_recv() {
            self.processing = false;
            match res {
                JobResult::Done { final_img } => {
                    self.result = Some(final_img);
                    self.refresh_texture(ctx);
                    self.refresh_swatches();
                    self.undo_stack.clear();
                    self.edited = false;
                    self.selection = None;
                    self.sel_anchor = None;
                    self.last_paint = None;
                    self.status = format!(
                        "Ready — {0}x{0}. Press Save to export.",
                        self.settings.target_size
                    );
                    if self.warn_discarded {
                        self.status = format!(
                            "Reprocessed — your manual edits were discarded. {}",
                            self.status
                        );
                        self.warn_discarded = false;
                    }
                }
                JobResult::Error(e) => {
                    self.status = e;
                }
            }
        }
    }

    fn refresh_texture(&mut self, ctx: &egui::Context) {
        let Some(img) = self.result.as_ref() else { return };
        let size = [img.width() as usize, img.height() as usize];
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, img);
        match self.preview.as_mut() {
            Some(tex) => tex.set(pixels, egui::TextureOptions::NEAREST),
            None => {
                self.preview =
                    Some(ctx.load_texture("preview", pixels, egui::TextureOptions::NEAREST))
            }
        }
    }

    /// Up to 14 most frequent opaque colors of the current result.
    fn refresh_swatches(&mut self) {
        self.swatches.clear();
        let Some(img) = self.result.as_ref() else { return };
        let mut counts: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
        for px in img.pixels() {
            if px.0[3] == 255 {
                *counts.entry([px.0[0], px.0[1], px.0[2]]).or_default() += 1;
            }
        }
        let mut sorted: Vec<_> = counts.into_iter().collect();
        sorted.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        self.swatches = sorted
            .into_iter()
            .take(14)
            .map(|(c, _)| egui::Color32::from_rgb(c[0], c[1], c[2]))
            .collect();
    }

    fn push_undo(&mut self) {
        if let Some(img) = self.result.as_ref() {
            if self.undo_stack.len() >= 64 {
                self.undo_stack.remove(0);
            }
            self.undo_stack.push(img.clone());
        }
    }

    fn undo(&mut self, ctx: &egui::Context) {
        if let Some(prev) = self.undo_stack.pop() {
            self.result = Some(prev);
            self.refresh_texture(ctx);
            self.refresh_swatches();
            self.edited = !self.undo_stack.is_empty();
            self.status = "Undo".into();
        }
    }

    fn paint_px(&mut self, x: i32, y: i32) {
        let sel = self.selection;
        let tool = self.tool;
        let color = self.draw_color;
        let Some(img) = self.result.as_mut() else { return };
        if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
            return;
        }
        let (x, y) = (x as u32, y as u32);
        if let Some([x0, y0, x1, y1]) = sel {
            if x < x0 || x > x1 || y < y0 || y > y1 {
                return;
            }
        }
        let px = img.get_pixel_mut(x, y);
        match tool {
            Tool::Draw => px.0 = [color.r(), color.g(), color.b(), 255],
            Tool::Erase => px.0 = [0, 0, 0, 0],
            _ => {}
        }
        self.edited = true;
    }

    /// Bucket fill. Recolors the clicked color area with the current draw
    /// color: connected pixels only, or every matching pixel when `global`.
    /// Pixels match within the tolerance setting; transparency is its own
    /// "color", so filling the background never bleeds into the object.
    fn fill(&mut self, x: i32, y: i32, global: bool) -> bool {
        let Some(img) = self.result.as_ref() else { return false };
        let (w, h) = img.dimensions();
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return false;
        }
        let (sx, sy) = (x as u32, y as u32);

        // An active selection constrains the fill just like the brush.
        let [bx0, by0, bx1, by1] = self
            .selection
            .unwrap_or([0, 0, w.saturating_sub(1), h.saturating_sub(1)]);
        if sx < bx0 || sx > bx1 || sy < by0 || sy > by1 {
            return false;
        }

        let seed = *img.get_pixel(sx, sy);
        let c = self.draw_color;
        let new = image::Rgba([c.r(), c.g(), c.b(), 255]);
        if seed == new {
            return false;
        }

        // Tolerance is a percentage of the maximum RGB distance.
        let tol = self.settings.fill_tolerance as f32 / 100.0 * 441.673;
        let matches = move |p: &image::Rgba<u8>| -> bool {
            if (p.0[3] == 0) != (seed.0[3] == 0) {
                return false;
            }
            if seed.0[3] == 0 {
                return true;
            }
            let dr = p.0[0] as f32 - seed.0[0] as f32;
            let dg = p.0[1] as f32 - seed.0[1] as f32;
            let db = p.0[2] as f32 - seed.0[2] as f32;
            (dr * dr + dg * dg + db * db).sqrt() <= tol
        };

        self.push_undo();
        let Some(img) = self.result.as_mut() else { return false };

        if global {
            for y in by0..=by1 {
                for x in bx0..=bx1 {
                    if matches(img.get_pixel(x, y)) {
                        img.put_pixel(x, y, new);
                    }
                }
            }
        } else {
            let wi = w as usize;
            let mut seen = vec![false; wi * h as usize];
            let mut queue = std::collections::VecDeque::new();
            seen[sy as usize * wi + sx as usize] = true;
            queue.push_back((sx, sy));
            while let Some((cx, cy)) = queue.pop_front() {
                if !matches(img.get_pixel(cx, cy)) {
                    continue;
                }
                img.put_pixel(cx, cy, new);
                let mut visit = |nx: u32, ny: u32| {
                    let idx = ny as usize * wi + nx as usize;
                    if !seen[idx] {
                        seen[idx] = true;
                        queue.push_back((nx, ny));
                    }
                };
                if cx > bx0 {
                    visit(cx - 1, cy);
                }
                if cx < bx1 {
                    visit(cx + 1, cy);
                }
                if cy > by0 {
                    visit(cx, cy - 1);
                }
                if cy < by1 {
                    visit(cx, cy + 1);
                }
            }
        }

        self.edited = true;
        true
    }

    /// Paints a continuous stroke segment so fast mouse moves leave no gaps.
    fn paint_line(&mut self, from: (i32, i32), to: (i32, i32)) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs()).max(1);
        for i in 0..=steps {
            let x = from.0 + dx * i / steps;
            let y = from.1 + dy * i / steps;
            self.paint_px(x, y);
        }
    }

    fn erase_selection(&mut self, ctx: &egui::Context) {
        let Some([x0, y0, x1, y1]) = self.selection else { return };
        self.push_undo();
        if let Some(img) = self.result.as_mut() {
            for y in y0..=y1.min(img.height() - 1) {
                for x in x0..=x1.min(img.width() - 1) {
                    img.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
                }
            }
        }
        self.edited = true;
        self.refresh_texture(ctx);
        self.refresh_swatches();
        self.status = "Selection erased".into();
    }

    /// The typed-in base name, cleaned of characters Windows forbids in
    /// file names. Empty input (or nothing valid left) means auto-naming.
    fn sanitized_custom_name(&self) -> Option<String> {
        let t = self.custom_name.trim();
        if t.is_empty() {
            return None;
        }
        let t = if t.to_ascii_lowercase().ends_with(".png") {
            &t[..t.len() - 4]
        } else {
            t
        };
        let cleaned: String = t
            .chars()
            .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
            .collect();
        let cleaned = cleaned.trim().trim_end_matches('.').trim();
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned.to_string())
        }
    }

    fn output_path(&self) -> PathBuf {
        let base = if let Some(name) = self.sanitized_custom_name() {
            name
        } else {
            let res = self.settings.target_size;
            match &self.source {
                Some(Source::File(stem)) => format!("{stem}_{res}x{res}"),
                _ => format!(
                    "clipboard_{}_{res}x{res}",
                    chrono::Local::now().format("%Y%m%d_%H%M%S")
                ),
            }
        };
        let dir = &self.settings.export_dir;
        let mut path = dir.join(format!("{base}.png"));
        let mut i = 1;
        while path.exists() {
            path = dir.join(format!("{base}_{i}.png"));
            i += 1;
        }
        path
    }

    fn save(&mut self) {
        let Some(img) = self.result.as_ref() else {
            self.status = "Nothing to save yet".into();
            return;
        };
        if !self.settings.export_dir.exists() {
            if let Err(e) = std::fs::create_dir_all(&self.settings.export_dir) {
                self.status = format!("Cannot create export folder: {e}");
                return;
            }
        }
        let path = self.output_path();
        match img.save(&path) {
            Ok(()) => self.status = format!("Saved: {}", path.display()),
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        // Drag-and-drop anywhere in the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(path) = dropped.first() {
            self.load_file(path);
        }

        // Ctrl+V — image paste. egui-winit swallows the V key event to turn
        // it into a text Paste (which never fires for images), so the key
        // press is invisible to egui input. Poll the keyboard directly
        // instead, but only while our window has focus.
        let focused = ctx.input(|i| i.focused);
        let paste_down = focused && ctrl_v_down();
        if paste_down && !self.paste_was_down {
            self.paste_from_clipboard();
        }
        self.paste_was_down = paste_down;

        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
            self.undo(ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
        {
            if self.selection.is_some() {
                self.erase_selection(ctx);
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.selection = None;
            self.sel_anchor = None;
        }
    }

    fn ui_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let enabled = self.result.is_some();
            ui.add_enabled_ui(enabled, |ui| {
                tool_button(ui, &mut self.tool, Tool::Draw, Icon::Pencil, "Draw");
                tool_button(ui, &mut self.tool, Tool::Erase, Icon::Eraser, "Erase");
                tool_button(ui, &mut self.tool, Tool::Fill, Icon::Bucket, "Fill");
                tool_button(ui, &mut self.tool, Tool::Pick, Icon::Dropper, "Pick");
                tool_button(ui, &mut self.tool, Tool::Select, Icon::Marquee, "Select");
                if self.tool == Tool::Fill {
                    ui.label("Tol:")
                        .on_hover_text("How similar a neighboring color must be to get filled");
                    ui.add(
                        egui::Slider::new(&mut self.settings.fill_tolerance, 0..=100)
                            .suffix("%"),
                    );
                }
                ui.separator();
                ui.color_edit_button_srgba(&mut self.draw_color);

                let sw: Vec<egui::Color32> = self.swatches.clone();
                for c in sw {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(16.0, 16.0),
                        egui::Sense::click(),
                    );
                    ui.painter().rect_filled(rect, 2.0, c);
                    if resp.hovered() || self.draw_color == c {
                        ui.painter().rect_stroke(
                            rect,
                            2.0,
                            egui::Stroke::new(1.5_f32, ui.visuals().strong_text_color()),
                            egui::StrokeKind::Outside,
                        );
                    }
                    if resp.clicked() {
                        self.draw_color = c;
                        if self.tool == Tool::Pick || self.tool == Tool::Select {
                            self.tool = Tool::Draw;
                        }
                    }
                }

                ui.separator();
                if ui
                    .add_enabled(!self.undo_stack.is_empty(), egui::Button::new("↺ Undo"))
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    self.undo(&ctx);
                }
                ui.checkbox(&mut self.settings.show_grid, "Grid");
            });
        });
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label("Resolution:");
            for res in RESOLUTIONS {
                let label = format!("{res}x{res}");
                if ui
                    .radio_value(&mut self.settings.target_size, res, label)
                    .changed()
                {
                    changed = true;
                }
            }
        });

        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut self.settings.remove_bg, "Remove background")
                .changed()
            {
                changed = true;
            }
            ui.add_enabled_ui(self.settings.remove_bg, |ui| {
                ui.label("Threshold:");
                let slider = ui.add(
                    egui::Slider::new(&mut self.settings.threshold, 0.0..=1.0)
                        .fixed_decimals(2),
                );
                if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                    changed = true;
                }
            });
        });

        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut self.settings.limit_colors, "Limit colors")
                .changed()
            {
                changed = true;
            }
            ui.add_enabled_ui(self.settings.limit_colors, |ui| {
                ui.label("Colors:");
                let slider = ui.add(
                    egui::Slider::new(&mut self.settings.color_count, 2..=64)
                        .logarithmic(true),
                );
                if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                    changed = true;
                }
                if ui
                    .checkbox(&mut self.settings.dither, "Dither")
                    .changed()
                {
                    changed = true;
                }
            });
        });

        ui.horizontal(|ui| {
            ui.label("Export folder:");
            let dir_text = self.settings.export_dir.display().to_string();
            ui.add(
                egui::Label::new(egui::RichText::new(dir_text).monospace())
                    .truncate(),
            );
            if ui.button("Browse...").clicked() {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&self.settings.export_dir)
                    .pick_folder()
                {
                    self.settings.export_dir = dir;
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("File name:");
            ui.add(
                egui::TextEdit::singleline(&mut self.custom_name)
                    .hint_text("auto")
                    .desired_width(140.0),
            );
            if self.result.is_some() {
                let path_text = format!("→ {}", self.output_path().display());
                ui.add(
                    egui::Label::new(egui::RichText::new(path_text).monospace().weak())
                        .truncate(),
                );
            }
        });

        if changed {
            self.retune();
        }
    }

    fn ui_preview(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let side = avail.x.min(avail.y - 8.0).max(64.0);
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(avail.x, side),
            egui::Sense::click_and_drag(),
        );
        // `fit` is the sprite at 100%: a square centered in the preview area.
        // Zoom and pan move away from it, so `view` is where the sprite
        // actually lands this frame — everything else derives from it.
        let fit = egui::Rect::from_center_size(rect.center(), egui::vec2(side, side));
        self.handle_view_input(ui, &response, rect, fit);
        let view =
            egui::Rect::from_center_size(fit.center() + self.pan, fit.size() * self.zoom);
        // Once zoomed the sprite reaches past the preview area, so paint it
        // through a painter clipped to that area instead of the whole panel.
        let painter = ui.painter_at(rect);

        // One sprite pixel on screen — the unit the checkerboard and the grid
        // both measure themselves in.
        let pixel = self
            .result
            .as_ref()
            .map(|r| view.width() / r.width() as f32)
            .unwrap_or(0.0);
        // With no sprite there is no grid to follow, so keep the roomier
        // default squares of the empty canvas.
        let checker = if pixel > 0.0 {
            checker_cell(pixel)
        } else {
            EMPTY_CHECKER
        };
        paint_checkerboard(&painter, view, rect, checker);

        if let Some(tex) = &self.preview {
            painter.image(
                tex.id(),
                view,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.text(
                fit.center(),
                egui::Align2::CENTER_CENTER,
                "Drop image here
or press Ctrl+V",
                egui::FontId::proportional(18.0),
                ui.visuals().weak_text_color(),
            );
        }

        let img_size = self.result.as_ref().map(|r| r.dimensions());
        if let Some((iw, ih)) = img_size {
            let cell = pixel;

            // Pixel grid (only when cells are big enough to matter).
            if self.settings.show_grid && cell >= 5.0 {
                let stroke =
                    egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(128, 128, 128, 40));
                for i in 1..iw {
                    let x = view.min.x + i as f32 * cell;
                    painter
                        .line_segment([egui::pos2(x, view.min.y), egui::pos2(x, view.max.y)], stroke);
                }
                for i in 1..ih {
                    let y = view.min.y + i as f32 * cell;
                    painter
                        .line_segment([egui::pos2(view.min.x, y), egui::pos2(view.max.x, y)], stroke);
                }
            }

            self.handle_canvas_input(ui, &response, view, iw, ih);

            // Selection overlay (committed or in progress).
            if let Some([x0, y0, x1, y1]) = self.selection {
                let sel_rect = egui::Rect::from_min_max(
                    egui::pos2(view.min.x + x0 as f32 * cell, view.min.y + y0 as f32 * cell),
                    egui::pos2(
                        view.min.x + (x1 + 1) as f32 * cell,
                        view.min.y + (y1 + 1) as f32 * cell,
                    ),
                );
                painter.rect_stroke(
                    sel_rect,
                    0.0,
                    egui::Stroke::new(2.0_f32, egui::Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
                painter.rect_stroke(
                    sel_rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                    egui::StrokeKind::Outside,
                );
            }

            // Tool cursor hint.
            if response.hovered() {
                let cursor = if self.panning {
                    egui::CursorIcon::Grabbing
                } else {
                    match self.tool {
                        Tool::Draw | Tool::Erase | Tool::Fill => egui::CursorIcon::Crosshair,
                        Tool::Pick => egui::CursorIcon::PointingHand,
                        Tool::Select => egui::CursorIcon::Cell,
                    }
                };
                ui.ctx().set_cursor_icon(cursor);
            }
        }

        // Zoom read-out: only worth the pixels when the view is not the fit.
        if self.zoom > 1.001 {
            painter.text(
                rect.left_top() + egui::vec2(6.0, 4.0),
                egui::Align2::LEFT_TOP,
                format!("{:.0}%", self.zoom * 100.0),
                egui::FontId::proportional(12.0),
                ui.visuals().weak_text_color(),
            );
        }

        if self.processing {
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(96));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Processing...",
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
    }

    /// Mouse wheel zooms toward the cursor, the middle button drags the view.
    /// Both are view-only: no tool ever sees them.
    fn handle_view_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: egui::Rect,
        fit: egui::Rect,
    ) {
        const MIN_ZOOM: f32 = 1.0;
        const MAX_ZOOM: f32 = 32.0;
        /// How far past its own edge the sprite may be dragged.
        const OVERSCROLL: f32 = 0.25;

        if self.result.is_none() {
            self.reset_view();
            self.panning = false;
            return;
        }

        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if response.hovered() && scroll != 0.0 {
            let old = self.zoom;
            let new = (old * (scroll * 0.0025).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
            if new != old {
                // Keep whatever pixel is under the cursor pinned to the cursor.
                let anchor = response.hover_pos().unwrap_or(rect.center());
                let center = fit.center() + self.pan;
                self.pan += (anchor - center) * (1.0 - new / old);
                self.zoom = new;
            }
        }

        self.panning = response.dragged_by(egui::PointerButton::Middle);
        if self.panning {
            self.pan += response.drag_delta();
        }

        if self.zoom <= MIN_ZOOM {
            // At the fit there is nothing to pan to, so snap back to centered.
            self.pan = egui::Vec2::ZERO;
        } else {
            let viewed = fit.size() * self.zoom;
            let limit = egui::vec2(
                ((viewed.x - rect.width()) * 0.5).max(0.0) + rect.width() * OVERSCROLL,
                ((viewed.y - rect.height()) * 0.5).max(0.0) + rect.height() * OVERSCROLL,
            );
            self.pan.x = self.pan.x.clamp(-limit.x, limit.x);
            self.pan.y = self.pan.y.clamp(-limit.y, limit.y);
        }
    }
}

impl RepixApp {
    fn handle_canvas_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        view: egui::Rect,
        iw: u32,
        ih: u32,
    ) {
        // The middle button belongs to the view, never to a tool.
        if self.panning {
            self.last_paint = None;
            self.sel_anchor = None;
            return;
        }

        let pos_to_px = |pos: egui::Pos2| -> (i32, i32) {
            let x = ((pos.x - view.min.x) / view.width() * iw as f32).floor() as i32;
            let y = ((pos.y - view.min.y) / view.height() * ih as f32).floor() as i32;
            (x, y)
        };
        let clamp_px = |(x, y): (i32, i32)| -> (u32, u32) {
            (
                x.clamp(0, iw as i32 - 1) as u32,
                y.clamp(0, ih as i32 - 1) as u32,
            )
        };
        // Right mouse button always picks the color under the cursor —
        // any tool, press or drag — and never switches tools or paints.
        if ui.input(|i| i.pointer.button_down(egui::PointerButton::Secondary)) {
            if let Some(hover) = response.hover_pos().filter(|p| view.contains(*p)) {
                let (x, y) = clamp_px(pos_to_px(hover));
                if let Some(img) = self.result.as_ref() {
                    let p = img.get_pixel(x, y);
                    if p.0[3] > 0 {
                        self.draw_color = egui::Color32::from_rgb(p.0[0], p.0[1], p.0[2]);
                        self.status =
                            format!("Picked #{:02X}{:02X}{:02X}", p.0[0], p.0[1], p.0[2]);
                    }
                }
            }
            return;
        }

        let Some(pos) = response.interact_pointer_pos() else {
            if response.drag_stopped() {
                self.last_paint = None;
                self.sel_anchor = None;
            }
            return;
        };
        let started = response.drag_started_by(egui::PointerButton::Primary) || response.clicked();
        let dragged = response.dragged_by(egui::PointerButton::Primary);
        let stopped = response.drag_stopped_by(egui::PointerButton::Primary);
        // Zoomed out of the sprite there is empty canvas around it; a stroke
        // must begin on the sprite itself, though it may wander off while held.
        if started && !view.contains(pos) {
            self.sel_anchor = None;
            return;
        }
        let px = pos_to_px(pos);

        match self.tool {
            Tool::Draw | Tool::Erase => {
                if started {
                    self.push_undo();
                    self.paint_px(px.0, px.1);
                    self.last_paint = Some(px);
                } else if dragged {
                    let from = self.last_paint.unwrap_or(px);
                    self.paint_line(from, px);
                    self.last_paint = Some(px);
                }
                if stopped {
                    self.last_paint = None;
                    self.refresh_swatches();
                }
                let ctx = ui.ctx().clone();
                self.refresh_texture(&ctx);
            }
            Tool::Fill => {
                if started {
                    let global = ui.input(|i| i.modifiers.command);
                    let (fx, fy) = clamp_px(px);
                    if self.fill(fx as i32, fy as i32, global) {
                        let ctx = ui.ctx().clone();
                        self.refresh_texture(&ctx);
                        self.refresh_swatches();
                        self.status = if global {
                            "Filled every matching pixel (Ctrl+click)".into()
                        } else {
                            "Filled connected area — Ctrl+click fills all matching pixels".into()
                        };
                    }
                }
            }
            Tool::Pick => {
                if started {
                    let (x, y) = clamp_px(px);
                    if let Some(img) = self.result.as_ref() {
                        let p = img.get_pixel(x, y);
                        if p.0[3] > 0 {
                            self.draw_color = egui::Color32::from_rgb(p.0[0], p.0[1], p.0[2]);
                            self.tool = Tool::Draw;
                            self.status = format!(
                                "Picked #{:02X}{:02X}{:02X} — Draw tool active",
                                p.0[0], p.0[1], p.0[2]
                            );
                        }
                    }
                }
            }
            Tool::Select => {
                if response.drag_started_by(egui::PointerButton::Primary) {
                    self.sel_anchor = Some(clamp_px(px));
                    self.selection = None;
                }
                if let Some((ax, ay)) = self.sel_anchor {
                    let (cx, cy) = clamp_px(px);
                    self.selection = Some([
                        ax.min(cx),
                        ay.min(cy),
                        ax.max(cx),
                        ay.max(cy),
                    ]);
                }
                if stopped {
                    self.sel_anchor = None;
                    if let Some([x0, y0, x1, y1]) = self.selection {
                        self.status = format!(
                            "Selected {}x{} px — Del to erase, Esc to deselect",
                            x1 - x0 + 1,
                            y1 - y0 + 1
                        );
                    }
                } else if response.clicked() {
                    // Plain click clears the selection.
                    self.selection = None;
                }
            }
        }
    }
}

#[cfg(windows)]
fn ctrl_v_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
    const VK_V: i32 = 0x56;
    unsafe {
        (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000 != 0)
            && (GetAsyncKeyState(VK_V) as u16 & 0x8000 != 0)
    }
}

#[cfg(not(windows))]
fn ctrl_v_down() -> bool {
    false
}

/// A `selectable_value` that leads with a vector icon instead of a glyph —
/// egui has no built-in for that, and the emoji it used to draw were three
/// near-identical squares.
fn tool_button(
    ui: &mut egui::Ui,
    current: &mut Tool,
    tool: Tool,
    icon: Icon,
    label: &str,
) -> egui::Response {
    const ICON_SIDE: f32 = 18.0;
    const ICON_GAP: f32 = 6.0;

    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, egui::Color32::PLACEHOLDER);
    let padding = ui.spacing().button_padding;
    let desired = egui::vec2(
        padding.x * 2.0 + ICON_SIDE + ICON_GAP + galley.size().x,
        (padding.y * 2.0 + galley.size().y.max(ICON_SIDE)).max(ui.spacing().interact_size.y),
    );

    let (rect, mut response) = ui.allocate_at_least(desired, egui::Sense::click());
    let selected = *current == tool;
    if response.clicked() && !selected {
        *current = tool;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.weak_bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.min.x + padding.x + ICON_SIDE / 2.0, rect.center().y),
            egui::vec2(ICON_SIDE, ICON_SIDE),
        );
        icons::paint(ui.painter(), icon_rect, icon, visuals.text_color());
        let text_pos = egui::pos2(
            icon_rect.max.x + ICON_GAP,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, visuals.text_color());
    }

    response
}

/// Checker square of the empty canvas, in points.
const EMPTY_CHECKER: f32 = 12.0;

/// Smallest transparency square worth drawing, in points: below this the
/// checkerboard turns into noise, so cells cover several sprite pixels instead.
const MIN_CHECKER: f32 = 6.0;

/// Checker size for a sprite whose pixels are `pixel` points wide: always a
/// whole number of sprite pixels, so the pattern lines up with the pixel grid
/// and zooms along with it instead of sitting still in screen space.
fn checker_cell(pixel: f32) -> f32 {
    if !(pixel > 0.0) {
        return MIN_CHECKER;
    }
    let mut cell = pixel;
    while cell < MIN_CHECKER {
        cell *= 2.0;
    }
    cell
}

/// Paints the transparency checkerboard of `view`, clipped to `clip`.
///
/// The pattern is anchored to `view.min` — the sprite's own top-left corner —
/// so zooming and panning carry it along with the pixels it sits behind.
fn paint_checkerboard(painter: &egui::Painter, view: egui::Rect, clip: egui::Rect, cell: f32) {
    let light = egui::Color32::from_gray(70);
    let dark = egui::Color32::from_gray(52);
    let area = view.intersect(clip);
    if !area.is_positive() {
        return;
    }
    painter.rect_filled(area, 2.0, dark);

    // Only the cells that actually reach the visible area: zoomed in far
    // enough, the full pattern would be millions of squares.
    let first_col = ((area.min.x - view.min.x) / cell).floor() as i64;
    let first_row = ((area.min.y - view.min.y) / cell).floor() as i64;
    let cols = (area.width() / cell).ceil() as i64 + 1;
    let rows = (area.height() / cell).ceil() as i64 + 1;
    for row in 0..rows {
        for col in 0..cols {
            let (cx, cy) = (first_col + col, first_row + row);
            if (cx + cy).rem_euclid(2) == 0 {
                continue;
            }
            let min = view.min + egui::vec2(cx as f32 * cell, cy as f32 * cell);
            let square = egui::Rect::from_min_size(min, egui::vec2(cell, cell)).intersect(area);
            if square.is_positive() {
                painter.rect_filled(square, 0.0, light);
            }
        }
    }
}

impl eframe::App for RepixApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_results(ctx);
        self.handle_input(ctx);

        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.processing {
                    ui.spinner();
                }
                ui.label(&self.status);
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.ui_settings(ui);
            ui.separator();

            ui.horizontal(|ui| {
                let can_save = self.result.is_some() && !self.processing;
                if ui
                    .add_enabled(can_save, egui::Button::new("💾 Save PNG"))
                    .clicked()
                {
                    self.save();
                }
                if ui.button("📋 Paste (Ctrl+V)").clicked() {
                    self.paste_from_clipboard();
                }
                if ui.button("📂 Open...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Images",
                            &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff"],
                        )
                        .pick_file()
                    {
                        self.load_file(&path);
                    }
                }
            });

            ui.separator();
            self.ui_toolbar(ui);
            ui.separator();
            self.ui_preview(ui);
        });
    }
}
