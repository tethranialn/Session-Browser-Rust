use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use crate::permissions::{PermissionDefault, PermissionName};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    #[default]
    Google,
    Bing,
    DuckDuckGo,
}

impl SearchProvider {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Bing => "bing",
            Self::DuckDuckGo => "duckduckgo",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Bing => "Bing",
            Self::DuckDuckGo => "DuckDuckGo",
        }
    }

    /// Static GET form endpoint used by the bundled start page.
    pub const fn search_form_action(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search",
            Self::Bing => "https://www.bing.com/search",
            Self::DuckDuckGo => "https://duckduckgo.com/",
        }
    }

    pub fn from_slug(value: &str) -> Option<Self> {
        match value {
            "google" => Some(Self::Google),
            "bing" => Some(Self::Bing),
            "duckduckgo" => Some(Self::DuckDuckGo),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPosition {
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSettings {
    pub theme: Theme,
    pub zoom: f32,
    /// Per-origin zoom overrides; the global zoom remains the fallback.
    #[serde(default)]
    pub site_zoom: BTreeMap<String, f32>,
    /// Browser-wide fallback policy for site permission prompts.
    #[serde(default)]
    pub permission_defaults: BTreeMap<PermissionName, PermissionDefault>,
    pub language: String,
    pub accent_color: String,
    pub search_provider: SearchProvider,
    pub auto_suspend_enabled: bool,
    pub auto_suspend_minutes: u16,
    pub panel_position: PanelPosition,
    pub hide_panel_on_startup: bool,
    pub sidebar_enabled: bool,
    pub player_enabled: bool,
    pub widgets_enabled: bool,
    pub bookmarks_bar_enabled: bool,
    pub show_clock: bool,
    pub show_clock_seconds: bool,
    pub show_battery: bool,
    pub check_updates_on_start: bool,
    pub password_save_prompt_enabled: bool,
    pub keep_signed_in: bool,
    pub remember_tile_positions: bool,
    pub open_start_page_on_startup: bool,
    pub weather_city: String,
    pub side_panel_width: u16,
    pub split_ratio: f32,
    pub group_name_max_length: u8,
    pub tab_name_max_length: u8,
    pub hidden_widgets: Vec<String>,
    pub hidden_buttons: Vec<String>,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            zoom: 1.0,
            site_zoom: BTreeMap::new(),
            permission_defaults: BTreeMap::new(),
            language: "ru".into(),
            accent_color: "#8999f7".into(),
            search_provider: SearchProvider::Google,
            auto_suspend_enabled: false,
            auto_suspend_minutes: 30,
            panel_position: PanelPosition::Top,
            hide_panel_on_startup: false,
            sidebar_enabled: true,
            player_enabled: true,
            widgets_enabled: true,
            bookmarks_bar_enabled: true,
            show_clock: true,
            show_clock_seconds: false,
            show_battery: false,
            check_updates_on_start: true,
            password_save_prompt_enabled: true,
            keep_signed_in: true,
            remember_tile_positions: true,
            open_start_page_on_startup: true,
            weather_city: String::new(),
            side_panel_width: 380,
            split_ratio: 0.5,
            group_name_max_length: 24,
            tab_name_max_length: 26,
            // Match the Electron reference: new optional widgets start hidden.
            hidden_widgets: vec!["calendar".into()],
            hidden_buttons: Vec::new(),
        }
    }
}

impl BrowserSettings {
    /// Resolve the browser-wide permission fallback. Missing entries mean Ask.
    pub fn permission_default(&self, permission: PermissionName) -> PermissionDefault {
        self.permission_defaults
            .get(&permission)
            .copied()
            .unwrap_or(PermissionDefault::Ask)
    }

    /// Set a browser-wide permission fallback. Ask removes the explicit override.
    pub fn set_permission_default(
        &mut self,
        permission: PermissionName,
        value: PermissionDefault,
    ) {
        if value == PermissionDefault::Ask {
            self.permission_defaults.remove(&permission);
        } else {
            self.permission_defaults.insert(permission, value);
        }
    }

    /// Resolve the effective zoom for an HTTP(S) page URL.
    pub fn zoom_for_url(&self, url: &str) -> f32 {
        canonical_zoom_origin(url)
            .and_then(|origin| self.site_zoom.get(&origin).copied())
            .unwrap_or(self.zoom)
    }

    /// Save a per-origin zoom override. Returns false for non-web or unsafe URLs.
    pub fn set_site_zoom(&mut self, url: &str, ratio: f32) -> bool {
        let Some(origin) = canonical_zoom_origin(url) else {
            return false;
        };
        if !ratio.is_finite() {
            return false;
        }
        if !self.site_zoom.contains_key(&origin) && self.site_zoom.len() >= 256 {
            self.site_zoom.pop_first();
        }
        self.site_zoom.insert(origin, ratio.clamp(0.5, 3.0));
        true
    }

    /// Remove one site's override and fall back to the browser-wide zoom.
    pub fn clear_site_zoom(&mut self, url: &str) -> bool {
        let Some(origin) = canonical_zoom_origin(url) else {
            return false;
        };
        self.site_zoom.remove(&origin).is_some()
    }

    /// Clamp persisted values to safe UI ranges and discard malformed strings.
    pub fn normalize(&mut self) {
        if !self.zoom.is_finite() {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(0.5, 3.0);
        self.site_zoom.retain(|origin, ratio| {
            canonical_zoom_origin(origin).as_deref() == Some(origin.as_str())
                && ratio.is_finite()
        });
        for ratio in self.site_zoom.values_mut() {
            *ratio = ratio.clamp(0.5, 3.0);
        }
        while self.site_zoom.len() > 256 {
            self.site_zoom.pop_first();
        }
        self.permission_defaults
            .retain(|_, value| *value != PermissionDefault::Ask);
        if !self.split_ratio.is_finite() {
            self.split_ratio = 0.5;
        }
        self.split_ratio = self.split_ratio.clamp(0.2, 0.8);
        self.auto_suspend_minutes = self.auto_suspend_minutes.clamp(5, 240);
        self.side_panel_width = self.side_panel_width.clamp(220, 720);
        self.group_name_max_length = self.group_name_max_length.clamp(8, 48);
        self.tab_name_max_length = self.tab_name_max_length.clamp(8, 48);
        if !matches!(self.language.as_str(), "ru" | "en") {
            self.language = "ru".into();
        }
        if !is_hex_color(&self.accent_color) {
            self.accent_color = Self::default().accent_color;
        }
        self.weather_city = clean_text(&self.weather_city, 80);
        self.hidden_widgets = normalize_unique_names(&self.hidden_widgets, 64);
        self.hidden_buttons = normalize_unique_names(&self.hidden_buttons, 64);
    }
}

fn canonical_zoom_origin(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

fn clean_text(value: &str, max_chars: usize) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn normalize_unique_names(values: &[String], max_items: usize) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .iter()
        .filter_map(|value| {
            let value = clean_text(value, 48);
            if value.is_empty() || !seen.insert(value.clone()) {
                None
            } else {
                Some(value)
            }
        })
        .take(max_items)
        .collect()
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_browser_startup_preferences() {
        let settings = BrowserSettings::default();
        assert_eq!(settings.theme, Theme::Dark);
        assert!(settings.sidebar_enabled && settings.player_enabled);
        assert_eq!(settings.auto_suspend_minutes, 30);
        assert_eq!(settings.search_provider, SearchProvider::Google);
        assert!(settings.keep_signed_in);
        assert!(settings.password_save_prompt_enabled);
        assert!(settings.hidden_widgets.iter().any(|name| name == "calendar"));
    }

    #[test]
    fn normalization_clamps_untrusted_persisted_values() {
        let mut settings = BrowserSettings {
            zoom: f32::NAN,
            split_ratio: 7.0,
            auto_suspend_minutes: 0,
            side_panel_width: u16::MAX,
            group_name_max_length: 2,
            tab_name_max_length: 255,
            language: "xx".into(),
            accent_color: "url(javascript:alert(1))".into(),
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.zoom, 1.0);
        assert_eq!(settings.split_ratio, 0.8);
        assert_eq!(settings.auto_suspend_minutes, 5);
        assert_eq!(settings.side_panel_width, 720);
        assert_eq!(settings.group_name_max_length, 8);
        assert_eq!(settings.tab_name_max_length, 48);
        assert_eq!(settings.language, "ru");
        assert_eq!(settings.accent_color, "#8999f7");
    }

    #[test]
    fn per_site_zoom_is_canonical_bounded_and_survives_serialization() {
        let mut settings = BrowserSettings {
            zoom: 1.25,
            ..Default::default()
        };
        assert!(settings.set_site_zoom("https://Example.com/path?q=1", 1.75));
        assert_eq!(settings.zoom_for_url("https://example.com/other"), 1.75);
        assert_eq!(settings.zoom_for_url("https://other.example/"), 1.25);
        assert!(!settings.set_site_zoom("javascript:alert(1)", 2.0));
        assert!(!settings.set_site_zoom("https://user:pass@example.com/", 2.0));
        assert!(settings.clear_site_zoom("https://example.com/"));
        assert_eq!(settings.zoom_for_url("https://example.com/"), 1.25);

        settings.set_site_zoom("https://example.com/", f32::INFINITY);
        assert_eq!(settings.site_zoom.len(), 0);
        settings.set_site_zoom("https://example.com/", 5.0);
        assert_eq!(settings.zoom_for_url("https://example.com/"), 3.0);
        settings.normalize();
        let encoded = serde_json::to_string(&settings).unwrap();
        let restored: BrowserSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored.zoom_for_url("https://example.com/path"), 3.0);
    }

    #[test]
    fn permission_defaults_round_trip_and_ask_removes_an_override() {
        let mut settings = BrowserSettings::default();
        assert_eq!(
            settings.permission_default(PermissionName::Notifications),
            PermissionDefault::Ask
        );
        settings.set_permission_default(
            PermissionName::Notifications,
            PermissionDefault::Allow,
        );
        assert_eq!(
            settings.permission_default(PermissionName::Notifications),
            PermissionDefault::Allow
        );
        settings.normalize();
        let json = serde_json::to_string(&settings).unwrap();
        let restored: BrowserSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.permission_default(PermissionName::Notifications),
            PermissionDefault::Allow
        );
        settings.set_permission_default(
            PermissionName::Notifications,
            PermissionDefault::Ask,
        );
        assert_eq!(
            settings.permission_default(PermissionName::Notifications),
            PermissionDefault::Ask
        );
    }

    #[test]
    fn normalization_removes_duplicates_and_control_characters() {
        let mut settings = BrowserSettings {
            hidden_widgets: vec![
                "clock".into(),
                "clock".into(),
                "\nweather".into(),
                "".into(),
            ],
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.hidden_widgets, vec!["clock", "weather"]);
    }

    #[test]
    fn old_settings_default_to_google_and_search_provider_round_trips() {
        let old: BrowserSettings =
            serde_json::from_str(r#"{"theme":"light","zoom":1.2}"#).unwrap();
        assert_eq!(old.search_provider, SearchProvider::Google);
        assert!(old.password_save_prompt_enabled);

        let mut current = old;
        current.search_provider = SearchProvider::DuckDuckGo;
        let json = serde_json::to_string(&current).unwrap();
        let restored: BrowserSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.search_provider, SearchProvider::DuckDuckGo);
    }

    #[test]
    fn partial_legacy_settings_load_with_defaults() {
        let value: BrowserSettings =
            serde_json::from_str(r#"{"theme":"light","zoom":1.2}"#).unwrap();
        assert_eq!(value.theme, Theme::Light);
        assert_eq!(value.zoom, 1.2);
        assert!(value.sidebar_enabled);
        assert!(value.password_save_prompt_enabled);
    }
}
