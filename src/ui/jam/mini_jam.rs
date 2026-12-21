//! A shortcut, not a second player. The dismiss button has its own hit target
//! so closing the chip can never navigate, pause playback or leave the room.
use super::{App, Entry, Page, Session, cat, room};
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
    if s.reconnecting || s.waiting_host() { return crate::tr!("jam-reconnecting").into(); }
    if !s.welcomed { return crate::tr!("jam-connecting").into(); }
    s.members.iter().find(|m| m.id == s.host)
        .map(|host| crate::tr!("jam-mini-title", name = host.name.as_str()))
        .unwrap_or_else(|| crate::tr!("jam-reconnecting").into())
}

fn picked_by<'a>(s: &'a Session, entry: &'a Entry) -> Option<&'a str> {
    // Tracks already playing when the jam starts come from the host's queue.
    if entry.jam.is_none() {
        return s.members.iter().find(|m| m.id == s.host).map(|m| m.name.as_str());
    }
    room::added_by(s, entry)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slide { Track, PickedBy, Room, Listeners }

impl Slide {
    fn first(has_track: bool) -> Self {
        if has_track { Self::Track } else { Self::Room }
    }

    fn next(self, has_track: bool, has_picker: bool) -> Self {
        match self {
            Self::Track if has_picker => Self::PickedBy,
            Self::Track | Self::PickedBy => Self::Room,
            Self::Room => Self::Listeners,
            Self::Listeners => Self::first(has_track),
        }
    }
}

#[derive(Clone, Copy)]
struct Ticker {
    key: egui::Id,
    slide: Slide,
    since: f64,
    paused: Option<f64>,
}

// Hold both ends still so even the last word can be read before the next line rolls in.
const HOLD: f32 = 1.2;
const SCROLL_SPEED: f32 = 34.0;
const ROLL: f32 = 0.32;

fn motion(elapsed: f32, overflow: f32) -> (f32, f32, f32) {
    let distance = overflow.max(0.0);
    let end = (2.0 * HOLD + distance / SCROLL_SPEED).max(3.6);
    let offset = ((elapsed - HOLD) * SCROLL_SPEED).clamp(0.0, distance);
    let t = ((elapsed - end) / ROLL).clamp(0.0, 1.0);
    let wait = if offset == distance { end - elapsed } else { HOLD - elapsed };
    (offset, t * t * (3.0 - 2.0 * t), wait.max(1.0 / 30.0))
}

fn ticker(app: &App, ui: &mut Ui, area: Rect, name: &str, hovered: bool) {
    let entry = app.queue.current_entry();
    let track = entry.map(|e| &e.track);
    let picker = entry.and_then(|e| picked_by(&app.jam, e)).filter(|name| !name.trim().is_empty());
    let now = ui.input(|i| i.time);
    let id = ui.scope_id().with("jam-ticker");
    let key = id.with((app.jam.code(), track.map(|t| &t.id), picker));
    let mut state = ui.data(|d| d.get_temp::<Ticker>(id)).filter(|s| s.key == key)
        .unwrap_or(Ticker { key, slide: Slide::first(track.is_some()), since: now, paused: None });
    if !hovered && let Some(at) = state.paused.take() {
        state.since += now - at;
    }
    let elapsed = (state.paused.unwrap_or(now) - state.since) as f32;
    let color = theme::text();
    let accent = app.accent_color();
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(area));
    line.set_clip_rect(ui.clip_rect().intersect(area));
    let paint = |slide: Slide, time: f32, incoming: Option<f32>| {
        let text = match slide {
            Slide::Track => {
                let t = track.expect("the ticker resets when the track changes");
                let artist = t.artist_line();
                if artist.is_empty() { t.title.clone() } else { format!("{} — {artist}", t.title) }
            }
            Slide::PickedBy => crate::tr!("jam-mini-picked-by", name = picker.unwrap_or_default()),
            Slide::Room => name.to_owned(),
            Slide::Listeners => crate::tr!("jam-listening-count", count = app.jam.member_count()),
        };
        let g = widgets::galley(ui, &text, theme::semibold(13.0), color, f32::INFINITY);
        let left = area.left() + if matches!(slide, Slide::Track | Slide::Listeners) { 18.0 } else { 0.0 };
        let overflow = (g.size().x - (area.right() - left)).max(0.0);
        let (offset, roll, wait) = motion(time, overflow);
        let y = area.center().y + area.height() * incoming.map_or(-roll, |progress| 1.0 - progress);
        let center = pos2(area.left() + 6.0, y);
        match slide {
            Slide::Track if app.playing() => widgets::equalizer(&line, Rect::from_center_size(center, Vec2::splat(12.0)), now, true, accent),
            Slide::Track => widgets::pause_bars(&line, center, 6.0, accent),
            Slide::Listeners => icon_at(&line, center, icon::USERS, 13.0, accent),
            Slide::Room | Slide::PickedBy => {}
        }
        let x = left - if crate::bidi::rtl_base(&text) { overflow - offset } else { offset };
        line.painter().with_clip_rect(area.with_min_x(left)).galley(pos2(x, y - g.size().y / 2.0), g, color);
        (roll, wait)
    };
    let (progress, wait) = paint(state.slide, elapsed, None);
    if progress > 0.0 {
        let next = state.slide.next(track.is_some(), picker.is_some());
        paint(next, 0.0, Some(progress));
        if progress >= 1.0 {
            state.slide = next;
            state.since = now;
        }
    } else if hovered {
        state.paused.get_or_insert(now);
    }
    if state.paused.is_none() {
        ui.ctx().request_repaint_after_secs(wait);
    }
    ui.data_mut(|d| d.insert_temp(id, state));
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
        .on_hover_ui(|ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| details(app, ui, &name));
        });
    let hide = crate::tr!("jam-mini-hide");
    let close = widgets::named(ui.interact(x, id.with("hide"), Sense::click()), hide)
        .on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hide);
    let accent = app.accent_color();
    ui.painter().rect_filled(r, 17.0, theme::with_alpha(accent, if open.hovered() { 0.23 } else { 0.13 }));
    let center = pos2(r.left() + 18.0, r.center().y);
    if let Some(host) = app.jam.members.iter().find(|m| m.id == app.jam.host) {
        cat::paint(ui, Rect::from_center_size(center, Vec2::splat(26.0)), app.jam.member_profile(host), None, app.playing() && !app.jam.reconnecting);
    } else {
        icon_at(ui, center, icon::USERS, 17.0, accent);
    }
    if width > COMPACT {
        let area = Rect::from_center_size(r.center() + vec2(3.0, 0.0), vec2(width - 70.0, 24.0));
        if app.jam.connected() && !theme::anim_off() {
            ticker(app, ui, area, &name, open.hovered());
        } else {
            text_at_elided(ui, area.left_center() - vec2(0.0, 8.0), &name, theme::semibold(13.0), theme::text(), area.width());
        }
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
            ui.spacing_mut().item_spacing.x = 12.0;
            let (art, _) = ui.allocate_exact_size(Vec2::splat(60.0), Sense::hover());
            widgets::paint_cover(ui, art, &track.thumbs, 6.0, 1.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(&track.title).font(theme::semibold(14.0)));
                ui.label(RichText::new(track.artist_line()).font(theme::regular(13.0)));
            });
        });
    } else {
        ui.label(crate::tr!("player-nothing-playing"));
    }
}

#[test]
fn long_titles_pause_at_both_edges_and_short_ones_stay_put() {
    assert_eq!(motion(0.8, 68.0).0, 0.0);
    assert!((motion(HOLD + 1.0, 68.0).0 - 34.0).abs() < 0.001);
    assert_eq!(motion(3.8, 68.0).0, 68.0);
    assert_eq!(motion(3.8, 68.0).1, 0.0);
    assert_eq!(motion(5.0, 68.0).1, 1.0);
    assert_eq!(motion(3.0, 0.0).0, 0.0);
    assert!(motion(0.0, 0.0).2 > 3.0);
}

#[test]
fn slides_skip_missing_tracks_and_unknown_listeners() {
    assert_eq!(Slide::first(false), Slide::Room);
    assert_eq!(Slide::Room.next(false, false), Slide::Listeners);
    assert_eq!(Slide::Listeners.next(false, false), Slide::Room);
    assert_eq!(Slide::Listeners.next(true, true), Slide::Track);
    assert_eq!(Slide::Track.next(true, true), Slide::PickedBy);
    assert_eq!(Slide::PickedBy.next(true, true), Slide::Room);
    assert_eq!(Slide::Track.next(true, false), Slide::Room);
}

#[test]
fn ticker_credits_each_pick_and_the_host_for_the_starting_song() {
    use crate::jam::QueueEntry;
    let mut s = Session { host: "a".into(), ..Default::default() };
    s.members = serde_json::from_str(r#"[{"id":"a","name":"Gabriel A. S."},{"id":"b","name":"Bia"}]"#).unwrap();
    let starting = Entry::new(Default::default(), None);
    let guest = Entry::new(Default::default(), Some(QueueEntry::new("b".into(), Some("Bia".into()))));
    assert_eq!(picked_by(&s, &starting), Some("Gabriel A. S."));
    assert_eq!(picked_by(&s, &guest), Some("Bia"));
    s.members.pop();
    assert_eq!(picked_by(&s, &guest), Some("Bia"));
}

#[test]
fn narrow_windows_keep_both_buttons_without_squeezing_the_label() {
    assert_eq!(chip_width(75.0), COMPACT);
    assert_eq!(chip_width(145.0), 145.0);
    assert_eq!(chip_width(600.0), FULL);
}
