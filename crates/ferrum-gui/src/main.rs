//! Ferrum's native desktop shell.
//!
//! The window chrome (tabs, toolbar, bookmarks, status bar) is egui. The page
//! itself is fetched, styled, scripted, laid out and rasterized by ferrum-core;
//! this crate only uploads the finished RGBA buffer as a texture and maps
//! pointer clicks onto the engine's link regions.

use eframe::egui::{self, Color32, RichText, TextStyle};
use ferrum_core::{Browser, Engine, EngineConfig};
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 900.0])
            .with_min_inner_size([760.0, 520.0])
            .with_title("Ferrum"),
        ..Default::default()
    };
    eframe::run_native(
        "Ferrum",
        options,
        Box::new(|cc| Ok(Box::new(FerrumApp::new(cc)))),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TextureKey {
    tab_id: usize,
    url: String,
    width: u32,
    height: u32,
    generation: u64,
}

#[derive(Debug)]
enum Action {
    Activate(usize),
    CloseTab(usize),
    NewTab,
    Navigate(String),
    Back,
    Forward,
    Reload,
    ToggleBookmark,
    RemoveBookmark(usize),
    Resize(u32),
}

struct FerrumApp {
    browser: Browser,
    address: String,
    texture: Option<egui::TextureHandle>,
    texture_key: Option<TextureKey>,
    /// Bumped whenever navigation or tab state changes, so identical URLs
    /// reloaded in the same tab still get a fresh texture.
    generation: u64,
    /// Last page width the engine was asked to lay out at.
    last_viewport_width: u32,
    focus_address: bool,
    select_all_next: bool,
    profile_path: PathBuf,
    status_message: String,
}

impl FerrumApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let mut config = EngineConfig::default();
        config.width = 1280;
        config.min_height = 900;
        config.max_height = 14_000;

        let engine = match Engine::new(config) {
            Ok(engine) => engine,
            Err(error) => {
                eprintln!("Ferrum could not start: {error}");
                std::process::exit(1);
            }
        };

        let profile_path = profile_path();
        let mut browser = Browser::new(engine);
        browser.load_profile(&profile_path);
        let address = browser.active_tab().url.clone();
        let last_viewport_width = browser.engine().width();

        Self {
            browser,
            address,
            texture: None,
            texture_key: None,
            generation: 0,
            last_viewport_width,
            focus_address: false,
            select_all_next: false,
            profile_path,
            status_message: String::new(),
        }
    }

    fn sync_address(&mut self) {
        self.address = self.browser.active_tab().url.clone();
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.texture = None;
        self.texture_key = None;
    }

    fn save_profile(&mut self) {
        if let Err(error) = self.browser.save_profile(&self.profile_path) {
            self.status_message = format!("Could not save profile: {error}");
        }
    }

    fn apply_actions(&mut self, actions: &mut Vec<Action>, ctx: &egui::Context) {
        if actions.is_empty() {
            return;
        }
        for action in actions.drain(..) {
            match action {
                Action::Activate(index) => {
                    self.browser.activate(index);
                    self.sync_address();
                    self.bump();
                    self.status_message.clear();
                }
                Action::CloseTab(index) => {
                    self.browser.close_tab(index);
                    self.sync_address();
                    self.bump();
                    self.status_message.clear();
                }
                Action::NewTab => {
                    self.browser.new_tab(None);
                    self.sync_address();
                    self.bump();
                    self.focus_address = true;
                    self.select_all_next = true;
                    self.status_message.clear();
                }
                Action::Navigate(input) => {
                    self.browser.navigate_active(&input);
                    self.sync_address();
                    self.bump();
                    self.status_message.clear();
                }
                Action::Back => {
                    if self.browser.back() {
                        self.sync_address();
                        self.bump();
                        self.status_message.clear();
                    }
                }
                Action::Forward => {
                    if self.browser.forward() {
                        self.sync_address();
                        self.bump();
                        self.status_message.clear();
                    }
                }
                Action::Reload => {
                    self.browser.reload();
                    self.sync_address();
                    self.bump();
                    self.status_message.clear();
                }
                Action::ToggleBookmark => {
                    let saved = self.browser.toggle_bookmark();
                    self.status_message = if saved {
                        "Bookmark saved.".to_string()
                    } else {
                        "Bookmark removed.".to_string()
                    };
                    self.save_profile();
                }
                Action::RemoveBookmark(index) => {
                    self.browser.remove_bookmark(index);
                    self.status_message = "Bookmark removed.".to_string();
                    self.save_profile();
                }
                Action::Resize(width) => {
                    self.browser.resize(width);
                    self.last_viewport_width = width;
                    self.sync_address();
                    self.bump();
                }
            }
        }
        ctx.request_repaint();
    }

    fn top_chrome(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::TopBottomPanel::top("ferrum_chrome")
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(32, 34, 39))
                    .inner_margin(egui::Margin::symmetric(8, 5)),
            )
            .show(ctx, |ui| {
                // Tab strip.
                egui::ScrollArea::horizontal()
                    .id_salt("ferrum_tab_strip")
                    .max_height(30.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let active = self.browser.active;
                            let tabs: Vec<(usize, String)> = self
                                .browser
                                .tabs
                                .iter()
                                .enumerate()
                                .map(|(index, tab)| {
                                    let title = if tab.title.trim().is_empty() {
                                        "New Tab".to_string()
                                    } else {
                                        tab.title.clone()
                                    };
                                    (index, truncate(&title, 26))
                                })
                                .collect();
                            for (index, title) in tabs {
                                let selected = index == active;
                                if ui
                                    .selectable_label(selected, title)
                                    .on_hover_text("Switch tab")
                                    .clicked()
                                {
                                    actions.push(Action::Activate(index));
                                }
                                if ui
                                    .small_button("x")
                                    .on_hover_text("Close tab")
                                    .clicked()
                                {
                                    actions.push(Action::CloseTab(index));
                                }
                                ui.add_space(2.0);
                            }
                            if ui.button("+").on_hover_text("New tab").clicked() {
                                actions.push(Action::NewTab);
                            }
                        });
                    });

                ui.separator();

                // Navigation toolbar.
                ui.horizontal(|ui| {
                    let tab = self.browser.active_tab();
                    if ui
                        .add_enabled(tab.can_go_back(), egui::Button::new("Back"))
                        .on_hover_text("Go back")
                        .clicked()
                    {
                        actions.push(Action::Back);
                    }
                    if ui
                        .add_enabled(tab.can_go_forward(), egui::Button::new("Forward"))
                        .on_hover_text("Go forward")
                        .clicked()
                    {
                        actions.push(Action::Forward);
                    }
                    if ui
                        .button("Reload")
                        .on_hover_text("Reload this page")
                        .clicked()
                    {
                        actions.push(Action::Reload);
                    }

                    let address_id = egui::Id::new("ferrum_address");
                    if self.focus_address {
                        ui.memory_mut(|memory| memory.request_focus(address_id));
                        self.focus_address = false;
                        self.select_all_next = true;
                    }

                    let mut output = egui::TextEdit::singleline(&mut self.address)
                        .id(address_id)
                        .hint_text("Search or enter a web address")
                        .desired_width(f32::INFINITY)
                        .font(TextStyle::Monospace)
                        .show(ui);

                    if output.response.gained_focus() {
                        self.select_all_next = true;
                    }
                    if output.response.has_focus() && self.select_all_next {
                        use egui::text::{CCursor, CCursorRange};
                        let len = self.address.chars().count();
                        output.state.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(0),
                            CCursor::new(len),
                        )));
                        output.state.store(ui.ctx(), output.response.id);
                        self.select_all_next = false;
                    }

                    let pressed_enter = output.response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if pressed_enter {
                        actions.push(Action::Navigate(self.address.clone()));
                    }
                    if ui.button("Go").on_hover_text("Open this address").clicked() {
                        actions.push(Action::Navigate(self.address.clone()));
                    }

                    let bookmarked = self.browser.is_bookmarked(&self.browser.active_tab().url);
                    let label = if bookmarked { "Saved" } else { "Bookmark" };
                    if ui
                        .button(label)
                        .on_hover_text(if bookmarked {
                            "Remove this page from bookmarks"
                        } else {
                            "Save this page as a bookmark"
                        })
                        .clicked()
                    {
                        actions.push(Action::ToggleBookmark);
                    }
                });

                ui.separator();

                // Bookmarks bar.
                let bookmarks: Vec<(usize, String, String)> = self
                    .browser
                    .bookmarks
                    .iter()
                    .enumerate()
                    .map(|(index, bookmark)| {
                        (
                            index,
                            if bookmark.title.trim().is_empty() {
                                bookmark.url.clone()
                            } else {
                                bookmark.title.clone()
                            },
                            bookmark.url.clone(),
                        )
                    })
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Bookmarks")
                            .small()
                            .color(Color32::from_rgb(150, 158, 170)),
                    );
                    if bookmarks.is_empty() {
                        ui.label(
                            RichText::new("No bookmarks yet. Use Bookmark to save this page.")
                                .small()
                                .color(Color32::from_rgb(130, 138, 150)),
                        );
                    }
                    for (index, title, url) in bookmarks {
                        let label = truncate(&title, 28);
                        if ui
                            .small_button(label)
                            .on_hover_text(&url)
                            .clicked()
                        {
                            actions.push(Action::Navigate(url));
                        }
                        if ui
                            .small_button("x")
                            .on_hover_text("Remove bookmark")
                            .clicked()
                        {
                            actions.push(Action::RemoveBookmark(index));
                        }
                        ui.add_space(4.0);
                    }
                });
            });
    }

    fn page_viewport(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(23, 24, 27))
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ctx, |ui| {
                let available_width = ui.available_width();
                if self.last_viewport_width > 0 && available_width > 320.0 {
                    let difference = (available_width - self.last_viewport_width as f32).abs();
                    if difference > 48.0 {
                        let target = (available_width.round() as u32).clamp(320, 3840);
                        if target.abs_diff(self.last_viewport_width) > 48 {
                            actions.push(Action::Resize(target));
                        }
                    }
                }

                // Upload a fresh page texture only when the page, tab, size or
                // generation changed. This keeps per-frame uploads at zero.
                let page_meta = {
                    let tab = self.browser.active_tab();
                    tab.page.as_ref().map(|page| {
                        (
                            tab.id,
                            page.url.clone(),
                            page.width,
                            page.height,
                            page.pixels.len(),
                        )
                    })
                };
                let mut drawable = false;
                if let Some((tab_id, url, width, height, bytes)) = page_meta {
                    let expected = width as usize * height as usize * 4;
                    if width > 0 && height > 0 && bytes == expected {
                        drawable = true;
                        let key = TextureKey {
                            tab_id,
                            url,
                            width,
                            height,
                            generation: self.generation,
                        };
                        if self.texture_key.as_ref() != Some(&key) || self.texture.is_none() {
                            if let Some(page) = self.browser.active_tab().page.as_ref() {
                                let image = egui::ColorImage::from_rgba_unmultiplied(
                                    [width as usize, height as usize],
                                    &page.pixels,
                                );
                                self.texture = Some(ui.ctx().load_texture(
                                    "ferrum_page",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ));
                                self.texture_key = Some(key);
                            }
                        }
                    } else {
                        self.texture = None;
                        self.texture_key = None;
                    }
                } else {
                    self.texture = None;
                    self.texture_key = None;
                }

                let Some(tab) = self.browser.tabs.get(self.browser.active) else {
                    ui.centered_and_justified(|ui| {
                        ui.label("No active tab.");
                    });
                    return;
                };
                let Some(page) = tab.page.as_ref() else {
                    ui.centered_and_justified(|ui| {
                        ui.label("No page loaded.");
                    });
                    return;
                };

                if !drawable {
                    ui.centered_and_justified(|ui| {
                        ui.label("This page has no drawable pixels.");
                    });
                    return;
                }
                let Some(texture_id) = self.texture.as_ref().map(|texture| texture.id()) else {
                    ui.centered_and_justified(|ui| {
                        ui.label("The page texture is not ready.");
                    });
                    return;
                };

                let page_size = egui::vec2(page.width as f32, page.height as f32);
                let mut clicked_href: Option<String> = None;

                egui::ScrollArea::both()
                    .id_salt("ferrum_page_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(8.0);
                        let side_margin = ((available_width - page_size.x) * 0.5).max(0.0);
                        ui.horizontal(|ui| {
                            ui.add_space(side_margin);
                            let response = ui.add(
                                egui::Image::new((texture_id, page_size))
                                    .sense(egui::Sense::click()),
                            );
                            if response.clicked() {
                                if let Some(pointer) = response.interact_pointer_pos() {
                                    let local = pointer - response.rect.min;
                                    if let Some(href) = page.link_at(local.x, local.y) {
                                        clicked_href = Some(href.to_string());
                                    }
                                }
                            }
                        });
                        ui.add_space(12.0);
                    });

                if let Some(href) = clicked_href {
                    actions.push(Action::Navigate(href));
                }
            });
    }

    fn status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("ferrum_status")
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(28, 30, 35))
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                let tab = self.browser.active_tab();
                let page = tab.page.as_ref();
                let dimensions = page
                    .map(|page| format!("{} x {} px", page.width, page.height))
                    .unwrap_or_else(|| "no page".to_string());
                let console = page
                    .and_then(|page| page.console.last())
                    .map(|line| truncate(line, 72));
                let muted = Color32::from_rgb(155, 163, 175);

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("URL: {}", truncate(&tab.url, 84)))
                            .small()
                            .color(muted),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("Title: {}", truncate(&tab.title, 44)))
                            .small()
                            .color(muted),
                    );
                    ui.separator();
                    ui.label(RichText::new(dimensions).small().color(muted));
                    if let Some(line) = console {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("Console: {line}"))
                                .small()
                                .color(Color32::from_rgb(200, 180, 120)),
                        );
                    }
                    if !self.status_message.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(&self.status_message)
                                .small()
                                .color(Color32::from_rgb(130, 200, 150)),
                        );
                    }
                });
            });
    }
}

impl eframe::App for FerrumApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::L)
        }) {
            self.focus_address = true;
            self.select_all_next = true;
        }
        if ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::R)
        }) {
            let mut actions = vec![Action::Reload];
            self.apply_actions(&mut actions, ctx);
        }

        let mut actions: Vec<Action> = Vec::new();
        self.top_chrome(ctx, &mut actions);
        self.apply_actions(&mut actions, ctx);

        self.page_viewport(ctx, &mut actions);
        self.apply_actions(&mut actions, ctx);

        self.status_bar(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.browser.save_profile(&self.profile_path);
    }
}

fn profile_path() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home).join(".ferrum").join("profile.json"),
        _ => PathBuf::from(".ferrum").join("profile.json"),
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut output: String = text.chars().take(keep).collect();
    output.push_str("...");
    output
}
