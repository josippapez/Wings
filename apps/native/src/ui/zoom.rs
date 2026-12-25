//! The whole window's zoom, as a browser's: Cmd-= and Cmd-- step it through `LEVELS`, Cmd-0 puts it back to 100%.
//!
//! Every size in Wings is in points (`px`), so the zoom isn't a size anything reads. The window tells GPUI it has
//! `level` times more device pixels a point and `level` times fewer points than it has (`ZoomPlatform`), and GPUI lays
//! out, draws and hit-tests everything (text, spacing, icons, borders, terminals' cells) in those points. A step lays the
//! window out once, at its new size, as a resize does: terminals refit their shells after `RESIZE_DELAY`, once.
//!
//! A window never lays out smaller than its minimum size (`LAID_OUT_MIN` for the workspace's): below it, the sidebar
//! and a page squeeze into each other. A window too small for the zoom draws at the largest level that leaves it that
//! room (`fits`), and the toast says so; it zooms further as it grows.
//!
//! What Wings puts on the window's AppKit views itself (web views, the spinners and backdrops that turn in Core
//! Animation) is placed in the window's real points: `to_points`, at the window's own zoom (`of`).

use std::{cell::{Cell, RefCell}, collections::HashMap};

use gpui::{App, Bounds, Global, Pixels, Size, Window, WindowId, point, px, size};

#[cfg(any(target_os = "macos", windows))]
mod platform;

#[cfg(any(target_os = "macos", windows))]
pub use platform::ZoomPlatform;

/// The zooms a step moves between, as Chrome's and Safari's, from 50% to 200%.
pub const LEVELS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The least a workspace window lays out in, in points: its minimum size (`main.rs`), and the room a window with no
/// minimum of its own keeps when zoomed.
pub const LAID_OUT_MIN: (f32, f32) = (640.0, 320.0);

thread_local! {
    /// The windows' zoom, read by every window of the thread as it draws (`ZoomPlatform`): the UI thread's, or a test's.
    static LEVEL: Cell<f32> = const { Cell::new(1.0) };
    /// The zoom each window draws at now, where its size holds it under `LEVEL` (`fits`).
    static SHOWN: RefCell<HashMap<WindowId, f32>> = RefCell::new(HashMap::new());
}

/// The zoom the windows draw at now, 1 for 100%.
pub fn level() -> f32 {
    LEVEL.get()
}

/// The zoom a window `real` points large draws at, when it lays out in no less than `least` points: `level`, or the
/// largest of `LEVELS` under it that leaves the window that room, and never less than 100% for that.
pub fn fits(level: f32, real: Size<Pixels>, least: Size<Pixels>) -> f32 {
    if level <= 1.0 {
        return level;
    }
    let room = (f32::from(real.width) / f32::from(least.width)).min(f32::from(real.height) / f32::from(least.height));
    LEVELS.into_iter().rev().find(|fit| *fit <= level && *fit <= room + 0.001).unwrap_or(1.0).max(1.0)
}

/// The workspace's `LAID_OUT_MIN`, as a size.
pub fn laid_out_min() -> Size<Pixels> {
    size(px(LAID_OUT_MIN.0), px(LAID_OUT_MIN.1))
}

/// The zoom the window `id` draws at: the zoom, unless it is too small for it (`fits`).
pub fn of_id(id: WindowId) -> f32 {
    SHOWN.with_borrow(|shown| shown.get(&id).copied()).unwrap_or_else(level)
}

/// The zoom `window` draws at.
pub fn of(window: &Window) -> f32 {
    of_id(window.window_handle().window_id())
}

/// Says the zoom the window `id` draws at (`ZoomPlatform`), or that it is gone.
pub(crate) fn shown_in(id: WindowId, zoom: Option<f32>) {
    SHOWN.with_borrow_mut(|shown| match zoom {
        Some(zoom) => drop(shown.insert(id, zoom)),
        None => drop(shown.remove(&id)),
    });
}

/// The zoom the windows draw at, as a global: the workspace saves and announces a change of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom(pub f32);

impl Global for Zoom {}

/// `level` as one of `LEVELS`, the nearest, for one read from a file.
pub fn nearest(level: f32) -> f32 {
    if !level.is_finite() {
        return 1.0;
    }
    LEVELS.into_iter().min_by(|a, b| (a - level).abs().total_cmp(&(b - level).abs())).unwrap_or(1.0)
}

/// The zoom one step in (`1`) or out (`-1`) from `level`, or the reset (`0`): the next level beyond it, kept within
/// `LEVELS`.
pub fn after(level: f32, step: i8) -> f32 {
    match step.signum() {
        0 => 1.0,
        1 => LEVELS.into_iter().find(|next| *next > level + 0.001).unwrap_or(LEVELS[LEVELS.len() - 1]),
        _ => LEVELS.into_iter().rev().find(|next| *next < level - 0.001).unwrap_or(LEVELS[0]),
    }
}

/// `level` in percent, as the toast and the menus say it.
pub fn percent(level: f32) -> u32 {
    (level * 100.0).round() as u32
}

/// Sets the zoom the windows open at, before any is open: the saved one, at launch.
pub fn start_at(level: f32) {
    LEVEL.set(nearest(level));
}

/// Zooms every window to `level`: each lays out once at its new size, after the action that asked for it.
pub fn set(level: f32, cx: &mut App) {
    let level = nearest(level);
    if cx.try_global::<Zoom>().map(|zoom| zoom.0) == Some(level) && LEVEL.get() == level {
        return;
    }
    LEVEL.set(level);
    cx.set_global(Zoom(level));
    // Not inside the window update the key's action runs in: each window reads its new size and scale from the platform
    // (`ZoomPlatform`), as after a resize.
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, cx| window.bounds_changed(cx));
        }
    });
}

/// One step in (`1`), out (`-1`) or back to 100% (`0`), from the zoom the window in front draws at: a step out of a
/// window too small for the zoom makes it smaller at once.
pub fn step(step: i8, cx: &mut App) {
    let from = cx.active_window().map_or_else(level, |window| of_id(window.window_id()));
    set(after(from, step), cx);
}

/// `bounds`, in the window's points as GPUI lays them out at `zoom` (`of`), in the window's real points, where an AppKit
/// view goes.
pub fn to_points(bounds: Bounds<Pixels>, zoom: f32) -> Bounds<Pixels> {
    scale_bounds(bounds, zoom)
}

pub(crate) fn scale_bounds(bounds: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.origin.x * by, bounds.origin.y * by),
        size(bounds.size.width * by, bounds.size.height * by),
    )
}

/// Room the window's close, minimize and zoom buttons take at the left of the title bar: AppKit draws them at their own
/// size whatever the zoom, so the room is the same in the window's real points. Windows has its buttons at the right
/// (`ui::caption`), so there it is the padding the sidebar's rows have.
pub fn traffic_lights(window: &Window) -> f32 {
    if super::caption::shown() {
        return 12.0;
    }
    super::TRAFFIC_LIGHTS / of(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_goes_to_the_next_level_and_stays_within_fifty_and_two_hundred() {
        assert_eq!(after(1.0, 1), 1.1);
        assert_eq!(after(1.1, 1), 1.25);
        assert_eq!(after(1.0, -1), 0.9);
        assert_eq!(after(0.5, -1), 0.5, "never below 50%");
        assert_eq!(after(2.0, 1), 2.0, "never above 200%");
        assert_eq!(after(1.75, 0), 1.0);
        assert_eq!(after(1.2, 1), 1.25, "from between levels it goes to the next");
        assert_eq!(nearest(1.3), 1.25);
        assert_eq!(nearest(9.0), 2.0);
        assert_eq!(nearest(f32::NAN), 1.0);
        assert_eq!(percent(0.67), 67);
    }

    #[test]
    fn a_window_too_small_for_the_zoom_draws_at_the_most_that_leaves_it_its_minimum() {
        let least = laid_out_min();
        let window = |width: f32, height: f32| size(px(width), px(height));
        assert_eq!(fits(2.0, window(1600.0, 900.0), least), 2.0, "1600 by 900 lays out in 800 by 450");
        assert_eq!(fits(2.0, window(1000.0, 640.0), least), 1.5, "1000 wide holds 640 at 156%: 150%");
        assert_eq!(fits(1.25, window(1000.0, 640.0), least), 1.25);
        assert_eq!(fits(2.0, window(640.0, 640.0), least), 1.0, "a window at its minimum stays at 100%");
        assert_eq!(fits(2.0, window(1600.0, 400.0), least), 1.25, "the height holds it too");
        assert_eq!(fits(0.5, window(640.0, 320.0), least), 0.5, "zooming out always fits");
    }
}
