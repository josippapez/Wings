//! The Chat and Terminals views: the switch in the title bar, Chat's project bar in its row, and Chat's empty state.
use super::*;

/// `-- <out-dir> views-<scene>[-light]`: `terminals`, `chat`, `chat-hidden-sidebar`, `chat-empty` or `settings` (Settings, General, with the Feature previews card), at 1000 and 640 points.
pub(super) fn views(cx: &mut VisualTestAppContext, base: &Config, out: &Path, scene: &str) {
    let scene = scene.trim_end_matches("-light");
    for width in [1000.0, 640.0] {
        let config = base.clone();
        let height = if scene == "settings" { 1000.0 } else { 640.0 };
        let handle = cx
            .open_offscreen_window(size(px(width), px(height)), move |window, cx| {
                cx.new(|cx| Workspace::new(config, window, cx))
            })
            .expect("open an offscreen window");
        let window: AnyWindowHandle = handle.into();
        settle(cx, window, Duration::from_millis(1500));
        let name = scene.to_owned();
        handle
            .update(cx, |w, window, cx| match name.as_str() {
                "chat-empty" => w.shot_chat_blank(window, cx),
                "settings" => w.shot_view(false, None, false, window, cx),
                name => w.shot_view(name.starts_with("chat"), Some(("demo", "fixture")), name.ends_with("hidden-sidebar"), window, cx),
            })
            .unwrap();
        if scene == "settings" {
            cx.simulate_keystrokes(window, "cmd-,");
        }
        settle(cx, window, Duration::from_millis(800));
        let light = if std::env::var("SHOT_THEME").is_ok_and(|name| name == "light") { "-light" } else { "" };
        save(cx, window, &out.join(format!("views-{scene}{light}-{width}.png")));
        let _ = cx.update_window(window, |_, window, _| window.remove_window());
    }
}
