//! The pictures a page is handed to send to an agent, pasted into a message box or picked in the system's file picker
//! (`wings.pickFiles`): each png, jpeg, gif or webp as its media type and base64, made to fit what Claude takes.

use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    imageops::FilterType,
    metadata::Orientation,
};
use serde_json::{Value, json};

/// The most bytes of one picture a page is handed. Amazon Bedrock, the strictest platform an agent may send it to, takes
/// an image of up to 5 MB as base64, which is 3.75 MB of bytes (the Claude API takes 10 MB). A picture scaled down to
/// what Claude looks at is rarely this big, and one that is becomes a jpeg.
pub const MAX_IMAGE_BYTES: usize = 3_750_000;
/// The most bytes of pictures one pick hands over: each is within `MAX_IMAGE_BYTES`, but a page has 64 MB and holds each
/// picture a few times over on its way to the agent, so a pick of many would stop it.
const MAX_PICKED_BYTES: usize = 2 * MAX_IMAGE_BYTES;
/// What Claude looks at (Claude 4.7 and later): at most this long a side and this many 28-pixel patches. It scales a
/// bigger picture down to fit both before it looks, so the pixels past them only cost bytes and upload time.
const MAX_EDGE: u32 = 2576;
const MAX_PATCHES: u64 = 4784;
const PATCH: u32 = 28;

/// Why a picture can't be sent, to follow its name: "shot.heic isn't a png, …".
pub const NOT_A_PICTURE: &str = "isn't a png, jpeg, gif or webp";
pub const UNREADABLE: &str = "couldn't be read";

/// `bytes` as a picture Claude takes: its media type and bytes. One within what Claude looks at and `MAX_IMAGE_BYTES`
/// comes back as it is, byte for byte. A bigger one is scaled down, keeping its shape, to the largest size Claude looks
/// at, as Claude would scale it. It stays a png (a jpeg stays a jpeg, and a gif or webp becomes a png) unless that is
/// still over `MAX_IMAGE_BYTES`: then it is a jpeg, of lower quality and then smaller until it fits. Err is why it can't
/// be sent, `NOT_A_PICTURE` or `UNREADABLE`. It takes up to a few hundred ms, so it runs off the window's thread.
pub fn fit_image(bytes: Vec<u8>) -> Result<(&'static str, Vec<u8>), &'static str> {
    let format = format_of(&bytes).ok_or(NOT_A_PICTURE)?;
    let reader = || ImageReader::with_format(Cursor::new(&bytes[..]), format);
    let (width, height) = reader().into_dimensions().map_err(|_| UNREADABLE)?;
    if claude_size(width, height) == (width, height) && bytes.len() <= MAX_IMAGE_BYTES {
        return Ok((media_type(format), bytes));
    }
    let mut decoder = reader().into_decoder().map_err(|_| UNREADABLE)?;
    // A camera's jpeg says which way is up, and that is lost once it's written again.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| UNREADABLE)?;
    picture.apply_orientation(orientation);
    // Eight bits a channel: Claude sees no more.
    let picture = match picture.color().has_alpha() {
        true => DynamicImage::ImageRgba8(picture.into_rgba8()),
        false => DynamicImage::ImageRgb8(picture.into_rgb8()),
    };
    let (width, height) = claude_size(picture.width(), picture.height());
    let picture = match (width, height) == (picture.width(), picture.height()) {
        true => picture,
        false => picture.resize_exact(width, height, FilterType::CatmullRom),
    };
    if format != ImageFormat::Jpeg {
        let mut png = Vec::new();
        picture.write_with_encoder(PngEncoder::new(&mut png)).map_err(|_| UNREADABLE)?;
        if png.len() <= MAX_IMAGE_BYTES {
            return Ok(("image/png", png));
        }
    }
    Ok(("image/jpeg", jpeg_within(on_white(picture))?))
}

/// The largest size, of the same shape, that Claude looks at in full: no side past `MAX_EDGE` and no more than
/// `MAX_PATCHES` patches, each side counted up to whole patches. This is the reference implementation in Claude's docs
/// ("How Claude resizes and pads images").
fn claude_size(width: u32, height: u32) -> (u32, u32) {
    let fits = |w: u32, h: u32| {
        w.div_ceil(PATCH) * PATCH <= MAX_EDGE
            && h.div_ceil(PATCH) * PATCH <= MAX_EDGE
            && u64::from(w.div_ceil(PATCH)) * u64::from(h.div_ceil(PATCH)) <= MAX_PATCHES
    };
    if width == 0 || height == 0 || fits(width, height) {
        return (width, height);
    }
    if height > width {
        let (tall, wide) = claude_size(height, width);
        return (wide, tall);
    }
    let shape = f64::from(width) / f64::from(height);
    let height_at = |w: u32| ((f64::from(w) / shape).round_ties_even() as u32).max(1);
    // Halves the gap between a width that fits and one that doesn't.
    let (mut fit, mut over) = (1, width);
    while fit + 1 < over {
        let mid = (fit + over) / 2;
        match fits(mid, height_at(mid)) {
            true => fit = mid,
            false => over = mid,
        }
    }
    (fit, height_at(fit))
}

/// A picture with see-through parts on white, which a jpeg has no room for.
fn on_white(picture: DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.into_rgb8();
    }
    let rgba = picture.into_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

/// The picture as a jpeg within `MAX_IMAGE_BYTES`: at quality 90, then lower, then a quarter smaller each side and again.
fn jpeg_within(mut picture: RgbImage) -> Result<Vec<u8>, &'static str> {
    loop {
        for quality in [90, 80, 70, 60] {
            let mut jpeg = Vec::new();
            picture.write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, quality)).map_err(|_| UNREADABLE)?;
            if jpeg.len() <= MAX_IMAGE_BYTES {
                return Ok(jpeg);
            }
        }
        let (width, height) = ((picture.width() * 3 / 4).max(1), (picture.height() * 3 / 4).max(1));
        picture = image::imageops::resize(&picture, width, height, FilterType::CatmullRom);
    }
}

/// `[{ mediaType, data } | { error }]` for the files at `paths`, in order: each picture fitted as `fit_image` does, or a
/// line that says why it can't be sent. One that would take the pick past `MAX_PICKED_BYTES` is left out with a line too.
pub fn picked_images(paths: &[PathBuf]) -> String {
    let mut total = 0;
    let picked = paths.iter().map(|path| {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        match read_picture(path).and_then(fit_image) {
            Ok((_, bytes)) if total + bytes.len() > MAX_PICKED_BYTES => {
                json!({ "error": format!("{name} didn't fit in this pick: attach it on its own") })
            }
            Ok((media_type, bytes)) => {
                total += bytes.len();
                json!({ "mediaType": media_type, "data": STANDARD.encode(&bytes) })
            }
            Err(why) => json!({ "error": format!("{name} {why}") }),
        }
    });
    Value::Array(picked.collect()).to_string()
}

/// The bytes of the file at `path`, when its first bytes say it's a picture Claude takes. Any other file is left unread.
fn read_picture(path: &Path) -> Result<Vec<u8>, &'static str> {
    let mut file = std::fs::File::open(path).map_err(|_| UNREADABLE)?;
    let mut head = [0; 12];
    let read = file.read(&mut head).map_err(|_| UNREADABLE)?;
    format_of(&head[..read]).ok_or(NOT_A_PICTURE)?;
    let mut bytes = head[..read].to_vec();
    file.read_to_end(&mut bytes).map_err(|_| UNREADABLE)?;
    Ok(bytes)
}

/// What a file's first bytes say it is, of the pictures Claude takes.
fn format_of(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageFormat::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::WebP),
        _ => None,
    }
}

fn media_type(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => "image/png",
    }
}

/// A png `width` by `height`, its first `noisy_rows` rows noise (which doesn't compress) and the rest flat grey, so its
/// size is about `noisy_rows * width * 3` bytes. See-through on its left half with `clear_left`.
#[cfg(test)]
pub fn noisy_png(width: u32, height: u32, noisy_rows: u32, clear_left: bool) -> Vec<u8> {
    let mut seed = 0x2545_f491_u32;
    let picture = image::RgbaImage::from_fn(width, height, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        let alpha = if clear_left && x < width / 2 { 0 } else { 255 };
        if y < noisy_rows { image::Rgba([r, g, b, alpha]) } else { image::Rgba([128, 128, 128, alpha]) }
    });
    let picture = match clear_left {
        true => DynamicImage::ImageRgba8(picture),
        false => DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(picture).into_rgb8()),
    };
    let mut bytes = Vec::new();
    picture.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png).unwrap();
    bytes
}

#[cfg(test)]
mod tests;
