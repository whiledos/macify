//! The strings the Finder shows: sizes, kinds and calendar dates.

/// "532 bytes", "4 KB", "1.2 MB": decimal units, as the Finder counts them.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1000 {
        return if bytes == 1 { "1 byte".into() } else { format!("{bytes} bytes") };
    }
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    // Round first, then carry: 999.9 KB is "1 MB", not "1000 KB".
    loop {
        let shown = if unit == 0 { value.round() } else { (value * 10.0).round() / 10.0 };
        if shown >= 1000.0 && unit + 1 < UNITS.len() {
            value /= 1000.0;
            unit += 1;
            continue;
        }
        let text = if unit == 0 { format!("{shown:.0}") } else { format!("{shown:.1}") };
        return format!("{} {}", text.trim_end_matches(".0"), UNITS[unit]);
    }
}

/// The "Kind" column: what the Finder calls a file of this type.
pub fn kind_label(ext: &str, is_dir: bool) -> String {
    if is_dir {
        return "Folder".into();
    }
    let known = match ext {
        "png" => "PNG image",
        "jpg" | "jpeg" => "JPEG image",
        "gif" => "GIF image",
        "webp" => "WebP image",
        "bmp" => "BMP image",
        "svg" => "SVG image",
        "ico" => "Icon",
        "heic" => "HEIC image",
        "tif" | "tiff" => "TIFF image",
        "psd" => "Photoshop document",
        "txt" => "Plain text",
        "md" => "Markdown document",
        "rtf" => "Rich Text document",
        "pdf" => "PDF document",
        "doc" | "docx" => "Word document",
        "xls" | "xlsx" => "Excel spreadsheet",
        "ppt" | "pptx" => "PowerPoint presentation",
        "csv" => "CSV document",
        "json" => "JSON document",
        "xml" => "XML document",
        "html" | "htm" => "HTML document",
        "css" => "CSS style sheet",
        "js" | "mjs" => "JavaScript source",
        "ts" => "TypeScript source",
        "rs" => "Rust source",
        "py" => "Python script",
        "c" | "h" => "C source",
        "cpp" | "hpp" | "cc" => "C++ source",
        "cs" => "C# source",
        "java" => "Java source",
        "go" => "Go source",
        "toml" => "TOML document",
        "yaml" | "yml" => "YAML document",
        "ini" | "cfg" | "conf" => "Configuration file",
        "log" => "Log file",
        "zip" => "ZIP archive",
        "7z" => "7-Zip archive",
        "rar" => "RAR archive",
        "tar" | "gz" | "tgz" => "Archive",
        "iso" => "Disc image",
        "exe" => "Application",
        "msi" => "Installer package",
        "dll" => "Library",
        "bat" | "cmd" => "Batch script",
        "ps1" => "PowerShell script",
        "lnk" => "Shortcut",
        "url" => "Internet shortcut",
        "mp3" => "MP3 audio",
        "wav" => "WAV audio",
        "flac" => "FLAC audio",
        "m4a" | "aac" => "AAC audio",
        "ogg" => "Ogg audio",
        "mp4" | "m4v" => "MPEG-4 movie",
        "mov" => "QuickTime movie",
        "mkv" => "Matroska movie",
        "avi" => "AVI movie",
        "webm" => "WebM movie",
        "ttf" | "otf" | "woff" | "woff2" => "Font",
        _ => "",
    };
    if !known.is_empty() {
        known.into()
    } else if ext.is_empty() {
        "Document".into()
    } else {
        format!("{} document", ext.to_uppercase())
    }
}

/// Seconds to add to UTC for this PC's clock as it is set now, daylight saving included.
pub fn utc_offset_seconds() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone = TIME_ZONE_INFORMATION::default();
    // 1: standard time is in force, 2: daylight time, 0: the zone has no such change
    let extra = match unsafe { GetTimeZoneInformation(&mut zone) } {
        1 => zone.StandardBias,
        2 => zone.DaylightBias,
        0 => 0,
        _ => return 0,
    };
    -i64::from(zone.Bias + extra) * 60
}

/// Days since 1970-01-01 -> (year, month 1-12, day 1-31). Proleptic Gregorian calendar.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    ];
    NAMES[(month.clamp(1, 12) - 1) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_decimal_and_carry_over() {
        assert_eq!(format_size(0), "0 bytes");
        assert_eq!(format_size(1), "1 byte");
        assert_eq!(format_size(532), "532 bytes");
        assert_eq!(format_size(1_000), "1 KB");
        assert_eq!(format_size(1_500), "2 KB");
        assert_eq!(format_size(999_999), "1 MB");
        assert_eq!(format_size(1_234_567), "1.2 MB");
        assert_eq!(format_size(12_000_000), "12 MB");
        assert_eq!(format_size(3_400_000_000), "3.4 GB");
    }

    #[test]
    fn kinds_have_names() {
        assert_eq!(kind_label("", true), "Folder");
        assert_eq!(kind_label("png", false), "PNG image");
        assert_eq!(kind_label("xyz", false), "XYZ document");
        assert_eq!(kind_label("", false), "Document");
    }

    #[test]
    fn dates_come_out_of_day_numbers() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29)); // a leap day
        assert_eq!(civil_from_days(20_406), (2025, 11, 14));
        assert_eq!(month_name(11), "November");
    }
}
