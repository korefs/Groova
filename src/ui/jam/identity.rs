//! Public room profile and short-lived expressions. Only the local choices are saved.
use super::{App, Session, cat, divider, my_name, pill, section_label, setting_row, settings_card};
use crate::jam::{Member, Mood, Profile};
use crate::theme::{self, icon};
use crate::ui::widgets::{self, icon_at, text_at};
use egui::{Align2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::time::{Duration, Instant};

impl Session {
    pub(in crate::ui) fn load_profile(saved: Option<&str>) -> Profile {
        use std::hash::BuildHasher;
        if let Some(profile) = saved.and_then(|s| serde_json::from_str(s).ok()) {
            return profile;
        }
        let statuses = [
            crate::tr!("jam-status-beat"),
            crate::tr!("jam-status-repeat"),
            crate::tr!("jam-status-discover"),
            crate::tr!("jam-status-chill"),
            crate::tr!("jam-status-chorus"),
            crate::tr!("jam-status-bass"),
            crate::tr!("jam-status-dance"),
            crate::tr!("jam-status-purr"),
        ];
        let rng = std::collections::hash_map::RandomState::new();
        Profile {
            cat: (rng.hash_one("cat") % 4) as u8,
            color: (rng.hash_one("color") % cat::COLORS.len() as u64) as u8,
            status: statuses[rng.hash_one("status") as usize % statuses.len()].to_owned(),
        }
    }

    pub(super) fn receive_reaction(&mut self, from: String, mood: Mood) {
        if self.members.iter().any(|m| m.id == from) {
            self.moods.insert(from, (mood, Instant::now()));
        }
    }

    fn mood(&self, m: &Member) -> Option<Mood> {
        self.moods.get(&m.id).filter(|(_, at)| at.elapsed() < Duration::from_secs(4)).map(|(mood, _)| *mood)
    }

    fn edit_profile(&mut self) {
        self.draft.get_or_insert_with(|| (self.nickname.as_ref().unwrap_or(&self.name).clone(), self.profile.clone()));
        self.scroll_to_profile = true;
    }

    pub(super) fn member_profile<'a>(&'a self, member: &'a Member) -> &'a Profile {
        if !self.profiles && member.id == self.you { &self.profile } else { &member.profile }
    }
}

pub(super) fn publish(app: &App) {
    if app.jam.profiles && !app.jam.reconnecting && let Some(conn) = &app.jam.conn {
        conn.profile(&my_name(app), &app.jam.profile);
    }
}

fn field(ui: &mut Ui, value: &mut String, hint: &str, limit: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(210.0), 36.0), Sense::hover());
    ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.08));
    let inner = rect.shrink2(vec2(12.0, 4.0));
    ui.put(inner, egui::TextEdit::singleline(value)
        .hint_text(RichText::new(hint).color(theme::text_faint()))
        .font(theme::regular(14.0)).char_limit(limit).frame(egui::Frame::NONE)
        .align(Align2::LEFT_CENTER).desired_width(inner.width()));
}

fn choice(ui: &mut Ui, label: &str, selected: bool, side: f32, paint: impl FnOnce(&Ui, Rect)) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    let resp = widgets::named(resp, label).on_hover_text(label).on_hover_cursor(egui::CursorIcon::PointingHand);
    if selected || resp.hovered() {
        ui.painter().circle_stroke(r.center(), side * 0.5 - 1.0, Stroke::new(1.8, if selected { theme::text() } else { theme::text_dim() }));
    }
    widgets::focus_ring(ui, &resp, r, side / 2.0);
    paint(ui, r.shrink(4.0));
    resp.clicked()
}

pub(super) fn editor(ui: &mut Ui, name: &mut String, profile: &mut Profile, account: Option<&str>) {
    setting_row(ui, crate::tr!("jam-name"), Some(crate::tr!("jam-name-desc")), |ui| {
        field(ui, name, account.unwrap_or_else(|| crate::tr!("jam-guest")), 32);
    });
    divider(ui);
    setting_row(ui, crate::tr!("jam-status"), Some(crate::tr!("jam-profile-desc")), |ui| {
        field(ui, &mut profile.status, crate::tr!("jam-status-hint"), 48);
    });
    divider(ui);
    avatar_choices(ui, profile);
}

fn avatar_choices(ui: &mut Ui, profile: &mut Profile) {
    ui.add_space(10.0);
    ui.label(RichText::new(crate::tr!("jam-avatar")).font(theme::semibold(14.5)).color(theme::text()));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let cats = [crate::tr!("jam-cat-black"), crate::tr!("jam-cat-white"), crate::tr!("jam-cat-orange"), crate::tr!("jam-cat-gray")];
        for (i, label) in cats.into_iter().enumerate() {
            let sample = Profile { cat: i as u8, color: profile.color, ..Default::default() };
            if choice(ui, label, profile.cat == i as u8, 48.0, |ui, r| cat::paint(ui, r, &sample, None, false)) {
                profile.cat = i as u8;
            }
        }
        ui.add_space(10.0);
        for (i, color) in cat::COLORS.into_iter().enumerate() {
            let label = crate::tr!("jam-color", number = i + 1);
            if choice(ui, &label, profile.color == i as u8, 27.0, |ui, r| { ui.painter().circle_filled(r.center(), r.width() / 2.0, color); }) {
                profile.color = i as u8;
            }
        }
    });
    ui.add_space(10.0);
}

fn reactions(ui: &mut Ui, s: &mut Session) {
    ui.horizontal_wrapped(|ui| {
        for (mood, label) in [(Mood::Happy, crate::tr!("jam-happy")), (Mood::Love, crate::tr!("jam-love")), (Mood::Wow, crate::tr!("jam-wow"))] {
            let selected = s.members.iter().find(|m| m.id == s.you).and_then(|m| s.mood(m)) == Some(mood);
            if choice(ui, label, selected, 42.0, |ui, r| cat::paint(ui, r, &s.profile, Some(mood), false))
                && let Some(conn) = &s.conn
            {
                conn.react(mood);
            }
        }
        ui.add_space(8.0);
        if widgets::icon_chip(ui, icon::CIRCLE_USER, crate::tr!("jam-profile"), s.draft.is_some()).clicked() {
            if s.draft.is_some() {
                s.draft = None;
            } else {
                s.edit_profile();
            }
        }
    });
}

pub(super) fn people(app: &mut App, ui: &mut Ui) {
    let playing = app.playing();
    let s = &mut app.jam;
    if !s.welcomed { return; }
    let ready = !s.reconnecting && !s.waiting_host();
    let playing = ready && playing;
    // A paused room otherwise has no reason to repaint when a reaction ends.
    for (_, at) in s.moods.values() {
        if let Some(left) = Duration::from_secs(4).checked_sub(at.elapsed()) {
            ui.ctx().request_repaint_after(left);
        }
    }
    section_label(ui, crate::tr!("jam-people"), Some(&crate::tr!("jam-listening-count", count = s.members.len())));
    let mut publish_now = false;
    let mut edit_avatar = false;
    settings_card(ui, |ui| {
        ui.add_space(6.0);
        if ready && (s.profiles || s.draft.is_some()) {
            if s.profiles { reactions(ui, s); }
            if let Some((name, profile)) = &mut s.draft {
                if s.profiles {
                    editor(ui, name, profile, app.account_name.as_deref());
                } else {
                    avatar_choices(ui, profile);
                }
                if std::mem::take(&mut s.scroll_to_profile) {
                    ui.scroll_to_cursor(Some(egui::Align::Center));
                }
                let mut cancel = false;
                ui.horizontal(|ui| {
                    publish_now = pill(ui, crate::tr!("ui-done"), Some(icon::CHECK), true).clicked();
                    cancel = pill(ui, crate::tr!("ui-cancel"), None, false).clicked();
                });
                if publish_now && let Some((name, profile)) = s.draft.take() {
                    if s.profiles { s.nickname = Some(name); }
                    s.profile = profile;
                }
                if cancel { s.draft = None; }
            }
            ui.add_space(8.0);
            divider(ui);
        }
        for m in &s.members {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
            let y = r.center().y;
            let avatar = Rect::from_center_size(pos2(r.left() + 21.0, y), vec2(40.0, 40.0));
            let profile = s.member_profile(m);
            cat::paint(ui, avatar, profile, s.mood(m), playing);
            if ready && m.id == s.you {
                let label = crate::tr!("jam-profile");
                let button = widgets::named(ui.interact(avatar, ui.scope_id().with("my-jam-avatar"), Sense::click()), label)
                    .on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label);
                widgets::focus_ring(ui, &button, avatar, avatar.width() / 2.0);
                edit_avatar = button.clicked();
            }
            let name = if m.id == s.you { crate::tr!("jam-yourself", name = m.name.as_str()) } else { m.name.clone() };
            let mut end = r.right() - 4.0;
            if m.id == s.host {
                end = ui.painter().text(pos2(end, y), Align2::RIGHT_CENTER, crate::tr!("jam-host"), theme::regular(12.5), theme::text_dim()).left() - 16.0;
                icon_at(ui, pos2(end, y), icon::CROWN, 16.0, app.accent);
            } else if s.is_host() && s.transfer && ready {
                let mut row = ui.new_child(egui::UiBuilder::new().id_salt(&m.id).max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
                let button = widgets::chip(&mut row, crate::tr!("jam-transfer"), false);
                end = button.rect.left();
                if button.clicked() { app.dialog = Some(crate::ui::Dialog::TransferJam(m.clone())); }
            }
            let x = r.left() + 54.0;
            let width = (end - x - 12.0).max(0.0);
            let status = &profile.status;
            let top = if status.is_empty() { y - 9.0 } else { y - 19.0 };
            text_at(ui, pos2(x, top), &name, theme::semibold(14.5), theme::text(), width);
            if !status.is_empty() { text_at(ui, pos2(x, y + 2.0), status, theme::regular(13.0), theme::text_dim(), width); }
        }
        ui.add_space(6.0);
    });
    if edit_avatar { s.edit_profile(); }
    if publish_now { publish(app); }
}

#[test]
fn reopening_my_avatar_keeps_unsaved_choices_until_done() {
    let mut s = Session { nickname: Some("Sam".into()), ..Default::default() };
    s.edit_profile();
    let (name, profile) = s.draft.as_mut().unwrap();
    assert_eq!(name, "Sam");
    profile.cat = 2;
    profile.color = 5;
    s.edit_profile();
    let (_, draft) = s.draft.as_ref().unwrap();
    assert_eq!((draft.cat, draft.color), (2, 5));
    assert_eq!(s.profile, Profile::default());
}

#[test]
fn new_profiles_have_valid_choices_and_saved_profiles_keep_even_an_empty_status() {
    let profile = Session::load_profile(None);
    assert!(profile.cat < 4 && (profile.color as usize) < cat::COLORS.len());
    assert!((1..=48).contains(&profile.status.chars().count()));
    let saved = Profile { cat: 2, color: 5, status: String::new() };
    assert_eq!(Session::load_profile(Some(&serde_json::to_string(&saved).unwrap())), saved);
}

#[test]
fn expressions_belong_to_members_and_expire() {
    let m = serde_json::from_str::<Member>(r#"{"id":"a","name":"Alice"}"#).unwrap();
    assert_eq!(m.profile, Profile::default());
    let mut session = Session { members: vec![m.clone()], ..Default::default() };
    session.receive_reaction("other".into(), Mood::Happy);
    assert!(session.moods.is_empty());
    session.receive_reaction(m.id.clone(), Mood::Love);
    assert_eq!(session.mood(&m), Some(Mood::Love));
    session.moods.get_mut(&m.id).unwrap().1 -= Duration::from_secs(5);
    assert_eq!(session.mood(&m), None);
}
