//! The whole window zoomed (`ui::zoom`): a terminal, the Issues page and Settings at 80%, 100%, 150% and 200%, and what a
//! step costs.
use super::*;
use wings_native::ui::zoom;

/// The window's width and scale as GPUI lays it out, and the zoom it draws at.
fn laid_out(cx: &mut VisualTestAppContext, window: AnyWindowHandle) -> (f32, f32, f32) {
    cx.update_window(window, |_, window, _| {
        (f32::from(window.viewport_size().width), window.scale_factor(), zoom::of(window))
    })
    .expect("the window")
}

/// Draws `frames` frames `STEP` apart and says how long a draw took on average, in ms.
fn draws(cx: &mut VisualTestAppContext, window: AnyWindowHandle, frames: u32) -> f64 {
    let mut drawn = Duration::ZERO;
    for _ in 0..frames {
        cx.run_until_parked();
        cx.advance_clock(STEP);
        cx.run_until_parked();
        let start = Instant::now();
        let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
        drawn += start.elapsed();
    }
    drawn.as_secs_f64() * 1000.0 / f64::from(frames)
}

pub(super) fn zoom(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    // 1000 and 640 wide, and a window large enough for 200% (`zoom::fits`).
    for (width, height) in [(1000.0f32, 640.0f32), (640.0, 640.0), (1440.0, 900.0)] {
        let config = base.clone();
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_secs(3));
        let (points, scale, _) = laid_out(cx, window);
        assert_eq!(points, width, "100% is the window's own points");

        // One step with a terminal in front: the window lays out once, and the shell gets its new grid once, after the
        // terminal's wait for the size to hold.
        let grid = |cx: &mut VisualTestAppContext| {
            handle.update(cx, |w, _, cx| w.terminal(0).map(|terminal| terminal.read(cx).grid())).unwrap()
        };
        let idle_before = draws(cx, window, 60);
        let mut grids = vec![grid(cx)];
        cx.update(|cx| zoom::set(1.25, cx));
        let start = Instant::now();
        let mut frames = 0;
        let mut slowest = Duration::ZERO;
        for _ in 0..30 {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
            let at = Instant::now();
            let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
            slowest = slowest.max(at.elapsed());
            frames += 1;
            grids.push(grid(cx));
            thread::sleep(Duration::from_millis(5));
        }
        let took = start.elapsed();
        settle(cx, window, Duration::from_secs(2));
        grids.push(grid(cx));
        grids.dedup();
        let idle_after = draws(cx, window, 60);
        println!(
            "[measure] zoom 100% -> 125% at {width}: {frames} frames in {:.1} ms, slowest draw {:.2} ms, grids {grids:?}; \
             idle draw {idle_before:.2} ms at 100%, {idle_after:.2} ms at 125%",
            took.as_secs_f64() * 1000.0,
            slowest.as_secs_f64() * 1000.0,
        );
        // A window at its minimum width has no room for 125%, and stays as it is.
        let resizes = if zoom::fits(1.25, size(px(width), px(height)), zoom::laid_out_min()) > 1.0 { 2 } else { 1 };
        assert_eq!(grids.len(), resizes, "one resize of the shell for a zoom step, not one a frame: {grids:?}");

        for level in [0.8f32, 1.0, 1.5, 2.0] {
            cx.update(|cx| zoom::set(level, cx));
            // Past the toast that says the zoom, which `zoom-toast` shows.
            wait(cx, window, Duration::from_millis(1700));
            // A window too small for the zoom draws at the most that keeps it 640 by 320 (`zoom::fits`).
            let (points, zoomed, drawn) = laid_out(cx, window);
            let fits = zoom::fits(level, size(px(width), px(height)), zoom::laid_out_min());
            assert_eq!(drawn, fits, "{width} wide at {level}");
            assert!((points - width / fits).abs() < 0.01, "{points} points wide at {level}");
            assert!((zoomed - scale * fits).abs() < 0.001, "{zoomed} pixels a point at {level}");
            assert!(points >= 639.99, "never laid out narrower than the window's minimum: {points}");
            println!("[zoom] {width} wide at {level}: draws at {fits}, {points} points wide");
            let percent = zoom::percent(level);
            save(cx, window, &out.join(format!("zoom-{percent}-terminal-{width}.png")));
            // The Issues page, the tab after the terminal.
            cx.simulate_keystrokes(window, "cmd-]");
            wait(cx, window, Duration::from_millis(400));
            save(cx, window, &out.join(format!("zoom-{percent}-page-{width}.png")));
            cx.simulate_keystrokes(window, "cmd-,");
            wait(cx, window, Duration::from_millis(400));
            save(cx, window, &out.join(format!("zoom-{percent}-settings-{width}.png")));
            cx.simulate_keystrokes(window, "escape");
            wait(cx, window, Duration::from_millis(400));
            cx.simulate_keystrokes(window, "cmd-[");
            wait(cx, window, Duration::from_millis(400));
        }
        // The keys, and the toast that says where they went: one step, and then past what the window fits.
        cx.simulate_keystrokes(window, "cmd-0 cmd-=");
        wait(cx, window, Duration::from_millis(400));
        save(cx, window, &out.join(format!("zoom-toast-{width}.png")));
        cx.simulate_keystrokes(window, "cmd-= cmd-= cmd-= cmd-= cmd-=");
        wait(cx, window, Duration::from_millis(400));
        save(cx, window, &out.join(format!("zoom-toast-larger-{width}.png")));
        cx.update(|cx| zoom::set(1.0, cx));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
        wait(cx, window, Duration::from_millis(300));
    }
}
