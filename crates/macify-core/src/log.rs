//! A minimal file log, `%LOCALAPPDATA%\Macify\macify.log`. Macify is a GUI process without a
//! console, so this is the only place a startup failure can be read afterwards.

use std::{
    fmt::Display,
    fs::{self, OpenOptions},
    io::Write,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::paths;

/// When the log grows past this it is moved to `macify.log.old` (one generation is kept).
const MAX_BYTES: u64 = 512 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

pub fn info(message: impl Display) {
    write("INFO ", &message);
}

pub fn warn(message: impl Display) {
    write("WARN ", &message);
}

pub fn error(message: impl Display) {
    write("ERROR", &message);
}

fn write(level: &str, message: &dyn Display) {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Unit tests must not write into the user's real log.
    let path = if cfg!(test) {
        std::env::temp_dir().join("macify-core-tests.log")
    } else {
        paths::state_dir().join("macify.log")
    };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.old"));
    }
    let thread = std::thread::current();
    let line = format!(
        "{} {level} [{}:{}] {message}\n",
        timestamp(),
        std::process::id(),
        thread.name().unwrap_or("?")
    );
    if append(&path, &line) {
        return;
    }
    // Something else holds the log (an editor, a scanner). Do not lose the line silently:
    // it goes to a file of its own, named after this process.
    let fallback = path.with_file_name(format!("macify-{}.log", std::process::id()));
    append(&fallback, &line);
}

/// Append with a couple of short retries, since a scanner can hold the file for a moment.
fn append(path: &std::path::Path, line: &str) -> bool {
    for attempt in 0..3 {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            return file.write_all(line.as_bytes()).is_ok();
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    false
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, without a date-time dependency.
fn timestamp() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
    let (days, day_seconds) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        day_seconds / 3600,
        day_seconds % 3600 / 60,
        day_seconds % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn timestamp_has_the_documented_shape() {
        let stamp = super::timestamp();
        assert_eq!(stamp.len(), 19, "{stamp}");
        assert!(stamp.starts_with("20"), "{stamp}");
    }
}
