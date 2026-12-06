//! The shader backdrops a page can ask for behind it (`backdrop: "gradient:<preset>"` on its `Page`): Ember haze, Ink
//! current, Contour drift, Dither dusk and five more of their families, which a Metal shader of Wings' own draws
//! (`ui/gradient.metal`), slow and in the
//! page's own colours. Here are the presets, the values each frame hands the shader and the bounds that keep the page's
//! muted text readable on every pixel of them.
//!
//! The looks are ports of the fragment shaders approved on the design canvas, with the same maths and constants.

use crate::theme::Palette;

/// A shader backdrop, by the name a page asks for it with after `gradient:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Ember,
    Ink,
    Contour,
    Dither,
    /// Ember haze's glows low and wide, rising from below the composer.
    Sunrise,
    /// Ink current's smoke kept along the bottom of the page.
    LowMist,
    /// Thin veins folding through the ground.
    Marble,
    /// Contour drift's steps each filled a shade deeper.
    Terraces,
    /// Ember haze's two glows in big dithered pixels, four shades.
    EmberPixels,
}

/// What a preset looks like: its three accents on a dark page and on a light one, as 0xRRGGBB (0 where a look uses fewer). The ground and the text colour
/// are the page's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub name: &'static str,
    pub label: &'static str,
    pub dark: [u32; 3],
    pub light: [u32; 3],
}

/// The names `gradient:<name>` had before the shader backdrops: each one draws Ember haze now, so a saved choice or
/// another plugin's page keeps a background.
pub const RETIRED_GRADIENTS: [&str; 11] =
    ["halo", "pensive", "mint", "interstella", "nighty-night", "topo", "flow", "grid", "dots", "silk", "cells"];

impl Preset {
    pub const ALL: [Preset; 9] = [
        Preset::Ember,
        Preset::Ink,
        Preset::Contour,
        Preset::Dither,
        Preset::Sunrise,
        Preset::LowMist,
        Preset::Marble,
        Preset::Terraces,
        Preset::EmberPixels,
    ];

    /// Whether the look is drawn as a grid of big pixels (a dither), which must stay sharp.
    pub fn is_grid(self) -> bool {
        matches!(self, Preset::Dither | Preset::EmberPixels)
    }

    /// The preset a page names, as in `"gradient:ember"` less its `gradient:`.
    pub fn named(name: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|preset| preset.look().name == name)
    }

    pub fn look(self) -> Look {
        match self {
            Preset::Ember => Look {
                name: "ember",
                label: "Ember haze",
                dark: [0xd97757, 0xb8566e, 0],
                light: [0xe08a64, 0xd58aa0, 0],
            },
            Preset::Ink => Look { name: "ink", label: "Ink current", dark: [0, 0x9cc0ff, 0], light: [0, 0x2f7ae5, 0] },
            Preset::Contour => {
                Look { name: "contour", label: "Contour drift", dark: [0xd97757, 0, 0], light: [0xc96442, 0, 0] }
            }
            Preset::Dither => Look {
                name: "dither",
                label: "Dither dusk",
                dark: [0x1f1b25, 0x2a1f22, 0],
                light: [0xeeedf2, 0xf3e9e3, 0],
            },
            Preset::Sunrise => Look {
                name: "sunrise",
                label: "Sunrise",
                dark: [0xe08a5e, 0x9c4f6a, 0],
                light: [0xeaa07a, 0xe2a7b8, 0],
            },
            Preset::LowMist => {
                Look { name: "low-mist", label: "Low mist", dark: [0, 0x9cc0ff, 0], light: [0, 0x2f7ae5, 0] }
            }
            Preset::Marble => Look { name: "marble", label: "Marble", dark: [0, 0x9cc0ff, 0], light: [0, 0x2f7ae5, 0] },
            Preset::Terraces => {
                Look { name: "terraces", label: "Terraces", dark: [0xd97757, 0, 0], light: [0xc96442, 0, 0] }
            }
            Preset::EmberPixels => Look {
                name: "ember-pixels",
                label: "Ember pixels",
                dark: [0x231a1f, 0x30211f, 0x3f2822],
                light: [0xf3ece9, 0xf0e2da, 0xebd5c9],
            },
        }
    }
}

/// Where the shader's clock starts, in seconds: the canvas' own, where the noise is already moving.
const START: f64 = 40.0;

/// How many seconds the clock runs before it starts again, so the noise keeps its precision however long Wings runs.
pub const PERIOD: f64 = 1200.0;

/// The last seconds of a period, over which the look fades into the one the next period starts with, so the restart
/// shows no jump.
pub const FADE: f64 = 20.0;

/// The contrast muted text keeps on the brightest (or, on a light page, the darkest) pixel. WCAG's 4.5 for text, and a
/// margin for the 8-bit planes the frame is handed over in, their dither and the grain.
pub const CONTRAST: f32 = 4.8;

/// The side of a dither cell in points.
pub const DITHER_CELL: f32 = 4.0;

/// What a frame hands the shader, laid out as `Gradient` in `gradient.metal` (144 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uniforms {
    /// The look's two accents, as sRGB 0 to 1.
    pub inks: [[f32; 4]; 2],
    /// The relative luminance every pixel stays within, so muted text keeps `CONTRAST` on it: the lowest, the highest,
    /// and the ground's own.
    pub bound: [f32; 4],
    /// The page's ground and its text colour, as sRGB 0 to 1.
    pub ground: [f32; 4],
    pub text: [f32; 4],
    /// The frame's size in its pixels, and the size of the plane being drawn now (the chroma plane is half of it).
    pub size: [f32; 2],
    pub target: [f32; 2],
    /// Shader time, the time a period earlier and how far the look has faded into it, 0 to 1.
    pub time: f32,
    pub time_before: f32,
    pub fade: f32,
    /// 0 Ember, 1 Ink, 2 Contour, 3 Dither, 4 Sunrise, 5 Low mist, 6 Marble, 7 Terraces, 8 Ember pixels.
    pub shape: f32,
    /// 1 on a dark page, 0 on a light one.
    pub dark: f32,
    pub intensity: f32,
    /// A dither cell's side in the frame's pixels.
    pub cell: f32,
    /// How round the corners of what holds it are, in the frame's pixels.
    pub corner: f32,
    /// The look's third accent (Ember pixels' darkest shade).
    pub ink3: [f32; 4],
}

/// WCAG's relative luminance of a 0xRRGGBB colour.
pub fn luminance(color: u32) -> f32 {
    luminance_of(rgb(color))
}

fn luminance_of([r, g, b]: [f32; 3]) -> f32 {
    let linear = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// WCAG's contrast between two relative luminances.
pub fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn rgb(color: u32) -> [f32; 3] {
    [(color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff].map(|c| c as f32 / 255.0)
}

/// The luminances a pixel may have, lowest to highest, for `muted` text to keep `CONTRAST` on it: on a dark page up to
/// some bound above none, on a light one down to one below full white.
pub fn luma_bounds(palette: &Palette) -> (f32, f32) {
    let (muted, ground) = (luminance(palette.muted_foreground), luminance(palette.surface));
    if muted >= ground {
        (0.0, (muted + 0.05) / CONTRAST - 0.05)
    } else {
        ((muted + 0.05) * CONTRAST - 0.05, 1.0)
    }
}

/// Whether `palette` is a dark page, as the shaders dim their colours on a light one.
fn is_dark(palette: &Palette) -> bool {
    luminance(palette.surface) < 0.4
}

/// The values for a frame of `preset` behind a page in `palette`, `seconds` into its motion, `size` pixels big, in what
/// holds it whose corners are `corner` pixels round. `cell` is a dither cell's side in the frame's pixels.
pub fn uniforms(preset: Preset, palette: &Palette, seconds: f64, size: (u32, u32), corner: f32, cell: f32) -> Uniforms {
    let look = preset.look();
    let dark = is_dark(palette);
    let accents = if dark { look.dark } else { look.light };
    let four = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
    let (low, high) = luma_bounds(palette);
    let size = [size.0 as f32, size.1 as f32];
    let phase = seconds.rem_euclid(PERIOD);
    let time = START + phase;
    let fade = ((phase - (PERIOD - FADE)) / FADE).clamp(0.0, 1.0);
    Uniforms {
        inks: [four(rgb(accents[0])), four(rgb(accents[1]))],
        ink3: four(rgb(accents[2])),
        bound: [low, high, luminance(palette.surface), 0.0],
        ground: four(rgb(palette.surface)),
        text: four(rgb(palette.foreground)),
        size,
        target: size,
        time: time as f32,
        time_before: (time - PERIOD) as f32,
        fade: fade as f32,
        shape: match preset {
            Preset::Ember => 0.0,
            Preset::Ink => 1.0,
            Preset::Contour => 2.0,
            Preset::Dither => 3.0,
            Preset::Sunrise => 4.0,
            Preset::LowMist => 5.0,
            Preset::Marble => 6.0,
            Preset::Terraces => 7.0,
            Preset::EmberPixels => 8.0,
        },
        dark: if dark { 1.0 } else { 0.0 },
        intensity: 1.0,
        cell,
        corner,
    }
}

/// A few things made once and used in turn, as a frame's buffers are: the oldest is drawn into again once there are
/// `N`, so what was handed over most recently is never the one being drawn into.
pub struct Ring<T, const N: usize> {
    items: Vec<T>,
    next: usize,
}

impl<T, const N: usize> Default for Ring<T, N> {
    fn default() -> Self {
        Self { items: Vec::with_capacity(N), next: 0 }
    }
}

impl<T, const N: usize> Ring<T, N> {
    /// The next one to use: a new one from `make` until there are `N`, then the oldest again.
    pub fn advance<E>(&mut self, make: impl FnOnce() -> Result<T, E>) -> Result<&mut T, E> {
        let at = self.next;
        if self.items.len() <= at {
            self.items.push(make()?);
        }
        self.next = (at + 1) % N;
        Ok(&mut self.items[at])
    }

    /// The ones made, the most recently used first.
    pub fn newest_first(&self) -> impl Iterator<Item = &T> {
        let newest = (self.next + N - 1) % N;
        (0..N).map(move |back| (newest + N - back) % N).filter_map(|at| self.items.get(at))
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_names_a_preset_by_its_name_and_any_other_name_is_none() {
        for preset in Preset::ALL {
            assert_eq!(Preset::named(preset.look().name), Some(preset));
        }
        assert_eq!(Preset::named("ember"), Some(Preset::Ember));
        assert_eq!(Preset::named("dither"), Some(Preset::Dither));
        for (name, preset) in [
            ("sunrise", Preset::Sunrise),
            ("low-mist", Preset::LowMist),
            ("marble", Preset::Marble),
            ("terraces", Preset::Terraces),
            ("ember-pixels", Preset::EmberPixels),
        ] {
            assert_eq!(Preset::named(name), Some(preset), "{name}");
        }
        assert_eq!(Preset::named("Ember"), None);
        assert_eq!(Preset::named(""), None);
        assert_eq!(Preset::named("aurora"), None);
        // The old names aren't presets: the page's `backdrop` maps them (`Backdrop::named`).
        for old in RETIRED_GRADIENTS {
            assert_eq!(Preset::named(old), None, "{old}");
        }
    }

    #[test]
    fn the_uniforms_are_laid_out_as_the_shader_reads_them() {
        assert_eq!(std::mem::size_of::<Uniforms>(), 144);
        let u = uniforms(Preset::Ember, &Palette::app(), 0.0, (500, 380), 6.5, 1.0);
        let base = &u as *const Uniforms as usize;
        let offset = |field: &f32| field as *const f32 as usize - base;
        assert_eq!(offset(&u.bound[0]), 32);
        assert_eq!(offset(&u.ground[0]), 48);
        assert_eq!(offset(&u.text[0]), 64);
        assert_eq!(offset(&u.size[0]), 80);
        assert_eq!(offset(&u.time), 96);
        assert_eq!(offset(&u.shape), 108);
        assert_eq!(offset(&u.corner), 124);
        assert_eq!(offset(&u.ink3[0]), 128);
    }

    #[test]
    fn the_clock_starts_where_the_canvas_does_moves_on_and_fades_into_its_start_over_the_last_seconds() {
        let at = |seconds| uniforms(Preset::Ink, &Palette::app(), seconds, (500, 380), 6.5, 1.0);
        assert_eq!(at(12.5), at(12.5));
        assert_eq!(at(0.0).time, 40.0);
        assert_eq!(at(10.0).time, 50.0);
        assert_eq!(at(10.0).fade, 0.0);
        // Hours in, the time is still within the period, so the shader's noise keeps its precision.
        let late = at(36.0 * 3600.0 + 7.0);
        assert!((40.0..40.0 + PERIOD as f32).contains(&late.time), "{}", late.time);
        // Over the last seconds the look fades into the look a period on, the one the next period goes on from: a second
        // later the restart's time is a second past the time the fade was drawing, so no jump.
        let end = PERIOD - 1.0;
        assert!(at(end).fade > 0.9 && at(end).fade < 1.0);
        assert_eq!(at(PERIOD - FADE - 1.0).fade, 0.0);
        assert!((at(end + 1.0).time - at(end).time_before - 1.0).abs() < 1e-3, "{} then {}", at(end).time_before, at(end + 1.0).time);
    }

    #[test]
    fn each_preset_is_a_shader_of_its_own_in_the_pages_colours_dark_or_light() {
        let light = Palette { surface: 0xf7f7f8, foreground: 0x1d1d21, muted_foreground: 0x6a6a72, ..Palette::app() };
        for (at, preset) in Preset::ALL.into_iter().enumerate() {
            let dark = uniforms(preset, &Palette::app(), 0.0, (2, 2), 0.0, 1.0);
            let bright = uniforms(preset, &light, 0.0, (2, 2), 0.0, 1.0);
            assert_eq!((dark.shape, dark.dark, bright.dark), (at as f32, 1.0, 0.0));
            assert_eq!(dark.ground[..3], rgb(Palette::app().surface));
            assert_eq!(bright.text[..3], rgb(0x1d1d21));
            assert_ne!(dark.inks, bright.inks, "{preset:?} has its own accents on a light page");
        }
    }

    /// What the shader does to a finished pixel (`shade` in gradient.metal): a move towards the ground in linear light,
    /// which lands exactly on the bound, when the pixel is brighter than the highest or darker than the lowest luminance.
    fn clamped(pixel: [f32; 3], u: &Uniforms) -> [f32; 3] {
        let linear = |c: f32| {
            let c = c.clamp(0.0, 1.0);
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        let lin = pixel.map(linear);
        let ground = [u.ground[0], u.ground[1], u.ground[2]].map(linear);
        let (low, high, ground_luma) = (u.bound[0], u.bound[1], u.bound[2]);
        let luma = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
        let towards = |k: f32| [0, 1, 2].map(|i| ground[i] + (lin[i] - ground[i]) * k);
        let lin = if luma > high {
            towards((high - ground_luma).max(0.0) / (luma - ground_luma).max(1e-6))
        } else if luma < low {
            towards((ground_luma - low).max(0.0) / (ground_luma - luma).max(1e-6))
        } else {
            lin
        };
        lin.map(|c| if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 })
    }

    /// The pixel with the least contrast against muted text that a look can draw, as its shader mixes it in sRGB (every
    /// mix factor at its largest, then the grain either way), with or without the clamp that follows.
    fn worst_pixel(preset: Preset, palette: &Palette, clamp: bool) -> f32 {
        let u = uniforms(preset, palette, 0.0, (2, 2), 0.0, 1.0);
        let (ground, text) = ([u.ground[0], u.ground[1], u.ground[2]], [u.text[0], u.text[1], u.text[2]]);
        let ink = |at: usize| [u.inks[at][0], u.inks[at][1], u.inks[at][2]];
        let ink3 = [u.ink3[0], u.ink3[1], u.ink3[2]];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
        let dark = u.dark > 0.5;
        let steps = |n: usize| (0..=n).map(move |i| i as f32 / n as f32);
        let mut pixels: Vec<[f32; 3]> = Vec::new();
        match preset {
            Preset::Ember => {
                let s = if dark { 1.0 } else { 0.7 };
                let grain = if dark { 0.01 } else { 0.006 };
                for a in steps(20) {
                    for b in steps(20) {
                        let c = mix(mix(ground, ink(0), a * 0.26 * s), ink(1), b * 0.16 * s);
                        pixels.push(c.map(|v| v + grain));
                        pixels.push(c.map(|v| v - grain));
                    }
                }
            }
            Preset::Ink => {
                let s = if dark { 1.0 } else { 0.85 };
                for a in steps(20) {
                    for b in steps(20) {
                        let c = mix(mix(ground, text, a * 0.085 * s), ink(1), b * 0.07 * s);
                        pixels.push(c.map(|v| v + 0.005));
                        pixels.push(c.map(|v| v - 0.005));
                    }
                }
            }
            Preset::Contour => {
                let base = if dark { 0.05 } else { 0.06 };
                for glow in steps(100) {
                    for major in [1.0, 1.7] {
                        let line = mix(text, ink(0), (glow * 1.3).min(1.0));
                        pixels.push(mix(ground, line, (base * major * (1.0 + glow * 1.6)).min(1.0)));
                    }
                }
            }
            Preset::Dither => pixels.extend([ground, ink(0), ink(1)]),
            Preset::EmberPixels => pixels.extend([ground, ink(0), ink(1), ink3]),
            Preset::Sunrise => {
                let s = if dark { 1.0 } else { 0.7 };
                let grain = if dark { 0.01 } else { 0.006 };
                for g in steps(40) {
                    let tint = mix(ink(1), ink(0), ((g - 0.25) / 0.75).clamp(0.0, 1.0));
                    let c = mix(ground, tint, g * 0.32 * s);
                    pixels.push(c.map(|v| v + grain));
                    pixels.push(c.map(|v| v - grain));
                }
            }
            Preset::LowMist => {
                let s = if dark { 1.0 } else { 0.85 };
                for a in steps(20) {
                    for b in steps(20) {
                        let c = mix(mix(ground, text, a * 0.12 * s), ink(1), b * 0.09 * s);
                        pixels.push(c.map(|v| v + 0.005));
                        pixels.push(c.map(|v| v - 0.005));
                    }
                }
            }
            Preset::Marble => {
                let s = if dark { 1.0 } else { 0.9 };
                for a in steps(20) {
                    for b in steps(20) {
                        let c = mix(mix(ground, text, a * 0.055 * s), ink(1), b * a * 0.06 * s);
                        pixels.push(c.map(|v| v + 0.004));
                        pixels.push(c.map(|v| v - 0.004));
                    }
                }
            }
            Preset::Terraces => {
                let grain = if dark { 0.005 } else { 0.003 };
                for band in steps(20).map(|b| b * 0.9) {
                    for line in steps(10) {
                        let c = mix(ground, text, band * if dark { 0.2 } else { 0.16 });
                        let c = mix(c, ink(0), line * if dark { 0.06 } else { 0.07 });
                        pixels.push(c.map(|v| v + grain));
                        pixels.push(c.map(|v| v - grain));
                    }
                }
            }
        }
        let muted = luminance(palette.muted_foreground);
        pixels
            .into_iter()
            .map(|pixel| contrast(muted, luminance_of(if clamp { clamped(pixel, &u) } else { pixel })))
            .fold(f32::MAX, f32::min)
    }

    /// How much contrast muted text keeps on the worst pixel each look can draw, on the app's dark page and on its light
    /// one: at least WCAG's 4.5 after the shader's clamp, which only trims the brightest (dark) or darkest (light) spots.
    /// Without the clamp the looks fall short (Ember on dark is 3.48:1), so this fails if the clamp goes.
    #[test]
    fn muted_text_keeps_4_5_to_1_on_the_worst_pixel_of_each_look_in_both_themes() {
        let light = Palette { surface: 0xf7f7f8, foreground: 0x1d1d21, muted_foreground: 0x6a6a72, ..Palette::app() };
        for (name, palette) in [("dark", Palette::app()), ("light", light)] {
            let ground = contrast(luminance(palette.muted_foreground), luminance(palette.surface));
            for preset in Preset::ALL {
                let (raw, worst) = (worst_pixel(preset, &palette, false), worst_pixel(preset, &palette, true));
                eprintln!("[measure] {preset:?} on {name}: muted text {raw:.2}:1 unclamped, {worst:.2}:1 on its worst pixel after the clamp (the plain ground {ground:.2}:1)");
                assert!(worst >= 4.5, "{preset:?} on {name}: {worst:.2}:1");
            }
        }
        let raw: Vec<f32> = Preset::ALL.iter().map(|preset| worst_pixel(*preset, &Palette::app(), false)).collect();
        assert!(raw.iter().any(|ratio| *ratio < 4.5), "the clamp has something to do: {raw:?}");
    }

    #[test]
    fn a_ring_makes_n_and_then_uses_the_oldest_again() {
        let mut ring: Ring<usize, 3> = Ring::default();
        let mut made = 0;
        for step in 0..100 {
            let item = *ring.advance(|| -> Result<usize, ()> {
                made += 1;
                Ok(made - 1)
            })
            .unwrap();
            assert_eq!(item, step % 3);
            assert_eq!(ring.newest_first().next().copied(), Some(step % 3));
        }
        assert_eq!((made, ring.len()), (3, 3), "no more than three made in 100 steps");
        assert_eq!(ring.newest_first().copied().collect::<Vec<_>>(), [0, 2, 1]);
        // One that can't be made is not counted, and the next try makes it.
        let mut ring: Ring<usize, 2> = Ring::default();
        assert!(ring.advance(|| Err::<usize, _>("no device")).is_err());
        assert_eq!(ring.len(), 0);
        assert_eq!(*ring.advance(|| Ok::<_, ()>(7)).unwrap(), 7);
    }
}
