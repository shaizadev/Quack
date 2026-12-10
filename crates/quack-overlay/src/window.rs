//! The overlay window, after Oncore: drag it by the card, and when it lands
//! within a few pixels of a screen edge it goes flush. Resize from the edges.
use std::time::Duration;

use eframe::egui::{self, CursorIcon, Pos2, Rect, ResizeDirection, Response, Sense, Ui, Vec2, ViewportCommand};

use crate::app::QuackApp;
use crate::logic;

/// A move handed to the window manager, watched until the window stops.
pub(crate) struct MoveTrack {
    last: Option<Pos2>,
    moved: bool,
    since: f64,
}

/// A resize Quack does itself (macOS: winit cannot start a native one there).
pub(crate) struct ResizeTrack {
    dir: ResizeDirection,
    start_ptr: Pos2,
    start_size: Vec2,
}

/// How near (points) a screen edge has to be to snap to it.
pub(crate) const SNAP_PX: f32 = 18.0;
/// Width of the invisible resize band along the window's edges.
const GRIP: f32 = 7.0;
/// Native resize (window manager) everywhere but macOS, where winit has none.
const NATIVE_RESIZE: bool = !cfg!(target_os = "macos");

impl QuackApp {
    /// Start a window-manager move when `resp` starts dragging, then watch the
    /// window until it settles. Returns its outer rect once it has moved and stopped.
    /// The window manager moves it, so there is no jitter from feeding
    /// window-relative pointer deltas back into the position.
    pub(crate) fn track_move(&mut self, ctx: &egui::Context, resp: &Response) -> Option<Rect> {
        if resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            self.drag = Some(MoveTrack { last: None, moved: false, since: self.now });
        }
        let d = self.drag.as_mut()?;
        let pos = Self::outer(ctx).map(|o| o.min);
        if pos != d.last {
            d.moved |= d.last.is_some();
            d.last = pos;
            d.since = self.now;
        }
        let settled = d.moved && self.now - d.since > 0.25;
        let gave_up = !d.moved && self.now - d.since > 1.5;
        if resp.drag_stopped() && !d.moved {
            // The window manager never moved it.
            self.drag = None;
            None
        } else if settled || (resp.drag_stopped() && d.moved) || gave_up {
            self.drag = None;
            Self::outer(ctx).filter(|_| !gave_up)
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
            None
        }
    }

    /// Move the full overlay by `resp` and snap it to near screen edges when it stops.
    pub(crate) fn move_and_snap(&mut self, ctx: &egui::Context, resp: &Response) {
        let Some(o) = self.track_move(ctx, resp) else { return };
        if !self.card.snap {
            return;
        }
        let Some(area) = work_area(ctx, o) else { return };
        let to = logic::snap_to_edges((o.min.x, o.min.y), (o.width(), o.height()), (area.min.x, area.min.y, area.width(), area.height()), SNAP_PX);
        if to != (o.min.x, o.min.y) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(to.0, to.1)));
        }
    }

    /// Invisible bands along the window's edges and corners that resize it. Call
    /// after the content so the bands win at the edges.
    pub(crate) fn resize_grips(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        let (g, c) = (GRIP, 2.0 * GRIP);
        let zones = [
            (ResizeDirection::East, Rect::from_min_max(Pos2::new(r.right() - g, r.top() + c), Pos2::new(r.right(), r.bottom() - c))),
            (ResizeDirection::South, Rect::from_min_max(Pos2::new(r.left() + c, r.bottom() - g), Pos2::new(r.right() - c, r.bottom()))),
            (ResizeDirection::SouthEast, Rect::from_min_max(r.max - Vec2::splat(c), r.max)),
            (ResizeDirection::West, Rect::from_min_max(Pos2::new(r.left(), r.top() + c), Pos2::new(r.left() + g, r.bottom() - c))),
            (ResizeDirection::North, Rect::from_min_max(Pos2::new(r.left() + c, r.top()), Pos2::new(r.right() - c, r.top() + g))),
            (ResizeDirection::NorthWest, Rect::from_min_max(r.min, r.min + Vec2::splat(c))),
            (ResizeDirection::NorthEast, Rect::from_min_max(Pos2::new(r.right() - c, r.top()), Pos2::new(r.right(), r.top() + c))),
            (ResizeDirection::SouthWest, Rect::from_min_max(Pos2::new(r.left(), r.bottom() - c), Pos2::new(r.left() + c, r.bottom()))),
        ];
        for (dir, zone) in zones {
            // Without native resize only the edges that keep the window's origin still
            // can be dragged smoothly: the pointer is measured from that origin.
            if !NATIVE_RESIZE && !matches!(dir, ResizeDirection::East | ResizeDirection::South | ResizeDirection::SouthEast) {
                continue;
            }
            let resp = ui.interact(zone, ui.scope_id().with(("grip", dir as u8)), Sense::drag()).on_hover_cursor(cursor(dir));
            if resp.drag_started() {
                if NATIVE_RESIZE {
                    ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
                } else if let (Some(p), Some(inner)) = (resp.interact_pointer_pos(), ctx.input(|i| i.viewport().inner_rect)) {
                    self.resizing = Some(ResizeTrack { dir, start_ptr: p, start_size: inner.size() });
                }
            }
            if resp.dragged()
                && let (Some(t), Some(p)) = (&self.resizing, ctx.input(|i| i.pointer.interact_pos()))
            {
                let d = p - t.start_ptr;
                let (dx, dy) = match t.dir {
                    ResizeDirection::East => (d.x, 0.0),
                    ResizeDirection::South => (0.0, d.y),
                    _ => (d.x, d.y),
                };
                let size = (t.start_size + Vec2::new(dx, dy)).max(Self::MIN_SIZE).round();
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            }
            if resp.drag_stopped() {
                self.resizing = None;
            }
        }
    }
}

fn cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

/// The usable part of the screen the window `o` is on, in points: on Windows
/// the monitor's work area (without the taskbar).
#[cfg(windows)]
fn work_area(ctx: &egui::Context, o: Rect) -> Option<Rect> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let ppp = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
    let c = o.center();
    // SAFETY: plain Win32 calls with a zeroed, correctly sized MONITORINFO.
    unsafe {
        let mon = MonitorFromPoint(POINT { x: (c.x * ppp) as i32, y: (c.y * ppp) as i32 }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        let w = mi.rcWork;
        let pt = |x: i32, y: i32| Pos2::new(x as f32 / ppp, y as f32 / ppp);
        Some(Rect::from_min_max(pt(w.left, w.top), pt(w.right, w.bottom)))
    }
}

/// Elsewhere egui only knows the monitor's size, so the whole monitor counts.
/// shortcut: ignores the macOS menu bar and Linux panels; the macOS app is the Swift one.
#[cfg(not(windows))]
fn work_area(ctx: &egui::Context, o: Rect) -> Option<Rect> {
    let mon = ctx.input(|i| i.viewport().monitor_size)?;
    let origin = logic::monitor_origin((o.center().x, o.center().y), (mon.x, mon.y));
    Some(Rect::from_min_size(Pos2::new(origin.0, origin.1), mon))
}
