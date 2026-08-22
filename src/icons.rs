// SPDX-License-Identifier: GPL-3.0-or-later
//! Vector tool icons, painted straight into an egui `Painter`.
//!
//! Every glyph is authored on a 20x20 grid with a 1.6 px stroke — the same
//! geometry language the Reshot toolbar uses, and the eraser and the dashed
//! marquee are literally its paths. Drawing them by hand keeps the exe free of
//! an image loader and keeps the icons crisp at any DPI or button size.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke};

/// The grid every path below is authored on.
const GRID: f32 = 20.0;
/// Stroke width on that grid.
const WEIGHT: f32 = 1.6;

type P = [f32; 2];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Draw — a pencil pointing down-left.
    Pencil,
    /// Erase — Reshot's eraser (a rubber block seen from its corner).
    Eraser,
    /// Fill — a tipped paint bucket with a falling drop.
    Bucket,
    /// Pick — an eyedropper.
    Dropper,
    /// Select — Reshot's dashed rectangle.
    Marquee,
}

// --- Pencil -----------------------------------------------------------------
const PENCIL_BODY: [P; 5] = [
    [17.7, 5.7],
    [6.5, 16.8],
    [1.7, 18.3],
    [3.2, 13.5],
    [14.3, 2.3],
];
const PENCIL_FERRULE: [P; 2] = [[12.5, 4.2], [15.8, 7.5]];

// --- Eraser (Reshot: OverlayWindow.xaml, EraserTab) -------------------------
const ERASER_BODY: [P; 5] = [
    [6.0, 17.0],
    [1.5, 12.5],
    [11.0, 3.0],
    [17.5, 9.5],
    [10.0, 17.0],
];
const ERASER_BAND: [P; 2] = [[6.2, 7.8], [12.8, 14.4]];

// --- Paint bucket -----------------------------------------------------------
const BUCKET_BODY: [P; 5] = [
    [15.8, 9.2],
    [9.2, 2.5],
    [2.0, 9.7],
    [6.3, 14.0],
    [8.7, 14.0],
];
const BUCKET_HANDLE: [P; 2] = [[4.2, 1.7], [8.3, 5.8]];
const BUCKET_RIM: [P; 2] = [[2.6, 10.8], [13.4, 10.8]];
/// Apex of the falling drop; the bulb sits `2 * radius` below it.
const BUCKET_DROP: (P, f32) = ([16.9, 10.4], 1.6);

// --- Eyedropper -------------------------------------------------------------
const DROPPER_BARREL: [P; 5] = [
    [3.0, 17.0],
    [3.18, 14.35],
    [8.83, 8.69],
    [11.31, 11.17],
    [5.65, 16.82],
];
const DROPPER_BULB: [P; 4] = [
    [7.95, 7.81],
    [11.49, 4.27],
    [15.73, 8.51],
    [12.19, 12.05],
];

// --- Marquee (Reshot: OverlayWindow.xaml, SelectTab) ------------------------
const MARQUEE_MIN: P = [1.5, 3.0];
const MARQUEE_MAX: P = [18.5, 17.0];
const MARQUEE_DASH: f32 = 3.0;
const MARQUEE_GAP: f32 = 2.0;

/// Paints `icon` centered in `rect`, scaled to the smaller side.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let scale = side / GRID;
    let pen = Pen {
        painter,
        origin: rect.center() - egui::vec2(side, side) / 2.0,
        scale,
        stroke: Stroke::new((WEIGHT * scale).max(1.0), color),
        color,
    };

    match icon {
        Icon::Pencil => {
            pen.path(&PENCIL_BODY, true);
            pen.seg(&PENCIL_FERRULE);
        }
        Icon::Eraser => {
            pen.path(&ERASER_BODY, true);
            pen.seg(&ERASER_BAND);
        }
        Icon::Bucket => {
            pen.path(&BUCKET_BODY, true);
            pen.seg(&BUCKET_HANDLE);
            pen.seg(&BUCKET_RIM);
            pen.droplet(BUCKET_DROP.0, BUCKET_DROP.1);
        }
        Icon::Dropper => {
            pen.path(&DROPPER_BARREL, true);
            pen.path(&DROPPER_BULB, true);
        }
        Icon::Marquee => {
            pen.dashed_rect(MARQUEE_MIN, MARQUEE_MAX, MARQUEE_DASH, MARQUEE_GAP);
        }
    }
}

/// Maps authored grid coordinates onto the screen and strokes them.
struct Pen<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    scale: f32,
    stroke: Stroke,
    color: Color32,
}

impl Pen<'_> {
    fn at(&self, p: P) -> Pos2 {
        self.origin + egui::vec2(p[0], p[1]) * self.scale
    }

    fn path(&self, pts: &[P], closed: bool) {
        let pts: Vec<Pos2> = pts.iter().map(|&p| self.at(p)).collect();
        self.painter.add(if closed {
            Shape::closed_line(pts, self.stroke)
        } else {
            Shape::line(pts, self.stroke)
        });
    }

    fn seg(&self, seg: &[P; 2]) {
        self.painter
            .line_segment([self.at(seg[0]), self.at(seg[1])], self.stroke);
    }

    /// A teardrop: a point at `apex`, widening into a circle of `radius`
    /// whose center sits two radii below it.
    fn droplet(&self, apex: P, radius: f32) {
        const SEGMENTS: usize = 14;
        let (cx, cy) = (apex[0], apex[1] + 2.0 * radius);
        let mut pts = Vec::with_capacity(SEGMENTS + 2);
        pts.push(self.at(apex));
        for i in 0..=SEGMENTS {
            // Half a turn, from the left tangent around the bottom to the right.
            let a = std::f32::consts::PI * (1.0 - i as f32 / SEGMENTS as f32);
            pts.push(self.at([cx + radius * a.cos(), cy + radius * a.sin()]));
        }
        self.painter
            .add(Shape::convex_polygon(pts, self.color, Stroke::NONE));
    }

    fn dashed_rect(&self, min: P, max: P, dash: f32, gap: f32) {
        let corners = [
            [min[0], min[1]],
            [max[0], min[1]],
            [max[0], max[1]],
            [min[0], max[1]],
        ];
        // Each edge restarts the pattern, so all four corners get a dash.
        for i in 0..4 {
            self.dashed_seg(corners[i], corners[(i + 1) % 4], dash, gap);
        }
    }

    fn dashed_seg(&self, a: P, b: P, dash: f32, gap: f32) {
        let (from, to) = (egui::vec2(a[0], a[1]), egui::vec2(b[0], b[1]));
        let len = (to - from).length();
        if len <= 0.0 {
            return;
        }
        let dir = (to - from) / len;
        let mut t = 0.0;
        while t < len {
            let end = (t + dash).min(len);
            let p0 = from + dir * t;
            let p1 = from + dir * end;
            self.painter.line_segment(
                [self.at([p0.x, p0.y]), self.at([p1.x, p1.y])],
                self.stroke,
            );
            t = end + gap;
        }
    }
}
