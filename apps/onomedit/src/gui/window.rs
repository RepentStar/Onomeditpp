#[cfg(any(windows, test))]
use eframe::egui::Rect;
use eframe::egui::{self, Pos2, Vec2, ViewportCommand};

use super::mini_view::FULL_DEFAULT_SIZE;

pub(super) const MIN_SIZE: Vec2 = Vec2::splat(340.0);

#[derive(Clone, Copy, PartialEq)]
struct WorkArea {
    // All geometry is in egui points. Monitor size alone doesn't tell us its desktop origin.
    origin: Option<Pos2>,
    size: Vec2,
    pixels_per_point: f32,
}

impl WorkArea {
    #[cfg(any(windows, test))]
    fn from_pixels(work: Rect, pixels_per_point: f32) -> Self {
        Self {
            origin: Some(work.min / pixels_per_point),
            size: work.size() / pixels_per_point,
            pixels_per_point,
        }
    }

    fn current(viewport: &egui::ViewportInfo, pixels_per_point: f32) -> Option<Self> {
        #[cfg(windows)]
        if let Some(outer) = viewport.outer_rect
            && let Some(area) = windows::work_area(outer * pixels_per_point, Some(pixels_per_point))
        {
            return Some(area);
        }
        let size = viewport.monitor_size?;
        (size.is_finite() && size.min_elem() > 0.0).then_some(Self {
            origin: None,
            size,
            pixels_per_point,
        })
    }

    fn minimum(self, frame: Vec2) -> Vec2 {
        MIN_SIZE
            .min((self.size - frame).floor())
            .max(Vec2::splat(1.0))
    }

    fn fit(self, requested: Vec2, frame: Vec2) -> Vec2 {
        let limit = (self.size * Vec2::new(0.90, 0.85) - frame).floor();
        requested.min(limit).max(self.minimum(frame))
    }

    fn fit_existing(self, inner: Vec2, frame: Vec2) -> Vec2 {
        // Preserve the user's chosen size on every axis that still fits.
        let mut size = inner.max(self.minimum(frame));
        let fit = self.fit(inner, frame);
        if inner.x + frame.x > self.size.x {
            size.x = fit.x;
        }
        if inner.y + frame.y > self.size.y {
            size.y = fit.y;
        }
        size
    }

    fn position(self, outer_size: Vec2, previous: Option<Pos2>) -> Option<Pos2> {
        let origin = self.origin?;
        let room = (self.size - outer_size).max(Vec2::ZERO);
        Some(previous.map_or(origin + room * 0.5, |pos| pos.clamp(origin, origin + room)))
    }
}

#[derive(Default)]
pub(super) struct WindowSizing {
    last_area: Option<WorkArea>,
}

impl WindowSizing {
    pub(super) fn update(&mut self, context: &egui::Context) {
        self.adjust(context, None);
    }

    pub(super) fn resize(&mut self, context: &egui::Context, requested: [f32; 2]) {
        self.adjust(context, Some(requested.into()));
    }

    fn adjust(&mut self, context: &egui::Context, requested: Option<Vec2>) {
        let Some((area, inner, outer, maximized, fullscreen)) = context.input(|input| {
            let viewport = input.viewport();
            let maximized = viewport.maximized == Some(true);
            let minimized = viewport.minimized == Some(true);
            let fullscreen = viewport.fullscreen == Some(true);
            if minimized || (requested.is_none() && (maximized || fullscreen)) {
                return None;
            }
            Some((
                WorkArea::current(viewport, input.pixels_per_point()),
                viewport.inner_rect.unwrap_or(input.screen_rect()).size(),
                viewport.outer_rect,
                maximized,
                fullscreen,
            ))
        }) else {
            return;
        };
        if requested.is_some() {
            if fullscreen {
                context.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            }
            if maximized {
                context.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
        }
        let Some(area) = area else {
            if let Some(size) = requested {
                context.send_viewport_cmd(ViewportCommand::InnerSize(size));
            }
            return;
        };
        let initial = self.last_area.is_none();
        let changed = self.last_area.replace(area) != Some(area);
        if !changed && requested.is_none() {
            return;
        }

        let frame = outer.map_or(Vec2::ZERO, |rect| (rect.size() - inner).max(Vec2::ZERO));
        if changed {
            context.send_viewport_cmd(ViewportCommand::MinInnerSize(area.minimum(frame)));
        }
        let size = match requested {
            Some(target) => area.fit(target, frame),
            None if initial => area.fit(FULL_DEFAULT_SIZE.into(), frame),
            None => area.fit_existing(inner, frame),
        };
        if maximized || fullscreen || (size - inner).abs().max_elem() * area.pixels_per_point >= 0.5
        {
            context.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
        if let Some(outer) = outer {
            let previous = (!initial).then_some(outer.min);
            // With no monitor origin, preserve eframe's initial centering after resizing.
            let position = area
                .position(size + frame, previous)
                .or_else(|| initial.then(|| outer.center() - (size + frame) * 0.5));
            if let Some(pos) = position
                && (pos - outer.min).abs().max_elem() * area.pixels_per_point >= 0.5
            {
                context.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            }
        }
    }
}

#[cfg(windows)]
pub(super) use windows::initial_viewport;

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{AdjustWindowRect, WS_OVERLAPPEDWINDOW};

    use super::{FULL_DEFAULT_SIZE, Pos2, Rect, Vec2, WorkArea, egui};

    pub(super) fn work_area(outer_px: Rect, scale: Option<f32>) -> Option<WorkArea> {
        let rect = RECT {
            left: outer_px.left().round() as i32,
            top: outer_px.top().round() as i32,
            right: outer_px.right().round() as i32,
            bottom: outer_px.bottom().round() as i32,
        };
        // SAFETY: rect is valid for the duration of the call.
        let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: monitor is non-null and info has the required size and writable storage.
        if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return None;
        }
        let pixels_per_point = if let Some(scale) = scale {
            scale
        } else {
            let (mut x, mut y) = (0, 0);
            // SAFETY: the monitor was queried above and both DPI outputs are writable.
            if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } < 0 || x == 0
            {
                return None;
            }
            x as f32 / 96.0
        };
        let work = pixel_rect(info.rcWork);
        work.is_positive()
            .then(|| WorkArea::from_pixels(work, pixels_per_point))
    }

    fn pixel_rect(rect: RECT) -> Rect {
        Rect::from_min_max(
            Pos2::new(rect.left as f32, rect.top as f32),
            Pos2::new(rect.right as f32, rect.bottom as f32),
        )
    }

    // eframe calls this after winit enables DPI awareness, before showing the window.
    pub(in crate::gui) fn initial_viewport(
        builder: egui::ViewportBuilder,
    ) -> egui::ViewportBuilder {
        let Some(area) = work_area(Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0)), None) else {
            return builder;
        };
        let mut rect = RECT::default();
        // SAFETY: a writable client rect, standard resizable window style and no native menu.
        if unsafe { AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, 0) } == 0 {
            return builder;
        }
        let frame = pixel_rect(rect).size() / area.pixels_per_point;
        let size = area.fit(FULL_DEFAULT_SIZE.into(), frame);
        let Some(centered) = area.position(size + frame, None) else {
            return builder;
        };
        builder
            .with_min_inner_size(area.minimum(frame))
            .with_inner_size(size)
            .with_position(centered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::mini_view::{MINI_DEFAULT_SIZE, is_mini_viewport};
    use egui::{pos2, vec2};

    #[test]
    fn scaled_work_area_includes_window_frame_and_excludes_taskbar() {
        // 1920x1080 at 150%, with a 60 px taskbar and a 24x60 px frame.
        let work = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1020.0));
        let area = WorkArea::from_pixels(work, 1.5);
        let frame = vec2(16.0, 40.0);
        let size = area.fit(FULL_DEFAULT_SIZE.into(), frame);
        assert_eq!(size, vec2(1020.0, 538.0));
        assert_eq!(area.position(size + frame, None), Some(pos2(122.0, 51.0)));
        assert!(!is_mini_viewport(size));
        let large = WorkArea::from_pixels(work, 1.0);
        assert_eq!(
            large.fit(FULL_DEFAULT_SIZE.into(), frame),
            Vec2::from(FULL_DEFAULT_SIZE)
        );
    }

    #[test]
    fn restore_on_secondary_display_keeps_outer_bounds_in_work_area() {
        let work = Rect::from_min_max(pos2(-1200.0, 60.0), pos2(0.0, 900.0));
        let area = WorkArea::from_pixels(work, 1.5);
        let frame = vec2(16.0, 40.0);
        let size = area.fit(FULL_DEFAULT_SIZE.into(), frame);
        assert_eq!(size, vec2(704.0, 436.0));
        assert!(is_mini_viewport(size));
        let previous = Some(pos2(-440.0, 10.0));
        assert_eq!(
            area.position(size + frame, previous),
            Some(pos2(-720.0, 40.0))
        );
        assert_eq!(
            area.fit_existing(vec2(780.0, 690.0), frame),
            vec2(780.0, 436.0)
        );
        assert_eq!(
            area.fit_existing(vec2(420.0, 440.0), frame),
            vec2(420.0, 440.0)
        );
    }

    #[test]
    fn minimum_yields_only_when_it_cannot_fit() {
        let work = Rect::from_min_size(Pos2::ZERO, vec2(380.0, 320.0));
        let area = WorkArea::from_pixels(work, 1.0);
        let frame = vec2(16.0, 40.0);
        assert_eq!(area.minimum(frame), vec2(340.0, 280.0));
        assert_eq!(
            area.fit(MINI_DEFAULT_SIZE.into(), frame),
            vec2(340.0, 280.0)
        );
    }

    #[test]
    fn viewport_changes_do_not_override_manual_or_maximized_windows() {
        let context = egui::Context::default();
        let mut sizing = WindowSizing::default();
        let mut render = |monitor, inner, maximized, restore| {
            let mut input = egui::RawInput::default();
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.monitor_size = Some(monitor);
            viewport.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, inner));
            viewport.maximized = Some(maximized);
            let output = context.run(input, |ctx| {
                sizing.update(ctx);
                if restore {
                    sizing.resize(ctx, FULL_DEFAULT_SIZE);
                }
            });
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone()
        };
        let monitor = vec2(1280.0, 720.0);
        let manual = vec2(1100.0, 660.0);
        let fitted = ViewportCommand::InnerSize(vec2(1020.0, 612.0));
        assert!(render(monitor, manual, false, false).contains(&fitted));
        assert!(render(monitor, manual, false, false).is_empty());
        assert!(render(monitor, MINI_DEFAULT_SIZE.into(), false, true).contains(&fitted));
        let smaller = vec2(1160.0, 600.0);
        assert!(render(smaller, manual, true, false).is_empty());
        assert!(
            render(smaller, manual, false, false)
                .contains(&ViewportCommand::InnerSize(vec2(1100.0, 510.0)))
        );
    }

    #[test]
    fn explicit_resize_exits_maximized_or_fullscreen_before_resizing() {
        let context = egui::Context::default();
        let mut sizing = WindowSizing::default();
        let monitor = vec2(1280.0, 720.0);
        let run = |sizing: &mut WindowSizing,
                   maximized: bool,
                   fullscreen: bool,
                   minimized: bool,
                   requested: Option<[f32; 2]>| {
            let mut input = egui::RawInput::default();
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.monitor_size = Some(monitor);
            viewport.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, monitor));
            viewport.maximized = Some(maximized);
            viewport.fullscreen = Some(fullscreen);
            viewport.minimized = Some(minimized);
            let output = context.run(input, |ctx| match requested {
                Some(size) => sizing.resize(ctx, size),
                None => sizing.update(ctx),
            });
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone()
        };

        // Automatic update still skips maximized/fullscreen/minimized windows.
        assert!(run(&mut sizing, true, false, false, None).is_empty());
        assert!(run(&mut sizing, false, true, false, None).is_empty());
        assert!(run(&mut sizing, false, false, true, None).is_empty());

        // Explicit resize skips minimized windows.
        assert!(run(&mut sizing, false, false, true, Some(MINI_DEFAULT_SIZE)).is_empty());

        // Explicit resize from maximized exits maximized before resizing.
        let max_cmds = run(&mut sizing, true, false, false, Some(MINI_DEFAULT_SIZE));
        let unmax_pos = max_cmds
            .iter()
            .position(|cmd| *cmd == ViewportCommand::Maximized(false))
            .expect("Maximized(false) must be sent");
        let resize_pos = max_cmds
            .iter()
            .position(|cmd| *cmd == ViewportCommand::InnerSize(MINI_DEFAULT_SIZE.into()))
            .expect("InnerSize must be sent");
        assert!(unmax_pos < resize_pos, "{max_cmds:?}");

        // Explicit resize from fullscreen exits fullscreen before resizing.
        let fs_cmds = run(&mut sizing, false, true, false, Some(FULL_DEFAULT_SIZE));
        let unfs_pos = fs_cmds
            .iter()
            .position(|cmd| *cmd == ViewportCommand::Fullscreen(false))
            .expect("Fullscreen(false) must be sent");
        let fs_resize_pos = fs_cmds
            .iter()
            .position(|cmd| matches!(cmd, ViewportCommand::InnerSize(_)))
            .expect("InnerSize must be sent");
        assert!(unfs_pos < fs_resize_pos, "{fs_cmds:?}");
    }
}
