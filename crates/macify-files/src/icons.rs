//! The shell's icons and thumbnails as pixels for native drawing.

use std::path::Path;

use macify_winshell::apps::{ImageKind, Pixels, shell_image};

use crate::ensure_com;

/// The icon (or, for `Thumbnail`/`Any`, the content preview) of `path`, up to `size` pixels square, as
/// premultiplied BGRA. A cloud file that is not on disk gets its icon only: a thumbnail would download it.
pub fn pixels_of(path: &Path, size: u32, kind: ImageKind) -> Option<Pixels> {
    let kind = if !matches!(kind, ImageKind::Icon) && crate::listing::is_cloud_only(path) { ImageKind::Icon } else { kind };
    // Folders wear the macOS folder if one is installed (`icons\apps\folder.png`); drives keep their own icon.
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
    // An all-transparent image is "no image" (some providers return one).
    pixels.data.as_chunks::<4>().0.iter().any(|px| px[3] > 8).then_some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_gives_a_folder_icon_and_a_file_icon() {
        let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        for path in [Path::new(&windows).to_path_buf(), Path::new(&windows).join("notepad.exe")] {
            let pixels = pixels_of(&path, 64, ImageKind::Icon).expect("an icon");
            assert!(pixels.width >= 16, "{}", pixels.width);
            assert_eq!(pixels.data.len(), (pixels.width * pixels.height * 4) as usize);
            assert!(pixels.data.as_chunks::<4>().0.iter().any(|px| px[3] > 200), "has opaque pixels");
        }
    }

    #[test]
    fn a_missing_file_has_no_image() {
        assert!(pixels_of(Path::new(r"C:\no\such\thing.xyz"), 64, ImageKind::Any).is_none());
    }
}
