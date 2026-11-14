//! "E" badge: look the playing track up on Deezer and report `explicit_lyrics`.

use serde_json::Value;
use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Web::Http::HttpClient;

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Lowercase and drop everything in brackets / after a dash, so "Song (feat. X) - Remastered" matches "Song".
fn normalize(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let cut = out.split(" - ").next().unwrap_or("").trim().to_lowercase();
    cut
}

fn fetch(url: &str) -> windows::core::Result<String> {
    let client = HttpClient::new()?;
    let uri = Uri::CreateUri(&HSTRING::from(url))?;
    Ok(client.GetStringAsync(&uri)?.join()?.to_string())
}

/// Blocking; call from a worker thread.
pub fn lookup(title: &str, artist: &str) -> bool {
    let query = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{artist} {title}")
    };
    let url = format!("https://api.deezer.com/search/track?q={}&limit=10", percent_encode(&query));
    let Ok(body) = fetch(&url) else { return false };
    let Ok(json) = serde_json::from_str::<Value>(&body) else { return false };
    let wanted = normalize(title);
    json["data"]
        .as_array()
        .map(|tracks| {
            tracks.iter().any(|t| {
                t["explicit_lyrics"].as_bool() == Some(true)
                    && t["title"].as_str().map(|s| normalize(s) == wanted).unwrap_or(false)
            })
        })
        .unwrap_or(false)
}
