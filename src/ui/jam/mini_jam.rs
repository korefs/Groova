//! A shortcut, not a second player. The dismiss button has its own hit target
//! so closing the chip can never navigate, pause playback or leave the room.
use super::{App, Page, Session, cat};
use crate::theme::{self, icon};
use crate::ui::{Action, widgets::{self, icon_at, text_at_elided}};
use egui::{CursorIcon, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

const COMPACT: f32 = 66.0;
const FULL: f32 = 192.0;

/// The search box yields room for the shortcut, and the shortcut yields its
/// label on narrow windows. Leave space between the two hit targets.
pub(in crate::ui) fn width(app: &App, available: f32) -> f32 {
    if app.jam_hidden || !app.jam.active() { return 0.0; }
    chip_width(available)
}

fn chip_width(available: f32) -> f32 {
    if available < 126.0 { COMPACT } else { available.min(FULL) }
}

fn label(s: &Session) -> String {
    if !s.welcomed { return crate::tr!("jam-connecting").into(); }
    s.members.iter().find(|m| m.id == s.host)
        .map(|host| crate::tr!("jam-mini-title", name = host.name.as_str()))
        .unwrap_or_else(|| crate::tr!("jam-reconnecting").into())
}

pub(in crate::ui) fn show(app: &mut App, ui: &mut Ui, width: f32) {
    if width == 0.0 { return; }
    let (r, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    let name = label(&app.jam);
    let right = r.right() - 30.0;
    let body = r.with_max_x(right);
    let x = r.with_min_x(right);
    let id = ui.scope_id().with("mini-jam");
    let open = widgets::named(ui.interact(body, id, Sense::click()), &name)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| details(app, ui, &name));
    let hide = crate::tr!("jam-mini-hide");
    let close = widgets::named(ui.interact(x, id.with("hide"), Sense::click()), hide)
        .on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hide);
    let accent = app.accent_color();
    ui.painter().rect_filled(r, 17.0, theme::with_alpha(accent, if open.hovered() { 0.23 } else { 0.13 }));
    let center = pos2(r.left() + 18.0, r.center().y);
    if let Some(host) = app.jam.members.iter().find(|m| m.id == app.jam.host) {
        cat::paint(ui, Rect::from_center_size(center, Vec2::splat(26.0)), &host.profile, None, app.playing() && !app.jam.reconnecting);
    } else {
        icon_at(ui, center, icon::USERS, 17.0, accent);
    }
    if width > COMPACT {
        text_at_elided(ui, r.left_center() + vec2(38.0, -8.0), &name, theme::semibold(13.0), theme::text(), width - 70.0);
    }
    let cross = x.center() - vec2(2.0, 0.0);
    if close.hovered() { ui.painter().circle_filled(cross, 11.0, theme::glass(0.13)); }
    icon_at(ui, cross, icon::X, 14.0, theme::text_dim());
    widgets::focus_ring(ui, &open, body, 15.0);
    widgets::focus_ring(ui, &close, x, 15.0);
    if close.clicked() {
        app.jam_hidden = true;
    } else if open.clicked() {
        app.actions.push(Action::Go(Page::Jam));
    }
}

fn details(app: &App, ui: &mut Ui, name: &str) {
    ui.set_width(232.0);
    ui.label(RichText::new(name).font(theme::bold(16.0)));
    if !app.jam.welcomed { return; }
    if app.jam.reconnecting || app.jam.waiting_host() {
        ui.label(crate::tr!("jam-reconnecting"));
        return;
    }
    ui.label(crate::tr!("jam-listening-count", count = app.jam.member_count()));
    ui.add_space(5.0);
    if let Some(track) = app.current() {
        ui.horizontal(|ui| {
            let (art, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
            widgets::paint_cover(ui, art, &track.thumbs, 6.0, 1.0);
            let icon = if app.playing() { icon::PLAY } else { icon::PAUSE };
            icon_at(ui, art.right_center() + vec2(12.0, 0.0), icon, 13.0, app.accent_color());
            ui.add_space(22.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(&track.title).font(theme::semibold(14.0)));
                ui.label(RichText::new(track.artist_line()).font(theme::regular(13.0)));
            });
        });
    } else {
        ui.label(crate::tr!("player-nothing-playing"));
    }
}

pub(in crate::ui) fn restore(app: &mut App, ui: &mut Ui) {
    if app.jam_hidden && app.jam.active() {
        ui.add_space(8.0);
        if widgets::chip(ui, crate::tr!("jam-mini-show"), false).clicked() {
            app.jam_hidden = false;
        }
    }
}

#[test]
fn narrow_windows_keep_both_buttons_without_squeezing_the_label() {
    assert_eq!(chip_width(75.0), COMPACT);
    assert_eq!(chip_width(145.0), 145.0);
    assert_eq!(chip_width(600.0), FULL);
}
