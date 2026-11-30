//! The apps of Macify 2.0 and what Windows knows each one as (PLAN.md section 3: every app is a process of its own
//! with its own AppUserModelID, shortcut and icon).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppId {
    Calculator,
    Calendar,
    Clock,
    Music,
    Notes,
    Preview,
    Weather,
    Terminal,
    Photos,
    Finder,
    Settings,
}

impl AppId {
    pub const ALL: [AppId; 11] = [
        AppId::Calculator,
        AppId::Calendar,
        AppId::Clock,
        AppId::Music,
        AppId::Notes,
        AppId::Preview,
        AppId::Weather,
        AppId::Terminal,
        AppId::Photos,
        AppId::Finder,
        AppId::Settings,
    ];

    /// The word on the command line (`macify-apps.exe --app notes`) and the folder name of the app's data.
    pub fn id(self) -> &'static str {
        match self {
            AppId::Calculator => "calculator",
            AppId::Calendar => "calendar",
            AppId::Clock => "clock",
            AppId::Music => "music",
            AppId::Notes => "notes",
            AppId::Preview => "preview",
            AppId::Weather => "weather",
            AppId::Terminal => "terminal",
            AppId::Photos => "photos",
            AppId::Finder => "finder",
            AppId::Settings => "settings",
        }
    }

    pub fn from_id(text: &str) -> Option<AppId> {
        Self::ALL.into_iter().find(|app| app.id() == text)
    }

    pub fn name(self) -> &'static str {
        match self {
            AppId::Calculator => "Calculator",
            AppId::Calendar => "Calendar",
            AppId::Clock => "Clock",
            AppId::Music => "Music",
            AppId::Notes => "Notes",
            AppId::Preview => "Preview",
            AppId::Weather => "Weather",
            AppId::Terminal => "Terminal",
            AppId::Photos => "Photos",
            AppId::Finder => "Finder",
            AppId::Settings => "Settings",
        }
    }

    /// The AppUserModelID Windows groups the app's windows and shortcut by.
    pub fn user_model_id(self) -> String {
        format!("Macify.{}", self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_has_its_own_id_name_and_model_id() {
        let mut ids = std::collections::HashSet::new();
        let mut models = std::collections::HashSet::new();
        for app in AppId::ALL {
            assert_eq!(AppId::from_id(app.id()), Some(app));
            assert_eq!(serde_json::to_value(app).unwrap(), serde_json::json!(app.id()), "the wire name is the id");
            assert!(ids.insert(app.id()) && models.insert(app.user_model_id()));
            // Windows allows at most 128 characters and no spaces
            assert!(app.user_model_id().len() <= 128 && !app.user_model_id().contains(' '));
        }
        assert_eq!(AppId::from_id("Notes"), None);
        assert_eq!(AppId::from_id("../notes"), None);
    }
}
