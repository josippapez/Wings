use image::GenericImageView;

use super::*;

fn size_of(bytes: &[u8]) -> (u32, u32) {
    image::load_from_memory(bytes).unwrap().dimensions()
}

fn patches((width, height): (u32, u32)) -> u64 {
    u64::from(width.div_ceil(PATCH)) * u64::from(height.div_ceil(PATCH))
}

#[test]
fn a_picture_is_sized_as_claude_sizes_it() {
    // The sizes in Claude's docs, and a screenshot of a Retina screen.
    assert_eq!(claude_size(3840, 2160), (2576, 1449));
    assert_eq!(claude_size(1920, 1080), (1920, 1080));
    assert_eq!(claude_size(1075, 1520), (1075, 1520));
    assert_eq!(claude_size(2958, 2266), (2193, 1680));
    assert_eq!(claude_size(5000, 500), (2576, 258));
    assert_eq!(claude_size(500, 9000), (143, 2576));
}

#[test]
fn a_big_screenshot_is_scaled_to_what_claude_sees_and_stays_a_png() {
    let shot = noisy_png(2958, 2266, 600, false);
    assert!(shot.len() > MAX_IMAGE_BYTES, "{} bytes", shot.len());
    let (media_type, fitted) = fit_image(shot).unwrap();
    assert_eq!(media_type, "image/png");
    assert_eq!(format_of(&fitted), Some(ImageFormat::Png));
    assert!(fitted.len() <= MAX_IMAGE_BYTES, "{} bytes", fitted.len());
    let size = size_of(&fitted);
    assert_eq!(size, (2193, 1680));
    assert!(size.0.max(size.1) <= MAX_EDGE && patches(size) <= MAX_PATCHES);
}

#[test]
fn a_picture_claude_takes_as_it_is_comes_back_byte_for_byte() {
    let small = noisy_png(1920, 1080, 40, false);
    assert_eq!(fit_image(small.clone()), Ok(("image/png", small)));
    let mut jpeg = Vec::new();
    image::RgbImage::new(64, 48).write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg).unwrap();
    assert_eq!(fit_image(jpeg.clone()), Ok(("image/jpeg", jpeg)));
}

#[test]
fn what_isnt_a_picture_claude_takes_or_cant_be_read_says_so() {
    assert_eq!(fit_image(b"not a picture".to_vec()), Err(NOT_A_PICTURE));
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II*\0");
    assert_eq!(fit_image(tiff), Err(NOT_A_PICTURE));
    assert_eq!(fit_image(b"\x89PNG\r\n\x1a\nrest".to_vec()), Err(UNREADABLE));
}

#[test]
fn one_still_too_big_as_a_png_becomes_a_jpeg_with_its_clear_parts_white() {
    // Noise over the right half, within the size Claude looks at, is still over the cap as a png.
    let noise = noisy_png(2000, 1500, 1500, true);
    assert!(noise.len() > MAX_IMAGE_BYTES, "{} bytes", noise.len());
    let (media_type, fitted) = fit_image(noise).unwrap();
    assert_eq!(media_type, "image/jpeg");
    assert_eq!(format_of(&fitted), Some(ImageFormat::Jpeg));
    assert!(fitted.len() <= MAX_IMAGE_BYTES, "{} bytes", fitted.len());
    let picture = image::load_from_memory(&fitted).unwrap().into_rgb8();
    assert!(picture.get_pixel(10, 10).0.iter().all(|&channel| channel > 240), "{:?}", picture.get_pixel(10, 10));
}

#[test]
fn the_pictures_picked_are_fitted_and_each_file_that_isnt_one_says_why() {
    let folder = std::env::temp_dir().join(format!("wings-native-pick-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = folder.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let picked = |paths: &[PathBuf]| -> Vec<Value> {
        serde_json::from_str::<Value>(&picked_images(paths)).unwrap().as_array().unwrap().clone()
    };
    // Named for what they aren't: the bytes decide.
    let small = noisy_png(40, 30, 30, false);
    let png_file = file("a.jpg", &small);
    let text = file("c.png", b"not a picture");
    let shot = file("shot.png", &noisy_png(2958, 2266, 600, false));
    let gone = folder.join("gone.png");
    let answer = picked(&[png_file, text, shot, gone]);
    assert_eq!(answer[0], json!({ "mediaType": "image/png", "data": STANDARD.encode(&small) }));
    assert_eq!(answer[1], json!({ "error": "c.png isn't a png, jpeg, gif or webp" }));
    assert_eq!(answer[2]["mediaType"], "image/png");
    let fitted = STANDARD.decode(answer[2]["data"].as_str().unwrap()).unwrap();
    assert_eq!(size_of(&fitted), (2193, 1680));
    assert_eq!(answer[3], json!({ "error": "gone.png couldn't be read" }));
    assert_eq!(answer.len(), 4);
    // Two near-full pictures fill a pick, so a third is left out, and says so.
    let full = noisy_png(1100, 1000, 1000, false);
    assert!(full.len() > MAX_PICKED_BYTES / 3 && full.len() <= MAX_IMAGE_BYTES, "{} bytes", full.len());
    let fulls: Vec<PathBuf> = ["e.png", "f.png", "g.png"].iter().map(|name| file(name, &full)).collect();
    let answer = picked(&fulls);
    assert_eq!(answer[..2].iter().filter(|one| one["mediaType"] == "image/png").count(), 2);
    assert_eq!(answer[2], json!({ "error": "g.png didn't fit in this pick: attach it on its own" }));
    let _ = std::fs::remove_dir_all(&folder);
}
