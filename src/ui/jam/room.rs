//! The shared song comes first. The room permissions stay available without
//! pushing the listeners, next songs and recent activity below the fold.
use super::{App, Entry, Session, cat, dim, divider, guest_waiting_row, identity, pill, request_leave, section_label, setting_row, settings_card, toggle, upcoming};
use crate::theme::{self, icon};
use crate::ui::{Action, fmt_time, shell, widgets::{self, text_at}};
use egui::{Align2, Color32, Rect, Sense, Ui, Vec2, pos2, vec2};

fn title(s: &Session) -> String {
    s.members.iter().find(|m| m.id == s.host)
        .map(|host| crate::tr!("jam-room-title", name = host.name.as_str()))
        .unwrap_or_else(|| crate::tr!("nav-listen-together").to_owned())
}

pub(super) fn show(app: &mut App, ui: &mut Ui) {
    ui.add_space(12.0);
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let mut buttons = ui.new_child(egui::UiBuilder::new().max_rect(header).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let host = app.jam.is_host();
    let (label, desc, hint) = if host {
        (crate::tr!("jam-end-button"), crate::tr!("jam-end-desc"), crate::tr!("jam-end"))
    } else {
        (crate::tr!("jam-leave-button"), crate::tr!("jam-leave-desc"), crate::tr!("jam-leave"))
    };
    if pill(&mut buttons, label, Some(icon::LOG_OUT), false).on_hover_text(format!("{hint}\n{desc}")).clicked() {
        request_leave(app);
        if !host { return; }
    }
    buttons.add_space(6.0);
    if widgets::disclosure_button(&mut buttons, icon::SETTINGS, 18.0, crate::tr!("jam-room-controls"), app.jam.controls_open).clicked() {
        app.jam.controls_open = !app.jam.controls_open;
    }
    let mini_hint = if app.jam_hidden { crate::tr!("jam-mini-show") } else { crate::tr!("jam-mini-hide") };
    let mini_icon = if app.jam_hidden { icon::PIN } else { icon::PIN_OFF };
    if widgets::icon_button(&mut buttons, mini_icon, 18.0, mini_hint, !app.jam_hidden).clicked() {
        app.jam_hidden = !app.jam_hidden;
    }
    text_at(ui, header.left_top() + vec2(0.0, 3.0), &title(&app.jam), theme::bold(30.0), theme::text(), (buttons.cursor().right() - header.left() - 10.0).max(0.0));
    if app.jam.controls_open {
        settings_card(ui, |ui| permissions(app, ui));
    }
    ui.add_space(10.0);
    if !app.jam.welcomed || app.jam.reconnecting || app.jam.waiting_host() {
        ui.horizontal(|ui| {
            widgets::loader(ui);
            dim(ui, if app.jam.welcomed { crate::tr!("jam-reconnecting") } else { crate::tr!("jam-connecting") });
        });
    } else {
        now_playing(app, ui);
    }
    if !app.jam.local_dj { invite(app, ui); }
    if app.jam.connected() && app.jam.is_host() {
        super::twitch::panel(app, ui);
    }
    if !app.jam.welcomed { return; }
    // Give the profile editor a full row, even on a large display.
    let w = ui.available_width();
    if w >= 800.0 && app.jam.draft.is_none() {
        ui.horizontal_top(|ui| {
            let side = (w - 18.0) * 0.5;
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.vertical(|ui| {
                ui.set_width(side);
                identity::people(app, ui);
            });
            ui.add_space(18.0);
            ui.vertical(|ui| {
                ui.set_width(side);
                next_songs(app, ui);
            });
        });
    } else {
        identity::people(app, ui);
        next_songs(app, ui);
    }
    app.jam.feed.show(ui);
    ui.add_space(18.0);
}

fn invite(app: &mut App, ui: &mut Ui) {
    let Some(code) = app.jam.code().map(str::to_owned) else { return };
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let hint = if app.jam.is_host() { crate::tr!("jam-share-code") } else { crate::tr!("jam-you-joined") };
        if pill(ui, &code, Some(icon::COPY), false).on_hover_text(crate::tr!("jam-copy-code")).clicked() {
            app.share_pending = Some(code.clone());
            app.toast(crate::tr!("jam-code-copied"));
        }
        if pill(ui, crate::tr!("ui-copy-link"), Some(icon::LINK), true).on_hover_text(hint).clicked() {
            app.share_pending = Some(crate::jam::share_link(app.jam.server().unwrap_or_else(|| app.jam_server.effective()), &code));
            app.toast(crate::tr!("status-link-copied"));
        }
        let qr = pill(ui, crate::tr!("jam-invite-qr"), None, false);
        egui::Popup::menu(&qr).show(|ui| {
            let link = crate::jam::share_link(app.jam.server().unwrap_or_else(|| app.jam_server.effective()), &code);
            let image = ui.ctx().data_mut(|data| {
                data.get_temp_mut_or_insert_with(ui.scope_id().with(&link), || {
                    qrcode::QrCode::new(link.as_bytes()).ok().map(std::sync::Arc::new)
                }).clone()
            });
            if let Some(image) = image {
                // Leave four white modules on each edge for phone cameras.
                let size = image.width();
                let unit = (220.0 / (size + 8) as f32).floor().max(1.0);
                let (area, _) = ui.allocate_exact_size(egui::Vec2::splat((size + 8) as f32 * unit), egui::Sense::hover());
                ui.painter().rect_filled(area, 0, egui::Color32::WHITE);
                for y in 0..size {
                    for x in 0..size {
                        if image[(x, y)] == qrcode::Color::Dark {
                            let pos = area.min + egui::vec2((x + 4) as f32, (y + 4) as f32) * unit;
                            ui.painter().rect_filled(egui::Rect::from_min_size(pos, egui::Vec2::splat(unit)), 0, egui::Color32::BLACK);
                        }
                    }
                }
            } else {
                ui.label(link);
            }
        });
        if app.jam.members.len() > 1 && !app.jam.reconnecting && !app.jam.waiting_host() {
            if app.jam.direct == 0 {
                dim(ui, crate::tr!("jam-relay"));
            } else {
                dim(ui, &crate::tr!("jam-direct-count", count = app.jam.direct));
            }
        } else if app.jam.is_host() && app.jam.p2p_first && app.jam.members.len() == 1 {
            dim(ui, crate::tr!("jam-no-guests-expiry"));
        }
    });
}

// Resolve the exact occurrence, not the video ID. Keep the original label
// when the guest who queued this copy has already left the room.
pub(super) fn added_by<'a>(s: &'a Session, entry: &'a Entry) -> Option<&'a str> {
    let jam = entry.jam.as_ref()?;
    s.members.iter().find(|m| m.id == jam.owner).map(|m| m.name.as_str()).or(jam.by.as_deref())
}

fn now_playing(app: &App, ui: &mut Ui) {
    let w = ui.available_width();
    let accent = app.accent_color();
    let Some(entry) = app.queue.current_entry() else {
        let (r, _) = ui.allocate_exact_size(vec2(w, 106.0), Sense::hover());
        ui.painter().rect_filled(r, theme::panel_radius(), theme::with_alpha(accent, 0.09));
        let avatar = Rect::from_center_size(pos2(r.left() + 52.0, r.center().y), Vec2::splat(66.0));
        cat::paint(ui, avatar, &app.jam.profile, None, false);
        let line = if app.jam.is_host() || app.jam.queue { crate::tr!("jam-room-waiting") } else { crate::tr!("jam-room-waiting-guest") };
        text_at(ui, r.left_center() + vec2(102.0, -11.0), line, theme::semibold(17.0), theme::text(), (w - 112.0).max(0.0));
        return;
    };
    let t = &entry.track;
    let side = (w * 0.23).clamp(92.0, 160.0);
    let (r, card) = ui.allocate_exact_size(vec2(w, side.max(142.0) + 36.0), Sense::hover());
    crate::ui::hook_preview::row(&card, t, false);
    let p = ui.painter();
    p.rect_filled(r, theme::panel_radius(), theme::glass_panel(0.055));
    // Fade the album accent behind the cover, staying inside the rounded rim.
    let tint = theme::with_alpha(accent, 0.17);
    let split = r.left() + side * 0.65;
    let radius = theme::panel_radius();
    p.rect_filled(r.with_max_x(split), egui::CornerRadius { nw: radius, sw: radius, ne: 0, se: 0 }, tint);
    let art = Rect::from_center_size(pos2(r.left() + 18.0 + side / 2.0, r.center().y), Vec2::splat(side));
    shell::hgradient(p, r.with_min_x(split).with_max_x(r.right() - 20.0), tint, Color32::TRANSPARENT);
    widgets::paint_cover(ui, art, &t.thumbs, theme::corner(12.0), 1.0);
    let x = art.right() + 20.0;
    let y = r.center().y;
    let width = (r.right() - x - 22.0).max(0.0);
    let playing = app.playing();
    let state = if playing { crate::tr!("ui-now-playing") } else { crate::tr!("jam-room-paused") };
    widgets::equalizer(ui, Rect::from_min_size(pos2(x, y - 66.0), Vec2::splat(15.0)), ui.input(|i| i.time), playing, accent);
    text_at(ui, pos2(x + 24.0, y - 67.0), state, theme::semibold(13.0), theme::text_dim(), (width - 24.0).max(0.0));
    text_at(ui, pos2(x, y - 44.0), &t.title, theme::bold(if w < 520.0 { 20.0 } else { 26.0 }), theme::text(), width);
    text_at(ui, pos2(x, y - 10.0), &t.artist_line(), theme::regular(15.0), theme::text_dim(), width);
    if let Some(name) = added_by(&app.jam, entry) {
        text_at(ui, pos2(x, y + 13.0), &crate::tr!("player-added-by", name = name), theme::regular(13.0), theme::text_dim(), width);
    }
    let total = app.seek_length();
    let pos = app.seek_position(total);
    let bar = Rect::from_min_size(pos2(x, y + 42.0), vec2(width, 4.0));
    p.rect_filled(bar, 2.0, theme::glass(0.15));
    if total > 0.0 {
        p.rect_filled(bar.with_max_x(x + width * pos / total), 2.0, accent);
        for (align, x, secs) in [(Align2::LEFT_TOP, x, pos), (Align2::RIGHT_TOP, x + width, total)] {
            p.text(pos2(x, y + 52.0), align, fmt_time(secs as u32), theme::regular(12.0), theme::text_dim());
        }
    }
}

fn next_songs(app: &mut App, ui: &mut Ui) {
    section_label(ui, crate::tr!("ui-up-next"), None);
    settings_card(ui, |ui| {
        ui.add_space(6.0);
        if upcoming(app).is_empty() { dim(ui, crate::tr!("ui-empty-queue")); }
        let first = app.queue.index.map_or(0, |i| i + 1);
        for (i, entry) in app.queue.entries.iter().enumerate().skip(first).take(3) {
            let enabled = !app.jam.guest_without_control() && !app.jam.reconnecting && !app.jam.waiting_host();
            let sense = if enabled { Sense::click() } else { Sense::hover() };
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), sense);
            let t = &entry.track;
            let previewing = crate::ui::hook_preview::row(&resp, t, false);
            if enabled {
                let label = crate::tr!("player-play-item", title = t.title.as_str());
                let resp = widgets::named(resp, &label).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() { ui.painter().rect_filled(r.expand(2.0), 8.0, theme::glass(0.08)); }
                widgets::focus_ring(ui, &resp, r, 8.0);
                if resp.clicked() { app.actions.push(Action::QueueJump(i)); }
            }
            let art = Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), Vec2::splat(40.0));
            widgets::paint_cover(ui, art, &t.thumbs, 6.0, 1.0);
            if previewing {
                ui.painter().rect_filled(art, 6.0, theme::shade(0.45));
                widgets::equalizer(ui, art.shrink(10.0), ui.input(|i| i.time), true, Color32::WHITE);
            }
            let x = art.right() + 12.0;
            let mut end = r.right();
            if crate::ui::hook_preview::available(ui, t) {
                let mut row = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
                let label = crate::tr!("jam-preview");
                let button = if r.width() > widgets::pill_width(&row, label, Some(icon::HEADPHONES)) + 230.0 {
                    pill(&mut row, label, Some(icon::HEADPHONES), false)
                } else {
                    widgets::icon_button(&mut row, icon::HEADPHONES, 18.0, label, previewing)
                };
                end = button.rect.left() - 8.0;
                crate::ui::hook_preview::button(button, t);
            }
            let width = (end - x).max(0.0);
            let subtitle = added_by(&app.jam, entry).map_or_else(|| t.artist_line(), |name| crate::tr!("player-added-by", name = name));
            text_at(ui, pos2(x, r.center().y - 19.0), &t.title, theme::semibold(14.5), theme::text(), width);
            text_at(ui, pos2(x, r.center().y + 2.0), &subtitle, theme::regular(13.0), theme::text_dim(), width);
        }
        ui.add_space(6.0);
        let label = if app.queue_open { crate::tr!("player-hide-queue") } else { crate::tr!("player-show-queue") };
        if widgets::chip(ui, label, app.queue_open).clicked() { app.toggle_queue(); }
        ui.add_space(6.0);
    });
}

fn permissions(app: &mut App, ui: &mut Ui) {
    let host = app.jam.is_host();
    if host {
        let (mut queue, mut on) = (app.jam.queue, app.jam.control);
        setting_row(ui, crate::tr!("jam-allow-add"), Some(crate::tr!("jam-allow-add-desc")), |ui| {
            if toggle(ui, &mut queue, crate::tr!("jam-allow-add")).changed() {
                app.jam.set_control(on, queue);
            }
        });
        divider(ui);
        if app.jam.queue {
            if app.jam.browser_party && app.jam.connected() {
                let mut enabled = app.jam.browsers.is_some();
                setting_row(ui, crate::tr!("jam-browser-party"), Some(crate::tr!("jam-browser-party-desc")), |ui| {
                    if toggle(ui, &mut enabled, crate::tr!("jam-browser-party")).changed() {
                        super::browser_party::set_enabled(&mut app.jam, enabled);
                    }
                });
                divider(ui);
            }
            guest_waiting_row(app, ui);
            divider(ui);
        }
        let desc = if app.jam.party && queue { crate::tr!("jam-control-party-desc") } else { crate::tr!("jam-allow-control-desc") };
        setting_row(ui, crate::tr!("jam-allow-control"), Some(desc), |ui| {
            if toggle(ui, &mut on, crate::tr!("jam-allow-control")).changed() {
                app.jam.set_control(on, queue);
            }
        });
        if app.jam.party {
            divider(ui);
            let mut edit = app.jam.edit;
            setting_row(ui, crate::tr!("jam-allow-edit"), Some(crate::tr!("jam-allow-edit-desc")), |ui| {
                if toggle(ui, &mut edit, crate::tr!("jam-allow-edit")).changed() {
                    app.jam.edit = edit;
                    app.jam.set_control(edit || on, edit || queue);
                }
            });
        }
    } else {
        let desc = match (app.jam.queue, app.jam.control) {
            _ if app.jam.can_edit() => crate::tr!("jam-guest-edit"),
            _ if app.jam.can_play_now() => crate::tr!("jam-guest-play-now"),
            (true, true) => crate::tr!("jam-guest-can-do-both"),
            (true, false) => crate::tr!("jam-guest-can-add"),
            (false, true) => crate::tr!("jam-guest-can-control"),
            (false, false) => crate::tr!("jam-host-controls"),
        };
        setting_row(ui, crate::tr!("jam-follow-host"), Some(desc), |_| {});
    }
}

#[test]
fn credit_follows_each_request_even_after_a_rename_or_departure() {
    use crate::jam::QueueEntry;
    let mut s = Session::default();
    let first = Entry::new(Default::default(), Some(QueueEntry::new("one".into(), Some("Guest".into()))));
    let second = Entry::new(Default::default(), Some(QueueEntry::new("two".into(), None)));
    s.members.push(serde_json::from_str(r#"{"id":"one","name":"Bia"}"#).unwrap());
    assert_eq!(added_by(&s, &first), Some("Bia"));
    assert_eq!(added_by(&s, &second), None);
    s.members.clear();
    assert_eq!(added_by(&s, &first), Some("Guest"));
}
