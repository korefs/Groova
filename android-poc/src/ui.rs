use std::sync::Arc;

use crate::covers::Covers;
use crate::player::State;
use crate::resolve::ResolveError;
use crate::{App, Catalog, Import, Item, Kind, Library, Request, Tab, Visitor, egui, visitor};
use egui::{Align2, Color32, FontFamily, FontId, Rect, RichText, Sense, Ui, pos2, vec2};

const BG: Color32 = Color32::from_rgb(12, 10, 14);
const PANEL: Color32 = Color32::from_rgb(29, 25, 34);
const TEXT: Color32 = Color32::from_rgb(246, 243, 249);
const DIM: Color32 = Color32::from_rgb(179, 171, 190);
const ACCENT: Color32 = Color32::from_rgb(208, 171, 255);
const HEART: char = '\u{e0f2}';
const PLAY: char = '\u{e13c}';
const SEARCH: char = '\u{e151}';
const CLOSE: char = '\u{e1b2}';
const QUEUE: char = '\u{e2e0}';

pub fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("icons".into(), Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/lucide.ttf"))));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    fonts.font_data.insert("Inter".into(), Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/Inter-Medium.ttf"))));
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "Inter".into());
    ctx.set_fonts(fonts);
    ctx.global_style_mut(|s| {
        s.visuals = egui::Visuals::dark();
        s.visuals.panel_fill = BG;
        s.visuals.override_text_color = Some(TEXT);
        s.visuals.selection.bg_fill = ACCENT;
        s.visuals.widgets.inactive.weak_bg_fill = PANEL;
        s.spacing.interact_size.y = 42.;
        s.spacing.button_padding = vec2(12., 8.);
        s.spacing.item_spacing = vec2(6., 6.);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.));
    });
}

fn symbol(ui: &Ui, at: egui::Pos2, icon: char, size: f32, color: Color32) {
    ui.painter().text(at, Align2::CENTER_CENTER, icon, FontId::new(size, FontFamily::Name("icons".into())), color);
}

fn icon(ui: &mut Ui, glyph: char, color: Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(42., 44.), Sense::click());
    symbol(ui, rect.center(), glyph, 21., color);
    response.clicked()
}

fn pill(ui: &mut Ui, text: String, active: bool) -> bool {
    let label = RichText::new(text).color(if active { BG } else { TEXT });
    ui.add(egui::Button::new(label).fill(if active { ACCENT } else { PANEL }).corner_radius(22)).clicked()
}

fn line(ui: &Ui, at: egui::Pos2, width: f32, text: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), FontId::proportional(size), color, width.max(10.));
    job.wrap.max_rows = 1;
    job.wrap.overflow_character = Some('…');
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(at, galley, color);
}

fn heading(ui: &mut Ui, label: &str) {
    ui.add_space(6.);
    ui.add(egui::Label::new(RichText::new(label).size(20.).strong()).truncate());
}

fn time(ms: u32) -> String { format!("{}:{:02}", ms / 60000, ms / 1000 % 60) }

struct Rows<'a> {
    api: &'a Visitor,
    covers: &'a mut Covers,
    library: &'a Library,
    current: Option<&'a str>,
}

enum Action {
    Open(Item),
    Play(Vec<Item>, usize, Option<(Request, String)>),
    Jump(usize),
    Save(Item),
    Enqueue(Item),
    More,
}

impl Rows<'_> {
    fn cover(&mut self, ui: &Ui, rect: Rect, item: &Item) {
        let fallback;
        let url = if let Some(url) = item.cover.as_deref() { Some(url) }
            else if item.kind == Kind::Song && crate::resolve::valid_video_id(&item.id) {
                fallback = format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", item.id);
                Some(fallback.as_str())
            } else { None };
        if let Some(texture) = url.and_then(|url| self.covers.get(ui.ctx(), &self.api.http, url)) {
            egui::Image::new((texture, rect.size())).corner_radius(8).paint_at(ui, rect);
        } else {
            ui.painter().rect_filled(rect, 8, PANEL);
            symbol(ui, rect.center(), '\u{e122}', 21., DIM);
        }
    }

    fn label(&mut self, ui: &Ui, rect: Rect, item: &Item, active: bool) {
        let center = rect.center().y;
        self.cover(ui, Rect::from_min_size(pos2(rect.left(), center - 23.), vec2(46., 46.)), item);
        let left = rect.left() + 56.;
        let width = rect.width() - 59.;
        line(ui, pos2(left, center - if item.subtitle.is_empty() { 10. } else { 20. }), width, &item.title, 15., if active { ACCENT } else { TEXT });
        line(ui, pos2(left, center + 2.), width, &item.subtitle, 12.5, DIM);
    }

    fn row(&mut self, ui: &mut Ui, item: &Item, active: bool, queue: bool, selected: impl FnOnce() -> Action) -> Option<Action> {
        let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::hover());
        if !ui.is_rect_visible(rect) { return None; }
        let mut end = rect.right();
        let mut button = |name, glyph, color| {
            end -= 44.;
            let at = Rect::from_min_size(pos2(end, rect.top()), vec2(44., rect.height()));
            symbol(ui, at.center(), glyph, 20., color);
            ui.interact(at, row.id.with(name), Sense::click()).clicked()
        };
        if button("save", HEART, if self.library.saved(item) { ACCENT } else { DIM }) {
            return Some(Action::Save(item.clone()));
        }
        if !queue && item.kind == Kind::Song && button("enqueue", '\u{e23f}', DIM) {
            return Some(Action::Enqueue(item.clone()));
        }
        let main = Rect::from_min_max(rect.min, pos2(end, rect.bottom()));
        self.label(ui, main, item, active);
        if ui.interact(main, row.id.with("open"), Sense::click()).clicked() {
            return Some(if item.kind == Kind::Song { selected() } else { Action::Open(item.clone()) });
        }
        None
    }

    fn shelf(&mut self, ui: &mut Ui, items: &[Item], index: usize) -> Option<Action> {
        let mut action = None;
        egui::ScrollArea::horizontal().id_salt(("shelf", index)).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, item) in items.iter().enumerate() {
                    let (tile, response) = ui.allocate_exact_size(vec2(132., 181.), Sense::click());
                    if !ui.is_rect_visible(tile) { continue; }
                    self.cover(ui, Rect::from_min_size(tile.min, vec2(132., 132.)), item);
                    line(ui, tile.min + vec2(0., 138.), 130., &item.title, 14., TEXT);
                    line(ui, tile.min + vec2(0., 158.), 130., &item.subtitle, 12., DIM);
                    if response.clicked() {
                        action = Some(if item.kind == Kind::Song { Action::Play(items.to_vec(), i, None) } else { Action::Open(item.clone()) });
                    }
                }
            });
        });
        action
    }

    fn catalog(&mut self, ui: &mut Ui, catalog: &Catalog) -> Option<Action> {
        let home = matches!(catalog.request, Some(Request::Home));
        let mut action = None;
        for (index, section) in catalog.sections.iter().enumerate() {
            if !section.title.is_empty() { heading(ui, &section.title); }
            let items = &section.items;
            if home {
                action = self.shelf(ui, items, index).or(action);
            } else {
                // Skip off-screen rows as a block even for large desktop imports.
                let height = 56. + ui.spacing().item_spacing.y;
                let y = ui.cursor().top();
                let first = (((ui.clip_rect().top() - y) / height).floor() as usize).min(items.len());
                let last = (((ui.clip_rect().bottom() - y) / height).ceil() as usize).clamp(first, items.len());
                ui.add_space(height * first as f32);
                for (offset, item) in items[first..last].iter().enumerate() {
                    let i = first + offset;
                    let active = self.current == Some(&item.id);
                    let click = ui.push_id((index, i), |ui| self.row(ui, item, active, false, || {
                        Action::Play(items.clone(), i, catalog.request.clone().zip(catalog.next.clone()))
                    })).inner;
                    if click.is_some() { action = click; }
                }
                ui.add_space(height * (items.len() - last) as f32);
            }
        }
        action
    }
}

impl App {
    fn rows(&mut self) -> Rows<'_> {
        Rows { api: &self.api, covers: &mut self.covers, library: &self.library, current: self.player.current().map(|t| t.id.as_str()) }
    }

    fn handle(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Open(item) => self.open(item, ctx),
            Action::Play(items, start, more) => {
                self.player.replace(&items, start, more);
                self.player.play(self.player.index, &self.api, &*self.platform, ctx);
            }
            Action::Jump(index) => self.player.play(index, &self.api, &*self.platform, ctx),
            Action::Save(item) => {
                if self.library.toggle(item).is_err() { self.notify(tr!("mobile-save-failed", self)); }
            }
            Action::Enqueue(item) => {
                self.player.tracks.push(item);
                self.notify(tr!("mobile-queued", self));
            }
            Action::More => {
                let catalog = if let Some(collection) = &mut self.collection { &mut collection.catalog }
                    else if self.tab == Tab::Search { &mut self.results } else { &mut self.home };
                catalog.fetch(&self.api, ctx);
            }
        }
        ctx.request_repaint();
    }

    fn navigation(&mut self, ui: &mut Ui) {
        let (bar, response) = ui.allocate_exact_size(vec2(ui.available_width(), 61.), Sense::hover());
        let tabs = [
            (Tab::Home, '\u{e0f5}', tr!("settings-home", self)),
            (Tab::Search, SEARCH, tr!("settings-search", self)),
            (Tab::Library, '\u{e100}', tr!("nav-library", self)),
            (Tab::Queue, QUEUE, tr!("ui-queue", self)),
        ];
        let width = bar.width() / tabs.len() as f32;
        for (index, (tab, glyph, label)) in tabs.into_iter().enumerate() {
            let rect = Rect::from_min_size(bar.min + vec2(index as f32 * width, 0.), vec2(width, bar.height()));
            let tint = if tab == self.tab { ACCENT } else { DIM };
            symbol(ui, rect.center() - vec2(0., 9.), glyph, 21., tint);
            ui.painter().text(rect.center() + vec2(0., 14.), Align2::CENTER_CENTER, label, FontId::proportional(12.), tint);
            if ui.interact(rect, response.id.with(tab), Sense::click()).clicked() { self.navigate(tab); }
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        let Some(track) = self.player.current().cloned() else { return };
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let (rect, response) = ui.allocate_exact_size(vec2((ui.available_width() - 144.).max(60.), 52.), Sense::click());
            self.rows().label(ui, rect, &track, false);
            if response.clicked() { self.navigate(Tab::Queue); }
            let index = self.player.index;
            if icon(ui, '\u{e15f}', if index > 0 { TEXT } else { DIM }) {
                self.player.play(index.saturating_sub(1), &self.api, &*self.platform, &ctx);
            }
            let glyph = match self.player.state { State::Playing => '\u{e12e}', State::Loading => CLOSE, _ => PLAY };
            if icon(ui, glyph, ACCENT) { self.player.toggle(&self.api, &*self.platform, &ctx); }
            let next = self.player.can_advance();
            if icon(ui, '\u{e160}', if next { TEXT } else { DIM }) && next { self.player.next(&self.api, &*self.platform, &ctx); }
        });
        if let State::Failed(error) = self.player.state {
            let msg = match error {
                ResolveError::Login => tr!("mobile-sign-in-required", self),
                ResolveError::Guest => tr!("mobile-visitor-error", self),
                _ => tr!("mobile-audio-failed", self),
            };
            ui.label(msg);
            if ui.link(tr!("mobile-open", self)).clicked() { let _ = (self.platform)("open", &track.id, ""); }
        } else if self.player.state == State::Loading {
            ui.horizontal(|ui| { ui.spinner(); ui.label(tr!("ui-loading", self)); });
        } else if self.player.duration > 0 {
            let duration = self.player.duration;
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::click_and_drag());
            let left = rect.left() + 50.;
            let width = (rect.width() - 100.).max(1.);
            let mut position = self.player.position.min(duration);
            if let Some(pointer) = response.interact_pointer_pos() {
                position = (((pointer.x - left) / width).clamp(0., 1.) * duration as f32) as u32;
                if response.clicked() || response.drag_stopped() { let _ = (self.platform)("seek", &position.to_string(), ""); }
            }
            let y = rect.center().y;
            let thumb = left + width * position as f32 / duration as f32;
            ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, time(position), FontId::proportional(12.), DIM);
            ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, time(duration), FontId::proportional(12.), DIM);
            ui.painter().line_segment([pos2(left, y), pos2(left + width, y)], (3., DIM));
            ui.painter().line_segment([pos2(left, y), pos2(thumb, y)], (3., ACCENT));
            ui.painter().circle_filled(pos2(thumb, y), 6., ACCENT);
        }
    }

    fn search_header(&mut self, ui: &mut Ui) {
        let hint = tr!("mobile-search", self);
        #[cfg(target_os = "android")]
        {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
            ui.painter().rect_filled(rect, 24, PANEL);
            symbol(ui, rect.left_center() + vec2(23., 0.), SEARCH, 20., ACCENT);
            let value = if self.query.is_empty() { &hint } else { &self.query };
            line(ui, rect.min + vec2(44., 14.), rect.width() - 56., value, 14., TEXT);
            if response.clicked() && !self.editing {
                self.editing = (self.platform)("search", &self.query, &hint).is_ok();
                ui.ctx().request_repaint();
            }
        }
        #[cfg(not(target_os = "android"))]
        ui.horizontal(|ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(ui.available_width() - 60.).hint_text(hint));
            if icon(ui, SEARCH, ACCENT) || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) { self.search(ui.ctx()); }
        });
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [(Kind::Song, tr!("nav-songs", self)), (Kind::Playlist, tr!("nav-playlists", self)), (Kind::Album, tr!("nav-albums", self))] {
                if pill(ui, label, self.kind == kind) && self.kind != kind {
                    self.kind = kind;
                    self.search(ui.ctx());
                }
            }
        });
    }

    fn catalog(&mut self, ui: &mut Ui) -> Option<Action> {
        let catalog = if let Some(collection) = &self.collection { &collection.catalog }
            else if self.tab == Tab::Search { &self.results } else { &self.home };
        let mut action = None;
        if let Some(collection) = &self.collection {
            let item = &collection.item;
            ui.horizontal(|ui| {
                if let Some(section) = catalog.sections.first() && let Some(start) = section.items.iter().position(|i| i.kind == Kind::Song)
                    && pill(ui, tr!("ui-play-all", self), true) {
                    action = Some(Action::Play(section.items.clone(), start, catalog.request.clone().zip(catalog.next.clone())));
                }
                if catalog.request.is_some() && !catalog.sections.is_empty() && icon(ui, HEART, if self.library.saved(item) { ACCENT } else { DIM }) {
                    action = Some(Action::Save(item.clone()));
                }
            });
        }
        let mut rows = Rows { api: &self.api, covers: &mut self.covers, library: &self.library, current: self.player.current().map(|t| t.id.as_str()) };
        action = rows.catalog(ui, catalog).or(action);
        if catalog.pending.is_some() {
            ui.horizontal(|ui| { ui.spinner(); ui.label(tr!("ui-loading", self)); });
        } else if let Some(error) = catalog.error {
            ui.label(if error == visitor::Error::Bootstrap { tr!("mobile-visitor-error", self) } else { tr!("nav-load-failed", self) });
            if pill(ui, tr!("ui-try-again", self), true) { action = Some(Action::More); }
        } else if catalog.next.is_some() {
            if pill(ui, tr!("mobile-more", self), false) { action = Some(Action::More); }
        } else if catalog.sections.is_empty() && catalog.request.is_some() {
            ui.label(tr!("nav-no-results", self));
        }
        action
    }

    fn library(&mut self, ui: &mut Ui) -> Option<Action> {
        if let Some(import) = &self.import {
            ui.label(tr!("mobile-pair", self));
            ui.add_space(12.);
            ui.label(RichText::new(tr!("phone-code", self)).color(DIM));
            ui.label(RichText::new(&import.code).monospace().size(32.).color(ACCENT));
            ui.label(tr!("mobile-expiry", self));
            ui.add_space(12.);
            ui.label(RichText::new(tr!("mobile-manual", self)).color(DIM));
            heading(ui, &import.ip.to_string());
            if pill(ui, tr!("ui-cancel", self), false) { self.stop_import(); }
            return None;
        }
        ui.label(RichText::new(tr!("mobile-library-help", self)).color(DIM));
        if pill(ui, tr!("mobile-import", self), true) {
            match Import::start(ui.ctx().clone()) {
                Ok(import) => {
                    let _ = (self.platform)("advertise", &crate::phone_link::PORT.to_string(), "");
                    self.import = Some(import);
                    self.remove = None;
                }
                Err(_) => self.notify(tr!("mobile-import-failed", self)),
            }
        }
        if !self.library.lists().is_empty() { heading(ui, &tr!("mobile-pc", self)); }
        for index in 0..self.library.lists().len() {
            let list = &self.library.lists()[index];
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::hover());
            let close = Rect::from_min_size(rect.right_top() - vec2(44., 0.), vec2(44., 50.));
            symbol(ui, rect.left_center() + vec2(16., 0.), QUEUE, 21., ACCENT);
            line(ui, rect.min + vec2(38., 14.), rect.width() - 88., &list.name, 16., TEXT);
            symbol(ui, close.center(), CLOSE, 18., DIM);
            if ui.interact(close, response.id.with("remove"), Sense::click()).clicked() { self.remove = Some(index); }
            if ui.interact(Rect::from_min_max(rect.min, close.left_bottom()), response.id.with("open"), Sense::click()).clicked() {
                self.remove = None;
                self.open_import(index);
                return None;
            }
            if self.remove == Some(index) {
                let mut delete = false;
                ui.horizontal(|ui| {
                    delete = pill(ui, tr!("ui-delete", self), true);
                    if pill(ui, tr!("ui-cancel", self), false) { self.remove = None; }
                });
                if delete {
                    if self.library.remove(index).is_err() { self.notify(tr!("mobile-save-failed", self)); }
                    self.remove = None;
                    break;
                }
            }
        }
        heading(ui, &tr!("mobile-library", self));
        let sections: Vec<_> = [(Kind::Playlist, tr!("nav-playlists", self)), (Kind::Album, tr!("nav-albums", self)), (Kind::Song, tr!("mobile-favorites", self))]
            .into_iter().map(|(kind, title)| self.library.section(kind, title)).filter(|s| !s.items.is_empty()).collect();
        if sections.is_empty() { ui.label(tr!("nav-empty", self)); }
        self.rows().catalog(ui, &Catalog { sections, ..Default::default() })
    }

    fn queue(&mut self, ui: &mut Ui) -> Option<Action> {
        if self.player.tracks.is_empty() { ui.label(tr!("ui-empty-queue", self)); return None; }
        let mut action = None;
        let mut rows = Rows { api: &self.api, covers: &mut self.covers, library: &self.library, current: None };
        egui::ScrollArea::vertical().id_salt("queue").show_rows(ui, 56., self.player.tracks.len(), |ui, range| {
            for i in range {
                if let Some(click) = rows.row(ui, &self.player.tracks[i], i == self.player.index, true, || Action::Jump(i)) { action = Some(click); }
            }
        });
        action
    }

    fn safe_area(&self, ctx: &egui::Context) -> egui::Margin {
        let Ok(Some(px)) = (self.platform)("insets", "", "") else { return egui::Margin::default() };
        let scale = ctx.pixels_per_point();
        let mut edges = px.split(':').map(|v| (v.parse::<f32>().unwrap_or_default() / scale).ceil() as i8);
        egui::Margin {
            left: edges.next().unwrap_or_default(), top: edges.next().unwrap_or_default(),
            right: edges.next().unwrap_or_default(), bottom: edges.next().unwrap_or_default(),
        }
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let safe = self.safe_area(ui.ctx());
        let controls = egui::Margin { top: 0, ..safe } + egui::Margin::symmetric(12, 4);
        let content = egui::Margin { bottom: 0, ..safe } + 14;
        egui::Panel::bottom("controls").resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(controls))
            .show(ui, |ui| {
                if let Some((notice, _)) = &self.notice { ui.label(RichText::new(notice).color(ACCENT)); }
                self.controls(ui);
                self.navigation(ui);
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(content)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if (self.collection.is_some() || self.import.is_some()) && icon(ui, '\u{e06e}', TEXT) { self.navigate(self.tab); }
                let title = if let Some(c) = &self.collection { c.item.title.clone() }
                    else if self.import.is_some() { tr!("mobile-import", self) }
                    else { match self.tab {
                        Tab::Home => "Groova".to_owned(), Tab::Search => tr!("settings-search", self),
                        Tab::Library => tr!("nav-library", self), Tab::Queue => tr!("ui-queue", self),
                    }};
                ui.add(egui::Label::new(RichText::new(title).size(25.).strong()).truncate());
                if self.tab == Tab::Home && self.collection.is_none() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(tr!("mobile-guest", self)).color(ACCENT));
                    });
                }
            });
            if self.tab == Tab::Search && self.collection.is_none() { self.search_header(ui); }
            let action = if self.tab == Tab::Queue {
                self.queue(ui)
            } else {
                let key = (self.tab, self.collection.as_ref().map(|c| &c.item.id), &self.query, self.kind as u8, self.import.is_some());
                egui::ScrollArea::vertical().id_salt(key).auto_shrink(false).show(ui, |ui| {
                    if self.tab == Tab::Library && self.collection.is_none() { self.library(ui) } else { self.catalog(ui) }
                }).inner
            };
            if let Some(action) = action { self.handle(action, ui.ctx()); }
        });
    }
}
