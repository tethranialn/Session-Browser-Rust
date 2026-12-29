//! Sidebar site selection state, independent of the CEF view adapter.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSite {
    Telegram,
    VkMessages,
    WhatsApp,
    YandexMusic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SidebarService {
    pub site: SidebarSite,
    pub title: &'static str,
    pub url: &'static str,
}

pub const SIDEBAR_SERVICES: [SidebarService; 4] = [
    SidebarService {
        site: SidebarSite::Telegram,
        title: "Telegram",
        url: "https://web.telegram.org/",
    },
    SidebarService {
        site: SidebarSite::VkMessages,
        title: "ВКонтакте",
        url: "https://vk.com/im",
    },
    SidebarService {
        site: SidebarSite::WhatsApp,
        title: "WhatsApp",
        url: "https://web.whatsapp.com/",
    },
    SidebarService {
        site: SidebarSite::YandexMusic,
        title: "Яндекс Музыка",
        url: "https://music.yandex.ru/",
    },
];

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SidebarState {
    pub enabled: bool,
    pub active_site: Option<SidebarSite>,
    pub width: u16,
}

impl SidebarState {
    pub fn select(&mut self, site: SidebarSite) {
        self.active_site = Some(site);
        self.enabled = true;
        self.normalize();
    }
    pub fn toggle(&mut self, site: SidebarSite) {
        if self.active_site == Some(site) && self.enabled {
            self.enabled = false;
        } else {
            self.select(site);
        }
    }
    pub fn close(&mut self) {
        self.enabled = false;
        self.active_site = None;
    }
    pub fn normalize(&mut self) {
        self.width = self.width.clamp(220, 720);
    }
    pub fn active_service(&self) -> Option<&'static SidebarService> {
        SIDEBAR_SERVICES
            .iter()
            .find(|service| Some(service.site) == self.active_site)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggle_switches_services_and_closes_the_selected_service() {
        let mut state = SidebarState {
            enabled: false,
            active_site: None,
            width: 900,
        };
        state.normalize();
        assert_eq!(state.width, 720);
        state.toggle(SidebarSite::Telegram);
        assert!(state.enabled);
        state.toggle(SidebarSite::WhatsApp);
        assert_eq!(state.active_site, Some(SidebarSite::WhatsApp));
        state.toggle(SidebarSite::WhatsApp);
        assert!(!state.enabled);
    }
}
