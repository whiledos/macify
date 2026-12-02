//! Quick Look: what the preview panel shows for one item.

use std::{fs, io::Read, os::windows::fs::MetadataExt, path::Path, time::{SystemTime, UNIX_EPOCH}};

use macify_winshell::apps::{ImageKind, Pixels};

use crate::{icons, listing::is_cloud_attributes, text::format_size};

/// A PNG the shell has no thumbnail for is decoded here, up to this size.
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 64 * 1024;

/// What Quick Look shows for one item. A cloud file that is not on disk is never read.
#[derive(Clone, Debug, PartialEq)]
pub struct NativePreview {
    /// `image`, `text`, `folder`, `cloud`, or `icon`
    pub kind: &'static str,
    pub pixels: Option<Pixels>,
    pub text: Option<String>,
    pub truncated: bool,
    pub summary: String,
    pub size: u64,
    pub modified: i64,
    pub created: i64,
    pub cloud_only: bool,
}

fn is_image(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico")
}

/// Text if the start of the file looks like it: no NUL bytes, and nearly all of it valid UTF-8
/// (or a UTF-16 byte-order mark).
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    if let [0xFF, 0xFE, rest @ ..] = bytes {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if let [0xFE, 0xFF, rest @ ..] = bytes {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let broken = text.chars().filter(|c| *c == '\u{FFFD}').count();
    // A multi-byte character cut at the end of the sample is one replacement character, not a binary file.
    (broken * 50 <= text.chars().count().max(1)).then(|| text.into_owned())
}

fn unix(time: std::io::Result<SystemTime>) -> i64 {
    match time {
        Ok(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_secs() as i64,
            Err(before) => -(before.duration().as_secs() as i64),
        },
        Err(_) => 0,
    }
}

fn png_pixels(path: &Path) -> Option<Pixels> {
    let bytes = fs::read(path).ok()?;
    let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.thumbnail(1024, 1024).to_rgba8();
    let (width, height) = picture.dimensions();
    let mut data = Vec::with_capacity(picture.as_raw().len());
    for pixel in picture.pixels() {
        let [r, g, b, a] = pixel.0;
        let premul = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        data.extend_from_slice(&[premul(b), premul(g), premul(r), a]);
    }
    Some(Pixels { width, height, data })
}

/// The preview of `path`, without downloading cloud-only files.
pub fn native_preview(path: &Path) -> NativePreview {
    let Ok(link_meta) = fs::symlink_metadata(path) else {
        return NativePreview { kind: "icon", pixels: None, text: None, truncated: false, summary: String::new(), size: 0, modified: 0, created: 0, cloud_only: false };
    };
    let cloud_only = is_cloud_attributes(link_meta.file_attributes());
    let modified = unix(link_meta.modified());
    let created = unix(link_meta.created());
    if cloud_only {
        let size = if link_meta.is_dir() { 0 } else { link_meta.len() };
        let summary = if link_meta.is_dir() { String::new() } else { format_size(size) };
        return NativePreview { kind: "cloud", pixels: icons::pixels_of(path, 256, ImageKind::Icon), text: None, truncated: false, summary, size, modified, created, cloud_only: true };
    }
    let Ok(metadata) = fs::metadata(path) else {
        return NativePreview { kind: "icon", pixels: None, text: None, truncated: false, summary: String::new(), size: 0, modified, created, cloud_only: false };
    };
    let modified = unix(metadata.modified());
    let created = unix(metadata.created());
    if metadata.is_dir() {
        let count = fs::read_dir(path).map(|dir| dir.count()).unwrap_or(0);
        return NativePreview {
            kind: "folder",
            pixels: icons::pixels_of(path, 256, ImageKind::Icon),
            text: None,
            truncated: false,
            summary: format!("{count} item{}", if count == 1 { "" } else { "s" }),
            size: 0,
            modified,
            created,
            cloud_only: false,
        };
    }
    let size = metadata.len();
    let summary = format_size(size);
    let ext = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    if is_image(&ext) {
        let pixels = icons::pixels_of(path, 1024, ImageKind::Thumbnail)
            .or_else(|| if ext == "png" && size <= MAX_IMAGE_BYTES { png_pixels(path) } else { None })
            .or_else(|| icons::pixels_of(path, 256, ImageKind::Icon));
        return NativePreview { kind: "image", pixels, text: None, truncated: false, summary, size, modified, created, cloud_only: false };
    }
    if size <= 200 * 1024 * 1024
        && let Ok(mut file) = fs::File::open(path)
    {
        let mut sample = Vec::with_capacity(MAX_TEXT_BYTES);
        if file.by_ref().take(MAX_TEXT_BYTES as u64).read_to_end(&mut sample).is_ok()
            && let Some(text) = decode_text(&sample)
        {
            return NativePreview { kind: "text", pixels: icons::pixels_of(path, 256, ImageKind::Icon), text: Some(text), truncated: size > MAX_TEXT_BYTES as u64, summary, size, modified, created, cloud_only: false };
        }
    }
    if let Some(pixels) = icons::pixels_of(path, 1024, ImageKind::Thumbnail) {
        return NativePreview { kind: "image", pixels: Some(pixels), text: None, truncated: false, summary, size, modified, created, cloud_only: false };
    }
    NativePreview { kind: "icon", pixels: icons::pixels_of(path, 256, ImageKind::Icon), text: None, truncated: false, summary, size, modified, created, cloud_only: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    #[test]
    fn text_is_told_from_binary() {
        assert_eq!(decode_text(b"hello\nworld").as_deref(), Some("hello\nworld"));
        assert_eq!(decode_text("привет".as_bytes()).as_deref(), Some("привет"));
        assert_eq!(decode_text(b"\xEF\xBB\xBFwith bom").as_deref(), Some("with bom"));
        assert_eq!(decode_text(&[0xFF, 0xFE, b'h', 0, b'i', 0]).as_deref(), Some("hi"));
        assert!(decode_text(b"MZ\x90\x00\x03\x00\x00\x00").is_none(), "a NUL byte means binary");
        assert!(decode_text(&[0x80; 100]).is_none(), "invalid UTF-8 all the way is binary");
        // a character cut in half at the end of the sample is still text
        let mut cut = "é".repeat(100).into_bytes();
        cut.pop();
        assert!(decode_text(&cut).is_some());
    }

    #[test]
    fn a_text_file_previews_as_text_and_a_big_one_is_cut() {
        let scratch = Scratch::new("preview");
        let small = scratch.file("a.txt", "just text");
        let big = scratch.file("big.log", &"line of log\n".repeat(10_000));
        let small = native_preview(&small);
        assert_eq!((small.kind, small.text.as_deref(), small.truncated), ("text", Some("just text"), false));
        let big = native_preview(&big);
        assert_eq!(big.kind, "text");
        assert!(big.truncated);
        assert!(big.text.unwrap().len() <= MAX_TEXT_BYTES);
    }

    #[test]
    fn an_image_previews_as_pixels_and_a_folder_counts_its_items() {
        let scratch = Scratch::new("preview-image");
        let picture = scratch.0.join("dot.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(&picture).unwrap();
        scratch.file("folder/one.txt", "1");
        scratch.file("folder/two.txt", "2");
        let image = native_preview(&picture);
        assert_eq!(image.kind, "image");
        assert!(image.pixels.is_some());
        let folder = native_preview(&scratch.0.join("folder"));
        assert_eq!((folder.kind, folder.summary.as_str()), ("folder", "2 items"));
    }
}
