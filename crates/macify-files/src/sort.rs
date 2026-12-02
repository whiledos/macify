//! Sorting and grouping of a folder's entries ("Sort By" and "Group By" of the View menu).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::{
    listing::Entry,
    text::{civil_from_days, month_name},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortKey {
    #[default]
    Name,
    Kind,
    Modified,
    Created,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sort {
    pub key: SortKey,
    pub ascending: bool,
    /// "Keep folders on top when sorting by name".
    pub folders_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self { key: SortKey::Name, ascending: true, folders_first: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Kind,
    Modified,
    Created,
    Size,
}

/// A run of `len` entries starting at `start` in the sorted list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub title: String,
    pub start: usize,
    pub len: usize,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Case-insensitive order in which digit runs compare as numbers: `file2` before `file10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let digits = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut run = String::new();
                    while let Some(&c) = chars.peek() {
                        if !c.is_ascii_digit() {
                            break;
                        }
                        run.push(c);
                        chars.next();
                    }
                    run
                };
                let (left, right) = (digits(&mut a), digits(&mut b));
                let (left, right) = (left.trim_start_matches('0'), right.trim_start_matches('0'));
                match left.len().cmp(&right.len()).then_with(|| left.cmp(right)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => {
                let (x, y) = (fold(x), fold(y));
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

pub fn sort(entries: &mut [Entry], by: &Sort) {
    let folders_first = by.folders_first && by.key == SortKey::Name;
    entries.sort_by(|a, b| {
        if folders_first && a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let by_name = || natural_cmp(&a.name, &b.name).then_with(|| a.name.cmp(&b.name));
        let order = match by.key {
            SortKey::Name => by_name(),
            SortKey::Kind => a.kind.to_lowercase().cmp(&b.kind.to_lowercase()).then_with(by_name),
            SortKey::Modified => a.modified.cmp(&b.modified).then_with(by_name),
            SortKey::Created => a.created.cmp(&b.created).then_with(by_name),
            SortKey::Size => a.size.cmp(&b.size).then_with(by_name),
        };
        if by.ascending { order } else { order.reverse() }
    });
}

/// How far back a date lies, as the Finder words it. `now` and `time` are unix seconds,
/// `utc_offset` the local offset in seconds east of UTC.
fn age_bucket(time: i64, now: i64, utc_offset: i64) -> (i64, String) {
    if time == 0 {
        return (i64::MAX, "Unknown".into());
    }
    let day = |t: i64| (t + utc_offset).div_euclid(86_400);
    let ago = day(now) - day(time);
    match ago {
        i64::MIN..=0 => (0, "Today".into()),
        1 => (1, "Yesterday".into()),
        2..=7 => (2, "Previous 7 Days".into()),
        8..=30 => (3, "Previous 30 Days".into()),
        _ => {
            let (now_year, now_month, _) = civil_from_days(day(now));
            let (year, month, _) = civil_from_days(day(time));
            if year == now_year {
                (100 + (now_month - month) as i64, month_name(month).into())
            } else {
                (1000 + (now_year - year), year.to_string())
            }
        }
    }
}

fn size_bucket(entry: &Entry) -> (i64, String) {
    if entry.is_dir {
        return (-1, "Folders".into());
    }
    const STEPS: [(u64, &str); 7] = [
        (10_000, "0 – 10 KB"),
        (100_000, "10 – 100 KB"),
        (1_000_000, "100 KB – 1 MB"),
        (10_000_000, "1 – 10 MB"),
        (100_000_000, "10 – 100 MB"),
        (1_000_000_000, "100 MB – 1 GB"),
        (10_000_000_000, "1 – 10 GB"),
    ];
    STEPS
        .iter()
        .position(|(limit, _)| entry.size < *limit)
        .map_or((7, "Over 10 GB".into()), |at| (at as i64, STEPS[at].1.into()))
}

fn bucket(entry: &Entry, by: GroupBy, now: i64, utc_offset: i64) -> (i64, String) {
    match by {
        GroupBy::None => (0, String::new()),
        GroupBy::Name => {
            let first = entry.name.chars().next().map_or('#', |c| c.to_uppercase().next().unwrap_or(c));
            if first.is_alphabetic() { (1, first.to_string()) } else { (0, "#".into()) }
        }
        GroupBy::Kind => (i64::from(!entry.is_dir), entry.kind.clone()),
        GroupBy::Modified => age_bucket(entry.modified, now, utc_offset),
        GroupBy::Created => age_bucket(entry.created, now, utc_offset),
        GroupBy::Size => size_bucket(entry),
    }
}

/// Reorder `entries` (already sorted) so that each group is contiguous, keeping the sort inside a
/// group, and say where each group starts. `GroupBy::None` leaves the list alone and returns no groups.
pub fn group(entries: &mut Vec<Entry>, by: GroupBy, now: i64, utc_offset: i64) -> Vec<Group> {
    if by == GroupBy::None {
        return Vec::new();
    }
    let mut keyed: Vec<((i64, String), Entry)> =
        std::mem::take(entries).into_iter().map(|entry| (bucket(&entry, by, now, utc_offset), entry)).collect();
    // Stable: the sort order inside a group survives.
    keyed.sort_by(|(a, _), (b, _)| a.0.cmp(&b.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    let mut groups: Vec<Group> = Vec::new();
    for (index, ((_, title), _)) in keyed.iter().enumerate() {
        match groups.last_mut() {
            Some(last) if last.title == *title => last.len += 1,
            _ => groups.push(Group { title: title.clone(), start: index, len: 1 }),
        }
    }
    *entries = keyed.into_iter().map(|(_, entry)| entry).collect();
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool, size: u64, modified: i64) -> Entry {
        let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).unwrap_or_default();
        Entry {
            name: name.into(),
            path: format!(r"C:\x\{name}"),
            is_dir,
            is_link: false,
            hidden: false,
            cloud_only: false,
            kind: crate::text::kind_label(&ext, is_dir),
            ext,
            size,
            modified,
            created: modified,
            tags: vec![],
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn numbers_inside_names_compare_as_numbers_and_case_does_not_matter() {
        assert_eq!(natural_cmp("file2.txt", "file10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("File2", "file2"), Ordering::Equal);
        assert_eq!(natural_cmp("a", "B"), Ordering::Less);
        assert_eq!(natural_cmp("img007", "img7"), Ordering::Equal);
        assert_eq!(natural_cmp("abc", "abcd"), Ordering::Less);
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
    }

    #[test]
    fn name_sort_keeps_folders_on_top_only_when_asked() {
        let mut list = vec![entry("b.txt", false, 1, 0), entry("Zoo", true, 0, 0), entry("a.txt", false, 1, 0), entry("Apps", true, 0, 0)];
        sort(&mut list, &Sort::default());
        assert_eq!(names(&list), ["Apps", "Zoo", "a.txt", "b.txt"]);
        sort(&mut list, &Sort { folders_first: false, ..Sort::default() });
        assert_eq!(names(&list), ["a.txt", "Apps", "b.txt", "Zoo"]);
    }

    #[test]
    fn descending_reverses_and_other_keys_fall_back_to_the_name() {
        let mut list = vec![entry("a.txt", false, 5, 10), entry("b.txt", false, 9, 10), entry("c.txt", false, 5, 30)];
        sort(&mut list, &Sort { key: SortKey::Size, ascending: false, folders_first: true });
        assert_eq!(names(&list), ["b.txt", "c.txt", "a.txt"]);
        sort(&mut list, &Sort { key: SortKey::Modified, ascending: true, folders_first: true });
        assert_eq!(names(&list), ["a.txt", "b.txt", "c.txt"]);
        sort(&mut list, &Sort { key: SortKey::Modified, ascending: false, folders_first: true });
        assert_eq!(names(&list), ["c.txt", "b.txt", "a.txt"]);
    }

    #[test]
    fn dates_group_into_the_finders_age_buckets() {
        // 2025-11-14 12:00 UTC
        let now = 20_406 * 86_400 + 43_200;
        let day = 86_400;
        let mut list = vec![
            entry("today", false, 1, now - 3_600),
            entry("yesterday", false, 1, now - day),
            entry("lastweek", false, 1, now - 5 * day),
            entry("lastmonth", false, 1, now - 20 * day),
            entry("october", false, 1, now - 40 * day),
            entry("old", false, 1, now - 800 * day),
        ];
        let groups = group(&mut list, GroupBy::Modified, now, 0);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Today", "Yesterday", "Previous 7 Days", "Previous 30 Days", "October", "2023"]);
        assert_eq!(names(&list), ["today", "yesterday", "lastweek", "lastmonth", "october", "old"]);
        assert!(groups.iter().all(|g| g.len == 1));
    }

    #[test]
    fn the_local_offset_moves_midnight() {
        // 23:30 UTC on the 13th is already the 14th at UTC+2, so "Today" for a clock at 01:00 local.
        let now = 20_406 * 86_400 + 3_600 - 2 * 3_600; // 2025-11-13 23:00 UTC
        let time = 20_405 * 86_400 + 23 * 3_600 + 1_800; // 2025-11-13 23:30 UTC
        let mut list = vec![entry("late", false, 1, time)];
        let groups = group(&mut list, GroupBy::Modified, now, 2 * 3_600);
        assert_eq!(groups[0].title, "Today");
    }

    #[test]
    fn kinds_group_folders_first_then_alphabetically_and_keep_the_sort_inside() {
        let mut list = vec![entry("b.png", false, 1, 0), entry("a.txt", false, 1, 0), entry("Dir", true, 0, 0), entry("a.png", false, 1, 0)];
        sort(&mut list, &Sort::default());
        let groups = group(&mut list, GroupBy::Kind, 0, 0);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        // alphabetical by kind, ignoring case: "Plain text" < "PNG image"
        assert_eq!(titles, ["Folder", "Plain text", "PNG image"]);
        assert_eq!(names(&list), ["Dir", "a.txt", "a.png", "b.png"]);
        assert_eq!(groups[2], Group { title: "PNG image".into(), start: 2, len: 2 });
    }

    #[test]
    fn sizes_group_by_magnitude_and_names_by_initial() {
        let mut list = vec![entry("big.bin", false, 2_000_000_000, 0), entry("tiny.txt", false, 100, 0), entry("Dir", true, 0, 0)];
        let groups = group(&mut list, GroupBy::Size, 0, 0);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Folders", "0 – 10 KB", "1 – 10 GB"]);

        let mut list = vec![entry("beta", false, 1, 0), entry("Alpha", false, 1, 0), entry("1st", false, 1, 0), entry("avocado", false, 1, 0)];
        sort(&mut list, &Sort::default());
        let groups = group(&mut list, GroupBy::Name, 0, 0);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["#", "A", "B"]);
        assert_eq!(names(&list), ["1st", "Alpha", "avocado", "beta"]);
    }

    #[test]
    fn no_grouping_leaves_the_list_alone() {
        let mut list = vec![entry("b", false, 1, 0), entry("a", false, 1, 0)];
        assert!(group(&mut list, GroupBy::None, 0, 0).is_empty());
        assert_eq!(names(&list), ["b", "a"]);
    }
}
