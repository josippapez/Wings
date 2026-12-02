//! The diagrams a page shows. A `Diagram` node holds Mermaid source; this module turns it into a picture once, on a thread
//! of its own, and keeps the picture by what the source says and the colours it was drawn in, so a page that renders again
//! (a chat streaming text under it, a scroll) costs a lookup and never lays the diagram out again. A source that can't be
//! drawn (it doesn't parse, it is too long or too slow) is kept too, with a line saying why, and the page shows it as code.
//!
//! The picture is Mermaid's SVG, drawn with the app's own colours as the theme, and rasterised by GPUI's SVG renderer.

use std::{
    collections::{HashMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{RenderImage, SvgRenderer};
use merman::{
    OperationControl, RenderError, RenderOutput, RenderRequest, Renderer, SvgEnvironment, SvgRequest,
    svg::{RenderResourcePolicy, SvgPipeline},
};
use serde_json::json;

use super::tree::diagram::MAX_SOURCE_CHARS;
use crate::theme::Palette;

/// How long laying one diagram out may take before it is given up on, from the moment its thread starts it.
const DEADLINE: Duration = Duration::from_secs(3);
/// The most bytes of SVG one diagram may make, and of pixels (at GPUI's 2x) it is rasterised to: a bigger one is drawn
/// smaller, which a diagram that wide is shown scaled down to the column anyway.
const MAX_SVG_BYTES: usize = 3 * 1024 * 1024;
const MAX_RASTER_PIXELS: f32 = 12_000_000.0;
/// What is kept: outcomes, and the bytes of the pictures in them. The least recently used go first.
const KEPT: usize = 64;
const KEPT_BYTES: usize = 192 * 1024 * 1024;
/// The most nodes whose last picture is remembered for the next render of the same node, across pages.
const KEPT_SHOWN: usize = 1024;

/// A diagram drawn: the picture and the size it has at one point to the pixel.
pub struct Drawn {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    bytes: usize,
}

/// What a source came to.
pub enum Outcome {
    Drawn(Drawn),
    /// A line saying why it can't be drawn.
    Failed(String),
}

/// The colours a diagram is drawn in: the page's palette, as the theme Mermaid takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Look(String);

impl Look {
    pub fn of(palette: &Palette) -> Look {
        let hex = |color: u32| format!("#{:06x}", color & 0xffffff);
        let luminance = |color: u32| {
            let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        let dark = luminance(palette.surface) < 0.5;
        // What a card (a few percent of white over the page) is, which labels and a pie's edge take, so they don't show as chips.
        let card = (0..3).fold(0, |card, at| {
            let channel = (palette.surface >> (16 - 8 * at)) & 0xff;
            card << 8 | (channel + (255 - channel) * 10 / 255)
        });
        let init = json!({
            "theme": "base",
            "gantt": { "axisFormat": "%m-%d", "useWidth": 560 },
            "themeVariables": {
                "darkMode": dark,
                "fontSize": "14px",
                "primaryColor": hex(palette.dialog),
                "primaryTextColor": hex(palette.foreground),
                "primaryBorderColor": hex(palette.muted_foreground),
                "lineColor": hex(palette.muted_foreground),
                "secondaryColor": hex(palette.dialog),
                "tertiaryColor": hex(palette.surface),
                "edgeLabelBackground": hex(card),
                "pieStrokeColor": hex(card),
                "pieOuterStrokeColor": hex(card),
                "textColor": hex(palette.foreground),
                "pie1": hex(palette.info),
                "pie2": hex(palette.done),
                "pie3": hex(palette.working),
                "pie4": hex(palette.danger),
            },
        });
        Look(format!("%%{{init: {init}}}%%\n"))
    }
}

fn key(source: &str, look: &Look) -> u64 {
    let mut hasher = DefaultHasher::new();
    look.0.hash(&mut hasher);
    source.hash(&mut hasher);
    hasher.finish()
}

/// `source` as SVG, in `look`. An error is one line.
pub fn svg_of(source: &str, look: &Look) -> Result<String, String> {
    if source.chars().count() > MAX_SOURCE_CHARS {
        return Err(format!("too long to draw (over {MAX_SOURCE_CHARS} characters)"));
    }
    let request = SvgRequest {
        environment: SvgEnvironment::deterministic().with_resource_policy(RenderResourcePolicy::interactive()),
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..SvgRequest::default()
    };
    let control = OperationControl::new().with_deadline(DEADLINE);
    let source = format!("{}{source}", look.0);
    match Renderer::new().render(RenderRequest::svg(&source, control, request)) {
        Ok(RenderOutput::Svg(Some(svg))) => {
            let svg = svg.svg();
            if svg.len() > MAX_SVG_BYTES {
                return Err("too big to draw".into());
            }
            // The labels' boxes are measured with a font table, not the font the picture is drawn in, and a box clips what
            // is wider: "Animal" lost its last letter. Let a label spill over its box.
            Ok(svg.replace("overflow:hidden;opacity:1", "overflow:visible;opacity:1"))
        }
        Ok(_) => Err("there is no diagram in it".into()),
        Err(error) => Err(match error {
            RenderError::Cancelled(_) => "it took too long to draw".to_owned(),
            other => one_line(&other.to_string()),
        }),
    }
}

fn one_line(text: &str) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("it can't be drawn").trim();
    match line.char_indices().nth(160) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

/// The size of the picture's own space, from its `viewBox`.
fn natural_size(svg: &str) -> Option<(f32, f32)> {
    let tag = &svg[svg.find("<svg")?..];
    let tag = &tag[..tag.find('>')?];
    let rest = &tag[tag.find("viewBox=\"")? + 9..];
    let mut numbers = rest[..rest.find('"')?].split([' ', ',']).filter(|part| !part.is_empty()).map(str::parse::<f32>);
    let (_, _, width, height) = (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
    (width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0).then_some((width, height))
}

/// `source` drawn in `look`: slow, so never on the window's thread.
pub fn draw(renderer: &SvgRenderer, source: &str, look: &Look) -> Outcome {
    let result = svg_of(source, look).and_then(|svg| {
        let (width, height) = natural_size(&svg).ok_or("it has no size")?;
        // GPUI rasterises at twice what it is given, for a sharp picture.
        let scale = (MAX_RASTER_PIXELS / (4.0 * width * height)).sqrt().min(1.0);
        let image = renderer.render_single_frame(svg.as_bytes(), scale).map_err(|_| "it can't be drawn".to_owned())?;
        let bytes = image.size(0).width.0.max(0) as usize * image.size(0).height.0.max(0) as usize * 4;
        Ok(Drawn { image, width: width * scale, height: height * scale, bytes })
    });
    match result {
        Ok(drawn) => Outcome::Drawn(drawn),
        Err(error) => Outcome::Failed(error),
    }
}

#[derive(Default)]
struct Store {
    done: HashMap<u64, Arc<Outcome>>,
    order: VecDeque<u64>,
    bytes: usize,
    /// The newest outcome a node of a page got, by the page and the node: what it shows while a newer one is made.
    shown: HashMap<(u64, u64), Arc<Outcome>>,
    /// Pictures let go of, whose textures the windows drop.
    retired: Vec<Arc<Outcome>>,
    /// How many times each source was drawn, for the tests that check a kept one is not drawn again.
    #[cfg(test)]
    made: HashMap<u64, usize>,
}

impl Store {
    fn put(&mut self, key: u64, page: (u64, u64), outcome: Arc<Outcome>) {
        if let Outcome::Drawn(drawn) = &*outcome {
            self.bytes += drawn.bytes;
        }
        if self.done.insert(key, outcome.clone()).is_some() {
            self.order.retain(|kept| *kept != key);
        }
        self.order.push_back(key);
        while self.order.len() > KEPT || self.bytes > KEPT_BYTES {
            let Some(oldest) = self.order.pop_front() else { break };
            if oldest == key {
                self.order.push_back(key);
                break;
            }
            if let Some(gone) = self.done.remove(&oldest) {
                if let Outcome::Drawn(drawn) = &*gone {
                    self.bytes -= drawn.bytes;
                }
                self.retired.push(gone);
            }
        }
        if self.shown.len() >= KEPT_SHOWN {
            self.shown.clear();
        }
        self.shown.insert(page, outcome);
    }
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn with_store<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    let mut store = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(store.get_or_insert_with(Store::default))
}

/// What a diagram of `page` (a view and a node) is, now: its outcome when it has been made (`Ok`), or the last one this
/// node had while a new one is made (`Err`).
pub fn get(source: &str, look: &Look, page: (u64, u64)) -> Result<Arc<Outcome>, Option<Arc<Outcome>>> {
    let key = key(source, look);
    with_store(|store| match store.done.get(&key).cloned() {
        Some(found) => {
            store.order.retain(|kept| *kept != key);
            store.order.push_back(key);
            store.shown.insert(page, found.clone());
            Ok(found)
        }
        None => Err(store.shown.get(&page).cloned()),
    })
}

/// Draws `source` and keeps it, unless it is already kept.
pub fn make(renderer: &SvgRenderer, source: &str, look: &Look, page: (u64, u64)) {
    let key = key(source, look);
    if with_store(|store| store.done.contains_key(&key)) {
        return;
    }
    let outcome = Arc::new(draw(renderer, source, look));
    with_store(|store| {
        #[cfg(test)]
        {
            *store.made.entry(key).or_default() += 1;
        }
        store.put(key, page, outcome);
    });
}

/// How many times `source` was drawn in `look`.
#[cfg(test)]
pub fn made(source: &str, look: &Look) -> usize {
    with_store(|store| store.made.get(&key(source, look)).copied().unwrap_or(0))
}

/// The pictures the store let go of, for a window to drop their textures.
pub fn take_retired() -> Vec<Arc<RenderImage>> {
    with_store(|store| std::mem::take(&mut store.retired))
        .into_iter()
        .filter_map(|outcome| match &*outcome {
            Outcome::Drawn(drawn) => Some(drawn.image.clone()),
            Outcome::Failed(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Palette, Theme};

    fn look() -> Look {
        Look::of(&Palette::of(Theme::default()))
    }

    #[test]
    fn a_flowchart_is_drawn_with_its_labels() {
        let svg = svg_of("flowchart LR\n  Start --> Finish", &look()).unwrap();
        assert!(svg.contains("Start") && svg.contains("Finish"), "{svg}");
        let (width, height) = natural_size(&svg).unwrap();
        assert!(width > 50.0 && height > 20.0);
    }

    #[test]
    fn a_source_that_does_not_parse_says_why_in_one_line() {
        let error = svg_of("flowchart LR\n  A --> -->", &look()).unwrap_err();
        assert!(!error.is_empty() && !error.contains('\n') && error.chars().count() <= 161, "{error}");
        assert!(svg_of("this is not a diagram", &look()).is_err());
    }

    #[test]
    fn a_source_past_the_limit_is_refused() {
        let long = format!("flowchart LR\n{}", "A --> B\n".repeat(MAX_SOURCE_CHARS / 8 + 10));
        let error = svg_of(&long, &look()).unwrap_err();
        assert!(error.starts_with("too long"), "{error}");
    }

    #[test]
    fn every_kind_the_chat_shows_draws() {
        for source in [
            "sequenceDiagram\n  A->>B: hi\n  B-->>A: yo",
            "classDiagram\n  class Animal\n  Animal <|-- Dog",
            "stateDiagram-v2\n  [*] --> Idle\n  Idle --> [*]",
            "erDiagram\n  CUSTOMER ||--o{ ORDER : places",
            "gantt\n  dateFormat YYYY-MM-DD\n  section S\n  Task :a1, 2026-01-01, 3d",
            "pie title Pets\n  \"Dogs\" : 2\n  \"Cats\" : 1",
        ] {
            svg_of(source, &look()).unwrap_or_else(|error| panic!("{source}: {error}"));
        }
    }

    #[test]
    fn the_theme_follows_the_palette() {
        let mut palette = Palette::of(Theme::default());
        palette.foreground = 0x123456;
        assert!(Look::of(&palette).0.contains("#123456"));
        assert_ne!(Look::of(&palette), look());
    }

    #[test]
    fn a_picture_is_kept_by_its_source_and_colours() {
        let page = (1, 1);
        assert!(get("a", &look(), page).is_err());
        with_store(|store| store.put(key("a", &look()), page, Arc::new(Outcome::Failed("x".into()))));
        assert!(get("a", &look(), page).is_ok());
        let mut other = Palette::of(Theme::default());
        other.foreground ^= 0xffffff;
        // Another colour is another picture, and until it is made the node shows the last one it had.
        assert!(matches!(get("a", &Look::of(&other), page), Err(Some(_))));
        assert!(get("b", &look(), (2, 2)).is_err());
    }

    /// The time to draw each kind, laid out and rasterised, which the window's thread never waits for. Run it in release
    /// with `--ignored --nocapture bench_diagrams`.
    #[test]
    #[ignore]
    fn bench_diagrams() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let look = look();
        let samples = [
            ("flowchart", "flowchart TD\n  A[Start] --> B{Is it ready?}\n  B -->|Yes| C[Ship it]\n  B -->|No| D[Fix the bug]\n  D --> B\n  C --> E((Done))"),
            ("sequence", "sequenceDiagram\n  participant U as User\n  participant S as Server\n  participant D as Database\n  U->>S: GET /items\n  S->>D: SELECT items\n  D-->>S: rows\n  S-->>U: 200 OK"),
            ("class", "classDiagram\n  class Animal {\n    +String name\n    +eat() void\n  }\n  Animal <|-- Dog\n  Animal <|-- Cat"),
            ("state", "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running: start\n  Running --> Paused: pause\n  Paused --> Running: resume\n  Running --> [*]: stop"),
            ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  ORDER ||--|{ LINE_ITEM : contains\n  PRODUCT ||--o{ LINE_ITEM : appears_in"),
            ("gantt", "gantt\n  dateFormat YYYY-MM-DD\n  section Build\n  Design :a1, 2026-01-01, 10d\n  Implement :after a1, 15d\n  section Ship\n  Test :2026-01-20, 7d"),
            ("pie", "pie title Pets\n  \"Dogs\" : 40\n  \"Cats\" : 35\n  \"Fish\" : 25"),
        ];
        let big = format!("flowchart LR\n{}", (0..150).map(|n| format!("  N{n} --> N{}\n", n + 1)).collect::<String>());
        for (name, source) in samples.iter().map(|(name, source)| (*name, source.to_string())).chain([("flowchart of 150 nodes", big)]) {
            for pass in ["cold", "warm"] {
                let started = std::time::Instant::now();
                let svg = svg_of(&source, &look);
                let laid_out = started.elapsed();
                let outcome = draw(&renderer, &source, &look);
                let total = started.elapsed() - laid_out;
                let size = match &outcome {
                    Outcome::Drawn(drawn) => format!("{:.0}x{:.0} pt", drawn.width, drawn.height),
                    Outcome::Failed(why) => why.clone(),
                };
                println!("[measure] {name:<24} {pass}: layout + svg {:.1} ms, layout + svg + raster {:.1} ms, {size}, svg {} B", laid_out.as_secs_f64() * 1e3, total.as_secs_f64() * 1e3, svg.map_or(0, |svg| svg.len()));
            }
        }
    }
}
