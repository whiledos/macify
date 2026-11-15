//! Quick Look: what the preview panel shows for one item.

use std::{fs, io::Read, path::Path};

use base64::Engine;
use macify_winshell::apps::ImageKind;
use serde::Serialize;

use crate::{icons, text::format_size};

/// Images are read straight from the file up to this size; bigger ones use the shell's thumbnail.
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// `image`, `text`, `folder` or `icon`
    pub kind: &'static str,
    /// A data URL for `image` and `icon`.
    pub url: Option<String>,
    pub text: Option<String>,
    /// The text was cut at 64 KB.
    pub truncated: bool,
    /// "12 items" for a folder, the size for a file.
    pub summary: String,
}

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => return None,
    })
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

pub fn preview(path: &Path) -> Preview {
    let Ok(metadata) = fs::metadata(path) else {
        return Preview { kind: "icon", url: None, text: None, truncated: false, summary: String::new() };
    };
    if metadata.is_dir() {
        let count = fs::read_dir(path).map(|dir| dir.count()).unwrap_or(0);
        return Preview {
            kind: "folder",
            url: icons::data_url(path, 256, ImageKind::Icon),
            text: None,
            truncated: false,
            summary: format!("{count} item{}", if count == 1 { "" } else { "s" }),
        };
    }
    let summary = format_size(metadata.len());
    let ext = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();

    if let Some(mime) = image_mime(&ext)
        && metadata.len() <= MAX_IMAGE_BYTES
        && let Ok(bytes) = fs::read(path)
    {
        let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        return Preview { kind: "image", url: Some(url), text: None, truncated: false, summary };
    }

    if metadata.len() <= 200 * 1024 * 1024
        && let Ok(mut file) = fs::File::open(path)
    {
        let mut sample = Vec::with_capacity(MAX_TEXT_BYTES);
        if file.by_ref().take(MAX_TEXT_BYTES as u64).read_to_end(&mut sample).is_ok()
            && let Some(text) = decode_text(&sample)
        {
            return Preview { kind: "text", url: None, text: Some(text), truncated: metadata.len() > MAX_TEXT_BYTES as u64, summary };
        }
    }

    // Videos, documents, anything the shell can draw a preview of; otherwise its icon.
    if let Some(url) = icons::data_url(path, 1024, ImageKind::Thumbnail) {
        return Preview { kind: "image", url: Some(url), text: None, truncated: false, summary };
    }
    Preview { kind: "icon", url: icons::data_url(path, 256, ImageKind::Icon), text: None, truncated: false, summary }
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
        let small = preview(&small);
        assert_eq!((small.kind, small.text.as_deref(), small.truncated), ("text", Some("just text"), false));
        let big = preview(&big);
        assert_eq!(big.kind, "text");
        assert!(big.truncated);
        assert!(big.text.unwrap().len() <= MAX_TEXT_BYTES);
    }

    #[test]
    fn an_image_previews_from_its_bytes_and_a_folder_counts_its_items() {
        let scratch = Scratch::new("preview-image");
        let picture = scratch.0.join("dot.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(&picture).unwrap();
        scratch.file("folder/one.txt", "1");
        scratch.file("folder/two.txt", "2");
        let image = preview(&picture);
        assert_eq!(image.kind, "image");
        assert!(image.url.unwrap().starts_with("data:image/png;base64,"));
        let folder = preview(&scratch.0.join("folder"));
        assert_eq!((folder.kind, folder.summary.as_str()), ("folder", "2 items"));
    }
}
