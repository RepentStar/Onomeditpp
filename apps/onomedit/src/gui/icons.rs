use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Folder,
    File,
    Sun,
    Moon,
    Search,
    ArrowRight,
    UploadDrop,
    MiniWindow,
    ExpandWindow,
}

pub(crate) fn paint_icon(
    painter: &egui::Painter,
    rect: Rect,
    icon: Icon,
    color: Color32,
    stroke_width: f32,
) {
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();
    let s = w.min(h);
    let stroke = Stroke::new(stroke_width, color);

    match icon {
        Icon::Folder => {
            let left = c.x - s * 0.42;
            let right = c.x + s * 0.42;
            let top = c.y - s * 0.30;
            let mid = c.y - s * 0.14;
            let bottom = c.y + s * 0.34;
            let tab_right = c.x - s * 0.05;
            let body = Rect::from_min_max(pos2(left, mid), pos2(right, bottom));
            painter.rect_filled(body, CornerRadius::same(2), color.linear_multiply(0.28));
            painter.rect_stroke(
                body,
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pos2(left, mid), pos2(left, top)], stroke);
            painter.line_segment([pos2(left, top), pos2(tab_right, top)], stroke);
            painter.line_segment(
                [pos2(tab_right, top), pos2(tab_right + s * 0.12, mid)],
                stroke,
            );
        }
        Icon::File => {
            let left = c.x - s * 0.30;
            let right = c.x + s * 0.30;
            let top = c.y - s * 0.38;
            let bottom = c.y + s * 0.38;
            let fold = s * 0.20;
            let pts = vec![
                pos2(left, top),
                pos2(right - fold, top),
                pos2(right, top + fold),
                pos2(right, bottom),
                pos2(left, bottom),
                pos2(left, top),
            ];
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment(
                [pos2(right - fold, top), pos2(right - fold, top + fold)],
                stroke,
            );
            painter.line_segment(
                [pos2(right - fold, top + fold), pos2(right, top + fold)],
                stroke,
            );
        }
        Icon::Sun => {
            let r = s * 0.22;
            painter.circle_stroke(c, r, stroke);
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                let dir = vec2(angle.cos(), angle.sin());
                painter.line_segment([c + dir * (s * 0.33), c + dir * (s * 0.44)], stroke);
            }
        }
        Icon::Moon => {
            let r = s * 0.36;
            let mut pts = Vec::with_capacity(28);
            // Outer arc (crescent back)
            for i in 0..=14 {
                let t = (i as f32) / 14.0;
                let angle = -0.75 + t * 4.25;
                pts.push(c + vec2(angle.cos(), angle.sin()) * r);
            }
            // Inner concave arc returning to start
            let inner_c = c + vec2(r * 0.42, -r * 0.24);
            let inner_r = r * 0.78;
            let start = pts[0];
            let end = *pts.last().unwrap();
            let a_end = (end.y - inner_c.y).atan2(end.x - inner_c.x);
            let mut a_start = (start.y - inner_c.y).atan2(start.x - inner_c.x);
            while a_start > a_end {
                a_start -= std::f32::consts::TAU;
            }
            for i in 1..12 {
                let t = (i as f32) / 12.0;
                let angle = a_end + (a_start - a_end) * t;
                pts.push(inner_c + vec2(angle.cos(), angle.sin()) * inner_r);
            }
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        Icon::Search => {
            let center = c + vec2(-s * 0.08, -s * 0.08);
            let r = s * 0.27;
            painter.circle_stroke(center, r, stroke);
            let dir = vec2(0.707, 0.707);
            painter.line_segment([center + dir * r, c + vec2(s * 0.38, s * 0.38)], stroke);
        }
        Icon::ArrowRight => {
            let d = s * 0.34;
            painter.line_segment([pos2(c.x - d, c.y), pos2(c.x + d, c.y)], stroke);
            painter.line_segment(
                [pos2(c.x + d * 0.35, c.y - d * 0.55), pos2(c.x + d, c.y)],
                stroke,
            );
            painter.line_segment(
                [pos2(c.x + d * 0.35, c.y + d * 0.55), pos2(c.x + d, c.y)],
                stroke,
            );
        }
        Icon::UploadDrop => {
            let r = s * 0.38;
            painter.line_segment(
                [pos2(c.x, c.y - r * 0.7), pos2(c.x, c.y + r * 0.35)],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(c.x - r * 0.45, c.y - r * 0.25),
                    pos2(c.x, c.y - r * 0.75),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(c.x + r * 0.45, c.y - r * 0.25),
                    pos2(c.x, c.y - r * 0.75),
                ],
                stroke,
            );
            let tray = vec![
                pos2(c.x - r * 0.85, c.y + r * 0.30),
                pos2(c.x - r * 0.85, c.y + r * 0.80),
                pos2(c.x + r * 0.85, c.y + r * 0.80),
                pos2(c.x + r * 0.85, c.y + r * 0.30),
            ];
            painter.add(egui::Shape::line(tray, stroke));
        }
        Icon::MiniWindow => {
            let outer = Rect::from_center_size(c, Vec2::splat(s * 0.78));
            painter.rect_stroke(
                outer,
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            let inner = Rect::from_min_max(
                pos2(c.x - s * 0.02, c.y - s * 0.02),
                pos2(outer.max.x - s * 0.08, outer.max.y - s * 0.08),
            );
            painter.rect_filled(inner, CornerRadius::same(1), color);
        }
        Icon::ExpandWindow => {
            let d = s * 0.34;
            // Top-right outward arrow
            let tr = pos2(c.x + d, c.y - d);
            painter.line_segment([pos2(c.x + s * 0.04, c.y - s * 0.04), tr], stroke);
            painter.line_segment([pos2(tr.x - s * 0.24, tr.y), tr], stroke);
            painter.line_segment([pos2(tr.x, tr.y + s * 0.24), tr], stroke);
            // Bottom-left outward arrow
            let bl = pos2(c.x - d, c.y + d);
            painter.line_segment([pos2(c.x - s * 0.04, c.y + s * 0.04), bl], stroke);
            painter.line_segment([pos2(bl.x + s * 0.24, bl.y), bl], stroke);
            painter.line_segment([pos2(bl.x, bl.y - s * 0.24), bl], stroke);
        }
    }
}

pub(crate) fn draw_inline_icon(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint_icon(ui.painter(), rect, icon, color, 1.5);
}

pub(crate) fn paint_dashed_rect(
    painter: &egui::Painter,
    rect: Rect,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    for i in 0..4 {
        draw_dashed_segment(
            painter,
            corners[i],
            corners[(i + 1) % 4],
            stroke,
            dash_len,
            gap_len,
        );
    }
}

fn draw_dashed_segment(
    painter: &egui::Painter,
    start: Pos2,
    end: Pos2,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    let delta = end - start;
    let total = delta.length();
    if total <= 0.0 {
        return;
    }
    let dir = delta / total;
    let step = (dash_len + gap_len).max(1.0);
    let mut dist = 0.0;
    while dist < total {
        let seg_end = (dist + dash_len).min(total);
        painter.line_segment([start + dir * dist, start + dir * seg_end], stroke);
        dist += step;
    }
}
