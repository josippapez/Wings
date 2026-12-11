//! The desktop app's icons: Lucide's (ISC) and the AI providers' marks (`provider_mark`), see `assets/icons/LICENSE`. Built into
//! the binary.

use std::borrow::Cow;

use gpui::{AnyElement, AssetSource, SharedString, Svg, prelude::*, px, rgb, svg};

macro_rules! icons {
    ($($name:ident = $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($name),*
        }

        impl Icon {
            fn path(self) -> &'static str {
                match self {
                    $(Icon::$name => concat!("icons/", $file, ".svg")),*
                }
            }
        }

        fn bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $file, ".svg") => {
                    Some(include_bytes!(concat!("../assets/icons/", $file, ".svg")))
                })*
                _ => None,
            }
        }
    };
}

icons!(
    Activity = "activity",
    AppWindow = "app-window",
    ArrowDown = "arrow-down",
    ArrowLeft = "arrow-left",
    ArrowRight = "arrow-right",
    Antigravity = "antigravity",
    ArrowUp = "arrow-up",
    ArrowUpDown = "arrow-up-down",
    Bell = "bell",
    Bot = "bot",
    Calendar = "calendar",
    CaseSensitive = "case-sensitive",
    ChartColumn = "chart-column",
    Check = "check",
    Circle = "circle",
    CircleArrowUp = "circle-arrow-up",
    CircleCheck = "circle-check",
    CircleDot = "circle-dot",
    CircleDotDashed = "circle-dot-dashed",
    CircleX = "circle-x",
    ChevronDown = "chevron-down",
    Claude = "claude",
    Clock = "clock",
    Code = "code",
    Codex = "codex",
    ChevronRight = "chevron-right",
    Columns = "columns-2",
    Copy = "copy",
    Cursor = "cursor",
    Ellipsis = "ellipsis",
    ExternalLink = "external-link",
    EyeOff = "eye-off",
    FileText = "file-text",
    FlaskConical = "flask-conical",
    Folder = "folder",
    FolderPlus = "folder-plus",
    FolderOpen = "folder-open",
    FolderTree = "folder-tree",
    Gauge = "gauge",
    GitBranch = "git-branch",
    GitCompareArrows = "git-compare-arrows",
    GitFork = "git-fork",
    GitGraph = "git-graph",
    GitMerge = "git-merge",
    GitPullRequest = "git-pull-request",
    GitPullRequestClosed = "git-pull-request-closed",
    GitPullRequestDraft = "git-pull-request-draft",
    Globe = "globe",
    Grok = "grok",
    Inbox = "inbox",
    Keyboard = "keyboard",
    Layers = "layers",
    List = "list",
    ListTree = "list-tree",
    ListTodo = "list-todo",
    Maximize = "maximize-2",
    MessageSquare = "message-square",
    MessageSquareText = "message-square-text",
    Minimize = "minimize-2",
    Minus = "minus",
    Opencode = "opencode",
    PanelBottom = "panel-bottom",
    PanelLeft = "panel-left",
    PanelRight = "panel-right",
    Palette = "palette",
    Pencil = "pencil",
    PictureInPicture = "picture-in-picture-2",
    Pin = "pin",
    PinOff = "pin-off",
    Plus = "plus",
    Puzzle = "puzzle",
    RefreshCw = "refresh-cw",
    Regex = "regex",
    Reply = "reply",
    Rows = "rows-2",
    RotateCcwClock = "rotate-ccw-clock",
    Rows3 = "rows-3",
    ScrollText = "scroll-text",
    Search = "search",
    SearchX = "search-x",
    Server = "server",
    Monitor = "monitor",
    Moon = "moon",
    Sun = "sun",
    Settings = "settings",
    SlidersHorizontal = "sliders-horizontal",
    Sparkles = "sparkles",
    SquareKanban = "square-kanban",
    SquarePlus = "square-plus",
    SquarePen = "square-pen",
    SquareTerminal = "square-terminal",
    StickyNote = "sticky-note",
    Terminal = "terminal",
    TextCursor = "text-cursor",
    TextWrap = "text-wrap",
    Timer = "timer",
    Trash = "trash",
    Type = "type",
    User = "user",
    Wrench = "wrench",
    X = "x",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// The mark and colour of an AI provider, the one table every place that shows one reads: the sidebar, Settings, a plugin's
/// `Icon` node and the chat's agent picker. `id` is an agent's or a plugin's id, or a provider as `<plugin>/<id>`.
pub fn provider_mark(id: &str) -> Option<(Icon, u32)> {
    Some(match id.split('/').next()? {
        "claude" | "claude-code" => (Icon::Claude, crate::theme::claude()),
        "antigravity" | "agy" => (Icon::Antigravity, 0x3186ff),
        "opencode" => (Icon::Opencode, crate::theme::foreground()),
        "codex" => (Icon::Codex, crate::theme::foreground()),
        "cursor" => (Icon::Cursor, crate::theme::foreground()),
        "grok" => (Icon::Grok, crate::theme::foreground()),
        _ => return None,
    })
}

/// `icon`, `size` points square, in `color`.
pub fn icon(icon: Icon, size: f32, color: u32) -> Svg {
    svg()
        .path(icon.path())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// A disclosure's chevron, `key`'s: right while closed, down while open, and turning between them as it flips, as the
/// desktop's `transition-transform` did. It swapped from one to the other before. GPUI draws the turn's end at once
/// under Reduce motion.
pub fn disclosure(key: impl Into<gpui::ElementId>, open: bool, size: f32, color: u32) -> gpui::AnyElement {
    use gpui::{Animation, AnimationExt, Transformation, radians};
    let key = key.into();
    let chevron = icon(Icon::ChevronRight, size, color);
    match crate::ui::motion::flips(&key, open) {
        0 => chevron.with_transformation(Transformation::rotate(radians(turn(open, 1.0)))).into_any_element(),
        flipped => {
            let ease = crate::ui::motion::cubic_bezier(crate::ui::motion::EASE);
            chevron
                .with_animation(gpui::ElementId::NamedInteger(format!("disclosure-{key}").into(), flipped as u64), Animation::new(DISCLOSURE).with_easing(ease), move |chevron, t| {
                    chevron.with_transformation(Transformation::rotate(radians(turn(open, t))))
                })
                .into_any_element()
        }
    }
}

/// Tailwind's `transition` time.
const DISCLOSURE: std::time::Duration = std::time::Duration::from_millis(150);

/// How far a disclosure's chevron has turned, in radians, `t` of the way to `open`.
fn turn(open: bool, t: f32) -> f32 {
    let quarter = std::f32::consts::FRAC_PI_2;
    if open { quarter * t } else { quarter * (1.0 - t) }
}

/// A plugin's icon, as the desktop's `PluginGlyph`: the built-in icon its manifest names (one of
/// `plugin-icons.json`), else the plugin's own SVG, else a globe for a name it doesn't know or a puzzle piece when it
/// names none.
pub fn plugin_glyph(name: &str, own: Option<&str>, size: f32, color: u32) -> AnyElement {
    let named = match name {
        "clock" => Some(Icon::Clock),
        "globe" => Some(Icon::Globe),
        "calendar" => Some(Icon::Calendar),
        "chart" => Some(Icon::ChartColumn),
        "list" => Some(Icon::List),
        "git-compare" => Some(Icon::GitCompareArrows),
        "git-graph" => Some(Icon::GitGraph),
        "git-branch" => Some(Icon::GitBranch),
        "folder-tree" => Some(Icon::FolderTree),
        "message" => Some(Icon::MessageSquareText),
        "scroll" => Some(Icon::ScrollText),
        "kanban" => Some(Icon::SquareKanban),
        "gauge" => Some(Icon::Gauge),
        "activity" => Some(Icon::Activity),
        "timer" => Some(Icon::Timer),
        "server" => Some(Icon::Server),
        "terminal" => Some(Icon::SquareTerminal),
        "todo" => Some(Icon::ListTodo),
        "puzzle" => Some(Icon::Puzzle),
        "sparkles" => Some(Icon::Sparkles),
        _ => None,
    };
    let (glyph, _drew) = match (provider_mark(name), named, own) {
        (Some((glyph, own_color)), _, _) => (icon(glyph, size, own_color).into_any_element(), name),
        (None, Some(glyph), _) => (icon(glyph, size, color).into_any_element(), name),
        (None, None, Some(own)) => (
            svg()
                .data(own.as_bytes())
                .size(px(size))
                .flex_none()
                .text_color(rgb(color))
                .into_any_element(),
            "own",
        ),
        (None, None, None) if name.is_empty() => {
            (icon(Icon::Puzzle, size, color).into_any_element(), "puzzle")
        }
        (None, None, None) => (icon(Icon::Globe, size, color).into_any_element(), "globe"),
    };
    // Tests find where each plugin icon was drawn, as `plugin-glyph:<name>`, `:own` for the plugin's SVG.
    #[cfg(feature = "test-support")]
    return gpui::div()
        .relative()
        .flex_none()
        .child(glyph)
        .children(crate::ui::spot(|| format!("plugin-glyph:{_drew}")))
        .into_any_element();
    #[cfg(not(feature = "test-support"))]
    glyph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ai_provider_has_one_mark_and_colour_whatever_id_names_it() {
        let claude = (Icon::Claude, crate::theme::claude());
        for id in ["claude", "claude-code", "claude-code/claude"] {
            assert_eq!(provider_mark(id), Some(claude), "{id}");
        }
        for id in ["antigravity", "agy", "antigravity/agy"] {
            assert_eq!(provider_mark(id), Some((Icon::Antigravity, 0x3186ff)), "{id}");
        }
        for (id, glyph) in [("opencode", Icon::Opencode), ("codex", Icon::Codex), ("cursor", Icon::Cursor), ("grok", Icon::Grok)] {
            assert_eq!(provider_mark(id), Some((glyph, crate::theme::foreground())), "{id}");
        }
        assert_eq!(provider_mark("clock"), None);
    }

    #[test]
    fn a_disclosure_chevron_turns_a_quarter_only_when_it_flips() {
        let key = gpui::ElementId::Name("disclosure-test".into());
        assert_eq!(crate::ui::motion::flips(&key, false), 0, "shown closed: no turn");
        assert_eq!(crate::ui::motion::flips(&key, false), 0);
        assert_eq!(crate::ui::motion::flips(&key, true), 1, "opened: a turn");
        assert_eq!(crate::ui::motion::flips(&key, true), 1, "the same turn while it runs");
        assert_eq!(crate::ui::motion::flips(&key, false), 2, "closed again: another");
        let quarter = std::f32::consts::FRAC_PI_2;
        assert_eq!((turn(true, 0.0), turn(true, 0.5), turn(true, 1.0)), (0.0, quarter / 2.0, quarter));
        assert_eq!((turn(false, 0.0), turn(false, 1.0)), (quarter, 0.0));
    }
}

