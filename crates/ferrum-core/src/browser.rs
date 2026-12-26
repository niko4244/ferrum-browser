//! Tabs, session history, bookmarks and profile persistence. This is UI-neutral
//! so both the native GUI and the headless CLI use the same state machine.

use crate::engine::{Engine, Page};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_SESSION_HISTORY: usize = 200;
const MAX_GLOBAL_HISTORY: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub visited_at: u64,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: usize,
    pub title: String,
    pub url: String,
    pub page: Option<Page>,
    pub back_stack: Vec<String>,
    pub forward_stack: Vec<String>,
}

impl Tab {
    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }
}

pub struct Browser {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    engine: Engine,
    next_tab_id: usize,
}

impl Browser {
    /// Create a browser with one New Tab tab open.
    pub fn new(engine: Engine) -> Self {
        let mut browser = Self {
            tabs: Vec::new(),
            active: 0,
            bookmarks: Vec::new(),
            history: Vec::new(),
            engine,
            next_tab_id: 1,
        };
        browser.new_tab(Some("ferrum://newtab"));
        browser
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len().saturating_sub(1))]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        let index = self.active.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[index]
    }

    /// Open a new tab, make it active and load `url` (default: New Tab).
    pub fn new_tab(&mut self, url: Option<&str>) -> usize {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let target = url.unwrap_or("ferrum://newtab").to_string();
        self.tabs.push(Tab {
            id,
            title: "New Tab".to_string(),
            url: "ferrum://newtab".to_string(),
            page: None,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
        });
        let index = self.tabs.len() - 1;
        self.active = index;
        if target != "ferrum://newtab" {
            let normalized = self.engine.normalize_input(&target);
            self.load_tab(index, &normalized, true);
        } else {
            self.load_tab(index, "ferrum://newtab", false);
        }
        index
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.new_tab(Some("ferrum://newtab"));
            return;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
    }

    pub fn activate(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        let stale = self.tabs[index]
            .page
            .as_ref()
            .map(|page| page.width != self.engine.width())
            .unwrap_or(true);
        if stale && self.tabs[index].url != "ferrum://newtab" {
            let url = self.tabs[index].url.clone();
            self.load_tab(index, &url, false);
        } else if self.tabs[index].page.is_none() {
            self.load_tab(index, "ferrum://newtab", false);
        }
    }

    /// Navigate the active tab. Keeps the forward stack only when reloading
    /// the same URL.
    pub fn navigate_active(&mut self, input: &str) {
        let index = self.active;
        let target = self.engine.normalize_input(input);
        let current = self.tabs[index].url.clone();
        let same_url = target == current && self.tabs[index].page.is_some();
        if !same_url {
            if !current.is_empty() {
                self.tabs[index].back_stack.push(current);
                if self.tabs[index].back_stack.len() > MAX_SESSION_HISTORY {
                    self.tabs[index].back_stack.remove(0);
                }
            }
            self.tabs[index].forward_stack.clear();
        }
        self.load_tab(index, &target, true);
    }

    pub fn open_in_new_tab(&mut self, input: &str) -> usize {
        let target = self.engine.normalize_input(input);
        self.new_tab(Some(&target))
    }

    pub fn back(&mut self) -> bool {
        let index = self.active;
        let Some(previous) = self.tabs[index].back_stack.pop() else {
            return false;
        };
        let current = self.tabs[index].url.clone();
        self.tabs[index].forward_stack.push(current);
        self.load_tab(index, &previous, true);
        true
    }

    pub fn forward(&mut self) -> bool {
        let index = self.active;
        let Some(next) = self.tabs[index].forward_stack.pop() else {
            return false;
        };
        let current = self.tabs[index].url.clone();
        self.tabs[index].back_stack.push(current);
        self.load_tab(index, &next, true);
        true
    }

    pub fn reload(&mut self) {
        let index = self.active;
        let url = self.tabs[index].url.clone();
        self.load_tab(index, &url, false);
    }

    /// Update the engine width and reflow the active tab.
    pub fn resize(&mut self, width: u32) {
        let width = width.clamp(320, 3840);
        if width == self.engine.width() {
            return;
        }
        self.engine.set_viewport_width(width);
        let index = self.active;
        let url = self.tabs[index].url.clone();
        self.load_tab(index, &url, false);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|bookmark| bookmark.url == url)
    }

    /// Add or remove the active page from bookmarks. Returns the new state.
    pub fn toggle_bookmark(&mut self) -> bool {
        let tab = self.active_tab();
        let url = tab.url.clone();
        let title = tab.title.clone();
        if let Some(position) = self.bookmarks.iter().position(|bookmark| bookmark.url == url) {
            self.bookmarks.remove(position);
            false
        } else {
            self.bookmarks.push(Bookmark { title, url });
            true
        }
    }

    pub fn remove_bookmark(&mut self, index: usize) {
        if index < self.bookmarks.len() {
            self.bookmarks.remove(index);
        }
    }

    fn load_tab(&mut self, index: usize, url: &str, record_history: bool) {
        let page = self.engine.navigate(url);
        let title = page.title.clone();
        let final_url = page.final_url.clone();
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = title.clone();
            tab.url = final_url.clone();
            tab.page = Some(page);
        }
        if record_history && final_url != "ferrum://newtab" {
            self.history.push(HistoryEntry {
                title,
                url: final_url,
                visited_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0),
            });
            if self.history.len() > MAX_GLOBAL_HISTORY {
                self.history.remove(0);
            }
        }
    }

    /// Save bookmarks and history as JSON.
    pub fn save_profile(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let state = Profile {
            bookmarks: self.bookmarks.clone(),
            history: self.history.clone(),
        };
        let json = serde_json::to_string_pretty(&state).map_err(std::io::Error::other)?;
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, json)
    }

    /// Load bookmarks and history from JSON, ignoring a missing or bad file.
    pub fn load_profile(&mut self, path: impl AsRef<Path>) {
        let Ok(contents) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(profile) = serde_json::from_str::<Profile>(&contents) else {
            return;
        };
        self.bookmarks = profile.bookmarks;
        self.history = profile.history;
    }
}

#[derive(Serialize, Deserialize)]
struct Profile {
    bookmarks: Vec<Bookmark>,
    history: Vec<HistoryEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;
    use std::path::PathBuf;

    fn offline_browser() -> Browser {
        let engine = Engine::new(EngineConfig {
            font_dir: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")),
            enable_js: false,
            width: 640,
            min_height: 320,
            ..EngineConfig::default()
        })
        .unwrap();
        Browser::new(engine)
    }

    #[test]
    fn tab_history_and_bookmarks_work() {
        let mut browser = offline_browser();
        assert_eq!(browser.tabs.len(), 1);
        assert_eq!(browser.active_tab().url, "ferrum://newtab");

        browser.navigate_active("about:blank");
        assert_eq!(browser.active_tab().url, "about:blank");
        assert!(browser.active_tab().can_go_back());

        browser.navigate_active("ferrum://newtab");
        assert_eq!(browser.active_tab().url, "ferrum://newtab");
        assert!(browser.back());
        assert_eq!(browser.active_tab().url, "about:blank");
        assert!(browser.forward());
        assert_eq!(browser.active_tab().url, "ferrum://newtab");

        assert!(browser.toggle_bookmark());
        assert_eq!(browser.bookmarks.len(), 1);
        assert!(browser.is_bookmarked("ferrum://newtab"));
        assert!(!browser.toggle_bookmark());
        assert!(browser.bookmarks.is_empty());

        browser.new_tab(Some("about:blank"));
        assert_eq!(browser.tabs.len(), 2);
        browser.close_tab(1);
        assert_eq!(browser.tabs.len(), 1);
    }
}
