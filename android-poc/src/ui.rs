use std::sync::Arc;

use crate::covers::Covers;
use crate::library::Mode;
use crate::player::{Repeat, State};
use crate::resolve::ResolveError;
use crate::{App, Catalog, Document, Edit, Import, Item, Kind, Library, List, Request, Tab, Visitor, egui, list_file, visitor};
use egui::{Align2, Color32, FontFamily, FontId, Rect, RichText, Sense, Ui, pos2, vec2};

const BG: Color32 = Color32::from_rgb(12, 10, 14);
const PANEL: Color32 = Color32::from_rgb(29, 25, 34);
const TEXT: Color32 = Color32::from_rgb(246, 243, 249);
const DIM: Color32 = Color32::from_rgb(179, 171, 190);
const THEMES: [Color32; 4] = [
    Color32::from_rgb(208, 171, 255), Color32::from_rgb(131, 233, 193),
    Color32::from_rgb(255, 164, 146), Color32::from_rgb(134, 211, 255),
];

// UIKit supplies the safe rectangle and Metal layer origin in physical
// pixels. Translate touches and layout together, including after rotation.
#[cfg(any(target_os = "ios", test))]
pub(super) fn ios_viewport(input: &mut egui::RawInput, viewport: &str, scale: f32) {
    let mut values = viewport.split(':').map(|s| s.parse::<f32>().unwrap_or_default() / scale);
    let [x, y, width, height, left, top] = std::array::from_fn(|_| values.next().unwrap_or_default());
    if width <= 0. || height <= 0. { return; }
    let offset = vec2(left, top);
    input.screen_rect = Some(Rect::from_min_size(pos2(x, y) - offset, vec2(width, height)));
    input.safe_area_insets = Some(egui::SafeAreaInsets::default());
    for event in &mut input.events {
        match event {
            egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } | egui::Event::Touch { pos, .. } => *pos -= offset,
            _ => {}
        }
    }
}

#[test]
fn ios_layout_and_touch_share_the_same_safe_rect() {
    for (geometry, tap, expected, size) in [
        ("0:186:1206:2334:0:186", pos2(65., 810.), pos2(65., 748.), vec2(402., 778.)),
        ("186:0:2250:1143:186:0", pos2(100., 351.), pos2(38., 351.), vec2(750., 381.)),
        ("0:186:1206:2334:0:0", pos2(65., 810.), pos2(65., 810.), vec2(402., 778.)),
    ] {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::PointerMoved(tap));
        ios_viewport(&mut input, geometry, 3.);
        let rect = input.screen_rect.unwrap();
        assert_eq!(rect.size(), size);
        assert_eq!(input.events, [egui::Event::PointerMoved(expected)]);
        assert_eq!(rect.bottom() - expected.y, 30.);
    }
}

fn accent(ui: &Ui) -> Color32 { ui.visuals().selection.bg_fill }

pub fn set_theme(ctx: &egui::Context, index: usize) {
    ctx.global_style_mut(|s| {
        let tint = THEMES.get(index).copied().unwrap_or(THEMES[0]);
        s.visuals.selection.bg_fill = tint;
        s.visuals.hyperlink_color = tint;
    });
}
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
    ui.add(egui::Button::new(label).fill(if active { accent(ui) } else { PANEL }).corner_radius(22)).clicked()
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
    Remove(usize),
    Save(Item),
    Enqueue(Item),
    FindTitles,
    EditPlaylist,
    SongMenu(Item, Option<usize>),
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
        line(ui, pos2(left, center - if item.subtitle.is_empty() { 10. } else { 20. }), width, &item.title, 15., if active { accent(ui) } else { TEXT });
        line(ui, pos2(left, center + 2.), width, &item.subtitle, 12.5, DIM);
    }

    fn row(&mut self, ui: &mut Ui, item: &Item, active: bool, queue_index: Option<usize>, selected: impl FnOnce() -> Action) -> Option<Action> {
        let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::hover());
        if !ui.is_rect_visible(rect) { return None; }
        let mut end = rect.right();
        let mut button = |name, glyph, color| {
            end -= 44.;
            let at = Rect::from_min_size(pos2(end, rect.top()), vec2(44., rect.height()));
            symbol(ui, at.center(), glyph, 20., color);
            ui.interact(at, row.id.with(name), Sense::click()).clicked()
        };
        if button("save", HEART, if self.library.saved(item) { accent(ui) } else { DIM }) {
            return Some(Action::Save(item.clone()));
        }
        if let Some(index) = queue_index {
            if button("remove", CLOSE, DIM) { return Some(Action::Remove(index)); }
        } else if item.kind == Kind::Song && button("enqueue", '\u{e23f}', DIM) {
            return Some(Action::Enqueue(item.clone()));
        }
        let main = Rect::from_min_max(rect.min, pos2(end, rect.bottom()));
        self.label(ui, main, item, active);
        let response = ui.interact(main, row.id.with("open"), Sense::click());
        if item.kind == Kind::Song && response.secondary_clicked() { return Some(Action::SongMenu(item.clone(), None)); }
        if response.clicked() {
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
                    if item.kind == Kind::Song && response.secondary_clicked() {
                        action = Some(Action::SongMenu(item.clone(), None));
                    } else if response.clicked() {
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
            if catalog.find.as_ref().is_some_and(|find| find.rows[index].is_empty()) { continue; }
            if !section.title.is_empty() { heading(ui, &section.title); }
            let items = &section.items;
            if home {
                action = self.shelf(ui, items, index).or(action);
            } else {
                // Skip off-screen rows as a block even for large desktop imports.
                let matches = catalog.find.as_ref().map(|find| &find.rows[index]);
                let count = matches.map_or(items.len(), Vec::len);
                let height = 56. + ui.spacing().item_spacing.y;
                let y = ui.cursor().top();
                let first = (((ui.clip_rect().top() - y) / height).floor() as usize).min(count);
                let last = (((ui.clip_rect().bottom() - y) / height).ceil() as usize).clamp(first, count);
                ui.add_space(height * first as f32);
                for visible in first..last {
                    let i = matches.map_or(visible, |indices| indices[visible]);
                    let item = &items[i];
                    let active = self.current == Some(&item.id);
                    let click = ui.push_id((index, i), |ui| self.row(ui, item, active, None, || {
                        Action::Play(items.clone(), i, catalog.request.clone().zip(catalog.next.clone()))
                    })).inner;
                    if let Some(click) = click {
                        action = Some(match click {
                            Action::SongMenu(song, _) => Action::SongMenu(song, Some(i)),
                            other => other,
                        });
                    }
                }
                ui.add_space(height * (count - last) as f32);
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
            Action::Play(items, start, more) => self.player.replace(items, start, more),
            Action::Jump(index) => self.player.jump(index),
            Action::Remove(index) => self.player.remove(index),
            Action::Save(item) => {
                if self.library.toggle(item).is_err() { self.notify(tr!("mobile-save-failed", self)); }
            }
            Action::Enqueue(item) => {
                self.player.append(item);
                self.notify(tr!("mobile-queued", self));
            }
            Action::SongMenu(song, position) => {
                self.song_menu = Some((song, position));
                self.remove = None;
                self.delete_audio = None;
            }
            Action::EditPlaylist => {
                let Some(c) = &self.collection else { return };
                let edit = if let Some(index) = c.personal { Edit::Rename(index) }
                    else if let Some(tracks) = c.copy_source() { Edit::Name(Arc::new(tracks.to_vec())) }
                    else { return };
                let title = c.item.title.clone();
                self.name_playlist(ctx, &title, edit);
            }
            Action::FindTitles => {
                if let Some(c) = &mut self.collection && let Some(section) = c.catalog.sections.first() {
                    let ids = list_file::batch(&section.items, &mut c.lookup_offset);
                    if !ids.is_empty() { c.titles = Some(crate::worker(ctx, &self.api, move |api| list_file::lookup(api, &ids).unwrap_or_default())); }
                }
            }
            Action::More => {
                let catalog = if let Some(collection) = &mut self.collection { &mut collection.catalog }
                    else if self.tab == Tab::Search { &mut self.results } else { &mut self.home };
                if catalog.error.is_some() { self.covers.retry_failed(); }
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
            let tint = if tab == self.tab { accent(ui) } else { DIM };
            symbol(ui, rect.center() - vec2(0., 9.), glyph, 21., tint);
            ui.painter().text(rect.center() + vec2(0., 14.), Align2::CENTER_CENTER, label, FontId::proportional(12.), tint);
            if ui.interact(rect, response.id.with(tab), Sense::click()).clicked() { self.navigate(tab); }
        }
    }

    fn song_links(&self, ui: &mut Ui, id: &str) {
        // A failed song already has both actions in the persistent controls.
        if matches!(self.player.state, State::Failed(_)) && self.player.current().is_some_and(|t| t.id == id) { return; }
        self.youtube_actions(ui, id);
    }

    fn youtube_actions(&self, ui: &mut Ui, id: &str) {
        if !crate::resolve::valid_video_id(id) { return; }
        ui.horizontal_wrapped(|ui| {
            if pill(ui, tr!("mobile-youtube", self), true) { self.player.youtube(id); }
            if ui.link(tr!("mobile-open", self)).clicked() { let _ = (self.platform)("open", id, ""); }
        });
    }

    fn controls(&mut self, ui: &mut Ui) {
        let Some(track) = self.player.current().cloned() else { return };
        ui.horizontal(|ui| {
            let (rect, response) = ui.allocate_exact_size(vec2((ui.available_width() - 144.).max(60.), 52.), Sense::click());
            self.rows().label(ui, rect, &track, false);
            if response.clicked() { self.navigate(Tab::Queue); }
            let index = self.player.index;
            if icon(ui, '\u{e15f}', if index > 0 { TEXT } else { DIM }) {
                self.player.previous();
            }
            let glyph = match self.player.state { State::Playing => '\u{e12e}', State::Loading => CLOSE, _ => PLAY };
            if icon(ui, glyph, accent(ui)) { self.player.toggle(); }
            let next = self.player.can_advance();
            if icon(ui, '\u{e160}', if next { TEXT } else { DIM }) && next { self.player.next(); }
        });
        if let State::Failed(error) = self.player.state {
            let msg = match error {
                ResolveError::Login => tr!("mobile-sign-in-required", self),
                ResolveError::Verification => tr!("mobile-verification", self),
                ResolveError::Guest => tr!("mobile-visitor-error", self),
                _ => tr!("mobile-audio-failed", self),
            };
            ui.label(msg);
            self.youtube_actions(ui, &track.id);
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
                if response.clicked() || response.drag_stopped() { self.player.seek(position); }
            }
            let y = rect.center().y;
            let thumb = left + width * position as f32 / duration as f32;
            ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, time(position), FontId::proportional(12.), DIM);
            ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, time(duration), FontId::proportional(12.), DIM);
            ui.painter().line_segment([pos2(left, y), pos2(left + width, y)], (3., DIM));
            ui.painter().line_segment([pos2(left, y), pos2(thumb, y)], (3., accent(ui)));
            ui.painter().circle_filled(pos2(thumb, y), 6., accent(ui));
        }
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn search_box(&mut self, ui: &mut Ui, hint: &str, local: bool) {
        let collection = self.collection.as_ref().filter(|_| local);
        let value = match collection {
            Some(c) => c.catalog.find.as_ref().map_or("", |f| f.query.as_str()),
            None => &self.query,
        };
        let width = if local && !value.is_empty() { ui.available_width() - 48. } else { ui.available_width() };
        let (rect, response) = ui.allocate_exact_size(vec2(width, 48.), Sense::click());
        ui.painter().rect_filled(rect, 24, PANEL);
        symbol(ui, rect.left_center() + vec2(23., 0.), SEARCH, 20., accent(ui));
        line(ui, rect.min + vec2(44., 14.), rect.width() - 56., if value.is_empty() { hint } else { value }, 14., TEXT);
        if response.clicked() && self.editing.is_none() {
            let _ = (self.platform)("labels", &tr!("settings-search", self), &tr!("ui-cancel", self));
            if (self.platform)("search", value, hint).is_ok() {
                self.editing = Some(collection.map_or(Edit::Search, |c| Edit::Find(c.item.id.clone())));
                ui.ctx().request_repaint();
            }
        }
    }

    fn find_header(&mut self, ui: &mut Ui) {
        let Some(c) = &self.collection else { return };
        if !matches!(c.item.kind, Kind::Album | Kind::Playlist) || c.catalog.sections.is_empty() { return; }
        let hint = tr!("ui-find-list", self);
        ui.horizontal(|ui| {
            #[cfg(any(target_os = "android", target_os = "ios"))]
            self.search_box(ui, &hint, true);
            let c = self.collection.as_mut().unwrap();
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            if ui.add(egui::TextEdit::singleline(&mut c.find_input).desired_width(ui.available_width() - 60.).hint_text(hint)).changed() {
                c.set_find(&c.find_input.clone());
            }
            if c.catalog.find.is_some() && icon(ui, CLOSE, DIM) {
                c.catalog.find = None;
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                c.find_input.clear();
            }
        });
        if let Some(find) = self.collection.as_ref().and_then(|c| c.catalog.find.as_ref()) {
            ui.label(RichText::new(tr!("ui-find-count", self, found = find.found, total = find.total)).color(DIM));
        }
    }

    fn search_header(&mut self, ui: &mut Ui) {
        let hint = tr!("mobile-search", self);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.search_box(ui, &hint, false);
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        ui.horizontal(|ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(ui.available_width() - 60.).hint_text(hint));
            if icon(ui, SEARCH, accent(ui)) || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) { self.search(ui.ctx()); }
        });
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [(Kind::Song, tr!("nav-songs", self)), (Kind::Playlist, tr!("nav-playlists", self)), (Kind::Album, tr!("nav-albums", self)), (Kind::Artist, tr!("nav-artists", self))] {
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
            ui.horizontal_wrapped(|ui| {
                if catalog.find.is_none() && let Some(section) = catalog.sections.first() && let Some(start) = section.items.iter().position(|i| i.kind == Kind::Song) {
                    let play = if self.library.prefer_youtube() { tr!("ui-play", self) } else { tr!("ui-play-all", self) };
                    if pill(ui, play, true) { action = Some(Action::Play(section.items.clone(), start, catalog.request.clone().zip(catalog.next.clone()))); }
                }
                if catalog.request.is_some() && !catalog.sections.is_empty() && icon(ui, HEART, if self.library.saved(item) { accent(ui) } else { DIM }) {
                    action = Some(Action::Save(item.clone()));
                }
                let edit_label = if catalog.find.is_none() && collection.personal.is_some() {
                    Some(tr!("mobile-rename", self))
                } else { collection.copy_source().map(|_| tr!("mobile-copy-list", self)) };
                if let Some(label) = edit_label && pill(ui, label, false) { action = Some(Action::EditPlaylist); }
            });
            if collection.titles.is_some() { ui.spinner(); }
            else if collection.personal.is_some() && catalog.sections[0].items.iter().any(list_file::untitled) {
                ui.label(RichText::new(tr!("mobile-list-titles", self)).color(DIM));
                if pill(ui, tr!("mobile-list-find", self), false) { action = Some(Action::FindTitles); }
            }
        }
        let mut rows = Rows { api: &self.api, covers: &mut self.covers, library: &self.library, current: self.player.current().map(|t| t.id.as_str()) };
        action = rows.catalog(ui, catalog).or(action);
        if let Some(Request::Song(id)) = &catalog.request {
            self.song_links(ui, id);
            if catalog.pending.is_some() { ui.spinner(); }
            else if catalog.error.is_some() {
                ui.label(RichText::new(tr!("mobile-song-unavailable", self)).color(DIM));
                if pill(ui, tr!("ui-try-again", self), false) { action = Some(Action::More); }
            }
            return action;
        }
        if catalog.pending.is_some() {
            ui.horizontal(|ui| { ui.spinner(); ui.label(tr!("ui-loading", self)); });
        } else if let Some(error) = catalog.error {
            ui.label(if error == visitor::Error::Bootstrap { tr!("mobile-visitor-error", self) } else { tr!("nav-load-failed", self) });
            if pill(ui, tr!("ui-try-again", self), true) { action = Some(Action::More); }
        } else if catalog.next.is_some() {
            if pill(ui, tr!("mobile-more", self), false) { action = Some(Action::More); }
        } else if (catalog.sections.is_empty() && catalog.request.is_some()) || catalog.find.as_ref().is_some_and(|f| f.found == 0) {
            ui.label(tr!("nav-no-results", self));
        }
        if catalog.find.is_none() {
            for (index, section) in catalog.related.iter().enumerate() {
                if !section.title.is_empty() { heading(ui, &section.title); }
                action = rows.shelf(ui, &section.items, index).or(action);
            }
        }
        action
    }

    fn library(&mut self, ui: &mut Ui) -> Option<Action> {
        if let Some(import) = &self.import {
            ui.label(match import.mode {
                Mode::Once => tr!("mobile-pair", self),
                Mode::Pair => tr!("mobile-pair-help", self),
                Mode::Update => tr!("mobile-sync-help", self),
            });
            ui.add_space(12.);
            if import.mode != Mode::Update {
                ui.label(RichText::new(tr!("phone-code", self)).color(DIM));
                ui.label(RichText::new(&import.code).monospace().size(32.).color(accent(ui)));
            }
            ui.label(tr!("mobile-expiry", self));
            ui.add_space(12.);
            ui.label(RichText::new(tr!("mobile-manual", self)).color(DIM));
            heading(ui, &import.ip.to_string());
            if pill(ui, tr!("ui-cancel", self), false) { self.stop_import(); }
            return None;
        }
        ui.label(RichText::new(tr!("mobile-library-help", self)).color(DIM));
        let mut import_pc = None;
        ui.horizontal_wrapped(|ui| {
            if self.picking.is_some() || self.reading.is_some() { ui.spinner(); return; }
            let paired = self.library.paired();
            if pill(ui, tr!("mobile-import", self), !paired) { import_pc = Some(Mode::Once); }
            if paired {
                if pill(ui, tr!("mobile-sync", self), true) { import_pc = Some(Mode::Update); }
            } else if pill(ui, tr!("mobile-pair-pc", self), false) { import_pc = Some(Mode::Pair); }
            if pill(ui, tr!("mobile-file", self), false) {
                if (self.platform)("pick", "audio", "").is_ok() { self.picking = Some(Document::Audio); }
                else { self.notify(tr!("mobile-file-failed", self)); }
            }
            if pill(ui, tr!("mobile-list-file", self), false) {
                if (self.platform)("pick", "playlist", "").is_ok() { self.picking = Some(Document::Playlist); }
                else { self.notify(tr!("mobile-list-failed", self)); }
            }
        });
        ui.label(RichText::new(tr!("mobile-list-help", self)).color(DIM));
        if let Some(mode) = import_pc {
            match Import::start(ui.ctx().clone(), mode, &self.library, &*self.platform) {
                Ok(import) => {
                    let _ = (self.platform)("advertise", &crate::phone_link::PORT.to_string(), "");
                    self.import = Some(import);
                    self.remove = None;
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => self.notify(tr!("mobile-pair-failed", self)),
                Err(_) => self.notify(tr!("mobile-import-failed", self)),
            }
            return None;
        }
        if !self.library.offline().is_empty() {
            heading(ui, &tr!("mobile-offline", self));
            for i in 0..self.library.offline().len() {
                let item = self.library.offline()[i].clone();
                let mut play = false;
                ui.horizontal(|ui| {
                    let (rect, response) = ui.allocate_exact_size(vec2((ui.available_width() - 96.).max(30.), 54.), Sense::click());
                    let active = self.player.current().is_some_and(|song| song.id == item.id);
                    self.rows().label(ui, rect, &item, active);
                    if response.secondary_clicked() { self.song_menu = Some((item.clone(), None)); }
                    else { play = response.clicked(); }
                    if icon(ui, '\u{e23f}', DIM) { self.player.append(item.clone()); self.notify(tr!("mobile-queued", self)); }
                    if icon(ui, CLOSE, DIM) { self.delete_audio = Some(item.id.clone()); }
                });
                if play { return Some(Action::Play(self.library.offline().to_vec(), i, None)); }
                if self.delete_audio.as_ref() == Some(&item.id) {
                    ui.label(tr!("mobile-file-copy", self));
                    let mut delete = false;
                    ui.horizontal(|ui| {
                        delete = pill(ui, tr!("ui-delete", self), true);
                        if pill(ui, tr!("ui-cancel", self), false) { self.delete_audio = None; }
                    });
                    if delete {
                        if self.player.tracks.iter().any(|song| song.id == item.id) { self.player.clear(); }
                        if self.library.delete_audio(&item.id).is_err() { self.notify(tr!("mobile-save-failed", self)); }
                        self.delete_audio = None;
                        break;
                    }
                }
            }
        }
        let personal = (0..self.library.playlists().len()).map(List::Personal);
        let imported = (0..self.library.lists().len()).map(List::Imported);
        for list in personal.chain(imported) {
            let (title, detail) = match list {
                List::Personal(i) => {
                    if i == 0 { heading(ui, &tr!("mobile-playlists", self)); }
                    let playlist = &self.library.playlists()[i];
                    (&playlist.title, tr!("status-songs", self, count = playlist.items.len()))
                }
                List::Imported(i) => {
                    if i == 0 { heading(ui, &tr!("mobile-pc", self)); }
                    let saved = &self.library.lists()[i];
                    let mode = if saved.linked() { tr!("mobile-linked-list", self) } else { tr!("mobile-snapshot", self) };
                    let count = tr!("status-songs", self, count = saved.list().tracks.len());
                    (&saved.list().name, format!("{count} • {mode}"))
                }
            };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::hover());
            let close = Rect::from_min_size(rect.right_top() - vec2(44., 0.), vec2(44., 50.));
            symbol(ui, rect.left_center() + vec2(16., 0.), QUEUE, 21., accent(ui));
            line(ui, rect.min + vec2(38., 4.), rect.width() - 88., title, 16., TEXT);
            line(ui, rect.min + vec2(38., 26.), rect.width() - 88., &detail, 12.5, DIM);
            symbol(ui, close.center(), CLOSE, 18., DIM);
            if ui.interact(close, response.id.with("remove"), Sense::click()).clicked() { self.remove = Some(list); }
            if ui.interact(Rect::from_min_max(rect.min, close.left_bottom()), response.id.with("open"), Sense::click()).clicked() {
                self.remove = None;
                self.open_list(list);
                return None;
            }
            if self.remove == Some(list) {
                let mut delete = false;
                ui.horizontal(|ui| {
                    delete = pill(ui, tr!("ui-delete", self), true);
                    if pill(ui, tr!("ui-cancel", self), false) { self.remove = None; }
                });
                if delete {
                    let result = match list {
                        List::Personal(i) => self.library.remove_playlist(i),
                        List::Imported(i) => self.library.remove(i),
                    };
                    if result.is_err() { self.notify(tr!("mobile-save-failed", self)); }
                    self.remove = None;
                    break;
                }
            }
        }
        heading(ui, &tr!("mobile-library", self));
        let sections: Vec<_> = [(Kind::Playlist, tr!("nav-playlists", self)), (Kind::Album, tr!("nav-albums", self)),
            (Kind::Artist, tr!("nav-artists", self)), (Kind::Song, tr!("mobile-favorites", self))]
            .into_iter().map(|(kind, title)| self.library.section(kind, title)).filter(|s| !s.items.is_empty()).collect();
        if sections.is_empty() { ui.label(tr!("nav-empty", self)); }
        let saved = self.rows().catalog(ui, &Catalog { sections, ..Default::default() });
        heading(ui, &tr!("nav-history", self));
        self.history_controls(ui);
        let recent = crate::Section { title: String::new(), items: self.library.history().to_vec() };
        ui.push_id("history", |ui| self.rows().catalog(ui, &Catalog { sections: vec![recent], ..Default::default() })).inner.or(saved)
    }

    fn history_controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let label = if self.library.private() { tr!("mobile-history-resume", self) } else { tr!("mobile-history-pause", self) };
            if pill(ui, label, false) && self.library.toggle_private().is_err() { self.notify(tr!("mobile-save-failed", self)); }
            if !self.library.history().is_empty() && pill(ui, tr!("mobile-history-clear", self), false)
                && self.library.clear_history().is_err() { self.notify(tr!("mobile-save-failed", self)); }
        });
    }

    fn preferences(&mut self, ui: &mut Ui) {
        heading(ui, &tr!("ui-theme", self));
        let themes = ["Groova".to_owned(), tr!("mobile-theme-mint", self), tr!("mobile-theme-coral", self), tr!("mobile-theme-sky", self)];
        ui.horizontal_wrapped(|ui| {
            for (index, label) in themes.into_iter().enumerate() {
                let selected = self.library.theme() == index;
                let label = RichText::new(label).color(if selected { BG } else { THEMES[index] });
                let fill = if selected { THEMES[index] } else { PANEL };
                if ui.add(egui::Button::new(label).fill(fill).corner_radius(22)).clicked() {
                    if self.library.set_theme(index).is_ok() { set_theme(ui.ctx(), index); }
                    else { self.notify(tr!("mobile-save-failed", self)); }
                }
            }
        });
        heading(ui, &tr!("settings-language", self));
        ui.horizontal_wrapped(|ui| {
            let system = tr!("ui-system", self);
            let options = std::iter::once((None, system.as_str())).chain(crate::language::choices().map(|(id, name)| (Some(id), name)));
            for (id, name) in options {
                let selected = self.library.language() == id;
                if pill(ui, name.to_owned(), selected) && !selected { self.change_language(id, ui.ctx()); }
            }
        });
        heading(ui, &tr!("settings-playback", self));
        ui.horizontal_wrapped(|ui| {
            for (youtube, label) in [(false, "Groova".to_owned()), (true, tr!("mobile-youtube", self))] {
                let selected = self.library.prefer_youtube() == youtube;
                if pill(ui, label, selected) && !selected {
                    if self.library.set_prefer_youtube(youtube).is_ok() {
                        self.player.prefer_youtube(youtube);
                    } else { self.notify(tr!("mobile-save-failed", self)); }
                }
            }
        });
        ui.label(RichText::new(tr!("mobile-player-help", self)).color(DIM));
        heading(ui, &tr!("nav-history", self));
        self.history_controls(ui);
        if self.library.paired() {
            heading(ui, &tr!("mobile-paired", self));
            ui.label(RichText::new(tr!("mobile-forget-help", self)).color(DIM));
            if pill(ui, tr!("mobile-forget", self), false) {
                if self.library.forget(&*self.platform).is_ok() { self.notify(tr!("mobile-forgotten", self)); }
                else { self.notify(tr!("mobile-save-failed", self)); }
            }
        }
    }

    fn lyrics(&mut self, ui: &mut Ui) {
        let Some(track) = self.player.current() else { return };
        heading(ui, &track.title);
        if !crate::resolve::valid_video_id(&track.id) {
            ui.label(tr!("mobile-lyrics-local", self));
            return;
        }
        if self.lyrics.id != track.id {
            ui.label(tr!("mobile-lyrics-help", self));
            if pill(ui, tr!("mobile-lyrics-find", self), true) {
                self.lyrics = crate::lyrics::Lyrics::start(ui.ctx(), &self.api, track.clone(), self.player.duration);
            }
            return;
        }
        if self.lyrics.loading() { ui.spinner(); return; }
        if self.lyrics.lines.is_empty() {
            ui.label(tr!("mobile-lyrics-empty", self));
            if pill(ui, tr!("ui-try-again", self), false) {
                self.lyrics = crate::lyrics::Lyrics::start(ui.ctx(), &self.api, track.clone(), self.player.duration);
            }
            return;
        }
        ui.label(RichText::new(self.lyrics.source).color(DIM));
        let active = self.lyrics.active(self.player.position);
        let follow = active != self.lyrics.focused;
        self.lyrics.focused = active;
        egui::ScrollArea::vertical().id_salt(("lyrics", &track.id)).show(ui, |ui| {
            for (index, (ms, text)) in self.lyrics.lines.iter().enumerate() {
                let current = active == Some(index);
                let tint = if current { accent(ui) } else if ms.is_none() { TEXT } else { DIM };
                let label = egui::Label::new(RichText::new(text).size(20.).color(tint)).wrap();
                let response = ui.add(if ms.is_some() { label.sense(Sense::click()) } else { label });
                if current && follow { response.scroll_to_me(Some(egui::Align::Center)); }
                if response.clicked() && let Some(ms) = ms { self.player.seek(*ms); }
                ui.add_space(8.);
            }
        });
    }

    fn name_playlist(&mut self, ctx: &egui::Context, initial: &str, edit: Edit) {
        if self.editing.is_some() { return; }
        if let Edit::Name(tracks) = &edit && tracks.len() > 20_000 { self.notify(tr!("mobile-queue-limit", self)); return; }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let _ = (self.platform)("labels", &tr!("settings-save", self), &tr!("ui-cancel", self));
        if (self.platform)("name", initial, &tr!("dialog-playlist-name", self)).is_ok() {
            self.editing = Some(edit);
            ctx.request_repaint();
        } else { self.notify(tr!("mobile-save-failed", self)); }
    }

    fn song_actions(&mut self, ui: &mut Ui, song: Item, position: Option<usize>) {
        ui.horizontal(|ui| {
            if icon(ui, '\u{e06e}', TEXT) { self.song_menu = None; }
            ui.add(egui::Label::new(RichText::new(&song.title).size(20.)).truncate());
        });
        if !song.subtitle.is_empty() { ui.label(RichText::new(&song.subtitle).color(DIM)); }
        let current = self.collection.as_ref().and_then(|c| c.personal);
        if pill(ui, tr!("player-play-next", self), false) {
            self.player.play_next(song);
            self.song_menu = None;
            self.notify(tr!("mobile-queued", self));
            return;
        }
        if let (Some(index), Some(i)) = (current, position) && self.library.playlists()[index].items.len() > 1 {
            let mut change = None;
            // Hidden rows make "up" and "down" ambiguous. Removal still uses
            // the original position, even when several songs have the same ID.
            if self.collection.as_ref().is_some_and(|c| c.catalog.find.is_none()) {
                ui.horizontal_wrapped(|ui| {
                    if i > 0 && pill(ui, tr!("mobile-move-up", self), false) {
                        change = Some(self.library.move_song(index, i, i - 1));
                    }
                    if i + 1 < self.library.playlists()[index].items.len() && pill(ui, tr!("mobile-move-down", self), false) {
                        change = Some(self.library.move_song(index, i, i + 1));
                    }
                });
            }
            if pill(ui, tr!("ui-remove-playlist", self), false) { change = Some(self.library.remove_song(index, i)); }
            if let Some(result) = change {
                if result.is_ok() {
                    if let Some(c) = &mut self.collection { c.refresh_personal(&self.library); }
                } else { self.notify(tr!("mobile-save-failed", self)); }
                self.song_menu = None;
                return;
            }
        }
        self.song_links(ui, &song.id);
        heading(ui, &tr!("ui-add-playlist", self));
        if pill(ui, tr!("ui-new-playlist", self), true) {
            self.name_playlist(ui.ctx(), "", Edit::Name(Arc::new(vec![song])));
            self.song_menu = None;
            return;
        }
        for (index, list) in self.library.playlists().iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
            symbol(ui, rect.left_center() + vec2(16., 0.), QUEUE, 21., accent(ui));
            line(ui, rect.min + vec2(38., 14.), rect.width() - 42., &list.title, 16., TEXT);
            if response.clicked() {
                if list.items.len() >= 20_000 { self.notify(tr!("mobile-queue-limit", self)); }
                else if self.library.add_to_playlist(index, song).is_ok() {
                    if current == Some(index) && let Some(c) = &mut self.collection { c.refresh_personal(&self.library); }
                    self.notify(tr!("status-playlist-added", self));
                } else { self.notify(tr!("mobile-save-failed", self)); }
                self.song_menu = None;
                return;
            }
        }
    }

    fn queue(&mut self, ui: &mut Ui) -> Option<Action> {
        if self.player.tracks.is_empty() { ui.label(tr!("ui-empty-queue", self)); return None; }
        ui.horizontal_wrapped(|ui| {
            if pill(ui, tr!("settings-lyrics", self), self.show_lyrics) {
                self.show_lyrics = !self.show_lyrics;
                self.lyrics.focused = None;
            }
            if pill(ui, tr!("mobile-save-queue", self), false) { self.name_playlist(ui.ctx(), "", Edit::Name(self.player.tracks.clone())); }
            if pill(ui, tr!("ui-clear-queue", self), false) { self.player.clear(); self.show_lyrics = false; }
        });
        if self.show_lyrics { self.lyrics(ui); return None; }
        ui.horizontal_wrapped(|ui| {
            let repeat = match self.player.repeat {
                Repeat::Off => tr!("player-repeat-off", self),
                Repeat::All => tr!("player-repeat-all", self),
                Repeat::One => tr!("player-repeat-one", self),
            };
            if pill(ui, repeat, self.player.repeat != Repeat::Off) { self.player.cycle_repeat(); }
            if self.player.index + 2 < self.player.tracks.len() && pill(ui, tr!("mobile-shuffle-next", self), false) {
                self.player.shuffle_upcoming();
                self.notify(tr!("mobile-shuffled", self));
            }
        });
        let mut action = None;
        let mut rows = Rows { api: &self.api, covers: &mut self.covers, library: &self.library, current: None };
        egui::ScrollArea::vertical().id_salt("queue").show_rows(ui, 56., self.player.tracks.len(), |ui, range| {
            for i in range {
                if let Some(click) = rows.row(ui, &self.player.tracks[i], i == self.player.index, Some(i), || Action::Jump(i)) { action = Some(click); }
            }
        });
        action
    }

    #[cfg(not(target_os = "ios"))]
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
        #[cfg(not(target_os = "ios"))]
        let safe = self.safe_area(ui.ctx());
        #[cfg(target_os = "ios")]
        let safe = egui::Margin::default(); // Already applied in raw_input_hook.
        let controls = egui::Margin { top: 0, ..safe } + egui::Margin::symmetric(12, 4);
        let content = egui::Margin { bottom: 0, ..safe } + 14;
        egui::Panel::bottom("controls").resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(controls))
            .show(ui, |ui| {
                if let Some((notice, _)) = &self.notice { ui.label(RichText::new(notice).color(accent(ui))); }
                self.controls(ui);
                self.navigation(ui);
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(content)).show(ui, |ui| {
            if let Some((song, position)) = self.song_menu.clone() {
                egui::ScrollArea::vertical().id_salt(("actions", song.id.clone())).show(ui, |ui| self.song_actions(ui, song, position));
                return;
            }
            ui.horizontal(|ui| {
                if (self.collection.is_some() || self.import.is_some() || self.settings) && icon(ui, '\u{e06e}', TEXT) { self.navigate(self.tab); }
                let title = if self.settings { tr!("settings-title", self) }
                    else if let Some(c) = &self.collection { c.item.title.clone() }
                    else if let Some(import) = &self.import { match import.mode {
                        Mode::Once => tr!("mobile-import", self), Mode::Pair => tr!("mobile-pair-pc", self),
                        Mode::Update => tr!("mobile-sync", self),
                    }}
                    else { match self.tab {
                        Tab::Home => "Groova".to_owned(), Tab::Search => tr!("settings-search", self),
                        Tab::Library => tr!("nav-library", self), Tab::Queue => tr!("ui-queue", self),
                    }};
                ui.add(egui::Label::new(RichText::new(title).size(25.).strong()).truncate());
                if self.tab == Tab::Home && self.collection.is_none() && !self.settings {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon(ui, '\u{e154}', TEXT) { self.settings = true; }
                        ui.label(RichText::new(tr!("mobile-guest", self)).color(accent(ui)));
                    });
                }
            });
            if self.collection.is_some() { self.find_header(ui); }
            else if self.tab == Tab::Search { self.search_header(ui); }
            let action = if self.settings {
                egui::ScrollArea::vertical().id_salt("settings").show(ui, |ui| self.preferences(ui));
                None
            } else if self.tab == Tab::Queue {
                self.queue(ui)
            } else {
                let list = self.collection.as_ref().map(|c| (&c.item.id, c.catalog.find.as_ref().map(|f| &f.query)));
                let key = (self.tab, list, &self.query, self.kind as u8, self.import.is_some());
                egui::ScrollArea::vertical().id_salt(key).auto_shrink(false).show(ui, |ui| {
                    if self.tab == Tab::Library && self.collection.is_none() { self.library(ui) } else { self.catalog(ui) }
                }).inner
            };
            if let Some(action) = action { self.handle(action, ui.ctx()); }
        });
    }
}
