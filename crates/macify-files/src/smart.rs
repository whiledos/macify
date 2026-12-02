//! Saved Searches / Smart Folders model and entry filter.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::listing::Entry;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartFolder {
    pub id: String,
    pub name: String,
    pub scope: PathBuf,
    #[serde(default)]
    pub query: String,
    /// Lower-case extensions without leading dots (e.g. `["png", "jpg"]`). Empty matches all.
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub include_hidden: bool,
    #[serde(default)]
    pub folders_only: Option<bool>,
    #[serde(default)]
    pub modified_within_days: Option<u32>,
}

impl SmartFolder {
    pub fn matches(&self, entry: &Entry, now_unix: i64) -> bool {
        if !self.include_hidden && entry.hidden {
            return false;
        }
        if let Some(only_dirs) = self.folders_only
            && entry.is_dir != only_dirs
        {
            return false;
        }
        let needle = self.query.trim().to_lowercase();
        if !needle.is_empty()
            && !entry.name.to_lowercase().contains(&needle)
            && !entry.kind.to_lowercase().contains(&needle)
        {
            return false;
        }
        if !self.extensions.is_empty()
            && (entry.is_dir || !self.extensions.iter().any(|ext| ext.eq_ignore_ascii_case(&entry.ext)))
        {
            return false;
        }
        if let Some(tag) = &self.tag
            && !entry.tags.iter().any(|t| t == tag)
        {
            return false;
        }
        if let Some(days) = self.modified_within_days {
            let max_age = i64::from(days) * 86_400;
            if entry.modified <= 0 || now_unix.saturating_sub(entry.modified) > max_age {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, ext: &str, modified: i64, tags: &[&str]) -> Entry {
        Entry {
            name: name.into(),
            path: format!(r"C:\Docs\{name}"),
            is_dir: ext.is_empty(),
            is_link: false,
            hidden: name.starts_with('.'),
            cloud_only: false,
            ext: ext.into(),
            size: 120,
            modified,
            created: modified,
            kind: if ext.is_empty() { "Folder".into() } else { "Document".into() },
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn smart_folder_filters_by_query_extension_tag_and_recency() {
        let now = 1_750_000_000;
        let rule = SmartFolder {
            id: "sf-1".into(),
            name: "Recent Red Images".into(),
            scope: PathBuf::from(r"C:\Docs"),
            query: "vacation".into(),
            extensions: vec!["png".into(), "jpg".into()],
            tag: Some("red".into()),
            include_hidden: false,
            folders_only: Some(false),
            modified_within_days: Some(7),
        };
        assert!(rule.matches(&sample("Vacation_1.jpg", "jpg", now - 3_600, &["red"]), now));
        assert!(!rule.matches(&sample(".Vacation_1.jpg", "jpg", now - 3_600, &["red"]), now));
        assert!(!rule.matches(&sample("Vacation_1.txt", "txt", now - 3_600, &["red"]), now));
        assert!(!rule.matches(&sample("Vacation_1.jpg", "jpg", now - 3_600, &["blue"]), now));
        assert!(!rule.matches(&sample("Vacation_1.jpg", "jpg", now - 10 * 86_400, &["red"]), now));
    }
}
