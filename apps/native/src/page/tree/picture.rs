//! The `Image` a page shows: a picture the page registered with `wings.registerImage` and names by the id it gave. The
//! node never carries bytes, a path or a URL: `src` is only that id, so a page can't read a file or fetch anything
//! through it (`page::images` holds the bytes and decodes them).

use serde_json::{Map, Value};

use super::{number, str_prop, text_prop, valid_handler};

/// The size a picture is drawn at when the page says none, and the most it may ask for, in points.
const DEFAULT_WIDTH: f64 = 240.0;
const DEFAULT_HEIGHT: f64 = 180.0;
const MAX_SIDE: f64 = 2_000.0;
const MAX_RADIUS: f64 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub id: u64,
    pub src: String,
    /// What a screen reader says for it.
    pub label: Option<String>,
    pub max_width: f32,
    pub max_height: f32,
    /// Fill the whole box and crop what overflows, in place of fitting the picture inside it.
    pub cover: bool,
    pub radius: f32,
    /// Also keep within the window less a dialog's frame, for a picture shown large.
    pub fit_window: bool,
    /// `zoom: true`: the picture fills what holds it, fitted, and zooms (the wheel, a pinch, its bar's buttons, a double
    /// click) and pans (a drag) in the app, which never asks the page for a step (`Zoom`).
    pub zoom: bool,
    pub on_click: Option<String>,
    /// A zooming picture with the keyboard sends the keys it doesn't take itself (←, →) to `onKeyDown`.
    pub on_key_down: Option<String>,
}

/// An id a page may register an image under: short, and only letters, digits, `-` and `_`, so it can never be a path or
/// a URL.
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The `Image` in `props`, or `None` when its `src` isn't an id a page can register (so never a path or a URL).
pub fn parse(id: u64, props: &Map<String, Value>) -> Option<Picture> {
    let src = str_prop(props, "src").filter(|src| valid_id(src))?;
    let side = |name: &str, default: f64| number(props, name).unwrap_or(default).clamp(16.0, MAX_SIDE) as f32;
    Some(Picture {
        id,
        src: src.to_owned(),
        label: Some(text_prop(props, "label")).filter(|label| !label.is_empty()),
        max_width: side("maxWidth", DEFAULT_WIDTH),
        max_height: side("maxHeight", DEFAULT_HEIGHT),
        cover: str_prop(props, "fit") == Some("cover"),
        radius: number(props, "radius").unwrap_or(6.0).clamp(0.0, MAX_RADIUS) as f32,
        fit_window: props.get("fitWindow") == Some(&Value::Bool(true)),
        zoom: props.get("zoom") == Some(&Value::Bool(true)),
        on_click: str_prop(props, "onClick").filter(|handler| valid_handler(handler)).map(str::to_owned),
        on_key_down: str_prop(props, "onKeyDown").filter(|handler| valid_handler(handler)).map(str::to_owned),
    })
}

impl Picture {
    /// The box to draw a `width` by `height` picture in, in points: the picture scaled down to fit the most the page
    /// allows (never up), or with `cover` the most itself. `room` is what its dialog leaves it (`room_in`), which
    /// `fit_window` keeps within.
    pub fn size(&self, width: u32, height: u32, room: Option<(f32, f32)>) -> (f32, f32) {
        let (mut most_w, mut most_h) = (self.max_width, self.max_height);
        if let (true, Some((room_w, room_h))) = (self.fit_window, room) {
            most_w = most_w.min(room_w.max(64.0));
            most_h = most_h.min(room_h.max(64.0));
        }
        if self.cover {
            return (most_w, most_h);
        }
        let (width, height) = (width.max(1) as f32, height.max(1) as f32);
        let scale = (most_w / width).min(most_h / height).min(1.0);
        ((width * scale).round().max(1.0), (height * scale).round().max(1.0))
    }
}

/// What a dialog `width` points wide drawn over an `area` (the page's, not the window's, which sidebars share) leaves
/// what it holds: it is at most 92% of the area wide with 24 points either side, and as tall as the area less 32 points above and below,
/// with the title over it and the padding under it.
pub fn room_in(area: (f32, f32), width: f32) -> (f32, f32) {
    (width.min(area.0 * 0.92) - 48.0, area.1 - 150.0)
}

/// The most a zooming picture is enlarged, and how much a step of its buttons or keys zooms.
pub const ZOOM_MOST: f32 = 8.0;
pub const ZOOM_STEP: f32 = 1.25;

/// How a zooming picture is shown in its box: `scale` (`None` while it is fitted, so it keeps fitting as the box changes)
/// and how far it is moved from the box's middle, in points. Sizes are a `natural` picture's in pixels, shown a point a
/// pixel at 100%, and the box's (`room`) in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zoom {
    pub scale: Option<f32>,
    pub pan: (f32, f32),
}

impl Zoom {
    /// The scale that fits a `natural` picture in `room`: never above 100%, as a small picture isn't enlarged to fit.
    pub fn fit(natural: (f32, f32), room: (f32, f32)) -> f32 {
        (room.0 / natural.0.max(1.0)).min(room.1 / natural.1.max(1.0)).min(1.0).max(0.001)
    }

    pub fn scale(&self, natural: (f32, f32), room: (f32, f32)) -> f32 {
        self.scale.unwrap_or_else(|| Self::fit(natural, room))
    }

    pub fn fitted(&self) -> bool {
        self.scale.is_none()
    }

    /// Zooms to `target`, kept between fitting and `ZOOM_MOST`, keeping the point `around` (from the box's middle) where
    /// it is. Zoomed to the fit, it fits again from then on.
    pub fn zoom_to(&mut self, target: f32, around: (f32, f32), natural: (f32, f32), room: (f32, f32)) {
        let fit = Self::fit(natural, room);
        let (now, to) = (self.scale(natural, room), target.clamp(fit, ZOOM_MOST.max(fit)));
        let k = to / now;
        self.pan = (around.0 - (around.0 - self.pan.0) * k, around.1 - (around.1 - self.pan.1) * k);
        self.scale = ((to - fit).abs() >= 0.001).then_some(to);
        self.pan = self.clamped(self.pan, natural, room);
    }

    /// A double click: fitted, to 100% (200% for a picture that fits at 100%) at the pointer; else back to fitting.
    pub fn toggle(&mut self, around: (f32, f32), natural: (f32, f32), room: (f32, f32)) {
        let fit = Self::fit(natural, room);
        let to = if !self.fitted() { fit } else if fit < 1.0 { 1.0 } else { 2.0 };
        self.zoom_to(to, around, natural, room);
    }

    /// Moves the picture by `by` points, as far as it covers the box.
    pub fn pan_by(&mut self, from: (f32, f32), by: (f32, f32), natural: (f32, f32), room: (f32, f32)) {
        self.pan = self.clamped((from.0 + by.0, from.1 + by.1), natural, room);
    }

    /// `pan` kept so the picture never leaves a gap at an edge it overflows, and centred on a side it doesn't fill.
    fn clamped(&self, pan: (f32, f32), natural: (f32, f32), room: (f32, f32)) -> (f32, f32) {
        let scale = self.scale(natural, room);
        let side = |pan: f32, size: f32, room: f32| {
            let most = ((size - room) / 2.0).max(0.0);
            pan.clamp(-most, most)
        };
        (side(pan.0, natural.0 * scale, room.0), side(pan.1, natural.1 * scale, room.1))
    }

    /// Whether it is larger than its box, so a drag moves it.
    pub fn movable(&self, natural: (f32, f32), room: (f32, f32)) -> bool {
        let scale = self.scale(natural, room);
        natural.0 * scale > room.0 + 0.5 || natural.1 * scale > room.1 + 0.5
    }

    /// Where it is drawn in its box: left, top, width and height in points from the box's top left.
    pub fn placed(&self, natural: (f32, f32), room: (f32, f32)) -> (f32, f32, f32, f32) {
        let scale = self.scale(natural, room);
        let (w, h) = (natural.0 * scale, natural.1 * scale);
        let pan = self.clamped(self.pan, natural, room);
        (room.0 / 2.0 - w / 2.0 + pan.0, room.1 / 2.0 - h / 2.0 + pan.1, w, h)
    }

    /// What of the picture the box shows, as fractions of its width and height (left, top, right, bottom): for the
    /// overview map. None while all of it shows.
    pub fn seen(&self, natural: (f32, f32), room: (f32, f32)) -> Option<(f32, f32, f32, f32)> {
        if !self.movable(natural, room) {
            return None;
        }
        let (left, top, w, h) = self.placed(natural, room);
        let frac = |from: f32, size: f32, room: f32| ((-from).max(0.0) / size, (room - from).min(size) / size);
        let ((x0, x1), (y0, y1)) = (frac(left, w, room.0), frac(top, h, room.1));
        Some((x0, y0, x1, y1))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn picture(props: Value) -> Option<Picture> {
        parse(1, props.as_object().unwrap())
    }

    #[test]
    fn an_image_is_named_by_the_id_the_page_registered_and_by_nothing_else() {
        assert_eq!(picture(json!({"src":"i0"})).unwrap().src, "i0");
        for refused in [
            "/etc/passwd",
            "../a",
            "file:///etc/passwd",
            "https://example.com/a.png",
            "data:image/png;base64,AAAA",
            "a.png",
            "",
            &"a".repeat(65),
        ] {
            assert_eq!(picture(json!({ "src": refused })), None, "{refused}");
        }
        assert_eq!(picture(json!({})), None);
        assert_eq!(picture(json!({"src": 7})), None);
    }

    #[test]
    fn what_the_page_asks_for_is_kept_within_what_the_app_draws() {
        let big = picture(json!({"src":"i0","maxWidth":99999,"maxHeight":-4,"radius":500})).unwrap();
        assert_eq!((big.max_width, big.max_height, big.radius), (2000.0, 16.0, 24.0));
        let plain = picture(json!({"src":"i0","label":"A chart","fit":"cover","onClick":"3:onClick","fitWindow":true})).unwrap();
        assert_eq!((plain.max_width, plain.max_height, plain.radius), (240.0, 180.0, 6.0));
        assert_eq!(plain.label.as_deref(), Some("A chart"));
        assert!(plain.cover && plain.fit_window);
        assert_eq!(plain.on_click.as_deref(), Some("3:onClick"));
        // A handler that isn't a handler id is dropped, as for every node.
        assert_eq!(picture(json!({"src":"i0","onClick":"no handler"})).unwrap().on_click, None);
    }

    #[test]
    fn a_picture_is_scaled_down_to_its_box_and_never_up() {
        let thumb = picture(json!({"src":"i0","maxWidth":100,"maxHeight":100})).unwrap();
        assert_eq!(thumb.size(400, 200, None), (100.0, 50.0));
        assert_eq!(thumb.size(200, 400, None), (50.0, 100.0));
        assert_eq!(thumb.size(40, 20, None), (40.0, 20.0));
        let cover = picture(json!({"src":"i0","maxWidth":64,"maxHeight":64,"fit":"cover"})).unwrap();
        assert_eq!(cover.size(400, 200, None), (64.0, 64.0));
    }

    #[test]
    fn a_picture_shown_large_keeps_within_the_window() {
        let large = picture(json!({"src":"i0","maxWidth":1800,"maxHeight":1800,"fitWindow":true})).unwrap();
        // A wide dialog over 1000 x 700: 92% less 48 wide, the area less 150 tall.
        let room = Some(room_in((1000.0, 700.0), 2000.0));
        let (w, h) = large.size(2000, 1000, room);
        assert_eq!((w, h), (872.0, 436.0));
        let (w, h) = large.size(1000, 2000, room);
        assert_eq!((w, h), (275.0, 550.0));
        // A dialog 760 wide holds it to its own width, less its sides, though the area would leave more.
        let (w, h) = large.size(2000, 1520, Some(room_in((1000.0, 1200.0), 760.0)));
        assert_eq!((w, h), (712.0, 541.0));
        // Without the window it is as the page said.
        assert_eq!(large.size(2000, 1000, None), (1800.0, 900.0));
    }

    #[test]
    fn a_zooming_picture_asks_for_its_prop_and_its_keys() {
        let zooming = picture(json!({"src":"i0","zoom":true,"onKeyDown":"4:onKeyDown"})).unwrap();
        assert!(zooming.zoom);
        assert_eq!(zooming.on_key_down.as_deref(), Some("4:onKeyDown"));
        assert!(!picture(json!({"src":"i0"})).unwrap().zoom, "other pictures don't zoom");
    }

    #[test]
    fn a_zoom_fits_at_first_and_keeps_the_point_under_the_pointer() {
        // A tall screenshot in a wide box: fitted to its height.
        let (natural, room) = ((956.0, 2096.0), (1264.0, 684.0));
        let mut zoom = Zoom::default();
        let fit = Zoom::fit(natural, room);
        assert!((fit - 684.0 / 2096.0).abs() < 1e-6);
        assert_eq!(zoom.placed(natural, room).1, 0.0, "fitted, it touches the top");
        assert!(!zoom.movable(natural, room) && zoom.seen(natural, room).is_none());
        // To 200% around a point 100 points below the middle: that point of the picture stays under the pointer.
        let under = |zoom: &Zoom| (room.1 / 2.0 + 100.0 - zoom.placed(natural, room).1) / zoom.scale(natural, room);
        let before = under(&zoom);
        zoom.zoom_to(2.0, (0.0, 100.0), natural, room);
        assert_eq!(zoom.scale, Some(2.0));
        assert_eq!(zoom.placed(natural, room).2, 1912.0);
        assert!((under(&zoom) - before).abs() < 0.01, "{} against {before}", under(&zoom));
        assert!(zoom.movable(natural, room));
        // Never past the most, nor under the fit.
        zoom.zoom_to(100.0, (0.0, 0.0), natural, room);
        assert_eq!(zoom.scale, Some(ZOOM_MOST));
        zoom.zoom_to(0.01, (0.0, 0.0), natural, room);
        assert!(zoom.fitted(), "zoomed down to the fit, it fits again");
        assert_eq!(zoom.pan, (0.0, 0.0));
    }

    #[test]
    fn a_drag_moves_a_zoomed_picture_only_as_far_as_its_edges() {
        let (natural, room) = ((1000.0, 1000.0), (500.0, 500.0));
        let mut zoom = Zoom::default();
        // Fitted, it doesn't move.
        zoom.pan_by((0.0, 0.0), (80.0, 80.0), natural, room);
        assert_eq!(zoom.pan, (0.0, 0.0));
        zoom.zoom_to(1.0, (0.0, 0.0), natural, room);
        zoom.pan_by(zoom.pan, (100.0, -40.0), natural, room);
        assert_eq!(zoom.pan, (100.0, -40.0));
        // As far as its edge meets the box's, and no gap past it.
        zoom.pan_by(zoom.pan, (900.0, 900.0), natural, room);
        assert_eq!(zoom.pan, (250.0, 250.0));
        assert_eq!(zoom.placed(natural, room).0, 0.0);
        // The map shows its top left quarter.
        assert_eq!(zoom.seen(natural, room), Some((0.0, 0.0, 0.5, 0.5)));
    }

    #[test]
    fn a_double_click_goes_to_100_percent_and_back_to_fitting() {
        let (natural, room) = ((2000.0, 1000.0), (1000.0, 800.0));
        let mut zoom = Zoom::default();
        zoom.toggle((0.0, 0.0), natural, room);
        assert_eq!(zoom.scale, Some(1.0));
        zoom.toggle((0.0, 0.0), natural, room);
        assert!(zoom.fitted());
        // A picture that already shows at 100% goes to 200%.
        let small = (300.0, 200.0);
        let mut zoom = Zoom::default();
        zoom.toggle((0.0, 0.0), small, room);
        assert_eq!(zoom.scale, Some(2.0));
    }
}
