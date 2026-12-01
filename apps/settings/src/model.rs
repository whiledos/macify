//! The panels and their rows, from `panels.json` (one description for every language; a test in macify-core checks
//! each row against the settings schema), the values they show, and search.

use std::sync::OnceLock;

use macify_ui::Lang;
use serde::Deserialize;
use serde_json::Value;

const DESCRIPTION: &str = include_str!("../../../ui/settings/panels.json");

#[derive(Debug, Deserialize)]
pub struct Description {
    pub panels: Vec<Panel>,
}

#[derive(Debug, Deserialize)]
pub struct Panel {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub blurb: String,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub about: bool,
}

#[derive(Debug, Deserialize)]
pub struct Group {
    pub title: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    Iconstyle,
    Toggle,
    Segmented,
    Popup,
    Color,
    Stepper,
    Slider,
    Reset,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Plain,
    Percent,
    Times,
    Px,
    Ms,
    Deg,
}

impl Format {
    pub fn text(self, value: f32) -> String {
        match self {
            Format::Plain => format!("{}", (value * 100.0).round() / 100.0),
            Format::Percent => format!("{}%", (value * 100.0).round()),
            Format::Times => format!("{value:.2}×"),
            Format::Px => format!("{} px", value.round()),
            Format::Ms => format!("{} ms", value.round()),
            Format::Deg => format!("{}°", value.round()),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Row {
    pub label: String,
    pub help: Option<String>,
    pub path: Option<String>,
    pub control: Control,
    /// `[value, label]`
    #[serde(default)]
    pub options: Vec<(String, String)>,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub step: f32,
    #[serde(default)]
    pub format: Format,
    /// "hue" or "saturation": a colour track.
    pub track: Option<String>,
    /// Labels at the ends of a slider, instead of its value.
    pub ends: Option<(String, String)>,
    /// What a reset row puts back.
    pub section: Option<String>,
    pub confirm: Option<String>,
    #[serde(default)]
    pub keywords: String,
    /// Shown only while this setting has this value.
    pub when: Option<(String, Value)>,
}

fn one() -> f32 {
    1.0
}

pub fn description() -> &'static Description {
    static PARSED: OnceLock<Description> = OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(DESCRIPTION).expect("panels.json is checked by the tests"))
}

pub fn panel(id: &str) -> Option<&'static Panel> {
    description().panels.iter().find(|panel| panel.id == id)
}

/// The value at a dotted path (`dock.size`).
pub fn get<'a>(settings: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(settings, |node, key| node.get(key))
}

/// Put a value at a path that exists.
pub fn set(settings: &mut Value, path: &str, value: Value) {
    if let Some(slot) = path.split('.').try_fold(settings, |node, key| node.get_mut(key)) {
        *slot = value;
    }
}

/// A number as the settings take it: whole values as integers (some settings are counts).
pub fn number(value: f32) -> Value {
    // two decimals are enough for every setting, and keep float noise out of the file
    let value = (f64::from(value) * 1000.0).round() / 1000.0;
    if value.fract() == 0.0 { Value::from(value as i64) } else { Value::from(value) }
}

pub fn shown(row: &Row, settings: &Value) -> bool {
    row.when.as_ref().is_none_or(|(path, wanted)| get(settings, path) == Some(wanted))
}

/// Whether every word typed is somewhere in what describes a row, in English or in the language shown.
pub fn matches(words: &[String], texts: &[&str], lang: Lang) -> bool {
    let mut all = String::new();
    for text in texts {
        all.push_str(text);
        all.push(' ');
        all.push_str(lang.text(text));
        all.push(' ');
    }
    let all = all.to_lowercase();
    !words.is_empty() && words.iter().all(|word| all.contains(word))
}

pub fn words(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

/// The rows a search finds, panel by panel.
pub fn search(query: &str, lang: Lang) -> Vec<(&'static Panel, Vec<&'static Row>)> {
    let words = words(query);
    description()
        .panels
        .iter()
        .filter_map(|panel| {
            let rows: Vec<&Row> = panel
                .groups
                .iter()
                .flat_map(|group| &group.rows)
                .filter(|row| row.control != Control::Reset)
                .filter(|row| matches(&words, &[&row.label, row.help.as_deref().unwrap_or(""), &row.keywords, &panel.title], lang))
                .collect();
            (!rows.is_empty()).then_some((panel, rows))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use macify_core::settings::Settings;

    use super::*;

    #[test]
    fn every_row_reads_a_setting_with_a_value_it_can_show() {
        let settings = serde_json::to_value(Settings::default()).unwrap();
        for panel in &description().panels {
            for row in panel.groups.iter().flat_map(|group| &group.rows) {
                if row.control == Control::Reset {
                    assert!(row.section.is_some() && row.confirm.is_some(), "{}", row.label);
                    continue;
                }
                let path = row.path.as_deref().unwrap();
                let value = get(&settings, path).unwrap_or_else(|| panic!("{path} is not a setting"));
                match row.control {
                    Control::Toggle => assert!(value.is_boolean(), "{path}"),
                    Control::Segmented | Control::Popup | Control::Iconstyle => {
                        let text = value.as_str().unwrap();
                        assert!(row.options.iter().any(|(option, _)| option == text), "{path}: {text} is not offered");
                    }
                    Control::Slider | Control::Stepper => {
                        let number = value.as_f64().unwrap() as f32;
                        assert!(number >= row.min && number <= row.max, "{path}: {number} outside {}..{}", row.min, row.max);
                    }
                    Control::Color => assert!(value.is_string(), "{path}"),
                    Control::Reset => {}
                }
            }
        }
    }

    #[test]
    fn setting_numbers_keeps_counts_whole() {
        let mut settings = serde_json::to_value(Settings::default()).unwrap();
        set(&mut settings, "hotCorners.dwellMs", number(250.0));
        set(&mut settings, "dock.size", number(0.8999999));
        set(&mut settings, "no.such", number(1.0));
        let back = macify_core::settings::from_value(&settings).unwrap();
        assert_eq!(back.hot_corners.dwell_ms, 250.0);
        assert!((back.dock.size - 0.9).abs() < 1e-6);
        assert!(get(&settings, "no.such").is_none());
    }

    #[test]
    fn search_finds_rows_in_three_languages() {
        for (query, lang) in [("magnification", Lang::English), ("увеличение", Lang::Russian), ("збільшення", Lang::Ukrainian), ("genie", Lang::Russian)] {
            let found = search(query, lang);
            assert!(found.iter().any(|(panel, _)| panel.id == "dock"), "{query}: {:?}", found.iter().map(|f| &f.0.id).collect::<Vec<_>>());
        }
        // every word must match, and reset buttons are not results
        assert!(search("clock zzz", Lang::English).is_empty());
        assert!(search("reset dock settings", Lang::English).iter().all(|(_, rows)| rows.iter().all(|row| row.control != Control::Reset)));
        assert!(search("  ", Lang::English).is_empty());
    }

    #[test]
    fn rows_that_depend_on_a_setting_hide() {
        let mut settings = serde_json::to_value(Settings::default()).unwrap();
        let tint = panel("dock").unwrap().groups.iter().flat_map(|g| &g.rows).find(|row| row.path.as_deref() == Some("dock.iconTintHue")).unwrap();
        set(&mut settings, "dock.iconTinted", Value::Bool(false));
        assert!(!shown(tint, &settings));
        set(&mut settings, "dock.iconTinted", Value::Bool(true));
        assert!(shown(tint, &settings));
    }

    #[test]
    fn values_read_as_the_old_settings_showed_them() {
        assert_eq!(Format::Percent.text(1.1), "110%");
        assert_eq!(Format::Times.text(1.5), "1.50×");
        assert_eq!(Format::Ms.text(380.0), "380 ms");
        assert_eq!(Format::Plain.text(0.254), "0.25");
    }
}
