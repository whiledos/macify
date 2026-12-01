//! The shell's icons and thumbnails as PNG data URLs for the WebView.

use std::path::Path;

use base64::Engine;
use macify_winshell::apps::{ImageKind, Pixels, shell_image};

use crate::ensure_com;

/// Premultiplied BGRA -> straight RGBA, which is what PNG holds.
fn to_rgba(pixels: &Pixels) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.data.len());
    for px in pixels.data.as_chunks::<4>().0 {
        let (b, g, r, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        let straight = |c: u32| if a == 0 || a == 255 { c as u8 } else { (c * 255 / a).min(255) as u8 };
        out.extend_from_slice(&[straight(r), straight(g), straight(b), a as u8]);
    }
    out
}

pub fn png(pixels: &Pixels) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_raw(pixels.width, pixels.height, to_rgba(pixels))?;
    let mut out = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

pub fn data_url_of(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

/// The icon (or, for `Thumbnail`/`Any`, the content preview) of `path`, up to `size` pixels square.
pub fn image_of(path: &Path, size: u32, kind: ImageKind) -> Option<Vec<u8>> {
    // Folders wear the macOS folder if one is installed (`icons\apps\folder.png`); drives keep their own icon.
    if path.is_dir() && path.parent().is_some() && !matches!(kind, ImageKind::Thumbnail)
        && let Some(folder) = macify_winshell::apps::custom_png("folder") {
            return Some(folder);
        }
    ensure_com();
    let pixels = shell_image(path, size.clamp(16, 1024) as i32, kind)?;
    // An all-transparent image is "no image" (some providers return one).
    if !pixels.data.as_chunks::<4>().0.iter().any(|px| px[3] > 8) {
        return None;
    }
    png(&pixels)
}

/// Like [`image_of`], as premultiplied BGRA pixels for native drawing.
pub fn pixels_of(path: &Path, size: u32, kind: ImageKind) -> Option<Pixels> {
    if path.is_dir() && path.parent().is_some() && !matches!(kind, ImageKind::Thumbnail)
        && let Some(folder) = macify_winshell::apps::custom_png("folder")
        && let Ok(picture) = image::load_from_memory_with_format(&folder, image::ImageFormat::Png)
    {
        // an installed macOS folder is usually much larger than it is drawn
        let picture = picture.thumbnail(size, size).to_rgba8();
        let (width, height) = picture.dimensions();
        let mut data = Vec::with_capacity(picture.as_raw().len());
        for pixel in picture.pixels() {
            let [r, g, b, a] = pixel.0;
            let premultiply = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
            data.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
        }
        return Some(Pixels { width, height, data });
    }
    ensure_com();
    let pixels = shell_image(path, size.clamp(16, 1024) as i32, kind)?;
    pixels.data.as_chunks::<4>().0.iter().any(|px| px[3] > 8).then_some(pixels)
}

pub fn data_url(path: &Path, size: u32, kind: ImageKind) -> Option<String> {
    image_of(path, size, kind).map(|bytes| data_url_of(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplied_pixels_become_straight_rgba() {
        // BGRA half-transparent pure red, premultiplied: (0, 0, 128, 128)
        let rgba = to_rgba(&Pixels { width: 1, height: 1, data: vec![0, 0, 128, 128] });
        assert_eq!(rgba[3], 128);
        assert!(rgba[0] >= 254 && rgba[1] == 0 && rgba[2] == 0, "{rgba:?}");
        // opaque and fully transparent pass through
        assert_eq!(to_rgba(&Pixels { width: 1, height: 1, data: vec![10, 20, 30, 255] }), [30, 20, 10, 255]);
        assert_eq!(to_rgba(&Pixels { width: 1, height: 1, data: vec![0, 0, 0, 0] }), [0, 0, 0, 0]);
    }

    #[test]
    fn the_shell_gives_a_folder_icon_and_a_file_icon_as_png() {
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let folder = image_of(Path::new(&windows), 64, ImageKind::Icon).expect("a folder icon");
        let file = image_of(&Path::new(&windows).join("notepad.exe"), 64, ImageKind::Icon).expect("an exe icon");
        // an installed macOS folder (`icons\apps\folder.png`) is passed on at its own size, often 1024 px
        let installed = macify_winshell::apps::custom_png("folder").is_some();
        for (bytes, any_size) in [(&folder, installed), (&file, false)] {
            let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).expect("valid PNG");
            assert!(decoded.width() >= 16 && (any_size || decoded.width() <= 64 * 4), "{}", decoded.width());
            assert!(decoded.to_rgba8().pixels().any(|px| px.0[3] > 200), "has opaque pixels");
        }
        if let Some(dir) = std::env::var_os("MACIFY_DUMP_DIR") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::write(dir.join("folder.png"), &folder).unwrap();
            std::fs::write(dir.join("exe.png"), &file).unwrap();
        }
        assert!(data_url_of(&folder).starts_with("data:image/png;base64,"));
    }

    #[test]
    fn a_missing_file_has_no_image() {
        assert!(image_of(Path::new(r"C:\no\such\thing.xyz"), 64, ImageKind::Any).is_none());
    }
}
