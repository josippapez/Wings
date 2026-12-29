//! The tree a page sends, parsed from its JSON and checked, so the view draws only what it knows and a page can't
//! make it hold or draw more than these limits.
//!
//! A page's host components are `wings-plugin-ui/native`'s: a component with named parts (a page's toolbar, an empty
//! state's description) sends each part as a `Slot` child, and a component the host doesn't know is dropped with
//! everything in it.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::fmt;

pub mod code;
pub mod diagram;
mod kit;
mod picture;
pub mod prompt_rail;
mod sunburst;
mod svg;
mod tab_strip;
pub use code::Code;
pub use diagram::Diagram;
pub use picture::{Picture, ZOOM_STEP, Zoom, room_in as picture_room, valid_id as valid_image_id};
pub use prompt_rail::PromptRail;
pub use sunburst::{Geometry, Hit, Sunburst, Wedge};
pub use svg::Svg;
pub use tab_strip::{GroupTone, Tab, TabGroup, TabItem, TabStrip};

/// The largest tree JSON the host parses.
pub const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_NODES: usize = 20_000;
pub const MAX_DEPTH: usize = 32;
/// A longer text is cut to this many characters: a long paragraph of a chat's reply fits.
pub const MAX_TEXT_CHARS: usize = 20_000;
const MAX_HANDLER_BYTES: usize = 64;
/// A select shows this many of its options; the rest are dropped.
pub const MAX_OPTIONS: usize = 200;
/// The most children a `Scroll`'s `track` names.
const MAX_TRACKED: usize = 2_000;
/// A text input holds this many characters of what the page gave it. The rest of the page's text is cut to
/// `MAX_TEXT_CHARS`, which would cut what the person typed in a long field.
pub const MAX_INPUT_CHARS: usize = 200_000;

#[derive(Debug, PartialEq, Eq)]
pub enum TreeError {
    TooLarge,
    TooManyNodes,
    TooDeep,
    Invalid(String),
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TreeError::TooLarge => write!(f, "the page's tree is over {MAX_JSON_BYTES} bytes"),
            TreeError::TooManyNodes => write!(f, "the page's tree has over {MAX_NODES} nodes"),
            TreeError::TooDeep => write!(f, "the page's tree is nested over {MAX_DEPTH} deep"),
            TreeError::Invalid(why) => write!(f, "the page's tree isn't valid: {why}"),
        }
    }
}

impl std::error::Error for TreeError {}

/// A string a component prop can pick from, by its name in ui.d.ts.
trait Choice: Sized {
    fn choose(text: &str) -> Option<Self>;
}

macro_rules! choice {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name {
            #[default]
            $($variant),+
        }

        impl Choice for $name {
            fn choose(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

// The first variant of each is what a missing or unknown value means, as in ui.d.ts.
choice!(Gap { M = "m", None = "none", Xs = "xs", S = "s", L = "l" });
choice!(Align { Center = "center", Start = "start", Baseline = "baseline" });
choice!(Justify { Start = "start", End = "end", Between = "between", Center = "center" });
choice!(Edge { None = "none", Top = "top", Bottom = "bottom" });
choice!(
    /// `field` is native.js's own, for a `Field`'s label and hint.
    TextSize { Normal = "normal", Small = "small", Tiny = "tiny", Large = "large", Field = "field" }
);
choice!(Weight { Normal = "normal", Medium = "medium", Strong = "strong" });
choice!(
    /// The names `Icon` draws.
    IconName {
        Check = "check", ChevronDown = "chevron-down", Copy = "copy", Trash = "trash", Claude = "claude",
        Antigravity = "antigravity", Opencode = "opencode", Codex = "codex", Cursor = "cursor", Grok = "grok",
    }
);
choice!(
    /// A button's `size`, as plugin-ui.css's `.w-button[data-size]`.
    ButtonSize { Default = "default", Xs = "xs", Sm = "sm", Lg = "lg", Icon = "icon", IconXs = "icon-xs", IconSm = "icon-sm", IconLg = "icon-lg" }
);
choice!(
    /// The variants of both `Button` and `Badge`.
    Variant { Default = "default", Secondary = "secondary", Outline = "outline", Ghost = "ghost", Destructive = "destructive", Link = "link" }
);

/// A colour that says something. A text or badge without one has the plain colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Muted,
    Info,
    Success,
    Warn,
    Danger,
    /// Purple, as GitHub marks what is merged or done.
    Merged,
}

impl Choice for Tone {
    fn choose(text: &str) -> Option<Self> {
        Some(match text {
            "muted" => Tone::Muted,
            "info" => Tone::Info,
            "success" => Tone::Success,
            "warn" => Tone::Warn,
            "danger" => Tone::Danger,
            "merged" => Tone::Merged,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub children: Vec<Node>,
    /// The page lays itself out edge to edge with no padding, as a `{ fill: true }` page does on the desktop.
    pub fill: bool,
    /// The colours the page paints in place of the app's, as a mod's theme gave them. None paints in the app's.
    pub palette: Option<crate::theme::Palette>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// A string a component holds, like a button's label.
    Str {
        id: u64,
        text: String,
    },
    Slot(Slot),
    Page(Page),
    Toolbar(Toolbar),
    Stack(Stack),
    Row(Row),
    Text(Text),
    Button(Button),
    Notice(Notice),
    Toast(Toast),
    Spinner(Spinner),
    Checkbox(Checkbox),
    Confirm(Confirm),
    Badge(Badge),
    Empty(Empty),
    Loading(Loading),
    Card(Card),
    Heading(Heading),
    Dot(Dot),
    Gauge(Gauge),
    Meter(Meter),
    Board(Board),
    BoardRow(List),
    BoardColumn(BoardColumn),
    List(List),
    ListItem(ListItem),
    Disclosure(Disclosure),
    Select(Select),
    Chips(Select),
    TabStrip(TabStrip),
    Combobox(Combobox),
    Menu(Menu),
    ListButton(ListButton),
    SearchField(SearchField),
    Input(Input),
    Icon(Icon),
    Svg(Svg),
    Image(Picture),
    Diagram(Diagram),
    Graph(Graph),
    Avatar(Avatar),
    Skeleton(Skeleton),
    Scroll(Scroll),
    Split(Split),
    ByWidth(ByWidth),
    Bar(Bar),
    Table(Table),
    Sunburst(Sunburst),
    PromptRail(PromptRail),
    Dialog(Dialog),
    Sheet(Sheet),
    HoverCard(HoverCard),
    PopupMenu(PopupMenu),
    Terminal(Terminal),
    OpenedTab(OpenedTab),
    WebView(WebView),
    Code(Code),
    Actions(Actions),
}

/// What it holds in `wide` while it is at least `below` points wide, else what it holds in `narrow`: one layout for a
/// roomy place and another for a cramped one, as the address row of a Browser pane beside a chat takes a second line.
#[derive(Clone, Debug, PartialEq)]
pub struct ByWidth {
    pub id: u64,
    pub below: f32,
    pub wide: Vec<Node>,
    pub narrow: Vec<Node>,
}

/// A dialog's or a confirm's buttons, as the app lays them out: at the end of the line, the ones that dismiss first and
/// in the ghost variant, then the ones that act.
#[derive(Clone, Debug, PartialEq)]
pub struct Actions {
    pub id: u64,
    pub children: Vec<Node>,
}

/// A named part of the component it's in.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: String,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: u64,
    pub toolbar: Vec<Node>,
    pub flush: bool,
    pub body: Vec<Node>,
    /// `onTextScale`: the page sizes its own text, so Cmd-+, Cmd-- and Cmd-0 send it `{ "step": "bigger" | "smaller" |
    /// "reset" }` while its tab has the keyboard, in place of changing the terminals' font.
    pub on_text_scale: Option<String>,
    /// `shortcuts` and `onShortcut`: keys the page takes for itself while its tab has the keyboard, even ones Wings binds
    /// (Cmd-T, Cmd-W, Cmd-[), routed to the page before Wings' own actions: it hears `{ "key": "<the key as it wrote it>" }`.
    pub claims: Vec<Claim>,
    pub on_shortcut: Option<String>,
    /// What Wings draws behind the whole page in place of its plain ground (`backdrop`), where the page fills a tab.
    pub backdrop: Option<Backdrop>,
    /// `column`: the width in points of the one centred column the body is set in and the toolbar's content lines up
    /// with. A reading page (a detail view, a form) has one; a wide page (a list, a board) doesn't.
    pub column: Option<f32>,
    /// The `toasts` slot: small cards floating over the body's foot, which don't scroll with it.
    pub toasts: Vec<Node>,
}

/// A page's `backdrop`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backdrop {
    /// `"gradient:<preset>"`: a slow shader in the page's colours, `ember`, `ink`, `contour`, `dither`, `sunrise`, `low-mist`, `marble`, `terraces` or `ember-pixels` (`gradients`).
    Gradient(crate::gradients::Preset),
}

impl Backdrop {
    /// The backdrop a page's `backdrop` names, if Wings draws it. The names of the backdrops before the shaders still
    /// give one: every `pixels` is Dither dusk, as the pixel patterns' dithered look went, and every old gradient is
    /// Ember haze.
    fn named(name: &str) -> Option<Backdrop> {
        use crate::gradients::{Preset, RETIRED_GRADIENTS};
        if name == "pixels" || name.starts_with("pixels:") {
            return Some(Backdrop::Gradient(Preset::Dither));
        }
        let preset = name.strip_prefix("gradient:")?;
        match Preset::named(preset) {
            Some(preset) => Some(Backdrop::Gradient(preset)),
            None => RETIRED_GRADIENTS.contains(&preset).then_some(Backdrop::Gradient(Preset::Ember)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toolbar {
    pub id: u64,
    pub title: Vec<Node>,
    pub filters: Vec<Node>,
    pub actions: Vec<Node>,
}

/// What a `Stack` with `tile` is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Icon,
    Success,
    Danger,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub id: u64,
    pub gap: Gap,
    pub grow: bool,
    /// `fill: true`: it takes what is left of its parent's height and no more, so a `Scroll` in it scrolls rather than push
    /// what follows out of view. A `grow` stack keeps the height of what it holds.
    pub fill: bool,
    /// A fixed width in points, for a column beside others.
    pub width: Option<f32>,
    /// At most this wide, centred: a reading column, as plugin-ui.css's `.w-stack[data-max-width]`.
    pub max_width: Option<f32>,
    /// `enter: "rise"`: a child that wasn't there before fades in and rises into place, as a chat's new message does.
    pub enter: bool,
    /// `exit: "fade"`: a child that leaves fades out while its height eases to nothing, a child that arrives grows into its
    /// room, and one whose height changes eases to the new one, so the others glide instead of jumping.
    pub exit: bool,
    /// `markdown: true`: what it holds was written as Markdown, and a copy of it is.
    pub markdown: bool,
    /// `links: true`: every `Text` in it finds Wings' links, as one with `links: true` does.
    pub links: bool,
    /// `hoverGroup: true`: the `showOnHover` texts in it show while the pointer is on it.
    pub hover_group: bool,
    /// `find: "words"`: the words are marked wherever a text or code in it holds them, in any case, as a search's hits. A
    /// stack inside it with `findCurrent: true` marks them as the hit in use.
    pub find: Option<String>,
    pub find_current: bool,
    /// What to send back to the page when the right mouse button is pressed inside it: where, which of its children was
    /// under the pointer and what link or code was (`onContextMenu`).
    pub on_context_menu: Option<String>,
    /// Set only by a component the app lays out (`ListRow`, `Section`), never by a page: in by a `ListButton`'s border and
    /// padding, so what it holds lines up with the list buttons beside it without being a button.
    pub inset: bool,
    /// Set only by a `Section`: at most this wide from its left edge, so a description reads at a measure without being
    /// centred as a `maxWidth` column is.
    pub measure: Option<f32>,
    /// Set only by a `ListRow` with a `trailing` control: its words keep at least this share of the row's width, so a wide
    /// control goes under them instead of squeezing them to a letter a line.
    pub min_share: Option<f32>,
    /// `minWidth`: never narrower than this many points, so in a row that wraps what stands beside it goes on the next line
    /// instead of squeezing it.
    pub min_width: Option<f32>,
    /// `quote: true`: a bar down its left edge and what it holds set in from it, as a Markdown quote is drawn. The bar is
    /// part of the box, so it runs the quote's whole height and a selection never copies it.
    pub quote: bool,
    /// `scroll: true`: what it holds is kept whole on its lines and scrolls sideways as one when it is wider than its place,
    /// with a thin thumb under it, as a `Code` with `scroll` does; a wheel up or down passes on. Its children are as wide as
    /// the widest, so a diff's bands in it line up and keep their tint to the end of the longest line.
    pub scroll: bool,
    /// `tile`: a small box for an icon, centred in it: `"icon"` is a 22 point sunk square with 6 point corners (a Live card's
    /// kind), `"success"` and `"danger"` a 15 point circle tinted in that tone (a finished call's mark).
    pub tile: Option<Tile>,
    /// `pt`: room above it in points, as a heading has in a column of Markdown.
    pub pt: Option<f32>,
    /// `floatBottom: true`: out of the flow, over the foot of its parent, centred, so a small control (a round "to the latest"
    /// button) sits over a scroll area without taking a row of its own.
    pub float_bottom: bool,
    /// `floatTop: true`: out of the flow, over the top of its parent, as far in as a Bar's content, so a row (the chat's
    /// usage pills under a panel above it) sits over a scroll area that runs under it.
    pub float_top: bool,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: u64,
    pub gap: Gap,
    pub align: Align,
    pub justify: Justify,
    pub wrap: bool,
    pub grow: bool,
    /// `scroll: true`: one line that scrolls sideways when it is wider than its place, never wrapping, and a wheel up or
    /// down over it moves it sideways too. A strip of thumbnails.
    pub scroll: bool,
    /// `reveal: index`, with `scroll`: the `index`th child is scrolled as little as brings it into view whenever the index
    /// changes, as a strip's current thumbnail is.
    pub reveal: Option<usize>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub id: u64,
    pub tone: Option<Tone>,
    pub size: TextSize,
    pub weight: Weight,
    pub mono: bool,
    /// `italic: true`: slanted, as Markdown's emphasis is. Only a nested `Text` inside a line draws it.
    pub italic: bool,
    /// `strike: true`: a line through it, as Markdown's `~~words~~`. Only a nested `Text` inside a line draws it.
    pub strike: bool,
    pub truncate: bool,
    /// `shrink: "last"`: beside other text in a row, it keeps its width while they have any to give.
    pub shrink_last: bool,
    /// `expandable: true` with `truncate`: the app adds More after the text while it is cut short, and Less once it
    /// is opened, so a page never guesses from its length whether it fits.
    pub expandable: bool,
    pub clamp: bool,
    pub grow: bool,
    /// What to send back to the page when the text is clicked, for a link inside a line of text.
    pub on_click: Option<String>,
    /// The hover text, drawn as the app's tooltip.
    pub title: Option<String>,
    /// It pulses softly, as a shimmer does, while something it names is under way, like "Thinking".
    pub shimmer: bool,
    /// `mark: true`: a word a search found, marked as Past sessions marks it.
    pub mark: bool,
    /// `showOnHover: true`: inside a `Stack` with `hoverGroup: true`, drawn only while the pointer is on that stack. It keeps
    /// its room, and a screen reader reads it.
    pub show_on_hover: bool,
    /// Milliseconds since the epoch: the text ends with how long ago that was, counting up while it shows, as in
    /// "Running pnpm test · 16s". The app counts, so the page needn't send a new tree each second.
    pub since: Option<i64>,
    /// `links: true`: words in it that a plugin that is on declares in `contributes.links` are links to that plugin.
    pub links: bool,
    /// `select: false`: it can't be selected, so a copy of what is around it leaves it out, as a code block's language.
    pub select: bool,
    /// `href`: the `https:` address a link inside a line goes to, or the absolute path of a local file it opens, which a
    /// right-click on it tells the page (`onContextMenu`). The page still opens it with its `onClick`.
    pub href: Option<String>,
    pub children: Vec<Node>,
}

/// A terminal the agent of the page's tab opened, by its pane id, drawn live where the node is, `height` points tall.
/// The app draws only a terminal it handed to that tab, and nothing for any other.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub id: u64,
    pub pane: String,
    pub height: f32,
    /// Takes the height its container leaves (the whole column of a docked split, shared with the others in it), not `height`.
    pub fill: bool,
}

/// An `OpenedTab`: a tab the page opened for its agent (`tabs` it hears), by its id, drawn live where the node is: the tab's own page, in a
/// layer of the window, so what it does never draws this page again. `height` points tall, or the room its container
/// leaves with `fill`. The app draws only a tab it handed to this page, and a line for any other.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenedTab {
    pub id: u64,
    pub tab: String,
    pub height: f32,
    pub fill: bool,
}

/// A web page drawn by the system's web engine where the node is, for a plugin whose manifest asks for `webView`. Wings
/// keeps the engine's view by `name` while the page sends the node, so a new tree never loads the page again: `url` is
/// only where it starts, and `command` (one, or a list of them in the order sent, each run once: those whose `token` is
/// past the last one run) loads, goes back or forward, reloads or stops. A list lets a page send two before its next
/// tree goes out (an agent's step and a click) without dropping one. `onState` hears where it is: `{ url, title,
/// loading, canGoBack, canGoForward, error }`.
#[derive(Clone, Debug, PartialEq)]
pub struct WebView {
    pub id: u64,
    pub name: String,
    pub url: Option<String>,
    pub commands: Vec<WebCommand>,
    /// `keepData: false` keeps its cookies and site data only while Wings runs, in a store apart from the kept one.
    pub keep_data: bool,
    /// `partition` keeps its cookies and site data in a store of the plugin's named so, apart from its other web views'
    /// (`web::Profile::with_partition`): 1 to 32 of `a-z`, `0-9` and `-`. Empty is the plugin's one store.
    pub partition: String,
    pub height: f32,
    pub fill: bool,
    pub on_state: Option<String>,
    /// Hears what a command that answers (`eval`, `snapshot`, `network`, `emulate`, `styles`...) came to: `{ token, value }`
    /// or `{ token, error }`.
    pub on_result: Option<String>,
    /// Draws no place and takes no room, yet its view is made and keeps its commands and tellings: a tab in the
    /// background.
    pub hidden: bool,
    /// With `hidden`: the engine keeps it rendering, so screenshots and scripts work on it.
    pub live: bool,
    /// The view the engine already made for a window another of the page's views opened (`onPopup`'s `popup`): the node
    /// takes it, with its opener, rather than loading `url`.
    pub popup: Option<u64>,
    /// Hears a window the page opens (`target="_blank"`, `window.open`, a Cmd-click): `{ url, background, popup }` for one
    /// to show as a tab, `popup` the view made for it; `{ url, blocked: true }` for one opened with no click. A view with
    /// none of it loads such a link in itself.
    pub on_popup: Option<String>,
    /// Hears that the page closed its own window (`window.close()` in a window a script opened).
    pub on_close: Option<String>,
    /// Hears each download's state: `{ id, url, name, path, state, received, total, error }`. A view with none downloads
    /// nothing.
    pub on_download: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebCommand {
    pub go: WebGo,
    pub token: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebGo {
    Load(String),
    Back,
    Forward,
    /// Loads the page again; with `ignore_cache` everything it loads comes from the network rather than the cache (WebKit
    /// revalidates each with the server instead, which it calls a reload from the origin).
    Reload { ignore_cache: bool },
    Stop,
    /// Runs `script`, the body of an async function, in the page's own world (`page`, where its scripts' variables are)
    /// or one of the plugin's that sees only the page's document, and answers what it returns, as JSON.
    Eval { script: String, page: bool },
    /// A picture of the page, as a PNG.
    Snapshot(WebShot),
    /// Answers the page's open `alert`, `confirm` or `prompt` (`State::dialog`): OK with `text` for a prompt, or Cancel.
    Dialog { accept: bool, text: Option<String> },
    /// The page's recent console messages and `fetch`/`XMLHttpRequest` calls, for a plugin that may run scripts.
    Logs,
    /// Clicks the button of the extension of this id for the page: its popup opens next to the button, or it hears the
    /// click. Only right after your click in the page (`web::needs_click`).
    Extension(String),
    /// Puts files in a file input of the page (Chromium only): the one a `ref` of the plugin's helper or a `selector` names.
    /// Each file is a path, which the app checks against the folders a plugin may reach (`web::policy`), or passed inline.
    Upload { reference: Option<String>, selector: Option<String>, files: Vec<WebFile> },
    /// A fresh picture of the page against the PNG at `baseline` (Chromium only): how many pixels differ by more than
    /// `threshold` (0 to 1 of a channel's 255), for all of it or the `clip` in CSS pixels (`[x, y, width, height]`). The
    /// picture it took goes to `current` and the picture of the differences to `diff`, when they say where.
    ScreenshotDiff { baseline: String, threshold: f64, clip: Option<[f64; 4]>, current: Option<String>, diff: Option<String> },
    /// A recording of the page as an .mp4 (Chromium only).
    Record(WebRecord),
    /// Acts on a file the page's views downloaded (`onDownload`'s `id`), never on another path.
    Download { id: u64, act: WebDownload },
    /// Real mouse and keyboard input, sent in order (Chromium only): what the page hears is trusted (`isTrusted`), as the
    /// person's own. Checked as a script is, and refused on a page that shows a password or card field.
    Input(Vec<WebInput>),
    /// The page's requests, kept as they came (Chromium only): a list, filtered, or one request's headers and, on ask, its
    /// response body.
    Network(WebNetwork),
    /// What the page is told it shows on (Chromium only): a viewport, media features, a slow network or processor, another
    /// user agent, as `web::chromium::emulate` reads the `set` and names what it can't take.
    Emulate(Map<String, Value>),
    /// The CSS rules that match an element of the page (Chromium only), the one a `ref` of the plugin's helper names, and
    /// its computed values: a few, those of `properties` and those the rules set.
    Styles { reference: String, properties: Vec<String> },
    /// The page printed to a PDF file (Chromium only), refused on a page that showed a password, card or one-time-code
    /// field, as a PDF can't have them painted over.
    Pdf(WebPdf),
    /// Fake responses to the data the tab's scripts ask for, on the site it is on (Chromium only): a list replaces all of
    /// them, an empty one takes them off, and none only answers which are in force. What each holds is read where it is
    /// used, which names what it can't take (`web::chromium::mock`).
    Mock(Option<Vec<Map<String, Value>>>),
    /// Logpoints in the page's scripts (Chromium only): an agent's code that runs where a line does and logs what it comes
    /// to, so it is checked as a script in the page's own world is. A list replaces all of the tab's, an empty one takes them
    /// off, and none only answers which are in force; what each holds is read where it is used (`web::chromium::logpoint`).
    Logpoints(Option<Vec<Map<String, Value>>>),
    /// A memory snapshot of the page, or what one says (Chromium only).
    Memory(WebMemory),
    /// The person's choice about the page's certificate notice (`State::certificate`): open the site anyway, for this run,
    /// or give up the load. Only right after the person's click (`web::needs_click`), so no script and no agent decides it.
    Certificate { proceed: bool },
    /// Looks for `text` in the page and marks the matches. `again` goes on to the next (or, with `forward: false`, the
    /// previous) match of the same text, a fresh search otherwise. The result comes back in `State::find`.
    Find { text: String, forward: bool, again: bool },
    /// Ends the page's search and clears its marks.
    StopFind,
    /// Zooms the page one step, or back to 100%, for this view only. The level comes back in `State::zoom`.
    Zoom(WebZoom),
    /// Opens the engine's inspector for the page: Chromium's DevTools in a window of its own, and for WebKit Safari's
    /// Develop menu, which `State::inspectable` says is on.
    Inspect,
}

/// What a `snapshot` command is of, and where it goes. Anything but the default (what shows, in the plugin's screenshots)
/// is Chromium's only.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WebShot {
    /// The whole page, what is scrolled out too.
    pub full_page: bool,
    /// Only `[x, y, width, height]`, in CSS pixels of the viewport, which may reach outside it.
    pub clip: Option<[f64; 4]>,
    /// Saved here at its own resolution, rather than in the plugin's screenshots no bigger than Claude reads.
    pub path: Option<String>,
}

/// What a `pdf` command prints, and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct WebPdf {
    /// Saved here, by a picture's rules (`WebShot::path`); without it, beside the snapshots.
    pub path: Option<String>,
    pub landscape: bool,
    /// The page's background colours and pictures too.
    pub background: bool,
    /// 0.1 to 2 times the page's size.
    pub scale: f64,
    /// Which pages, one based, as `1-5, 8, 11-13`: all of them for none.
    pub page_ranges: Option<String>,
}

/// What a `memory` command does, by its `do`. Paths are as a picture's (`WebShot::path`).
#[derive(Clone, Debug, PartialEq)]
pub enum WebMemory {
    /// Takes one, saved at `path`, or beside the snapshots.
    Take { path: Option<String> },
    /// What grew from one to another.
    Compare { before: String, after: String },
    /// What keeps up to `limit` objects of the class `name` alive in one.
    Retainers { path: String, name: String, limit: usize },
}

/// What a `zoom` command does, by its `do`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebZoom {
    In,
    Out,
    Reset,
}

impl WebZoom {
    /// The step `web::prompts::zoom_after` takes.
    pub fn step(self) -> i8 {
        match self {
            Self::In => 1,
            Self::Out => -1,
            Self::Reset => 0,
        }
    }
}

/// One event of an `input` command, as the DevTools protocol's `Input` domain takes it.
#[derive(Clone, Debug, PartialEq)]
pub enum WebInput {
    /// `Input.dispatchMouseEvent`, at `x`, `y` in CSS pixels of the page's viewport.
    Mouse { kind: &'static str, x: f64, y: f64, button: &'static str, buttons: u32, click_count: u32, modifiers: u32 },
    /// `Input.dispatchKeyEvent`.
    Key { kind: &'static str, key: String, code: String, vk: u32, text: Option<String>, modifiers: u32, commands: Vec<&'static str> },
    /// `Input.insertText`: typed text in one go, as an input method makes it.
    Text(String),
}

/// What a `network` command asks.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WebNetwork {
    /// Only requests whose address holds this.
    pub url: Option<String>,
    /// `2xx`, `3xx`, `4xx`, `5xx`, an exact status like `404`, or `failed`.
    pub status: Option<String>,
    /// A resource type: `Document`, `XHR`, `Fetch`, `Script`, `Image`...
    pub kind: Option<String>,
    /// Only requests that began after this time, in milliseconds since 1970.
    pub since: Option<f64>,
    /// The most requests listed, the newest.
    pub limit: usize,
    /// One request by its id: its headers.
    pub detail: Option<String>,
    /// With `detail`: its response body too, as text.
    pub body: bool,
}

/// What a `download` command does to a download, by its `do`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebDownload {
    /// Shows the file in Finder.
    Reveal,
    /// Opens the finished file in its app, as a double click in Finder does.
    Open,
    /// Stops one under way and drops what it wrote.
    Cancel,
}

/// A file an `upload` command gives the page.
#[derive(Clone, Debug, PartialEq)]
pub enum WebFile {
    /// By its path: absolute, or relative to the plugin's web folder.
    Path(String),
    /// Its bytes, as base64, under a plain name.
    Inline { name: String, data: String },
}

/// What a `record` command does, by its `do`.
#[derive(Clone, Debug, PartialEq)]
pub enum WebRecord {
    /// Starts at most `fps` frames a second into `path`, and ends by itself after `max_ms`.
    Start { path: String, fps: u32, max_ms: u64 },
    Status,
    Stop,
    Cancel,
}

/// The most files an `upload` command names.
const WEB_UPLOAD_FILES_MAX: usize = 20;

/// The most bytes of files an `upload` command passes inline, decoded, together.
const WEB_INLINE_MAX: usize = 10 * 1024 * 1024;

/// The most characters of a path in a command, a `ref` or a selector.
const WEB_PATH_MAX: usize = 4096;

/// The longest a recording may be told to run, and how long when it isn't.
const WEB_RECORD_MAX_MS: u64 = 3_600_000;
const WEB_RECORD_MS: u64 = 900_000;

/// The most events an `input` command carries, and the most characters one `Text` event types.
const WEB_INPUT_EVENTS_MAX: usize = 256;
const WEB_INPUT_TEXT_MAX: usize = 100_000;

/// The most requests a `network` command lists, and when it doesn't say.
const WEB_NETWORK_MAX: usize = 500;
const WEB_NETWORK_LIMIT: usize = 100;

/// The farthest a `snapshot` command's clip reaches, in CSS pixels.
const WEB_CLIP_MAX: f64 = 1_000_000.0;

/// The most bytes of the `set` of an `emulate` command, as JSON.
const WEB_EMULATE_MAX: usize = 4096;

/// The most properties a `styles` command asks for, and the most characters of one's name.
const WEB_PROPERTIES_MAX: usize = 40;
const WEB_PROPERTY_MAX: usize = 64;

/// The most characters of a `pdf` command's `pageRanges`.
const WEB_PAGE_RANGES_MAX: usize = 100;

/// The most fake responses a `mock` command sets, and logpoints a `logpoints` one.
pub const WEB_MOCKS_MAX: usize = 20;
pub const WEB_LOGPOINTS_MAX: usize = 20;

/// The most characters of a class's name in a `memory` command, and objects it asks after, and when it doesn't say.
const WEB_CLASS_MAX: usize = 200;
const WEB_RETAINERS_MAX: u64 = 5;
const WEB_RETAINERS: usize = 3;

/// The most bytes of a script an `eval` command runs: a page's helper, not a library.
const WEB_SCRIPT_MAX: usize = 256 * 1024;

/// The most characters of a find bar's text.
const WEB_FIND_MAX: usize = 500;

/// The most commands a `WebView` takes in one tree.
const WEB_COMMANDS_MAX: usize = 32;

/// The most characters of a `WebView`'s `name`, which is a key and never shown.
const WEB_NAME_MAX: usize = 64;

/// Whether `name` may name a `WebView`'s `partition`: it becomes a folder name, so a short run of `a-z`, `0-9` and `-`.
pub fn web_partition(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// An address a `WebView` may load: `http`, `https` or `about:blank`, up to 8 KB. A `file:`, `javascript:` or `data:`
/// address would read this computer's files or run the plugin's own script in the page, so none of those.
pub fn web_address(url: &str) -> Option<String> {
    let url = url.trim();
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let allowed = lower.starts_with("https://") || lower.starts_with("http://") || url == "about:blank";
    (allowed && url.len() <= 8192 && !url.chars().any(char::is_control)).then(|| url.to_owned())
}

/// A path a command carries, absolute or relative to the plugin's web folder, with no control character. The app checks
/// where it leads (`web::policy`).
fn web_path(path: &str) -> Option<String> {
    (!path.is_empty() && path.len() <= WEB_PATH_MAX && !path.chars().any(char::is_control)).then(|| path.to_owned())
}

/// What `files` entry is: a path, or an inline `{ name, data }` file, and how many bytes the data decodes to at most.
fn web_file(file: &Value) -> Option<(WebFile, usize)> {
    if let Some(path) = file.as_str() {
        return Some((WebFile::Path(web_path(path)?), 0));
    }
    let name = file.get("name")?.as_str()?;
    let data = file.get("data")?.as_str()?;
    let plain = !name.is_empty() && name.len() <= 255 && name != "." && name != ".." && !name.contains(['/', '\\']) && !name.chars().any(char::is_control);
    plain.then(|| (WebFile::Inline { name: name.to_owned(), data: data.to_owned() }, data.len() / 4 * 3))
}

/// A key that may be missing or null, or else is a path: the outer `None` for one that is something else.
fn web_optional_path(value: &Value, key: &str) -> Option<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(path) => web_path(path.as_str()?).map(Some),
    }
}

/// A key that may be missing or null, or else is a non-empty string of up to `most` characters, without a control
/// character: the outer `None` for one that is something else.
fn web_optional_text(value: &Value, key: &str, most: usize) -> Option<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(text) => text.as_str().filter(|text| !text.is_empty() && text.len() <= most && !text.chars().any(char::is_control)).map(|text| Some(text.to_owned())),
    }
}

fn web_upload(value: &Value) -> Option<WebGo> {
    let reference = web_optional_text(value, "ref", 64)?;
    let selector = web_optional_text(value, "selector", WEB_PATH_MAX)?;
    // One of the two names the input.
    if reference.is_some() == selector.is_some() {
        return None;
    }
    let files = value.get("files")?.as_array()?;
    if files.is_empty() || files.len() > WEB_UPLOAD_FILES_MAX {
        return None;
    }
    let files = files.iter().map(web_file).collect::<Option<Vec<_>>>()?;
    if files.iter().map(|(_, bytes)| bytes).sum::<usize>() > WEB_INLINE_MAX {
        return None;
    }
    Some(WebGo::Upload { reference, selector, files: files.into_iter().map(|(file, _)| file).collect() })
}

fn web_screenshot_diff(value: &Value) -> Option<WebGo> {
    let baseline = web_path(value.get("baseline")?.as_str()?)?;
    let threshold = match value.get("threshold") {
        None | Some(Value::Null) => 0.1,
        Some(threshold) => threshold.as_f64().filter(|threshold| (0.0..=1.0).contains(threshold))?,
    };
    let clip = match value.get("clip") {
        None | Some(Value::Null) => None,
        Some(clip) => {
            let side = |key: &str| clip.get(key)?.as_f64().filter(|side| side.is_finite());
            let (x, y, width, height) = (side("x")?, side("y")?, side("width")?, side("height")?);
            (x >= 0.0 && y >= 0.0 && width > 0.0 && height > 0.0 && width <= 16384.0 && height <= 16384.0).then_some([x, y, width, height])
        }
    };
    if value.get("clip").is_some_and(|clip| !clip.is_null()) && clip.is_none() {
        return None;
    }
    Some(WebGo::ScreenshotDiff { baseline, threshold, clip, current: web_optional_path(value, "current")?, diff: web_optional_path(value, "diff")? })
}

fn web_record(value: &Value) -> Option<WebGo> {
    let record = match value.get("do")?.as_str()? {
        "start" => {
            let path = web_path(value.get("path")?.as_str()?).filter(|path| path.len() > 4 && path[path.len() - 4..].eq_ignore_ascii_case(".mp4"))?;
            let fps = match value.get("fps") {
                None | Some(Value::Null) => 30,
                Some(fps) => u32::try_from(fps.as_u64()?).ok().filter(|fps| (1..=60).contains(fps))?,
            };
            let max_ms = match value.get("maxMs") {
                None | Some(Value::Null) => WEB_RECORD_MS,
                Some(max) => max.as_u64().filter(|max| (1..=WEB_RECORD_MAX_MS).contains(max))?,
            };
            WebRecord::Start { path, fps, max_ms }
        }
        "status" => WebRecord::Status,
        "stop" => WebRecord::Stop,
        "cancel" => WebRecord::Cancel,
        _ => return None,
    };
    Some(WebGo::Record(record))
}

/// The editing commands a key event may carry (`Input.dispatchKeyEvent`'s `commands`). No copy, cut or paste: they reach the
/// person's own clipboard, and a paste would hand what is on it to the page and so to the agent.
const WEB_KEY_COMMANDS: [&str; 3] = ["selectAll", "undo", "redo"];

fn web_input_event(event: &Value) -> Option<WebInput> {
    let number = |key: &str| event.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
    let small = |key: &str, most: u64| match event.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(n) => n.as_u64().filter(|n| *n <= most).map(|n| n as u32),
    };
    let short = |key: &str| event.get(key).and_then(Value::as_str).filter(|text| text.len() <= 32 && !text.chars().any(char::is_control)).map(str::to_owned);
    match event.get("t")?.as_str()? {
        "mouse" => {
            let kind = ["mouseMoved", "mousePressed", "mouseReleased"].into_iter().find(|kind| event.get("type").and_then(Value::as_str) == Some(*kind))?;
            let (x, y) = (number("x").filter(|x| x.abs() <= 100_000.0)?, number("y").filter(|y| y.abs() <= 100_000.0)?);
            let button = match event.get("button").and_then(Value::as_str) {
                None | Some("none") => "none",
                Some("left") => "left",
                _ => return None,
            };
            Some(WebInput::Mouse { kind, x, y, button, buttons: small("buttons", 31)?, click_count: small("clickCount", 5)?, modifiers: small("modifiers", 15)? })
        }
        "key" => {
            let kind = ["keyDown", "rawKeyDown", "keyUp", "char"].into_iter().find(|kind| event.get("type").and_then(Value::as_str) == Some(*kind))?;
            let text = match event.get("text") {
                None | Some(Value::Null) => None,
                Some(text) => Some(text.as_str().filter(|text| text.chars().count() <= 8)?.to_owned()),
            };
            let commands = match event.get("commands") {
                None | Some(Value::Null) => Vec::new(),
                Some(list) => list.as_array().filter(|list| list.len() <= 2)?.iter().map(|name| WEB_KEY_COMMANDS.into_iter().find(|known| name.as_str() == Some(*known))).collect::<Option<Vec<_>>>()?,
            };
            let (key, code, vk, modifiers) = (short("key")?, short("code").unwrap_or_default(), small("vk", 255)?, small("modifiers", 15)?);
            // Shift-Insert pastes the person's clipboard, Ctrl-Insert copies to it and Shift-Delete cuts to it, with no
            // command (measured in Chromium 158 on a Mac): no agent key reaches the clipboard. Modifiers: 2 Ctrl, 8 Shift.
            let named = |name: &str, number: u32| vk == number || key.eq_ignore_ascii_case(name) || code.eq_ignore_ascii_case(name);
            if (named("Insert", 45) && modifiers & (2 | 8) != 0) || (named("Delete", 46) && modifiers & 8 != 0) {
                return None;
            }
            Some(WebInput::Key { kind, key, code, vk, text, modifiers, commands })
        }
        "text" => Some(WebInput::Text(event.get("text")?.as_str().filter(|text| !text.is_empty() && text.chars().count() <= WEB_INPUT_TEXT_MAX)?.to_owned())),
        _ => None,
    }
}

fn web_input(value: &Value) -> Option<WebGo> {
    let events = value.get("events")?.as_array().filter(|events| !events.is_empty() && events.len() <= WEB_INPUT_EVENTS_MAX)?;
    Some(WebGo::Input(events.iter().map(web_input_event).collect::<Option<Vec<_>>>()?))
}

fn web_network(value: &Value) -> Option<WebGo> {
    let limit = match value.get("limit") {
        None | Some(Value::Null) => WEB_NETWORK_LIMIT,
        Some(limit) => usize::try_from(limit.as_u64()?).ok().filter(|limit| (1..=WEB_NETWORK_MAX).contains(limit))?,
    };
    let since = match value.get("since") {
        None | Some(Value::Null) => None,
        Some(since) => Some(since.as_f64().filter(|since| since.is_finite() && *since >= 0.0)?),
    };
    let body = match value.get("body") {
        None | Some(Value::Null) => false,
        Some(body) => body.as_bool()?,
    };
    let detail = web_optional_text(value, "detail", 128)?;
    if body && detail.is_none() {
        return None;
    }
    Some(WebGo::Network(WebNetwork {
        url: web_optional_text(value, "url", 2048)?,
        status: web_optional_text(value, "status", 8)?,
        kind: web_optional_text(value, "type", 32)?,
        since,
        limit,
        detail,
        body,
    }))
}

fn web_shot(value: &Value) -> Option<WebGo> {
    let full_page = match value.get("fullPage") {
        None | Some(Value::Null) => false,
        Some(full) => full.as_bool()?,
    };
    let clip = match value.get("clip") {
        None | Some(Value::Null) => None,
        Some(clip) => {
            let sides = clip.as_array()?.iter().map(|side| side.as_f64().filter(|side| side.is_finite() && side.abs() <= WEB_CLIP_MAX)).collect::<Option<Vec<_>>>()?;
            let [x, y, width, height] = sides.try_into().ok()?;
            (width > 0.0 && height > 0.0).then_some(Some([x, y, width, height]))?
        }
    };
    if full_page && clip.is_some() {
        return None;
    }
    Some(WebGo::Snapshot(WebShot { full_page, clip, path: web_optional_path(value, "path")? }))
}

fn web_styles(value: &Value) -> Option<WebGo> {
    let plain = |name: &str| (1..=WEB_PROPERTY_MAX).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    let properties = match value.get("properties") {
        None | Some(Value::Null) => Vec::new(),
        Some(list) => list.as_array().filter(|list| list.len() <= WEB_PROPERTIES_MAX)?.iter().map(|name| name.as_str().filter(|name| plain(name)).map(str::to_owned)).collect::<Option<Vec<_>>>()?,
    };
    Some(WebGo::Styles { reference: web_optional_text(value, "ref", 64)??, properties })
}

fn web_pdf(value: &Value) -> Option<WebGo> {
    let flag = |key: &str| match value.get(key) {
        None | Some(Value::Null) => Some(false),
        Some(flag) => flag.as_bool(),
    };
    let scale = match value.get("scale") {
        None | Some(Value::Null) => 1.0,
        Some(scale) => scale.as_f64().filter(|scale| (0.1..=2.0).contains(scale))?,
    };
    // Only what Chromium reads as pages: an empty one is all of them.
    let page_ranges = match value.get("pageRanges") {
        None | Some(Value::Null) => None,
        Some(ranges) => {
            let ranges = ranges.as_str().filter(|ranges| ranges.len() <= WEB_PAGE_RANGES_MAX && ranges.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b',' | b'-' | b' ')))?;
            (!ranges.trim().is_empty()).then(|| ranges.to_owned())
        }
    };
    Some(WebGo::Pdf(WebPdf { path: web_optional_path(value, "path")?, landscape: flag("landscape")?, background: flag("background")?, scale, page_ranges }))
}

/// A `mock` or `logpoints` command's list: missing or null asks which are in force (the inner `None`), and each of at most
/// `most` is an object, whose keys are read where it is used (`web::chromium::mock`, `logpoint`).
fn web_list(value: &Value, key: &str, most: usize) -> Option<Option<Vec<Map<String, Value>>>> {
    match value.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(list) => list.as_array().filter(|list| list.len() <= most)?.iter().map(|one| one.as_object().cloned()).collect::<Option<Vec<_>>>().map(Some),
    }
}

fn web_memory(value: &Value) -> Option<WebGo> {
    let path = |key: &str| web_optional_path(value, key);
    Some(WebGo::Memory(match value.get("do")?.as_str()? {
        "take" => WebMemory::Take { path: path("path")? },
        "compare" => WebMemory::Compare { before: path("before")??, after: path("after")?? },
        "retainers" => WebMemory::Retainers {
            path: path("path")??,
            name: web_optional_text(value, "name", WEB_CLASS_MAX)??,
            limit: match value.get("limit") {
                None | Some(Value::Null) => WEB_RETAINERS,
                Some(limit) => limit.as_u64().filter(|limit| (1..=WEB_RETAINERS_MAX).contains(limit))? as usize,
            },
        },
        _ => return None,
    }))
}

fn web_command(value: &Value) -> Option<WebCommand> {
    let token = value.get("token")?.as_u64()?;
    let go = match value.get("action")?.as_str()? {
        "load" => WebGo::Load(web_address(value.get("url")?.as_str()?)?),
        "back" => WebGo::Back,
        "forward" => WebGo::Forward,
        "reload" => WebGo::Reload {
            ignore_cache: match value.get("ignoreCache") {
                None | Some(Value::Null) => false,
                Some(ignore) => ignore.as_bool()?,
            },
        },
        "stop" => WebGo::Stop,
        "eval" => WebGo::Eval {
            script: value.get("script")?.as_str().filter(|script| script.len() <= WEB_SCRIPT_MAX)?.to_owned(),
            page: value.get("world").and_then(Value::as_str) == Some("page"),
        },
        "snapshot" => web_shot(value)?,
        "dialog" => WebGo::Dialog {
            accept: value.get("accept")?.as_bool()?,
            text: value.get("text").and_then(Value::as_str).map(|text| text.chars().take(10_000).collect()),
        },
        "logs" => WebGo::Logs,
        // An extension's id as Wings named it (`web::extensions`): letters and digits, never a path.
        "extension" => WebGo::Extension(
            value.get("id")?.as_str().filter(|id| (1..=64).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))?.to_owned(),
        ),
        "upload" => web_upload(value)?,
        "screenshotDiff" => web_screenshot_diff(value)?,
        "record" => web_record(value)?,
        "input" => web_input(value)?,
        "network" => web_network(value)?,
        // What it holds is read where it is used, which answers what it can't take (`web::chromium::emulate`).
        "emulate" => WebGo::Emulate(value.get("set")?.as_object().filter(|set| serde_json::to_string(set).is_ok_and(|set| set.len() <= WEB_EMULATE_MAX))?.clone()),
        "styles" => web_styles(value)?,
        "pdf" => web_pdf(value)?,
        "mock" => WebGo::Mock(web_list(value, "mocks", WEB_MOCKS_MAX)?),
        "logpoints" => WebGo::Logpoints(web_list(value, "points", WEB_LOGPOINTS_MAX)?),
        "memory" => web_memory(value)?,
        "certificate" => WebGo::Certificate { proceed: value.get("proceed")?.as_bool()? },
        "find" => WebGo::Find {
            text: value.get("text")?.as_str().filter(|text| !text.is_empty() && text.chars().count() <= WEB_FIND_MAX && !text.chars().any(char::is_control))?.to_owned(),
            forward: value.get("forward").and_then(Value::as_bool).unwrap_or(true),
            again: value.get("again").and_then(Value::as_bool).unwrap_or(false),
        },
        "stopFind" => WebGo::StopFind,
        "zoom" => WebGo::Zoom(match value.get("do")?.as_str()? {
            "in" => WebZoom::In,
            "out" => WebZoom::Out,
            "reset" => WebZoom::Reset,
            _ => return None,
        }),
        "inspect" => WebGo::Inspect,
        "download" => WebGo::Download {
            id: value.get("id")?.as_u64()?,
            act: match value.get("do")?.as_str()? {
                "reveal" => WebDownload::Reveal,
                "open" => WebDownload::Open,
                "cancel" => WebDownload::Cancel,
                _ => return None,
            },
        },
        _ => return None,
    };
    Some(WebCommand { go, token })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub id: u64,
    pub variant: Variant,
    pub size: ButtonSize,
    /// A `Chip`: plugin-ui.css's `.w-chip`, tinted while `pressed`.
    pub chip: bool,
    pub pressed: bool,
    pub disabled: bool,
    /// The name a screen reader says, when it isn't the button's text (an icon button's).
    pub label: Option<String>,
    /// The hover text, drawn as the app's tooltip. It describes the button; `label` still names it.
    pub title: Option<String>,
    /// Its text wraps onto the lines it needs, from its start, and it's as tall as they are: an issue's title that is
    /// a button, as plugin-ui.css's `.w-button[data-wrap]`.
    pub wrap: bool,
    /// `round: true`: fully rounded, a circle at an icon size, as a chat's send button.
    pub round: bool,
    /// `join: "start"` or `"end"`: the first or last half of a split button, square on the side it meets the other.
    pub join: Option<Join>,
    /// What to send back to the page when it's clicked. A disabled button has none.
    pub on_click: Option<String>,
    pub on_key_down: Option<String>,
    /// The key that clicks it while its page's tab has the keyboard, shown in its tooltip.
    pub shortcut: Option<Shortcut>,
    /// A dim second line under the text of an item of a `PopupMenu`.
    pub description: Option<String>,
    /// `showOnHover: true`: inside a `Card`, drawn only while the pointer is on the card or the button has the
    /// keyboard, as a board card's actions.
    pub show_on_hover: bool,
    /// `keep: true`: an item of a `Menu` with `search` that shows whatever is typed, like a last "Search everything" row.
    pub keep: bool,
    /// `onClose`: an item of a `Menu` with `search` draws an X at its end, whose click sends this instead of the item's
    /// `onClick` and leaves the menu open, as a tab's close button in a list of tabs.
    pub on_close: Option<String>,
    /// `view`: the view of a `Menu` with `search` the item belongs to, so it shows only there; none is the menu's
    /// first view. `"search"` is the first view while something is typed, as a "New terminal" that shows for "term".
    pub view: Option<String>,
    /// `opens`: picking the item opens the menu's view of that name, with its own field, and the page hears nothing.
    pub opens: Option<String>,
    pub children: Vec<Node>,
}

/// Which half of a split button a `Button` is (`join`): the start keeps its rounded left corners, the end its right ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Start,
    End,
}

/// A `Button`'s `shortcut`, as `"cmd-shift-p"` writes it (`cmd` is Ctrl off macOS): Cmd or Ctrl and maybe Alt and Shift, with a letter, a digit, a
/// punctuation key or F1 to F12, or Enter with Shift or Alt too. A key the app or a text field answers to is refused, so a page can't take one away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// As GPUI names the key: lower case, `"f5"`.
    pub key: String,
}

/// A key a `Page` takes for itself (`shortcuts`), as the page wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub name: String,
    pub key: Shortcut,
    /// Pressed in one of the page's web pages, it acts on that page and leaves the keyboard there (`keepsPageKeys`: zoom,
    /// reload), where any other claim takes it to Wings' window (an address field).
    pub keeps_page: bool,
}

/// The most keys one page may take.
const CLAIMS_MAX: usize = 32;

/// The keys of a page's `shortcuts` that may be taken, each as the page wrote it: a key Wings reserves for itself alone
/// (quit, hide, minimize, the palette, settings, the tab numbers, full screen) or a text field needs (copy, paste, cut,
/// select all, undo) stays out, so a page can't take the window or the editing keys away.
fn claims(props: &Map<String, Value>) -> Vec<Claim> {
    let Some(Value::Array(list)) = props.get("shortcuts") else { return Vec::new() };
    let keeps: Vec<&str> = props.get("keepsPageKeys").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    list.iter()
        .filter_map(Value::as_str)
        .filter_map(|name| Some(Claim { name: name.to_owned(), key: Shortcut::parse_claim(name)?, keeps_page: keeps.contains(&name) }))
        .take(CLAIMS_MAX)
        .collect()
}

/// The app's keys (`actions.rs`) and a text field's, as `Shortcut::canonical` writes them, with Cmd-N kept for a new
/// window as on macOS. Elsewhere the app's keys are Ctrl-Shift, which `Shortcut::parse` refuses as a whole.
const RESERVED: &[&str] = &[
    "cmd-q", "cmd-w", "shift-cmd-w", "cmd-t", "cmd-n", "cmd-,", "ctrl-,", "cmd-[", "cmd-]", "alt-cmd-[", "alt-cmd-]",
    "cmd-d", "shift-cmd-d", "cmd-f", "cmd-c", "cmd-v", "cmd-x", "cmd-a", "cmd-z", "shift-cmd-z", "cmd-=",
    "shift-cmd-=", "cmd--", "cmd-0", "alt-cmd-=", "alt-shift-cmd-=", "alt-cmd--", "alt-cmd-0", "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
    "cmd-b", "shift-cmd-b", "cmd-\\", "cmd-k", "ctrl-`", "cmd-h", "alt-cmd-h", "cmd-m", "ctrl-cmd-f", "ctrl-a", "ctrl-c", "ctrl-v",
    "ctrl-x", "ctrl-z",
];

/// What a page's `shortcuts` may never take, as `Shortcut::canonical` writes them: the window's own keys and the editing
/// keys a text field answers to. Every other key Wings binds is one a page may take (`Shortcut::parse_claim`).
const UNCLAIMABLE: &[&str] = &[
    "cmd-q", "cmd-n", "cmd-,", "ctrl-,", "cmd-c", "cmd-v", "cmd-x", "cmd-a", "cmd-z", "shift-cmd-z", "cmd-1", "cmd-2",
    "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9", "cmd-k", "ctrl-`", "cmd-h", "alt-cmd-h", "cmd-m",
    "ctrl-cmd-f", "shift-cmd-w", "ctrl-a", "ctrl-c", "ctrl-v", "ctrl-x", "ctrl-z",
];

/// The app's own keys off macOS (`actions.rs`), which a page's button there may not take: its `cmd` is Ctrl, so
/// "cmd-shift-d" would be the split.
const RESERVED_CTRL: &[&str] = &[
    "ctrl-shift-q", "ctrl-shift-t", "ctrl-shift-]", "ctrl-shift-[", "ctrl-alt-shift-[", "ctrl-alt-shift-]",
    "ctrl-shift-d", "ctrl-alt-shift-d", "ctrl-shift-w", "ctrl-alt-shift-left", "ctrl-alt-shift-right",
    "ctrl-alt-shift-up", "ctrl-alt-shift-down", "ctrl-shift-+", "ctrl-shift-=", "ctrl-shift--", "ctrl-shift-0",
    "ctrl-alt-shift-+", "ctrl-alt-shift-=", "ctrl-alt-shift--", "ctrl-alt-shift-0", "ctrl-shift-b",
    "ctrl-alt-shift-b", "ctrl-shift-n", "ctrl-,", "ctrl-shift-\\", "ctrl-shift-k", "ctrl-`", "ctrl-shift-1",
    "ctrl-shift-2", "ctrl-shift-3", "ctrl-shift-4", "ctrl-shift-5", "ctrl-shift-6", "ctrl-shift-7", "ctrl-shift-8",
    "ctrl-shift-9",
];

/// Of `RESERVED_CTRL`, what a page's `shortcuts` may never take, as in `UNCLAIMABLE`.
const UNCLAIMABLE_CTRL: &[&str] = &[
    "ctrl-shift-q", "ctrl-,", "ctrl-shift-k", "ctrl-`", "ctrl-shift-1", "ctrl-shift-2", "ctrl-shift-3",
    "ctrl-shift-4", "ctrl-shift-5", "ctrl-shift-6", "ctrl-shift-7", "ctrl-shift-8", "ctrl-shift-9",
];

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        Self::parse_on(text, cfg!(target_os = "macos"))
    }

    fn parse_on(text: &str, mac: bool) -> Option<Self> {
        Self::parse_with(text, RESERVED).filter(|key| mac || !key.among(RESERVED_CTRL))
    }

    /// A key a page may take with `shortcuts`: as `parse` reads it, but a key Wings binds is allowed unless it is one of
    /// `UNCLAIMABLE`.
    pub fn parse_claim(text: &str) -> Option<Self> {
        Self::claim_on(text, cfg!(target_os = "macos"))
    }

    fn claim_on(text: &str, mac: bool) -> Option<Self> {
        Self::parse_with(text, UNCLAIMABLE).filter(|key| mac || !key.among(UNCLAIMABLE_CTRL))
    }

    /// Whether the key, with Ctrl in Cmd's place, is one of `keys`.
    fn among(&self, keys: &[&str]) -> bool {
        let ctrl = Self { cmd: false, ctrl: self.cmd || self.ctrl, ..self.clone() };
        keys.contains(&ctrl.canonical().as_str())
    }

    /// Whether `stroke` is this key: `cmd` is Ctrl off macOS.
    fn matches_on(&self, stroke: &gpui::Keystroke, mac: bool) -> bool {
        let held = stroke.modifiers;
        let (cmd, ctrl) = if mac { (self.cmd, self.ctrl) } else { (false, self.cmd || self.ctrl) };
        // AltGr arrives as Ctrl+Alt with the character it types, which is typing, not a shortcut.
        let typed = !mac && held.control && held.alt && stroke.key_char.is_some();
        !typed && (cmd, ctrl, self.alt, self.shift) == (held.platform, held.control, held.alt, held.shift) && self.key == stroke.key
    }

    pub fn matches(&self, stroke: &gpui::Keystroke) -> bool {
        self.matches_on(stroke, cfg!(target_os = "macos"))
    }

    fn parse_with(text: &str, refused: &[&str]) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        let (mods, key) = match text.strip_suffix("--") {
            Some(mods) => (mods, "-"),
            None => text.rsplit_once('-')?,
        };
        let mut shortcut = Self { cmd: false, ctrl: false, alt: false, shift: false, key: key.to_owned() };
        for part in mods.split('-') {
            match part {
                "cmd" => shortcut.cmd = true,
                "ctrl" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                _ => return None,
            }
        }
        let plain = matches!(key.as_bytes(), [b'a'..=b'z' | b'0'..=b'9' | b'`' | b'-' | b'=' | b'[' | b']' | b'\\' | b';' | b'\'' | b',' | b'.' | b'/']);
        let function = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n));
        // Enter sends in the message box and a focused field answers it with any modifier (Cmd-Enter sends, Shift-Enter
        // starts a line), so it counts only with Shift or Alt on top of Cmd or Ctrl: Cmd-Enter and Ctrl-Enter stay refused.
        let enter = key == "enter" && (shortcut.shift || shortcut.alt);
        let usable = (plain || function || enter)
            && (shortcut.cmd || shortcut.ctrl)
            && !(shortcut.ctrl && shortcut.shift && !shortcut.cmd)
            && !refused.contains(&shortcut.canonical().as_str());
        usable.then_some(shortcut)
    }

    /// GPUI's order: `ctrl-alt-shift-cmd-key`.
    pub fn canonical(&self) -> String {
        let flag = |on: bool, name: &'static str| if on { name } else { "" };
        format!("{}{}{}{}{}", flag(self.ctrl, "ctrl-"), flag(self.alt, "alt-"), flag(self.shift, "shift-"), flag(self.cmd, "cmd-"), self.key)
    }

    /// As the app writes a shortcut in a tooltip: "⇧⌘P" on macOS, "Ctrl+Shift+P" elsewhere.
    pub fn label(&self) -> String {
        self.label_on(cfg!(target_os = "macos"))
    }

    fn label_on(&self, mac: bool) -> String {
        let key = if self.key == "enter" {
            if mac { "↩".to_owned() } else { "Enter".to_owned() }
        } else {
            self.key.to_uppercase()
        };
        if mac {
            let flag = |on: bool, mark: &'static str| if on { mark } else { "" };
            format!("{}{}{}{}{key}", flag(self.ctrl, "⌃"), flag(self.alt, "⌥"), flag(self.shift, "⇧"), flag(self.cmd, "⌘"))
        } else {
            self.joined(["Ctrl", "Alt", "Shift", "Ctrl"], &key, mac)
        }
    }

    /// As `aria-keyshortcuts` writes it, for a screen reader.
    pub fn aria(&self) -> String {
        let key = if self.key == "enter" { "Enter".to_owned() } else { self.key.to_uppercase() };
        self.joined(["Control", "Alt", "Shift", "Meta"], &key, cfg!(target_os = "macos"))
    }

    fn joined(&self, names: [&str; 4], key: &str, mac: bool) -> String {
        // Off macOS `cmd` is Ctrl, named once and first.
        let (ctrl, cmd) = if mac { (self.ctrl, self.cmd) } else { (self.ctrl || self.cmd, false) };
        [(ctrl, names[0]), (self.alt, names[1]), (self.shift, names[2]), (cmd, names[3])]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .chain([key])
            .collect::<Vec<_>>()
            .join("+")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub id: u64,
    pub tone: Option<Tone>,
    pub children: Vec<Node>,
}

/// A `Toast`: a small card with a tone's icon, a message and a close button, for an action's result the person may not
/// see where they've scrolled to. A page puts it in its `toasts` slot, which floats over the foot of the body.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub tone: Option<Tone>,
    /// What the close button sends back to the page.
    pub on_dismiss: Option<String>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spinner {
    pub id: u64,
    pub large: bool,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Checkbox {
    pub id: u64,
    pub checked: bool,
    pub disabled: bool,
    /// `switch: true`: drawn as Settings' on/off switch, the name a screen reader reads out in `label`.
    pub switch: bool,
    pub label: String,
    pub on_change: Option<String>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub id: u64,
    pub title: Vec<Node>,
    pub body: Vec<Node>,
    pub actions: Vec<Node>,
    /// `tone`: the colour the card's edge takes, as a permission prompt's warning.
    pub tone: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub id: u64,
    pub variant: Variant,
    pub tone: Option<Tone>,
    pub small: bool,
    /// A badge that's a button, as a `SummaryChip` with an `onClick` is: plugin-ui.css draws it as the same pill.
    pub on_click: Option<String>,
    /// What a tooltip says: the whole name of a pill that is cut short with an ellipsis.
    pub title: Option<String>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Empty {
    pub id: u64,
    /// It takes the height it is in and sits in its middle (`fill`), as a new chat's does.
    pub fill: bool,
    /// A soft glow drifts behind it (`backdrop: "glow"`).
    pub glow: bool,
    pub title: Vec<Node>,
    pub description: Vec<Node>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loading {
    pub id: u64,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: u64,
    /// `variant: "raised"`: rounder, and lifted off the page by a shadow, as a chat's message box floats.
    pub raised: bool,
    /// `variant: "pill"`: a slim raised chip in the look of the selected tab, for a small readout or a button.
    pub pill: bool,
    /// `variant: "well"`: sunk into the page, where you type, as a chat's message box is.
    pub well: bool,
    /// `variant: "rows"`: each child a row, split from the one above by a hairline, as Wings' Settings groups its rows.
    pub rows: bool,
    /// `scroll: true`: in a column with too little room, as a floating panel over the page, the card shrinks to fit and
    /// what it holds scrolls inside it, so its edge and corners stay drawn.
    pub scrolls: bool,
    /// `fill: true`: it takes what is left of its parent's height, and a `fill` stack in it takes what is left of the card.
    pub fill: bool,
    /// `compact: true` on a well: a 32 point row for one line of controls, as an address row, in place of a message box's room.
    pub compact: bool,
    /// `tone` on a plain or rows card: tinted in it as a notice is, in place of the raised look, as a time tracker's running timers.
    pub tone: Option<Tone>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub id: u64,
    /// Level 3 names a section of a page, as `h3.w-heading` does.
    pub section: bool,
    /// `view`, as a `Button`'s: the view of a searchable `Menu` the heading shows in.
    pub view: Option<String>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dot {
    pub id: u64,
    /// Green, the plain colour, when there is none.
    pub tone: Option<Tone>,
    /// `0xRRGGBB`, a colour from the page's data, which wins over the tone.
    pub color: Option<u32>,
    /// `state`: an agent's state, drawn as the app's own status dot (a spinning ring while working), which wins
    /// over both, so an agent's page names its state as a terminal pane's header does.
    pub state: Option<crate::agents::AgentState>,
}

/// A column that scrolls and fills what is left of its parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Scroll {
    pub id: u64,
    /// `follow: "end"`: it stays at its end as what it holds grows, while you haven't scrolled up.
    pub follow_end: bool,
    /// `onReachStart`, with `follow: "end"`: sent when the scroll comes within a screen of its top, once until what
    /// is above it grows. The page then adds older items, and the view stays on what it showed.
    pub on_reach_start: Option<String>,
    /// `onReachEnd`, with `follow: "end"`: sent when the scroll comes within a screen of its end, once until what is
    /// below it grows, while the page shows an older part of a list too long to send whole. It doesn't follow its end
    /// then. The page adds newer items below and may take older ones away above, and the view stays on what it showed.
    pub on_reach_end: Option<String>,
    /// `textScale`: every text inside is this many times its size (0.5 to 2), as a page's text size setting asks.
    /// None keeps the scale the scroll is in.
    pub text_scale: Option<f32>,
    /// `scrollTo: { index, token }`: scrolls so the `index`th child of its first child is at the top of the view, once for
    /// each new `token`. The page keeps sending the same pair until it scrolls on its own; an unchanged token does nothing.
    pub scroll_to: Option<(usize, u64)>,
    /// `track: [index, ...]` (ascending) with `onTrack`: the children of its first child whose place the page wants to
    /// know. `onTrack` hears `{ at }`, the position in `track` of the last one whose top is at or above the top of the
    /// view (null when the view is above them all), whenever that changes.
    pub track: Vec<usize>,
    pub on_track: Option<String>,
    /// `onFollow`: sent `{ following }` when the view moves away from the end of what the scroll holds (`false`) or
    /// back to it (`true`), and once when it is first laid out, so a page can show a button back to the newest.
    pub on_follow: Option<String>,
    /// `maxHeight`: points. It is as tall as what it holds up to that, and scrolls inside itself past it, in place of
    /// filling what is left of its parent: a list in a card that is itself long. It sets no padding of its own, and the
    /// wheel over it scrolls it while it can go that way and its parent when it can't.
    pub max_height: Option<f32>,
    pub children: Vec<Node>,
}

/// A table: its first `Row` is the header and each `Row` after it is a body row, a cell for each child. The app sets the
/// columns' widths from what they hold, draws it as a card with hairlines between rows, and scrolls it sideways when it is
/// wider than its place.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub id: u64,
    pub children: Vec<Node>,
}

/// A strip across its parent, a page's header or footer: padded like a toolbar, with a hairline on one edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub id: u64,
    pub edge: Edge,
    pub gap: Gap,
    /// `variant: "slim"`: as tall as a terminal pane's header, for a title and a row of small icon buttons.
    pub slim: bool,
    /// `fill: true`: it takes what is left of its parent's height, and a `fill` card in it takes what is left of the bar.
    pub fill: bool,
    pub children: Vec<Node>,
}

/// A dialog over the page, wherever the page puts it: a dimmed backdrop over the whole page and, in its middle, a panel
/// with the `title`, a close button and what the dialog holds, which scrolls. Escape, a press on the backdrop and the
/// close button send `onClose`, and the page then leaves the dialog out.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub id: u64,
    pub title: String,
    /// How wide the panel is, in points, at most: in a narrower page it narrows with it.
    pub width: f32,
    /// `fill: true`: the panel covers the page but its margins, and what it holds fills it in place of scrolling, as a
    /// picture viewer does.
    pub fill: bool,
    pub on_close: Option<String>,
    pub children: Vec<Node>,
}

/// A panel that slides in over the page from its right edge, as Wings' Past sessions does: its `title` and
/// `description` with a close button, what its `header` slot holds under them (a search, filters) over a hairline, and
/// its other children under that, scrolling. `onClose` hears Escape, a press beside it and its close button.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub id: u64,
    pub title: Vec<Node>,
    pub description: Vec<Node>,
    pub header: Vec<Node>,
    pub body: Vec<Node>,
    pub on_close: Option<String>,
}

/// Two panes side by side: `start` is `size` points wide, `end` takes the rest. With `side: "end"` it is the other
/// way round: `end` is the fixed pane, on the right, and `start` takes the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub id: u64,
    pub size: f32,
    /// The fixed pane is `end`, on the right.
    pub fixed_end: bool,
    /// The fixed pane isn't drawn while the split itself is narrower than this many points.
    pub collapse_below: Option<f32>,
    /// The fixed pane stays however narrow the split is: the page wants it shown now.
    pub pinned: bool,
    /// With `fixed_end`: the fixed pane floats over the right of the split as a card and takes no width from `start`.
    pub float: bool,
    /// With `fixed_end`, and not `float`: the fixed pane is a column docked beside `start`, full height, flush, with a hairline
    /// between them, in place of a padded pane.
    pub dock: bool,
    /// With `dock`: the column's inner edge can be dragged. The page owns nothing of the drag: the app sets the width while
    /// the pointer moves and sends this once, with `{ "size": points }`, when it is let go (and with `reset_size` on a
    /// double press). The page keeps the number and gives it back as `defaultSize`.
    pub on_resize: Option<String>,
    /// With `onResize`: the narrowest the column is dragged to, and the least the other pane keeps.
    pub min_size: f32,
    pub min_rest: f32,
    /// With `onResize`: the width a double press on the edge sends back.
    pub reset_size: Option<f32>,
    /// Heard, with `{ "narrow": bool }`, when the split's width crosses `collapse_below`, and once it first has a width.
    pub on_narrow: Option<String>,
    /// A floating pane with this handler hears Escape in it and a press outside it.
    pub on_close: Option<String>,
    /// With `float`: while the split is at least this wide, `start` is set in from the right by the floating pane's width,
    /// so nothing of it goes under the pane. `onNarrow` then also says `inset`.
    pub inset_below: Option<f32>,
    /// With `insetBelow`: the width of the centred column `start` holds. Then `start` is set in only as far as keeps that
    /// column clear of the pane, and not at all where it already is, in place of the pane's whole width.
    pub inset_column: Option<f32>,
    /// With `dock` and `insetColumn`: the least the column narrows to, keeping its left edge where it is with no pane, before it
    /// moves left to keep that much. None is the column's own width: it moves instead of narrowing.
    pub inset_least: Option<f32>,
    /// Without `side: "end"`: no hairline on the start pane's inner edge (`hairline: false`), for a pane of cards that sit on the page.
    /// With `dock`: no hairline between `start` and the docked column, for a column that holds a card with its own edge.
    pub hairline: bool,
    /// The space each side of the divider, so cards in the two panes don't touch it. `none` by default: a list or a rail
    /// runs up to the divider.
    pub gap: Gap,
    pub start: Vec<Node>,
    pub end: Vec<Node>,
}

/// A round avatar with the initials of a name, on a colour that depends only on the name.
#[derive(Clone, Debug, PartialEq)]
pub struct Avatar {
    pub id: u64,
    pub name: String,
    pub large: bool,
}

/// How wide a skeleton is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Points(f32),
    Percent(f32),
}

/// A block that stands in for content that is loading.
#[derive(Clone, Debug, PartialEq)]
pub struct Skeleton {
    pub id: u64,
    /// The whole width when there is none.
    pub width: Option<Length>,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gauge {
    pub id: u64,
    pub label: String,
    /// From 0 to 100: a bar can't be fuller than full, so what the page sends is cut to that.
    pub percent: f64,
    /// Where the bar turns warn and danger.
    pub levels: Option<(f64, f64)>,
    /// How many equal lines the bar is in, which fill one after the other.
    pub parts: u32,
    /// What stands right after the label, like a badge.
    pub badge: Vec<Node>,
    pub note: Vec<Node>,
    /// Its number is still to come: the bar waits empty.
    pub loading: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub id: u64,
    pub label: String,
    pub percent: f64,
    pub tone: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub id: u64,
    pub label: String,
    pub lanes: bool,
    pub header: Vec<Node>,
    pub body: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardColumn {
    pub id: u64,
    pub label: String,
    pub cell: bool,
    pub count: Option<u64>,
    pub title: Vec<Node>,
    pub actions: Vec<Node>,
    pub body: Vec<Node>,
}

/// How full a gauge is, by its `levels`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warn,
    Danger,
}

impl Gauge {
    pub fn level(&self) -> Level {
        match self.levels {
            Some((_, danger)) if self.percent >= danger => Level::Danger,
            Some((warn, _)) if self.percent >= warn => Level::Warn,
            _ => Level::Normal,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub id: u64,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub id: u64,
    pub children: Vec<Node>,
    /// Buttons that show over the row's end while it is pointed at or one of them has the keyboard.
    pub actions: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoverCard {
    pub id: u64,
    /// What the pointer rests on, drawn where the node sits.
    pub children: Vec<Node>,
    /// The `card` slot: what the card over the page shows while the pointer is on the children or on it.
    pub card: Vec<Node>,
    /// `width`: how wide the card is, in points (300 by default, from 160 to 480).
    pub width: f32,
}

/// A list of actions over the page at a point of the window, as a right-click menu: the page opens it by sending the node
/// and closes it by leaving it out.
#[derive(Clone, Debug, PartialEq)]
pub struct PopupMenu {
    pub id: u64,
    /// Where the menu's top-left corner opens, in window points. It is moved in to stay inside the window.
    pub x: f32,
    pub y: f32,
    /// What to send back to the page when Escape or a press outside the menu asks for it to close.
    pub on_close: Option<String>,
    /// The items, each a `Node::Button`: its text or `label`, its `description`, its click, and red when its variant is
    /// destructive.
    pub items: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disclosure {
    pub id: u64,
    pub open: Option<bool>,
    pub on_open_change: Option<String>,
    /// Set only by a collapsible `Section` (never by a page): the summary is drawn as the section's heading and the body
    /// starts at the rows' own edge instead of under the summary's words.
    pub section: bool,
    pub summary: Vec<Node>,
    pub body: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    pub disabled: bool,
    /// A muted line under the label.
    pub detail: Option<String>,
    /// A setting rather than a choice: the row is set apart at the end of the menu with a switch showing this state, and
    /// picking it sends its value as any option does.
    pub toggle: Option<bool>,
    /// A section label over the rows after it: not a choice, so nothing picks it. A Wings before this draws it as a row.
    pub heading: bool,
    /// Whether the row is drawn with a check, for a menu with several groups that each have a choice. None leaves it to
    /// the select's `value`.
    pub checked: Option<bool>,
    /// Beside the label at the row's end, like the level an Effort row is on.
    pub trailing: Option<String>,
    /// A small pill before `trailing`, like "Recommended".
    pub pill: Option<String>,
    /// Rows that open under this one when it is clicked, which then is no choice of its own: an Effort row's levels.
    /// One level deep.
    pub children: Vec<SelectOption>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Select {
    pub id: u64,
    /// The select's accessible name.
    pub label: String,
    pub options: Vec<SelectOption>,
    pub value: Option<String>,
    /// What to send back to the page, with the value picked. A select with none can still be opened.
    pub on_change: Option<String>,
    /// What to send back to the page when a select's menu opens, so it can read its options again.
    pub on_open: Option<String>,
    /// Chips drawn as `Tabs` of the "line" variant are: labels with a line under the picked one.
    pub line: bool,
    /// Chips drawn as a toggle on a faint track, as a sheet's header draws them, wherever they are.
    pub segmented: bool,
    /// `variant: "ghost"`: a select as wide as its choice, with no box until you point at it, for a row of settings
    /// beside a field, like a chat's model and effort.
    pub quiet: bool,
    /// A word in an accent colour after what the select shows, like a chat's "Ultracode" when it is on.
    pub badge: Option<String>,
    /// What the trigger shows instead of the current option's label, like a chat's model with its effort.
    pub display: Option<String>,
}

/// wings-plugin-ui's `Menu`: a button that opens a list of actions over the page, under it. The page sends the button
/// and then one `Button` for each item, with its own click, and `Heading`s over groups of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub id: u64,
    /// The button that opens it, one `Node::Button`. The app opens the menu on its click, and sends the page nothing.
    pub trigger: Vec<Node>,
    /// The items, each a `Node::Button` (its text, its click, and red when its variant is destructive) or a
    /// `Node::Heading`, a small muted label over the items after it.
    pub items: Vec<Node>,
    /// The menu lines up with the button's right edge instead of its left.
    pub end: bool,
    /// `search: { placeholder }`: a field at the top of the open menu that filters its items by their text.
    pub search: Option<MenuSearch>,
    /// `shrink: true`: the menu's button gives up room when its row has too little, cutting its text short, as a title
    /// that opens a menu does.
    pub shrink: bool,
    /// `trigger: "chip"`: the menu's button is drawn raised with a border, as a quiet select's, and stays lit while the
    /// menu is open, like a chat's title.
    pub chip: bool,
}

/// A `Menu`'s search field. What is typed stays in the app until an item is picked, whose click then carries it as
/// `{ "query": ... }`.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuSearch {
    pub placeholder: String,
    /// `views`: the placeholder of each other view of the menu, by its name, which an item's `opens` leads to.
    pub views: Vec<(String, String)>,
}

/// The most characters of a menu's search placeholder.
const MAX_PLACEHOLDER_CHARS: usize = 200;

/// The most characters of a menu view's name, and the most views a menu names.
const MAX_VIEW_CHARS: usize = 40;
const MAX_MENU_VIEWS: usize = 8;

/// wings-plugin-ui/native's `Combobox`, which has no node of its own: the page sends a stack of its field and, under
/// it, the options that match the field as chips, or a muted line saying none do. The app draws them as a list over
/// the page, as the desktop does, instead of in the page's flow, where they pushed everything under the field down.
#[derive(Clone, Debug, PartialEq)]
pub struct Combobox {
    pub id: u64,
    /// The field, one `Node::Input`.
    pub field: Vec<Node>,
    /// The chips (`Node::Button`): a click on one picks its option.
    pub options: Vec<Node>,
    /// What the line saying nothing matches holds, when nothing does.
    pub empty: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListButton {
    pub button: Button,
    pub indent: f32,
    pub expanded: Option<bool>,
    pub vertical: bool,
    /// `align="baseline"`: its parts line up on their first lines, as a prompt's name and time beside its text.
    pub baseline: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchField {
    pub id: u64,
    pub label: String,
    pub placeholder: String,
    pub value: Option<String>,
    pub on_input: Option<String>,
}

/// A `TextInput`, or with `rows` a `Textarea`. The page holds its text: the one in the tree is what to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub id: u64,
    pub label: String,
    pub placeholder: String,
    pub value: String,
    pub rows: Option<usize>,
    /// `maxRows`: the lines a `Textarea` grows to, 12 by default and never fewer than `rows`. Past that it scrolls inside
    /// itself.
    pub max_rows: Option<usize>,
    /// `submitOnEnter`: a `Textarea` that sends Enter to `onKeyDown`, and starts a new line on Shift-Enter.
    pub enter_submits: bool,
    /// `takesTab`: a `Textarea` that sends Tab to `onKeyDown`, in place of moving focus on.
    pub takes_tab: bool,
    /// `takesShiftTab`: a `Textarea` that sends Shift-Tab to `onKeyDown` (as `key: "Tab"` with `shiftKey`), in place of
    /// moving focus back. Plain Tab still moves focus on, unless `takesTab` is on.
    pub takes_shift_tab: bool,
    /// `historyKeys`: a `Textarea` that sends Up from its first line and Down from its last to `onKeyDown` (as
    /// `ArrowUp` and `ArrowDown`), in place of moving the caret to the start or end of the text.
    pub history_keys: bool,
    /// `variant: "bare"`: no frame of its own, for a field inside a box that frames it.
    pub bare: bool,
    pub disabled: bool,
    pub max_length: Option<usize>,
    /// What to send back to the page, with the text after each edit.
    pub on_change: Option<String>,
    pub on_key_down: Option<String>,
    pub on_blur: Option<String>,
    /// `onPasteImage`: a paste of an image is sent here as `{ mediaType, data }`, with `data` in base64, a png, jpeg,
    /// gif or webp scaled down to what Claude looks at and within 3.75 MB, or as `{ error }`, a line that says why it
    /// can't be sent. Without it a pasted image does nothing.
    pub on_paste_image: Option<String>,
    /// `pasteLimit`: the most bytes of text a paste may leave a `Textarea` holding. A paste past it isn't put in, and is
    /// sent to `onPasteRefused` as `{ bytes }`, what the text would have been. Typing isn't held to it.
    pub paste_limit: Option<usize>,
    pub on_paste_refused: Option<String>,
    pub auto_focus: bool,
    pub select_on_focus: bool,
    /// A combobox's field shows its options when it takes the keyboard, unless the page sends `openOnFocus: false`.
    pub open_on_focus: bool,
    /// A picker's or message box's combobox has its first option highlighted until the arrows move, so Enter takes it,
    /// unless the page sends `autoHighlight: false`: then nothing is highlighted until an arrow key, Enter goes to the
    /// page, and Tab still takes the first option.
    pub auto_highlight: bool,
    /// `type="password"`: the text shows as dots and can't be copied. Any other type is plain text here, but time.
    pub password: bool,
    /// `type="time"`: digits alone make HH:MM, and the page hears "" until it is a whole time, as from a browser.
    pub time: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub id: u64,
    pub name: IconName,
    /// Points square, 16 unless the page says.
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphRow {
    pub hash: String,
    pub subject: String,
    pub author: String,
    pub date: String,
    pub refs: Vec<String>,
    pub lane: usize,
    pub color: usize,
    pub merge: bool,
    pub lines: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub id: u64,
    pub total: usize,
    pub lanes: usize,
    pub selected: i64,
    pub offset: usize,
    pub rows: Vec<GraphRow>,
    pub on_range: Option<String>,
    pub on_select: Option<String>,
}

fn graph(id: u64, props: &Map<String, Value>) -> Result<Graph, TreeError> {
    let invalid = || {
        TreeError::Invalid(
            "invalid graph window (10,000 total, 256 window rows, bounded fields required)".into(),
        )
    };
    let integer = |key| {
        props
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(invalid)
    };
    let total = integer("total")?;
    let lanes = integer("lanes")?;
    let offset = integer("offset")?;
    let selected = props
        .get("selected")
        .and_then(Value::as_i64)
        .ok_or_else(invalid)?;
    let rows: Vec<GraphRow> =
        serde_json::from_value(props.get("rows").cloned().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    let text_ok = |s: &str, max| s.chars().count() <= max;
    if total > 10_000
        || !(1..=24).contains(&lanes)
        || offset > total
        || rows.len() > 256
        || rows.len() > total - offset
        || selected < -1
        || selected >= total as i64
        || rows.iter().any(|r| {
            r.hash.is_empty()
                || !text_ok(&r.hash, 64)
                || !text_ok(&r.subject, 4096)
                || !text_ok(&r.author, 512)
                || !text_ok(&r.date, 64)
                || r.refs.len() > 64
                || r.refs.iter().any(|s| !text_ok(s, 1024))
                || r.lane > 10_000
                || r.color > 100_000
                || r.lines.len() > 4096
                || !r.lines.len().is_multiple_of(4)
                || r.lines
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|l| l[0] > 10_000 || l[1] > 10_000 || l[2] > 2 || l[3] > 100_000)
        })
    {
        return Err(invalid());
    }
    let handler = |key| {
        str_prop(props, key)
            .filter(|s| valid_handler(s))
            .map(str::to_owned)
    };
    Ok(Graph {
        id,
        total,
        lanes,
        selected,
        offset,
        rows,
        on_range: handler("onRangeChange"),
        on_select: handler("onSelect"),
    })
}

impl Select {
    /// The value the select is on: the one the page set, or the first option's when it set none.
    pub fn current(&self) -> Option<&str> {
        self.value
            .as_deref()
            .or_else(|| self.options.first().map(|option| option.value.as_str()))
    }

    /// What the select shows: its current option's label, or the page's value itself when no option has it.
    pub fn shown(&self) -> &str {
        if let Some(display) = &self.display {
            return display;
        }
        let current = self.current().unwrap_or_default();
        self.options
            .iter()
            .find(|option| option.value == current)
            .map_or(current, |option| option.label.as_str())
    }
}

/// What a page sends: `{id, type, props, children}`, or `{id, type: "#text", text}`.
#[derive(Deserialize)]
struct Raw {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    props: Map<String, Value>,
    #[serde(default)]
    children: Vec<Raw>,
    #[serde(default)]
    text: String,
}

impl Tree {
    pub fn parse(json: &str) -> Result<Tree, TreeError> {
        if json.len() > MAX_JSON_BYTES {
            return Err(TreeError::TooLarge);
        }
        let root: Raw =
            serde_json::from_str(json).map_err(|error| TreeError::Invalid(error.to_string()))?;
        if root.kind != "#root" {
            return Err(TreeError::Invalid("no root".into()));
        }
        let mut walk = Walk { nodes: 0 };
        let mut children = walk.children(root.children, 0)?;
        code::mark_changed(&mut children);
        // A page that is one `Page` with a toolbar draws that toolbar edge to edge whether or not the plugin asked
        // for `fill`: the shell's own padding put its title 14 points further in than the other pages' and stopped its
        // hairline short of the edges. The `Page` pads its body by itself.
        let toolbar_page = matches!(children.as_slice(), [Node::Page(page)] if !page.toolbar.is_empty());
        Ok(Tree {
            fill: toolbar_page || root.props.get("fill").and_then(Value::as_bool) == Some(true),
            children,
            palette: root.props.get("palette").and_then(palette),
        })
    }

    /// The prompt rail `id`, wherever it is in the tree.
    pub fn find_rail(&self, id: u64) -> Option<&PromptRail> {
        fn find(nodes: &[Node], id: u64) -> Option<&PromptRail> {
            nodes.iter().find_map(|node| match node {
                Node::PromptRail(rail) if rail.id == id => Some(rail),
                other => other.parts().into_iter().find_map(|part| find(part, id)),
            })
        }
        find(&self.children, id)
    }

    /// Every string in the tree, in order: what a reader would see.
    pub fn text(&self) -> String {
        plain_text(&self.children)
    }
}

/// A page's `palette`: each role (`base`, `page`, `dialog`, `popover`, `text`, `muted`, `info`, `danger`, `done`,
/// `working`) a `#rrggbb` colour, a role left out or not a colour keeping the app's, and `ground`
/// the colours the page lies on from `from` to `to` at `angle` degrees. None when it names no colour at all.
fn palette(props: &Value) -> Option<crate::theme::Palette> {
    let color = |value: &Value| {
        let hex = value.as_str()?.strip_prefix('#')?;
        (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| u32::from_str_radix(hex, 16).ok())?
    };
    let mut palette = crate::theme::Palette::app();
    let mut named = false;
    for (role, slot) in [
        ("base", &mut palette.background),
        ("page", &mut palette.surface),
        ("dialog", &mut palette.dialog),
        ("text", &mut palette.foreground),
        ("muted", &mut palette.muted_foreground),
        ("info", &mut palette.info),
        ("danger", &mut palette.danger),
        ("done", &mut palette.done),
        ("working", &mut palette.working),
    ] {
        if let Some(found) = props.get(role).and_then(color) {
            *slot = found;
            named = true;
        }
    }
    // A popover is see-through by as much as the app's.
    if let Some(found) = props.get("popover").and_then(color) {
        palette.popover = found << 8 | (crate::theme::popover() & 0xff);
        named = true;
    }
    let ground = props.get("ground").filter(|ground| ground.is_object());
    if let Some(ground) = ground
        && let (Some(from), Some(to)) = (color(&ground["from"]), color(&ground["to"]))
    {
        let angle = (ground["angle"].as_f64().filter(|angle| angle.is_finite()).unwrap_or(180.0) as f32).rem_euclid(360.0);
        palette.ground = Some((from, to, angle));
        named = true;
    }
    named.then_some(palette)
}

/// The strings under `nodes`: what a reader would see. Strings next to each other run together, and the parts of a
/// component (a page's toolbar and body) are told apart by a space.
pub fn plain_text(nodes: &[Node]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            Node::Str { text, .. } => text.clone(),
            // Its text is a prop, not a child, and a reader still sees it.
            Node::Code(code) => code.text.clone(),
            Node::Diagram(diagram) => diagram.source.clone(),
            // Its tabs are items, not children, and a reader still sees their titles.
            Node::TabStrip(strip) => strip
                .items
                .iter()
                .filter_map(|item| match item {
                    TabItem::Tab(tab) => Some(tab.title.as_str()),
                    TabItem::Group(group) => Some(group.name.as_str()),
                })
                .map(str::to_owned)
                .chain(Some(plain_text(&strip.actions)).filter(|text| !text.is_empty()))
                .collect::<Vec<_>>()
                .join(" "),
            other => other
                .parts()
                .into_iter()
                .map(plain_text)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect()
}

impl Node {
    /// The node's id, which a keyed node keeps from one build of the page to the next. A slot has none: it is a part of
    /// the component it's in.
    pub fn id(&self) -> Option<u64> {
        match self {
            Node::Str { id, .. } => Some(*id),
            Node::Slot(_) => None,
            Node::Page(n) => Some(n.id),
            Node::Toolbar(n) => Some(n.id),
            Node::Stack(n) => Some(n.id),
            Node::Row(n) => Some(n.id),
            Node::Text(n) => Some(n.id),
            Node::Button(n) => Some(n.id),
            Node::Notice(n) => Some(n.id),
            Node::Toast(n) => Some(n.id),
            Node::Spinner(n) => Some(n.id),
            Node::Checkbox(n) => Some(n.id),
            Node::Confirm(n) => Some(n.id),
            Node::Badge(n) => Some(n.id),
            Node::Empty(n) => Some(n.id),
            Node::Loading(n) => Some(n.id),
            Node::Card(n) => Some(n.id),
            Node::Heading(n) => Some(n.id),
            Node::Dot(n) => Some(n.id),
            Node::Gauge(n) => Some(n.id),
            Node::Meter(n) => Some(n.id),
            Node::Board(n) => Some(n.id),
            Node::BoardRow(n) => Some(n.id),
            Node::BoardColumn(n) => Some(n.id),
            Node::List(n) => Some(n.id),
            Node::ListItem(n) => Some(n.id),
            Node::Disclosure(n) => Some(n.id),
            Node::HoverCard(n) => Some(n.id),
            Node::PopupMenu(n) => Some(n.id),
            Node::Select(n) => Some(n.id),
            Node::Chips(n) => Some(n.id),
            Node::TabStrip(n) => Some(n.id),
            Node::Combobox(n) => Some(n.id),
            Node::Menu(n) => Some(n.id),
            Node::ListButton(n) => Some(n.button.id),
            Node::SearchField(n) => Some(n.id),
            Node::Input(n) => Some(n.id),
            Node::Icon(n) => Some(n.id),
            Node::Svg(n) => Some(n.id),
            Node::Image(n) => Some(n.id),
            Node::Graph(n) => Some(n.id),
            Node::Avatar(n) => Some(n.id),
            Node::Skeleton(n) => Some(n.id),
            Node::Scroll(n) => Some(n.id),
            Node::Split(n) => Some(n.id),
            Node::ByWidth(n) => Some(n.id),
            Node::Bar(n) => Some(n.id),
            Node::Table(n) => Some(n.id),
            Node::Sunburst(n) => Some(n.id),
            Node::PromptRail(n) => Some(n.id),
            Node::Dialog(n) => Some(n.id),
            Node::Sheet(n) => Some(n.id),
            Node::Terminal(n) => Some(n.id),
            Node::OpenedTab(n) => Some(n.id),
            Node::WebView(n) => Some(n.id),
            Node::Code(n) => Some(n.id),
            Node::Diagram(n) => Some(n.id),
            Node::Actions(n) => Some(n.id),
        }
    }

    /// What the component holds, one list for each of its named parts.
    pub fn parts(&self) -> Vec<&[Node]> {
        match self {
            Node::Str { .. } => vec![],
            Node::Slot(n) => vec![&n.children],
            Node::Page(n) => vec![&n.toolbar, &n.body, &n.toasts],
            Node::TabStrip(n) => vec![&n.actions],
            Node::Toolbar(n) => vec![&n.title, &n.filters, &n.actions],
            Node::Stack(n) => vec![&n.children],
            Node::Row(n) => vec![&n.children],
            Node::Text(n) => vec![&n.children],
            Node::Button(n) => vec![&n.children],
            Node::ListButton(n) => vec![&n.button.children],
            Node::Notice(n) => vec![&n.children],
            Node::Toast(n) => vec![&n.children],
            Node::Spinner(_) => vec![],
            Node::Checkbox(n) => vec![&n.children],
            Node::Confirm(n) => vec![&n.title, &n.body, &n.actions],
            Node::Badge(n) => vec![&n.children],
            Node::Empty(n) => vec![&n.title, &n.description, &n.children],
            Node::Loading(n) => vec![&n.children],
            Node::Card(n) => vec![&n.children],
            Node::Heading(n) => vec![&n.children],
            Node::Diagram(n) => vec![&n.code],
            Node::Dot(_)
            | Node::Select(_)
            | Node::Chips(_)
            | Node::SearchField(_)
            | Node::Input(_)
            | Node::Icon(_)
            | Node::Svg(_)
            | Node::Image(_)
            | Node::Graph(_)
            | Node::Avatar(_)
            | Node::Skeleton(_)
            | Node::Sunburst(_)
            | Node::PromptRail(_)
            | Node::Terminal(_)
            | Node::OpenedTab(_)
            | Node::WebView(_)
            | Node::Code(_) => vec![],
            Node::Scroll(n) => vec![&n.children],
            Node::Split(n) => vec![&n.start, &n.end],
            Node::ByWidth(n) => vec![&n.wide, &n.narrow],
            Node::Bar(n) => vec![&n.children],
            Node::Table(n) => vec![&n.children],
            Node::Dialog(n) => vec![&n.children],
            Node::Actions(n) => vec![&n.children],
            Node::Gauge(n) => vec![&n.badge, &n.note],
            Node::Meter(_) => vec![],
            Node::Board(n) => vec![&n.header, &n.body],
            Node::BoardRow(n) => vec![&n.children],
            Node::BoardColumn(n) => vec![&n.title, &n.actions, &n.body],
            Node::List(n) => vec![&n.children],
            Node::ListItem(n) => vec![&n.children, &n.actions],
            Node::Disclosure(n) => vec![&n.summary, &n.body],
            Node::HoverCard(n) => vec![&n.children, &n.card],
            Node::PopupMenu(n) => vec![&n.items],
            Node::Combobox(n) => vec![&n.field, &n.options, &n.empty],
            Node::Menu(n) => vec![&n.trigger, &n.items],
            Node::Sheet(n) => vec![&n.title, &n.description, &n.header, &n.body],
        }
    }

    /// `parts`, to change.
    fn parts_mut(&mut self) -> Vec<&mut Vec<Node>> {
        match self {
            Node::Str { .. } => vec![],
            Node::Slot(n) => vec![&mut n.children],
            Node::Page(n) => vec![&mut n.toolbar, &mut n.body, &mut n.toasts],
            Node::TabStrip(n) => vec![&mut n.actions],
            Node::Toolbar(n) => vec![&mut n.title, &mut n.filters, &mut n.actions],
            Node::Stack(n) => vec![&mut n.children],
            Node::Row(n) => vec![&mut n.children],
            Node::Text(n) => vec![&mut n.children],
            Node::Button(n) => vec![&mut n.children],
            Node::ListButton(n) => vec![&mut n.button.children],
            Node::Notice(n) => vec![&mut n.children],
            Node::Toast(n) => vec![&mut n.children],
            Node::Spinner(_) => vec![],
            Node::Checkbox(n) => vec![&mut n.children],
            Node::Confirm(n) => vec![&mut n.title, &mut n.body, &mut n.actions],
            Node::Badge(n) => vec![&mut n.children],
            Node::Empty(n) => vec![&mut n.title, &mut n.description, &mut n.children],
            Node::Loading(n) => vec![&mut n.children],
            Node::Card(n) => vec![&mut n.children],
            Node::Heading(n) => vec![&mut n.children],
            Node::Diagram(n) => vec![&mut n.code],
            Node::Dot(_)
            | Node::Select(_)
            | Node::Chips(_)
            | Node::SearchField(_)
            | Node::Input(_)
            | Node::Icon(_)
            | Node::Svg(_)
            | Node::Image(_)
            | Node::Graph(_)
            | Node::Avatar(_)
            | Node::Skeleton(_)
            | Node::Sunburst(_)
            | Node::PromptRail(_)
            | Node::Terminal(_)
            | Node::OpenedTab(_)
            | Node::WebView(_)
            | Node::Code(_) => vec![],
            Node::Scroll(n) => vec![&mut n.children],
            Node::Split(n) => vec![&mut n.start, &mut n.end],
            Node::ByWidth(n) => vec![&mut n.wide, &mut n.narrow],
            Node::Bar(n) => vec![&mut n.children],
            Node::Table(n) => vec![&mut n.children],
            Node::Dialog(n) => vec![&mut n.children],
            Node::Actions(n) => vec![&mut n.children],
            Node::Gauge(n) => vec![&mut n.badge, &mut n.note],
            Node::Meter(_) => vec![],
            Node::Board(n) => vec![&mut n.header, &mut n.body],
            Node::BoardRow(n) => vec![&mut n.children],
            Node::BoardColumn(n) => vec![&mut n.title, &mut n.actions, &mut n.body],
            Node::List(n) => vec![&mut n.children],
            Node::ListItem(n) => vec![&mut n.children, &mut n.actions],
            Node::Disclosure(n) => vec![&mut n.summary, &mut n.body],
            Node::HoverCard(n) => vec![&mut n.children, &mut n.card],
            Node::PopupMenu(n) => vec![&mut n.items],
            Node::Combobox(n) => vec![&mut n.field, &mut n.options, &mut n.empty],
            Node::Menu(n) => vec![&mut n.trigger, &mut n.items],
            Node::Sheet(n) => vec![&mut n.title, &mut n.description, &mut n.header, &mut n.body],
        }
    }
}

struct Walk {
    nodes: usize,
}

impl Walk {
    fn children(&mut self, raw: Vec<Raw>, depth: usize) -> Result<Vec<Node>, TreeError> {
        let mut out = Vec::with_capacity(raw.len());
        for child in raw {
            if let Some(node) = self.node(child, depth + 1)? {
                out.push(node);
            }
        }
        Ok(out)
    }

    fn node(&mut self, raw: Raw, depth: usize) -> Result<Option<Node>, TreeError> {
        if depth > MAX_DEPTH {
            return Err(TreeError::TooDeep);
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(TreeError::TooManyNodes);
        }
        let Raw {
            id,
            kind,
            props,
            children,
            text,
        } = raw;
        if kind == "#text" {
            return Ok(Some(Node::Str {
                id,
                text: cut(text),
            }));
        }
        // Checked before the children are walked, so a component nobody draws costs nothing.
        if !matches!(
            kind.as_str(),
            "Slot"
                | "Page"
                | "Toolbar"
                | "Stack"
                | "Row"
                | "Text"
                | "Button"
                | "Notice"
                | "Toast"
                | "Spinner"
                | "Checkbox"
                | "Confirm"
                | "Badge"
                | "Empty"
                | "Loading"
                | "Card"
                | "Heading"
                | "Dot"
                | "Gauge"
                | "Meter"
                | "Board"
                | "BoardRow"
                | "BoardColumn"
                | "List"
                | "ListItem"
                | "Disclosure"
                | "HoverCard"
                | "PopupMenu"
                | "Select"
                | "Chips"
                | "TabStrip"
                | "Tab"
                | "TabGroup"
                | "ListButton"
                | "SearchField"
                | "TextInput"
                | "Textarea"
                | "Icon"
                | "Svg"
                | "Image"
                | "Diagram"
                | "Graph"
                | "Avatar"
                | "Skeleton"
                | "Scroll"
                | "Split"
                | "ByWidth"
                | "Bar"
                | "Table"
                | "Sunburst"
                | "PromptRail"
                | "Menu"
                | "Dialog"
                | "Sheet"
                | "Terminal"
                | "OpenedTab"
                | "WebView"
                | "Code"
                | "ListRow"
                | "Section"
                | "Actions"
        ) {
            return Ok(None);
        }
        // A strip reads its own tabs and groups; one anywhere else has nothing to be in.
        match kind.as_str() {
            "TabStrip" => return tab_strip::parse(self, id, &props, children, depth).map(Some),
            "Tab" | "TabGroup" => return Ok(None),
            _ => {}
        }
        let children = self.children(children, depth)?;
        let on = |name: &str| props.get(name) == Some(&Value::Bool(true));
        let tone = str_prop(&props, "tone").and_then(Tone::choose);
        let handler = |name| {
            str_prop(&props, name)
                .filter(|value| !on("disabled") && valid_handler(value))
                .map(str::to_owned)
        };
        Ok(Some(match kind.as_str() {
            "Slot" => Node::Slot(Slot {
                name: str_prop(&props, "name").unwrap_or_default().to_owned(),
                children,
            }),
            "Page" => {
                let mut slots = Slots(children);
                Node::Page(Page {
                    id,
                    toolbar: slots.take("toolbar"),
                    flush: on("flush"),
                    body: slots.take("body"),
                    on_text_scale: handler("onTextScale"),
                    claims: claims(&props),
                    on_shortcut: handler("onShortcut"),
                    backdrop: str_prop(&props, "backdrop").and_then(Backdrop::named),
                    column: number(&props, "column").filter(|width| *width > 0.0).map(|width| width as f32),
                    toasts: slots.take("toasts"),
                })
            }
            "Toolbar" => {
                let mut slots = Slots(children);
                Node::Toolbar(Toolbar {
                    id,
                    title: slots.take("title"),
                    filters: slots.take("children"),
                    actions: slots.take("actions"),
                })
            }
            "Stack" => combobox(Stack {
                id,
                gap: choice(&props, "gap"),
                grow: on("grow"),
                fill: on("fill"),
                width: number(&props, "width")
                    .filter(|width| *width > 0.0)
                    .map(|width| width.min(2_000.0) as f32),
                max_width: number(&props, "maxWidth")
                    .filter(|width| *width > 0.0)
                    .map(|width| width as f32),
                enter: str_prop(&props, "enter") == Some("rise"),
                exit: str_prop(&props, "exit") == Some("fade"),
                markdown: on("markdown"),
                links: on("links"),
                hover_group: on("hoverGroup"),
                find: str_prop(&props, "find").map(find_words).filter(|words| !words.is_empty()),
                find_current: on("findCurrent"),
                on_context_menu: handler("onContextMenu"),
                inset: false,
                measure: None,
                min_share: None,
                min_width: number(&props, "minWidth").filter(|width| *width > 0.0).map(|width| width.min(2_000.0) as f32),
                quote: on("quote"),
                scroll: on("scroll"),
                tile: match str_prop(&props, "tile") {
                    Some("icon") => Some(Tile::Icon),
                    Some("success") => Some(Tile::Success),
                    Some("danger") => Some(Tile::Danger),
                    _ => None,
                },
                pt: number(&props, "pt").filter(|pt| *pt > 0.0).map(|pt| pt.min(200.0) as f32),
                float_bottom: on("floatBottom"),
                float_top: on("floatTop"),
                children: parts(children),
            }),
            "ListRow" => kit::list_row(id, children, handler("onClick"), title(&props)),
            "Section" => {
                let fold = on("collapsible").then(|| (props.get("open").and_then(Value::as_bool), handler("onOpenChange")));
                kit::section(id, children, fold)
            }
            "Actions" => kit::actions(id, children),
            "Row" => Node::Row(Row {
                id,
                gap: choice(&props, "gap"),
                align: choice(&props, "align"),
                justify: choice(&props, "justify"),
                wrap: on("wrap") && !on("scroll"),
                grow: on("grow"),
                scroll: on("scroll"),
                reveal: on("scroll").then(|| props.get("reveal").and_then(Value::as_u64).and_then(|at| usize::try_from(at).ok())).flatten(),
                children: parts(children),
            }),
            "Text" => Node::Text(Text {
                id,
                tone,
                size: choice(&props, "size"),
                weight: choice(&props, "weight"),
                mono: on("mono"),
                italic: on("italic"),
                strike: on("strike"),
                truncate: on("truncate"),
                shrink_last: str_prop(&props, "shrink") == Some("last"),
                expandable: on("expandable"),
                clamp: on("clamp"),
                grow: on("grow"),
                on_click: str_prop(&props, "onClick")
                    .filter(|handler| valid_handler(handler))
                    .map(str::to_owned),
                title: title(&props),
                shimmer: on("shimmer"),
                mark: on("mark"),
                show_on_hover: on("showOnHover"),
                since: props.get("since").and_then(Value::as_f64).map(|ms| ms as i64),
                select: props.get("select") != Some(&Value::Bool(false)),
                links: on("links"),
                href: str_prop(&props, "href").filter(|href| link_href(href)).map(str::to_owned),
                children: parts(children),
            }),
            "Terminal" => Node::Terminal(Terminal {
                id,
                pane: str_prop(&props, "pane").filter(|pane| pane.len() <= 20).unwrap_or_default().to_owned(),
                height: number(&props, "height").unwrap_or(220.0).clamp(80.0, 800.0) as f32,
                fill: on("fill"),
            }),
            "OpenedTab" => Node::OpenedTab(OpenedTab {
                id,
                tab: str_prop(&props, "tab").filter(|tab| tab.len() <= 20).unwrap_or_default().to_owned(),
                height: number(&props, "height").unwrap_or(220.0).clamp(80.0, 2000.0) as f32,
                fill: on("fill"),
            }),
            "WebView" => {
                // A partition asked for and not valid loads nothing, rather than the plugin's one store: a page that
                // keeps two accounts apart would otherwise show one account's sign-in in the other's view.
                let partition = props.get("partition").map(|name| name.as_str().filter(|name| web_partition(name)));
                let refused = matches!(partition, Some(None));
                Node::WebView(WebView {
                    id,
                    name: str_prop(&props, "name").filter(|name| name.len() <= WEB_NAME_MAX).unwrap_or_default().to_owned(),
                    url: str_prop(&props, "url").and_then(web_address).filter(|_| !refused),
                    commands: match props.get("command") {
                        _ if refused => Vec::new(),
                        Some(Value::Array(list)) => list.iter().take(WEB_COMMANDS_MAX).filter_map(web_command).collect(),
                        Some(one) => web_command(one).into_iter().collect(),
                        None => Vec::new(),
                    },
                    keep_data: props.get("keepData") != Some(&Value::Bool(false)),
                    partition: partition.flatten().unwrap_or_default().to_owned(),
                    height: number(&props, "height").unwrap_or(400.0).clamp(80.0, 4000.0) as f32,
                    fill: on("fill"),
                    on_state: handler("onState"),
                    on_result: handler("onResult"),
                    hidden: on("hidden"),
                    live: on("live"),
                    popup: props.get("popup").and_then(Value::as_u64),
                    on_popup: handler("onPopup"),
                    on_close: handler("onClose"),
                    on_download: handler("onDownload"),
                })
            }
            "Avatar" => Node::Avatar(Avatar {
                id,
                name: text_prop(&props, "name"),
                large: str_prop(&props, "size") == Some("large"),
            }),
            "Skeleton" => Node::Skeleton(Skeleton {
                id,
                width: match props.get("width") {
                    Some(Value::Number(width)) => width
                        .as_f64()
                        .filter(|width| *width > 0.0)
                        .map(|width| Length::Points(width.min(2_000.0) as f32)),
                    Some(Value::String(width)) => width
                        .strip_suffix('%')
                        .and_then(|percent| percent.trim().parse::<f32>().ok())
                        .filter(|percent| *percent > 0.0)
                        .map(|percent| Length::Percent(percent.min(100.0))),
                    _ => None,
                },
                height: number(&props, "height").unwrap_or(14.0).clamp(1.0, 400.0) as f32,
            }),
            "Button" => Node::Button(Button {
                id,
                variant: choice(&props, "variant"),
                size: choice(&props, "size"),
                chip: on("chip"),
                pressed: on("pressed"),
                disabled: on("disabled"),
                label: str_prop(&props, "label").map(|label| cut(label.to_owned())),
                title: title(&props),
                wrap: on("wrap"),
                round: on("round"),
                join: match str_prop(&props, "join") {
                    Some("start") => Some(Join::Start),
                    Some("end") => Some(Join::End),
                    _ => None,
                },
                on_click: handler("onClick"),
                on_key_down: handler("onKeyDown"),
                shortcut: str_prop(&props, "shortcut").and_then(Shortcut::parse),
                description: str_prop(&props, "description")
                    .filter(|text| !text.is_empty())
                    .map(|text| cut(text.to_owned())),
                show_on_hover: on("showOnHover"),
                keep: on("keep"),
                on_close: handler("onClose"),
                view: view_prop(&props, "view"),
                opens: view_prop(&props, "opens"),
                children: parts(children),
            }),
            "Notice" => Node::Notice(Notice {
                id,
                tone,
                children: parts(children),
            }),
            "Toast" => Node::Toast(Toast {
                id,
                tone,
                on_dismiss: handler("onDismiss"),
                children: parts(children),
            }),
            "Spinner" => Node::Spinner(Spinner {
                id,
                large: str_prop(&props, "size") == Some("large"),
                label: text_prop(&props, "label"),
            }),
            "Checkbox" => Node::Checkbox(Checkbox {
                id,
                checked: on("checked"),
                disabled: on("disabled"),
                switch: on("switch"),
                label: text_prop(&props, "label"),
                on_change: handler("onChange"),
                children: parts(children),
            }),
            "Confirm" => {
                let mut slots = Slots(children);
                Node::Confirm(Confirm {
                    id,
                    title: slots.take("title"),
                    body: slots.take("body"),
                    actions: slots.take("actions"),
                    tone,
                })
            }
            "Badge" => Node::Badge(Badge {
                id,
                // An unset variant is the quiet pill; the loud filled one is only for a badge that asks for `default`.
                variant: str_prop(&props, "variant").and_then(Variant::choose).unwrap_or(Variant::Secondary),
                tone,
                small: str_prop(&props, "size") == Some("sm"),
                on_click: handler("onClick"),
                title: title(&props),
                children: parts(children),
            }),
            "Empty" => {
                let mut slots = Slots(children);
                Node::Empty(Empty {
                    id,
                    fill: on("fill"),
                    glow: str_prop(&props, "backdrop") == Some("glow"),
                    title: slots.take("title"),
                    description: slots.take("description"),
                    children: slots.take("children"),
                })
            }
            "Loading" => Node::Loading(Loading {
                id,
                children: parts(children),
            }),
            "Card" => Node::Card(Card {
                id,
                raised: str_prop(&props, "variant") == Some("raised"),
                pill: str_prop(&props, "variant") == Some("pill"),
                well: str_prop(&props, "variant") == Some("well"),
                rows: str_prop(&props, "variant") == Some("rows"),
                scrolls: on("scroll"),
                fill: on("fill"),
                compact: on("compact"),
                tone,
                children: parts(children),
            }),
            "Heading" => Node::Heading(Heading {
                id,
                section: number(&props, "level") == Some(3.0),
                view: view_prop(&props, "view"),
                children: parts(children),
            }),
            "Dot" => Node::Dot(Dot {
                id,
                tone,
                color: number(&props, "color")
                    .filter(|color| (0.0..=16_777_215.0).contains(color))
                    .map(|color| color as u32),
                state: match str_prop(&props, "state") {
                    Some("working") => Some(crate::agents::AgentState::Working),
                    Some("blocked") => Some(crate::agents::AgentState::Blocked),
                    Some("done") => Some(crate::agents::AgentState::Done),
                    Some("idle") => Some(crate::agents::AgentState::Idle),
                    _ => None,
                },
            }),
            "Scroll" => Node::Scroll(Scroll {
                id,
                follow_end: str_prop(&props, "follow") == Some("end"),
                on_reach_start: handler("onReachStart"),
                on_reach_end: handler("onReachEnd"),
                text_scale: number(&props, "textScale").map(|scale| scale.clamp(0.5, 2.0) as f32),
                scroll_to: props.get("scrollTo").and_then(|to| {
                    let index = to.get("index")?.as_u64()?;
                    Some((usize::try_from(index).ok()?, to.get("token")?.as_u64()?))
                }),
                track: props
                    .get("track")
                    .and_then(Value::as_array)
                    .map(|track| track.iter().filter_map(Value::as_u64).take(MAX_TRACKED).filter_map(|at| usize::try_from(at).ok()).collect())
                    .unwrap_or_default(),
                on_track: handler("onTrack"),
                on_follow: handler("onFollow"),
                max_height: number(&props, "maxHeight").filter(|height| *height > 0.0).map(|height| height.min(10_000.0) as f32),
                children: parts(children),
            }),
            "Table" => Node::Table(Table { id, children }),
            "Bar" => Node::Bar(Bar {
                id,
                edge: choice(&props, "edge"),
                gap: choice(&props, "gap"),
                slim: str_prop(&props, "variant") == Some("slim"),
                fill: on("fill"),
                children: parts(children),
            }),
            "Sheet" => {
                let mut slots = Slots(children);
                Node::Sheet(Sheet {
                    id,
                    title: slots.take("title"),
                    description: slots.take("description"),
                    header: slots.take("header"),
                    body: parts(slots.0),
                    on_close: handler("onClose"),
                })
            }
            "Split" => {
                let mut slots = Slots(children);
                Node::Split(Split {
                    id,
                    size: number(&props, "defaultSize")
                        .unwrap_or(280.0)
                        .clamp(16.0, 1_000.0) as f32,
                    fixed_end: str_prop(&props, "side") == Some("end"),
                    collapse_below: number(&props, "collapseBelow")
                        .filter(|below| *below > 0.0)
                        .map(|below| below.min(10_000.0) as f32),
                    pinned: on("pinned"),
                    float: on("float"),
                    dock: on("dock"),
                    on_resize: handler("onResize"),
                    min_size: number(&props, "minSize").unwrap_or(120.0).clamp(16.0, 1_000.0) as f32,
                    min_rest: number(&props, "minRest").unwrap_or(0.0).clamp(0.0, 10_000.0) as f32,
                    reset_size: number(&props, "resetSize").filter(|size| *size > 0.0).map(|size| size.min(1_000.0) as f32),
                    on_narrow: handler("onNarrow"),
                    on_close: handler("onClose"),
                    inset_below: number(&props, "insetBelow")
                        .filter(|below| *below > 0.0)
                        .map(|below| below.min(10_000.0) as f32),
                    inset_column: number(&props, "insetColumn")
                        .filter(|column| *column > 0.0)
                        .map(|column| column.min(10_000.0) as f32),
                    inset_least: number(&props, "insetLeast")
                        .filter(|least| *least > 0.0)
                        .map(|least| least.min(10_000.0) as f32),
                    hairline: props.get("hairline").and_then(|value| value.as_bool()) != Some(false),
                    gap: str_prop(&props, "gap").and_then(Gap::choose).unwrap_or(Gap::None),
                    start: slots.take("start"),
                    end: slots.take("end"),
                })
            }
            "ByWidth" => {
                let mut slots = Slots(children);
                Node::ByWidth(ByWidth {
                    id,
                    below: number(&props, "below").unwrap_or(0.0).clamp(0.0, 10_000.0) as f32,
                    wide: slots.take("wide"),
                    narrow: slots.take("narrow"),
                })
            }
            "Sunburst" => Node::Sunburst(sunburst::parse(id, &props)?),
            "PromptRail" => Node::PromptRail(prompt_rail::parse(id, &props)),
            "Code" => Node::Code(code::parse(id, &props, tone)),
            "Diagram" => match diagram::parse(id, &props) {
                Some(diagram) => Node::Diagram(diagram),
                None => return Ok(None),
            },
            "Dialog" => Node::Dialog(Dialog {
                id,
                title: text_prop(&props, "title"),
                width: number(&props, "width")
                    .unwrap_or(560.0)
                    .clamp(280.0, 1_000.0) as f32,
                fill: on("fill"),
                on_close: handler("onClose"),
                children: parts(children),
            }),
            "Gauge" => {
                let mut slots = Slots(children);
                Node::Gauge(Gauge {
                    id,
                    label: text_prop(&props, "label"),
                    percent: number(&props, "percent").unwrap_or(0.0).clamp(0.0, 100.0),
                    levels: levels(&props),
                    parts: number(&props, "parts").unwrap_or(1.0).clamp(1.0, 10.0) as u32,
                    badge: slots.take("badge"),
                    note: slots.take("note"),
                    loading: on("loading"),
                })
            }
            "Meter" => Node::Meter(Meter {
                id,
                label: text_prop(&props, "label"),
                percent: number(&props, "percent").unwrap_or(0.0).clamp(0.0, 100.0),
                tone,
            }),
            "Board" => {
                let lanes = on("lanes");
                let (header, body) = if lanes {
                    let mut slots = Slots(children);
                    (slots.take("header"), slots.take("body"))
                } else {
                    (Vec::new(), parts(children))
                };
                Node::Board(Board {
                    id,
                    label: text_prop(&props, "label"),
                    lanes,
                    header,
                    body,
                })
            }
            "BoardRow" => Node::BoardRow(List {
                id,
                children: parts(children),
            }),
            "BoardColumn" => {
                let mut slots = Slots(children);
                Node::BoardColumn(BoardColumn {
                    id,
                    label: text_prop(&props, "label"),
                    cell: on("cell"),
                    count: props.get("count").and_then(Value::as_u64),
                    title: slots.take("title"),
                    actions: slots.take("actions"),
                    body: slots.take("body"),
                })
            }
            "List" => Node::List(List {
                id,
                children: parts(children),
            }),
            "ListItem" => {
                let mut slots = Slots(children);
                let actions = slots.take("actions");
                Node::ListItem(ListItem {
                    id,
                    children: parts(slots.0),
                    actions,
                })
            }
            "HoverCard" => {
                let mut slots = Slots(children);
                let card = slots.take("card");
                Node::HoverCard(HoverCard {
                    id,
                    card,
                    children: parts(slots.0),
                    width: number(&props, "width").map_or(300.0, |width| width.clamp(160.0, 480.0) as f32),
                })
            }
            "PopupMenu" => Node::PopupMenu(PopupMenu {
                id,
                // A point far outside any window is as good as none: the menu is moved in to stay in the window.
                x: number(&props, "x").map_or(0.0, |x| x.clamp(-100_000.0, 100_000.0) as f32),
                y: number(&props, "y").map_or(0.0, |y| y.clamp(-100_000.0, 100_000.0) as f32),
                on_close: handler("onClose"),
                items: children.into_iter().filter(|node| matches!(node, Node::Button(_))).collect(),
            }),
            "Disclosure" => {
                let mut slots = Slots(children);
                Node::Disclosure(Disclosure {
                    id,
                    open: props.get("open").and_then(Value::as_bool),
                    on_open_change: handler("onOpenChange"),
                    section: false,
                    summary: slots.take("summary"),
                    body: slots.take("body"),
                })
            }
            "Graph" => Node::Graph(graph(id, &props)?),
            "SearchField" => Node::SearchField(SearchField {
                id,
                label: text_prop(&props, "label"),
                placeholder: text_prop(&props, "placeholder"),
                value: str_prop(&props, "defaultValue").map(str::to_owned),
                on_input: str_prop(&props, "onInput")
                    .filter(|s| valid_handler(s))
                    .map(str::to_owned),
            }),
            "TextInput" | "Textarea" => Node::Input(Input {
                id,
                label: text_prop(&props, "label"),
                placeholder: text_prop(&props, "placeholder"),
                value: str_prop(&props, "value")
                    .unwrap_or_default()
                    .chars()
                    .take(MAX_INPUT_CHARS)
                    .collect(),
                rows: (kind == "Textarea")
                    .then(|| number(&props, "rows").unwrap_or(2.0).clamp(1.0, 24.0) as usize),
                max_rows: (kind == "Textarea").then(|| {
                    let rows = number(&props, "rows").unwrap_or(2.0).clamp(1.0, 24.0) as usize;
                    let most = number(&props, "maxRows").unwrap_or(12.0).clamp(1.0, 48.0) as usize;
                    most.max(rows)
                }),
                enter_submits: on("submitOnEnter"),
                takes_tab: on("takesTab"),
                takes_shift_tab: on("takesShiftTab"),
                history_keys: on("historyKeys"),
                bare: str_prop(&props, "variant") == Some("bare"),
                disabled: on("disabled"),
                max_length: number(&props, "maxLength")
                    .filter(|max| *max >= 0.0)
                    .map(|max| max as usize),
                on_change: handler("onChange"),
                on_key_down: handler("onKeyDown"),
                on_blur: handler("onBlur"),
                on_paste_image: handler("onPasteImage"),
                paste_limit: number(&props, "pasteLimit")
                    .filter(|limit| *limit >= 0.0)
                    .map(|limit| limit as usize),
                on_paste_refused: handler("onPasteRefused"),
                auto_focus: on("autoFocus"),
                select_on_focus: on("selectOnFocus"),
                open_on_focus: props.get("openOnFocus") != Some(&Value::Bool(false)),
                auto_highlight: props.get("autoHighlight") != Some(&Value::Bool(false)),
                password: kind == "TextInput" && str_prop(&props, "type") == Some("password"),
                time: kind == "TextInput" && str_prop(&props, "type") == Some("time"),
            }),
            "Icon" => match str_prop(&props, "name").and_then(IconName::choose) {
                Some(name) => Node::Icon(Icon {
                    id,
                    name,
                    size: number(&props, "size").unwrap_or(16.0).clamp(8.0, 32.0) as f32,
                }),
                None => return Ok(None),
            },
            // One that holds anything the app doesn't draw is left out, as an icon it has no name for is.
            "Svg" => match svg::parse(id, &props) {
                Some(drawing) => Node::Svg(drawing),
                None => return Ok(None),
            },
            // One whose `src` isn't an id a page registered is left out, as a path or a URL would be.
            "Image" => match picture::parse(id, &props) {
                Some(picture) => Node::Image(picture),
                None => return Ok(None),
            },
            "ListButton" => Node::ListButton(ListButton {
                button: Button {
                    id,
                    variant: Variant::Ghost,
                    size: ButtonSize::Default,
                    chip: false,
                    pressed: false,
                    disabled: on("disabled"),
                    label: None,
                    title: title(&props),
                    wrap: false,
                    round: false,
                    join: None,
                    on_click: handler("onClick"),
                    on_key_down: handler("onKeyDown"),
                    shortcut: str_prop(&props, "shortcut").and_then(Shortcut::parse),
                    description: None,
                    show_on_hover: false,
                    keep: false,
                    on_close: None,
                    view: None,
                    opens: None,
                    children: parts(children),
                },
                indent: number(&props, "indent")
                    .unwrap_or_default()
                    .clamp(0.0, 240.0) as f32,
                expanded: props.get("aria-expanded").and_then(Value::as_bool),
                vertical: str_prop(&props, "layout") == Some("column"),
                baseline: str_prop(&props, "align") == Some("baseline"),
            }),
            "Select" | "Chips" => {
                let select = Select {
                    id,
                    label: text_prop(&props, "label"),
                    options: options(&props),
                    value: str_prop(&props, "value").map(|value| cut(value.to_owned())),
                    on_change: str_prop(&props, "onChange")
                        .filter(|handler| valid_handler(handler))
                        .map(str::to_owned),
                    on_open: str_prop(&props, "onOpen")
                        .filter(|handler| kind == "Select" && valid_handler(handler))
                        .map(str::to_owned),
                    line: kind == "Chips" && on("line"),
                    segmented: kind == "Chips" && on("segmented"),
                    quiet: kind == "Select" && str_prop(&props, "variant") == Some("ghost"),
                    badge: str_prop(&props, "badge")
                        .filter(|badge| !badge.is_empty())
                        .map(|badge| cut(badge.to_owned())),
                    display: str_prop(&props, "display")
                        .filter(|display| !display.is_empty())
                        .map(|display| cut(display.to_owned())),
                };
                if kind == "Chips" {
                    Node::Chips(select)
                } else {
                    Node::Select(select)
                }
            }
            "Menu" => {
                // The first button opens it; the buttons and headings after it are its items.
                let mut items: Vec<Node> =
                    children.into_iter().filter(|node| matches!(node, Node::Button(_) | Node::Heading(_))).collect();
                let trigger = items.iter().position(|node| matches!(node, Node::Button(_))).map(|at| items.remove(at));
                let search = props.get("search").and_then(Value::as_object).map(|search| MenuSearch {
                    placeholder: str_prop(search, "placeholder")
                        .filter(|placeholder| !placeholder.trim().is_empty())
                        .unwrap_or("Search")
                        .chars()
                        .take(MAX_PLACEHOLDER_CHARS)
                        .collect(),
                    views: search
                        .get("views")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                        .filter_map(|(name, placeholder)| Some((name.chars().take(MAX_VIEW_CHARS).collect(), placeholder.as_str()?.chars().take(MAX_PLACEHOLDER_CHARS).collect())))
                        .take(MAX_MENU_VIEWS)
                        .collect(),
                });
                Node::Menu(Menu {
                    id,
                    trigger: trigger.into_iter().collect(),
                    items,
                    end: str_prop(&props, "align") == Some("end"),
                    search,
                    shrink: on("shrink"),
                    chip: str_prop(&props, "trigger") == Some("chip"),
                })
            }
            _ => return Ok(None),
        }))
    }
}

fn cut(text: String) -> String {
    if text.len() <= MAX_TEXT_CHARS {
        return text;
    }
    text.chars().take(MAX_TEXT_CHARS).collect()
}

/// The most characters of a `find` that are looked for.
const MAX_FIND_CHARS: usize = 200;

/// A `find` as it is looked for: trimmed and in lower case.
fn find_words(words: &str) -> String {
    words.trim().chars().take(MAX_FIND_CHARS).flat_map(char::to_lowercase).collect()
}

/// An item's `view` or `opens`: the name of a view of a searchable menu, when it is a non-empty string.
fn view_prop(props: &Map<String, Value>, name: &str) -> Option<String> {
    str_prop(props, name).filter(|view| !view.is_empty()).map(|view| view.chars().take(MAX_VIEW_CHARS).collect())
}

fn str_prop<'a>(props: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    props.get(name).and_then(Value::as_str)
}

/// A string prop as text the page shows, cut to `MAX_TEXT_CHARS`, or nothing when it isn't one.
fn text_prop(props: &Map<String, Value>, name: &str) -> String {
    cut(str_prop(props, name).unwrap_or_default().to_owned())
}

/// A `title`: the hover text, none when empty.
fn title(props: &Map<String, Value>) -> Option<String> {
    str_prop(props, "title")
        .filter(|title| !title.is_empty())
        .map(|title| cut(title.to_owned()))
}

fn number(props: &Map<String, Value>, name: &str) -> Option<f64> {
    props.get(name).and_then(Value::as_f64)
}

/// `[warn, danger]`: anything but two numbers is no levels.
fn levels(props: &Map<String, Value>) -> Option<(f64, f64)> {
    match props.get("levels")?.as_array()?.as_slice() {
        [warn, danger] => Some((warn.as_f64()?, danger.as_f64()?)),
        _ => None,
    }
}

/// `[{value, label, disabled?, detail?, toggle?, heading?, checked?}]`: an entry with no string `value` isn't one, and a missing label is the value.
fn options(props: &Map<String, Value>) -> Vec<SelectOption> {
    option_list(props.get("options"), true)
}

/// `options`' rows, with those of a row's own `options` too when `nested` allows.
fn option_list(all: Option<&Value>, nested: bool) -> Vec<SelectOption> {
    let Some(Value::Array(all)) = all else {
        return Vec::new();
    };
    all.iter()
        .filter_map(|option| {
            let option = option.as_object()?;
            let value = cut(str_prop(option, "value")?.to_owned());
            Some(SelectOption {
                label: str_prop(option, "label")
                    .map_or_else(|| value.clone(), |l| cut(l.to_owned())),
                disabled: option.get("disabled") == Some(&Value::Bool(true)),
                detail: str_prop(option, "detail").map(|detail| cut(detail.to_owned())),
                toggle: option.get("toggle").and_then(Value::as_bool),
                heading: option.get("heading") == Some(&Value::Bool(true)),
                checked: option.get("checked").and_then(Value::as_bool),
                trailing: str_prop(option, "trailing").map(|text| cut(text.to_owned())),
                pill: str_prop(option, "pill").map(|text| cut(text.to_owned())),
                children: option_list(option.get("options").filter(|_| nested), false),
                value,
            })
        })
        .take(MAX_OPTIONS)
        .collect()
}

fn choice<T: Choice + Default>(props: &Map<String, Value>, name: &str) -> T {
    str_prop(props, name)
        .and_then(T::choose)
        .unwrap_or_default()
}

/// An id the page made: `<instance id>:<prop>`. Anything else isn't one, and a click on it would reach nothing.
fn valid_handler(handler: &str) -> bool {
    handler.len() <= MAX_HANDLER_BYTES
        && handler
            .split_once(':')
            .is_some_and(|(id, name)| !id.is_empty() && !name.is_empty())
        && handler
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b':' || b == b'_')
}

/// `stack` as a `Combobox` when it is exactly what wings-plugin-ui/native's `Combobox` renders: a field with no key or
/// blur handler of its own, then its options as plain chips in a wrapping row, or a small muted line when none match.
/// When the field holds an option, or is empty with none to suggest, the stack is the field alone and stays a stack.
fn combobox(stack: Stack) -> Node {
    let plain = stack.on_context_menu.is_none()
        && stack.gap == Gap::S
        && !stack.grow && stack.width.is_none() && stack.max_width.is_none();
    // A picker's field selects its text when it takes the keyboard, and hears when it loses it. A message box that
    // sends on Enter takes suggestions too, like a chat's slash commands: it keeps its Enter while none show.
    let field = |node: &Node| {
        matches!(node, Node::Input(input) if !input.password
            && (input.enter_submits || (input.rows.is_none() && input.on_key_down.is_none())))
    };
    // An option's label, and its detail after it as a small muted text.
    let chip = |node: &Node| {
        matches!(node, Node::Button(button) if button.chip
        && !button.pressed
        && button.variant == Variant::Default
        && button.size == ButtonSize::Default
        && button.label.is_none()
        && button.on_click.is_some()
        && button.on_key_down.is_none()
        && match button.children.split_last() {
            Some((Node::Text(detail), label)) => {
                option_detail(detail) && label.iter().all(|child| matches!(child, Node::Str { .. }))
            }
            _ => button.children.iter().all(|child| matches!(child, Node::Str { .. })),
        })
    };
    let chips = |node: &Node| {
        matches!(node, Node::Row(row) if row.gap == Gap::S
            && row.wrap
            && !row.grow
            && row.align == Align::Center
            && row.justify == Justify::Start
            && !row.children.is_empty()
            && row.children.iter().all(chip))
    };
    let none_match = |node: &Node| matches!(node, Node::Text(text) if option_detail(text));
    if !(plain
        && stack.children.len() == 2
        && field(&stack.children[0])
        && (chips(&stack.children[1]) || none_match(&stack.children[1])))
    {
        return Node::Stack(stack);
    }
    let mut children = stack.children;
    let (options, empty) = match children.pop() {
        Some(Node::Row(row)) => (row.children, Vec::new()),
        Some(Node::Text(text)) => (Vec::new(), text.children),
        _ => unreachable!("matched above"),
    };
    Node::Combobox(Combobox {
        id: stack.id,
        field: children,
        options,
        empty,
    })
}

/// A small muted text with nothing else to it: a combobox option's detail, or its line saying nothing matches.
fn option_detail(text: &Text) -> bool {
    text.size == TextSize::Small
        && text.tone == Some(Tone::Muted)
        && text.weight == Weight::Normal
        && !text.mono
        && !text.truncate
        && !text.clamp
        && !text.grow
        && text.on_click.is_none()
}

/// A component's named parts, taken out by name.
struct Slots(Vec<Node>);

impl Slots {
    fn take(&mut self, name: &str) -> Vec<Node> {
        match self
            .0
            .iter()
            .position(|node| matches!(node, Node::Slot(slot) if slot.name == name))
        {
            Some(at) => match self.0.remove(at) {
                Node::Slot(slot) => slot.children,
                _ => unreachable!("position found a slot"),
            },
            None => Vec::new(),
        }
    }
}

/// What a component without named parts holds: a slot out of place has nothing to belong to, so it's dropped.
fn parts(children: Vec<Node>) -> Vec<Node> {
    children
        .into_iter()
        .filter(|node| !matches!(node, Node::Slot(_)))
        .collect()
}

#[cfg(test)]
mod tests;

impl Tree {
    /// Whether `next` is this tree again but for the text of inputs that already show it (`shows(id, text)`): a page
    /// sending back what was just typed, as each keystroke in a message box makes Claude chat do. Drawing the page again
    /// for that rebuilt a whole long chat once more for every key.
    pub fn echoes(&self, next: &Tree, shows: impl Fn(u64, &str) -> bool) -> bool {
        fn values(nodes: &[Node], into: &mut std::collections::HashMap<u64, String>) {
            for node in nodes {
                if let Node::Input(input) = node {
                    into.insert(input.id, input.value.clone());
                }
                for part in node.parts() {
                    values(part, into);
                }
            }
        }
        /// Puts back the text the inputs had before, saying whether each one that changed already shows its new text.
        fn restore(nodes: &mut [Node], before: &std::collections::HashMap<u64, String>, shows: &dyn Fn(u64, &str) -> bool) -> bool {
            let mut all = true;
            for node in nodes {
                if let Node::Input(input) = node
                    && let Some(old) = before.get(&input.id)
                    && *old != input.value
                {
                    all &= shows(input.id, &input.value);
                    input.value = old.clone();
                }
                for part in node.parts_mut() {
                    all &= restore(part, before, shows);
                }
            }
            all
        }
        let mut before = std::collections::HashMap::new();
        values(&self.children, &mut before);
        let mut next = next.clone();
        restore(&mut next.children, &before, &shows) && next == *self
    }

    /// The nodes that differ between this tree and `next`, the innermost ones whose children are the same, by the path of
    /// node kinds to them, with both versions: what a page changed in a tree it sent.
    #[cfg(feature = "test-support")]
    pub fn differences(&self, next: &Tree) -> Vec<String> {
        fn kind(node: &Node) -> String {
            format!("{node:?}").chars().take_while(|c| c.is_alphanumeric()).collect()
        }
        fn short(node: &Node) -> String {
            let said = format!("{node:?}");
            said.chars().take(600).collect()
        }
        fn walk(a: &[Node], b: &[Node], path: &str, out: &mut Vec<String>) {
            if a.len() != b.len() {
                out.push(format!("{path}: {} children, then {}", a.len(), b.len()));
            }
            for (x, y) in a.iter().zip(b) {
                if x == y || out.len() >= 8 {
                    continue;
                }
                let path = format!("{path} > {}", kind(x));
                let (px, py) = (x.parts(), y.parts());
                if kind(x) == kind(y) && px.len() == py.len() && px != py {
                    for (pa, pb) in px.iter().zip(&py) {
                        if pa != pb {
                            walk(pa, pb, &path, out);
                        }
                    }
                } else {
                    out.push(format!("{path}:\n    was {}\n    now {}", short(x), short(y)));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.children, &next.children, "", &mut out);
        out
    }
}

/// Whether a link may carry `href`: an `https:` address, or the absolute path of a local file (Wings 0.2.244).
fn link_href(href: &str) -> bool {
    match href.strip_prefix('/') {
        Some(_) => href.len() <= 4096 && !href.chars().any(char::is_control),
        None => href.starts_with("https://") && href.len() <= 2048,
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn a_pages_cmd_is_ctrl_off_macos_when_matched_and_when_shown() {
        let key = Shortcut::parse_on("cmd-shift-p", false).expect("usable");
        let press = |text| gpui::Keystroke::parse(text).unwrap();
        assert!(key.matches_on(&press("ctrl-shift-p"), false));
        assert!(!key.matches_on(&press("cmd-shift-p"), false));
        assert!(key.matches_on(&press("cmd-shift-p"), true));
        assert_eq!(key.label_on(false), "Ctrl+Shift+P");
        assert_eq!(key.label_on(true), "⇧⌘P");
        let alt = Shortcut::claim_on("cmd-alt-i", false).expect("usable");
        assert!(alt.matches_on(&press("ctrl-alt-i"), false));
        let altgr = gpui::Keystroke { key_char: Some("@".into()), ..press("ctrl-alt-i") };
        assert!(!alt.matches_on(&altgr, false), "AltGr typing a character is no shortcut");
    }

    #[test]
    fn off_macos_a_page_cannot_take_the_apps_ctrl_keys() {
        assert!(Shortcut::parse_on("cmd-shift-n", true).is_some());
        assert!(Shortcut::parse_on("cmd-shift-n", false).is_none(), "Ctrl+Shift+N is New Chat");
        assert!(Shortcut::claim_on("cmd-shift-t", false).is_some(), "a claim may, as on macOS");
        assert!(Shortcut::claim_on("cmd-shift-k", false).is_none(), "the palette stays");
        assert!(Shortcut::parse_on("cmd-shift-enter", false).is_some());
    }
}
