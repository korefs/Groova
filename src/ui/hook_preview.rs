//! Outside a jam the hook replaces playback for a moment. In a jam only the local
//! output hears a second stream; neither the queue nor the transport is involved.

use std::sync::atomic::Ordering;

use egui::{Context, Event, Id, Key, LayerId, Modifiers, PointerButton, RawInput, Rect, Response, Ui, vec2};

use crate::audio::{AudioCmd, PrivatePreview, PrivateState};
use crate::backend::Req;
use crate::model::Track;
use crate::theme::{self, icon};

use super::{App, mini, shell, widgets};

/// Passing over rows on the way somewhere doesn't start a preview of each.
const REST: f64 = 0.2;
/// Only explicit button holds wait. No backend work before the deadline.
const BUTTON_HOLD: f64 = 1.5;

#[derive(Clone, Copy)]
struct Hold {
    source: Gesture,
    deadline: f64,
}

fn row_id() -> Id {
    Id::unique("hook-preview-row")
}

fn playing_id() -> Id {
    Id::unique("hook-preview-playing")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gesture {
    Hover(Id),
    Pointer(Id),
    Key(Id, Key),
}

#[derive(Clone, Default)]
struct Targets {
    /// All visible song hit areas, not just the hovered one: Alt, move and press
    /// can arrive together, before egui has done the next hit test.
    rows: Vec<(LayerId, Rect)>,
    hovered: Option<(Id, Track)>,
    button: Option<(Hold, Track)>,
    held: Option<Hold>,
    pill: Option<Rect>,
}

#[derive(Clone, Copy, Default)]
struct Room {
    active: bool,
    ready: bool,
    hide_explicit: bool,
}

impl Room {
    fn allows(self, t: &Track) -> bool {
        self.ready && !(self.hide_explicit && t.explicit)
    }
}

struct Private {
    source: Gesture,
    id: String,
    title: String,
    handle: Option<PrivatePreview>,
    state: PrivateState,
}

#[derive(Default)]
pub(super) struct HookPreview {
    resting: Option<(String, f64)>,
    hover: Option<(Id, f64)>,
    hold: Option<Hold>,
    /// Outside a jam: a preview that ran its course doesn't start again meanwhile.
    on: Option<String>,
    private: Option<Private>,
    captured: [bool; egui::NUM_POINTER_BUTTONS],
    /// Leaving or reconnecting must not turn a held Alt into another preview,
    /// especially a regular one that pauses playback.
    wait_for_release: bool,
}

impl HookPreview {
    /// An automatic scroll can put another row under a stationary pointer,
    /// even for one frame before the scroll offset is clamped. Defer it until
    /// release, including while the preview is loading or has run its course.
    pub(super) fn defer_queue_scroll(&self) -> bool {
        self.private.is_some() || self.hover.is_some() || self.hold.is_some()
    }

    pub(super) fn cancel_private(&mut self) {
        self.private = None;
        self.hold = None;
        self.hover = None;
        self.resting = None;
        self.wait_for_release = true;
    }

    fn begin(&mut self, ctx: &Context, room: Room) -> Option<Track> {
        if room.active && (!room.ready || !ctx.input(|i| i.focused)) { self.cancel_private(); }
        if ctx.input(|i| i.focused && !i.modifiers.alt) { self.wait_for_release = false; }
        ctx.data_mut(|d| {
            d.insert_temp(row_id(), room);
            if room.active {
                let targets = d.get_temp_mut_or_default::<Targets>(row_id());
                targets.rows.clear();
                targets.hovered = None;
                targets.button = None;
                targets.pill = None;
                targets.held = self.hold;
            } else {
                d.remove::<Targets>(row_id());
            }
            d.remove_temp::<Track>(row_id())
        })
    }

    /// Remove the *press* before egui assigns it to a row, its drag grip, a
    /// floating play button or any nested link. Its release belongs to the same
    /// gesture even outside the row, without Alt, or after leaving the room.
    pub(super) fn filter(&mut self, ctx: &Context, raw: &mut RawInput, jam: bool) {
        if raw.viewport_id != egui::ViewportId::ROOT { return; }
        let (mut mods, mut focused) = ctx.input(|i| (i.modifiers, i.focused));
        raw.events.retain(|e| {
            match e {
                Event::ModifiersChanged(m) => {
                    // A release may be followed by a fresh Option press in this
                    // very batch. Never count the synthetic reset on focus loss.
                    if focused && !m.alt { self.wait_for_release = false; }
                    mods = *m;
                }
                Event::WindowFocused(true) => focused = true,
                Event::WindowFocused(false) => {
                    focused = false;
                    mods = Modifiers::NONE;
                    if jam { self.cancel_private(); }
                }
                Event::PointerButton { pos, button, pressed, modifiers } if !matches!(button, PointerButton::Extra1 | PointerButton::Extra2) => {
                    let captured = &mut self.captured[*button as usize];
                    if !pressed { return !std::mem::take(captured); }
                    *captured = false;
                    if jam && (*modifiers == Modifiers::ALT || (modifiers.is_none() && mods == Modifiers::ALT)) {
                        let top = ctx.layer_id_at(*pos);
                        *captured = ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).rows.iter()
                            .any(|(layer, rect)| rect.contains(*pos) && top.is_none_or(|l| *layer == l)));
                    }
                    return !*captured;
                }
                _ => {}
            }
            true
        });
    }
}

fn screen_rect(resp: &Response) -> Rect {
    let rect = resp.interact_rect;
    resp.ctx.layer_transform_to_global(resp.layer_id).map_or(rect, |transform| transform * rect)
}

/// Record the whole hit area, including nested controls and drag grips, even
/// when the device or the room isn't ready to play a preview.
pub(super) fn capture_area(resp: &Response) {
    let rect = screen_rect(resp);
    if resp.visible() && rect.is_positive() {
        resp.ctx.data_mut(|d| {
            if d.get_temp::<Room>(row_id()).is_some_and(|room| room.active) {
                d.get_temp_mut_or_default::<Targets>(row_id()).rows.push((resp.layer_id, rect));
            }
        });
    }
}

/// `regular` keeps the original set of previewable rows outside a room. In
/// a room the shared song can change independently of the song under Alt.
pub(super) fn row(resp: &Response, t: &Track, regular: bool) -> bool {
    target(resp, t, regular, resp.id)
}

/// The ordinary play/pause hit id includes the current song. The audition
/// belongs to the cover, not to the playback generation behind it.
pub(super) fn playing_cover(resp: &Response, t: &Track, scope: Id) {
    target(resp, t, false, scope.with("playing-cover"));
}

pub(super) fn pill_bounds(ctx: &Context, rect: Rect) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).pill = Some(rect));
}

fn target(resp: &Response, t: &Track, regular: bool, id: Id) -> bool {
    let ctx = &resp.ctx;
    let room = ctx.data(|d| d.get_temp::<Room>(row_id())).unwrap_or_default();
    if room.active {
        capture_area(resp);
        if room.allows(t) && resp.enabled() && resp.visible()
            && let Some(at) = ctx.input(|i| i.pointer.hover_pos().filter(|_| i.modifiers == Modifiers::ALT && !i.pointer.any_down()))
            && screen_rect(resp).contains(at) && ctx.layer_id_at(at).is_none_or(|l| l == resp.layer_id)
        {
            ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).hovered = Some((id, t.clone())));
        }
    } else if regular && ctx.input(|i| i.modifiers.alt) && widgets::pointer_on(resp) {
        ctx.data_mut(|d| d.insert_temp(row_id(), t.clone()));
    }
    ctx.data(|d| d.get_temp::<String>(playing_id())).is_some_and(|id| id == t.id)
}

pub(super) fn available(ui: &Ui, t: &Track) -> bool {
    ui.data(|d| d.get_temp::<Room>(row_id())).is_some_and(|room| room.allows(t))
}

/// The release isn't a menu action. Require a fresh press so moving off and
/// back, tabbing between buttons or auto-repeat can't start another preview.
pub(super) fn button(resp: Response, t: &Track) {
    let ctx = &resp.ctx;
    let id = resp.id.with(&t.id);
    let rect = screen_rect(&resp);
    let pointer = widgets::pointer_on(&resp) && ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| rect.contains(p)));
    let focus = resp.has_focus();
    let held = ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).held);
    let hold = ctx.input(|i| {
        if !resp.enabled() || !i.focused { return None; }
        let arm = |source, pressed| {
            if pressed { Some(Hold { source, deadline: i.time + BUTTON_HOLD }) }
            else { held.filter(|h| h.source == source) }
        };
        if pointer && i.pointer.primary_down() {
            let pressed = i.pointer.primary_pressed() && resp.is_pointer_button_down_on();
            if !pressed && i.raw.events.iter().any(|e| matches!(e, Event::PointerGone) || matches!(e, Event::PointerMoved(p) if !rect.contains(*p))) {
                return None;
            }
            if let Some(h) = arm(Gesture::Pointer(id), pressed) { return Some(h); }
        }
        if focus && i.modifiers.is_none() {
            for key in [Key::Space, Key::Enter] {
                let pressed = i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, repeat: false, modifiers, .. } if *k == key && modifiers.is_none()));
                if i.key_down(key) && let Some(h) = arm(Gesture::Key(id, key), pressed) { return Some(h); }
            }
        }
        None
    });
    let hint = crate::tr!("jam-preview-hint");
    ctx.accesskit_node_builder(resp.id, |node| node.set_description(hint));
    if let Some(hold) = hold {
        if matches!(hold.source, Gesture::Pointer(_)) { ctx.stop_dragging(); }
        let left = hold.deadline - ctx.input(|i| i.time);
        if left > 0.0 {
            widgets::hold_hint(ctx, &resp, crate::tr!("jam-preview-hold"));
            ctx.request_repaint_after_secs(left as f32);
        }
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).button = Some((hold, t.clone())));
    } else {
        resp.on_hover_text(hint);
    }
}

fn ready(app: &App, ctx: &Context) -> bool {
    app.jam.connected() && !app.destination.is_remote() && !app.window_hidden && app.mini.layout(ctx) != mini::Layout::Blank
}

/// Before layout, including logic-only frames while the window is hidden.
pub(super) fn tick(app: &mut App, ctx: &Context) {
    let room = Room { active: app.jam.active(), ready: ready(app, ctx), hide_explicit: app.hide_explicit };
    let st = &mut app.hook_preview;
    let row = st.begin(ctx, room);
    let alt = shell::alt_alone(ctx);
    if room.active { return; }
    let now = ctx.input(|i| i.time);
    let row = row.filter(|_| !st.wait_for_release);
    match &row {
        Some(t) if st.resting.as_ref().is_some_and(|(id, _)| *id == t.id) => {}
        Some(t) => st.resting = Some((t.id.clone(), now)),
        None => st.resting = None,
    }
    let rested = st.resting.as_ref().map_or(0.0, |(_, since)| now - since);
    let want = row.filter(|_| alt && rested >= REST);
    if want.as_ref().map(|t| &t.id) != st.on.as_ref() {
        end_regular(app);
        if let Some(t) = want {
            let seq = app.audio.status.preview_seq.fetch_add(1, Ordering::Relaxed) + 1;
            log::info!("hook preview of {} asked for", t.id);
            app.hook_preview.on = Some(t.id.clone());
            app.backend.request(Req::HookPreview { track: t, seq });
        }
    }
    let st = &app.hook_preview;
    let playing = st.on.clone().filter(|_| app.audio.status.previewing.load(Ordering::Relaxed));
    set_playing(ctx, playing);
    if st.on.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    } else if st.resting.is_some() && rested < REST {
        ctx.request_repaint_after_secs((REST - rested) as f32);
    }
}

/// End a regular preview *before* opening a connection, never as part of
/// starting or stopping a private one.
pub(super) fn end_regular(app: &mut App) {
    if app.hook_preview.on.take().is_some() {
        app.audio.status.preview_seq.fetch_add(1, Ordering::Relaxed);
        app.audio.send(AudioCmd::EndPreview);
    }
}

fn set_playing(ctx: &Context, playing: Option<String>) {
    ctx.data_mut(|d| match playing {
        Some(id) => { d.insert_temp(playing_id(), id); },
        None => d.remove::<String>(playing_id()),
    });
}

impl HookPreview {
    /// Resolve this pass's hit: leaving the area or closing the menu drops the
    /// guard immediately. A row can change under a stationary pointer when the
    /// room advances. Keep the original excerpt until the gesture changes.
    fn next(&mut self, ctx: &Context) -> Option<(Gesture, Track)> {
        let (hovered, button) = ctx.data_mut(|d| {
            let targets = d.get_temp_mut_or_default::<Targets>(row_id());
            (targets.hovered.take(), targets.button.take())
        });
        self.hold = button.as_ref().map(|(hold, _)| *hold);
        let want = if let Some((hold, track)) = button {
            self.hover = None;
            (ctx.input(|i| i.time) >= hold.deadline).then_some((hold.source, track))
        } else if let Some((id, track)) = hovered.filter(|_| !self.wait_for_release) {
            let now = ctx.input(|i| i.time);
            let (last, since) = self.hover.get_or_insert((id, now));
            if *last != id {
                *last = id;
                *since = now;
            }
            let left = REST - (now - *since);
            if left > 0.0 { ctx.request_repaint_after_secs(left as f32); }
            (shell::alt_alone(ctx) && left <= 0.0).then_some((Gesture::Hover(id), track))
        } else {
            self.hover = None;
            None
        };
        if want.as_ref().map(|(source, _)| *source) == self.private.as_ref().map(|p| p.source) {
            return None;
        }
        self.private = None;
        want
    }
}

pub(super) fn finish(app: &mut App, ctx: &Context) {
    if !app.jam.active() { return; }
    if !ready(app, ctx) || !ctx.input(|i| i.focused) {
        app.hook_preview.cancel_private();
        set_playing(ctx, None);
        return;
    }
    let st = &mut app.hook_preview;
    if let Some((source, track)) = st.next(ctx) {
        st.private = Some(Private {
            source, id: track.id.clone(), title: track.title.clone(),
            handle: Some(app.backend.private_preview(track)), state: PrivateState::Loading,
        });
    }
    let Some(p) = &mut st.private else {
        set_playing(ctx, None);
        return;
    };
    if let Some(handle) = &p.handle {
        p.state = handle.state();
        if matches!(p.state, PrivateState::Finished | PrivateState::Failed) {
            // Keep the result, not the handle, until the gesture ends.
            p.handle = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
    set_playing(ctx, (p.state == PrivateState::Playing).then(|| p.id.clone()));
    player(ctx, p, app.accent);
}

fn player(ctx: &Context, p: &Private, accent: egui::Color32) {
    let status = match p.state {
        PrivateState::Loading => crate::tr!("jam-preview-loading"),
        PrivateState::Playing => crate::tr!("jam-preview-playing"),
        PrivateState::Finished => crate::tr!("jam-preview-finished"),
        PrivateState::Failed => crate::tr!("jam-preview-failed"),
    };
    let pill = ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).pill);
    let screen = pill.unwrap_or_else(|| ctx.content_rect().shrink(12.0));
    let size = vec2(screen.width().min(318.0), screen.height().min(62.0));
    let mut pos = screen.right_top() - vec2(size.x, 0.0);
    if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|at| Rect::from_min_size(pos, size).expand(8.0).contains(at)) {
        pos = screen.left_bottom() - vec2(0.0, size.y);
    }
    // Never steal the hover which keeps the preview alive.
    egui::Area::new(Id::unique("private-preview")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{} · {status}", p.title)));
        widgets::soft_shadow(ui, r, 14.0, 18.0, 0.25);
        ui.painter().rect_filled(r, 14.0, theme::menu_fill_solid());
        ui.painter().rect_stroke(r, 14.0, egui::Stroke::new(1.0, theme::glass(0.14)), egui::StrokeKind::Inside);
        let center = r.left_center() + vec2(31.0, 0.0);
        ui.painter().circle_filled(center, 20.0, accent);
        widgets::icon_at(ui, center, icon::HEADPHONES, 20.0, theme::on_fill(accent));
        widgets::text_at_elided(ui, r.min + vec2(62.0, 11.0), &p.title, theme::semibold(15.0), theme::text(), r.width() - 76.0);
        widgets::text_at_elided(ui, r.min + vec2(62.0, 33.0), status, theme::regular(13.0), theme::text_dim(), r.width() - 76.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Sense, pos2};

    fn press(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
    }

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
    }

    // A row, its drag grip, a clickable cover, and a nested hold button like
    // Up next. Replace only the backend: a failed request leaves its result
    // visible but never owns audio, making accidental retries easy to count.
    struct Harness {
        ctx: Context,
        st: HookPreview,
        room: Room,
        track: Track,
        time: f64,
        starts: usize,
        clicks: usize,
        hint: bool,
        drag: Option<crate::ui::row_drag::RowDrag>,
    }

    impl Harness {
        fn new() -> Self {
            let mut h = Self {
                ctx: Context::default(), st: HookPreview::default(),
                room: Room { active: true, ready: true, hide_explicit: false },
                track: Track { id: "first".into(), ..Default::default() },
                time: 0.0, starts: 0, clicks: 0, hint: false, drag: None,
            };
            let mut fonts = egui::FontDefinitions::default();
            let fallback = fonts.families[&egui::FontFamily::Proportional].clone();
            fonts.families.insert(theme::semibold(12.0).family, fallback);
            h.ctx.set_fonts(fonts);
            h.frame(vec![]);
            h.frame(vec![]);
            h
        }

        fn frame(&mut self, events: Vec<Event>) {
            let ctx = self.ctx.clone();
            let focused = events.iter().rev().find_map(|e| match e { Event::WindowFocused(on) => Some(*on), _ => None }).unwrap_or(true);
            let mut raw = RawInput {
                focused,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                time: Some(self.time), events, ..Default::default()
            };
            self.time += 0.05;
            self.st.filter(&ctx, &mut raw, self.room.active);
            let mut output = ctx.run_ui(raw, |ui| {
                self.st.begin(&ctx, self.room);
                shell::alt_alone(&ctx);
                crate::ui::row_drag::grip(ui, &mut self.drag, Id::unique("list"), 0, &self.track);
                let (r, resp) = ui.allocate_exact_size(vec2(380.0, 56.0), Sense::click());
                row(&resp, &self.track, true);
                let cover = ui.interact(r.with_max_x(60.0), Id::unique("cover"), Sense::click());
                if resp.clicked() || cover.clicked() || resp.double_clicked() || cover.double_clicked() {
                    self.clicks += 1;
                }
                if available(ui, &self.track) {
                    button(ui.interact(r.with_min_x(240.0), Id::unique("listen"), Sense::click()), &self.track);
                }
                if self.room.active && let Some((source, t)) = self.st.next(&ctx) {
                    self.starts += 1;
                    self.st.private = Some(Private { source, id: t.id, title: t.title, handle: None, state: PrivateState::Failed });
                }
            });
            self.hint = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == crate::tr!("jam-preview-hold")));
            output.textures_delta.clear();
        }
    }

    #[test]
    fn fast_alt_double_click_and_drag_never_reach_the_row_or_its_grip() {
        for at in [pos2(32.0, 26.0), pos2(120.0, 26.0), pos2(300.0, 26.0)] {
            let mut h = Harness::new();
            h.frame(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at), press(at, true, Modifiers::ALT)]);
            h.frame(vec![press(at, false, Modifiers::ALT)]);
            h.frame(vec![press(at, true, Modifiers::ALT), press(at, false, Modifiers::ALT)]);
            h.frame(vec![press(at, true, Modifiers::ALT)]);
            h.frame(vec![Event::ModifiersChanged(Modifiers::NONE), Event::PointerMoved(pos2(80.0, 144.0))]);
            assert!(h.drag.is_none());
            assert!(!h.ctx.input(|i| i.pointer.any_down()));
            h.room = Room::default();
            h.frame(vec![press(pos2(80.0, 144.0), false, Modifiers::NONE)]);
            assert!(!h.ctx.input(|i| i.pointer.any_released()));
            assert_eq!((h.clicks, h.starts), (0, 0));
        }
    }

    #[test]
    fn only_unmodified_alt_in_a_room_owns_the_click() {
        let at = pos2(120.0, 26.0);
        for (jam, mods) in [(true, Modifiers::NONE), (true, Modifiers::ALT | Modifiers::SHIFT), (false, Modifiers::ALT)] {
            let mut h = Harness::new();
            h.room.active = jam;
            h.room.ready = jam;
            h.frame(vec![Event::ModifiersChanged(mods), Event::PointerMoved(at), press(at, true, mods)]);
            h.frame(vec![press(at, false, mods)]);
            assert_eq!((h.clicks, h.starts), (1, 0));
        }
    }

    #[test]
    fn hover_is_one_request_even_after_failure_or_a_shared_song_change() {
        let mut h = Harness::new();
        let at = pos2(40.0, 24.0);
        h.frame(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at)]);
        assert_eq!(h.starts, 0);
        h.time += 0.4;
        h.frame(vec![]);
        h.track.id = "second".into();
        h.time += 1.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        assert_eq!(h.st.private.as_ref().unwrap().id, "first");
        h.frame(vec![Event::PointerGone]);
        assert!(h.st.private.is_none());
        h.frame(vec![Event::PointerMoved(at)]);
        h.time += 0.4;
        h.frame(vec![]);
        assert_eq!(h.starts, 2);
        h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(h.st.private.is_none());
    }

    #[test]
    fn queue_follow_waits_for_release_even_if_the_excerpt_has_ended() {
        let mut h = Harness::new();
        assert!(!h.st.defer_queue_scroll());
        h.frame(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(pos2(90.0, 26.0))]);
        assert!(h.st.defer_queue_scroll());
        h.time += 0.4;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        assert!(h.st.defer_queue_scroll());
        h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(!h.st.defer_queue_scroll());

        let at = pos2(300.0, 26.0);
        h.frame(vec![Event::PointerMoved(at), press(at, true, Modifiers::NONE)]);
        assert!(h.st.defer_queue_scroll());
        h.frame(vec![press(at, false, Modifiers::NONE)]);
        assert!(!h.st.defer_queue_scroll());
    }

    #[test]
    fn a_shortcut_or_reconnection_requires_fresh_alt() {
        let mut h = Harness::new();
        h.frame(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(pos2(90.0, 26.0)), key(Key::ArrowLeft, true), key(Key::ArrowLeft, false)]);
        assert!(h.ctx.input(|i| i.key_pressed(Key::ArrowLeft)));
        h.time += 1.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 0);
        h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        h.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
        h.time += 0.4;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        h.room.ready = false;
        h.frame(vec![]);
        assert!(h.st.private.is_none());
        h.room.ready = true;
        h.frame(vec![]);
        h.time += 1.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
    }

    #[test]
    fn repeated_option_and_button_gestures_survive_navigation_focus_and_expiry() {
        let mut h = Harness::new();
        h.ctx.set_os(egui::os::OperatingSystem::Mac);
        let at = pos2(90.0, 26.0);
        let button = pos2(300.0, 26.0);
        for cycle in 0..100 {
            let option = if cycle % 2 == 0 { Key::AltLeft } else { Key::AltRight };
            h.frame(vec![Event::PointerMoved(at), key(option, true), Event::ModifiersChanged(Modifiers::ALT)]);
            h.time += 0.3;
            h.frame(vec![]);
            assert_eq!(h.starts, 2 * cycle + 1);
            h.st.private.as_mut().unwrap().state = PrivateState::Finished;
            h.time += 16.0;
            h.frame(vec![]);
            assert_eq!(h.starts, 2 * cycle + 1);
            h.frame(vec![Event::WindowFocused(false), Event::PointerGone]);
            h.track.id = format!("page-{cycle}");
            h.frame(vec![Event::WindowFocused(true), Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at)]);
            h.time += 1.0;
            h.frame(vec![]);
            assert!(h.st.private.is_none());
            h.frame(vec![key(option, false), Event::ModifiersChanged(Modifiers::NONE)]);
            h.frame(vec![Event::PointerMoved(button), press(button, true, Modifiers::NONE)]);
            h.time += 1.6;
            h.frame(vec![]);
            h.frame(vec![press(button, false, Modifiers::NONE)]);
            assert_eq!((h.starts, h.clicks), (2 * cycle + 2, 0));
        }
    }

    #[test]
    fn option_recovers_when_modifier_flags_clear_without_a_matching_key_up() {
        let mut h = Harness::new();
        h.ctx.set_os(egui::os::OperatingSystem::Mac);
        let at = pos2(90.0, 26.0);
        let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
        h.frame(vec![Event::PointerMoved(at), Event::ModifiersChanged(Modifiers::ALT)]);
        h.time += 0.3;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        h.frame(vec![key(Key::SuperLeft, true), Event::ModifiersChanged(cmd | Modifiers::ALT)]);
        assert!(h.st.private.is_none());
        h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        // Current flags say Command is up; the separate physical event was lost.
        for cycle in 0..3 {
            h.frame(vec![Event::PointerMoved(at), Event::ModifiersChanged(Modifiers::ALT)]);
            h.time += 0.3;
            h.frame(vec![]);
            assert_eq!(h.starts, cycle + 2);
            h.frame(vec![Event::ModifiersChanged(Modifiers::NONE), Event::PointerGone]);
        }
    }

    #[test]
    fn focus_reset_is_not_an_option_release_and_chords_still_block() {
        let mut h = Harness::new();
        let alt = Event::ModifiersChanged(Modifiers::ALT);
        let up = Event::ModifiersChanged(Modifiers::NONE);
        h.frame(vec![Event::PointerMoved(pos2(90.0, 26.0)), alt.clone()]);
        h.frame(vec![Event::WindowFocused(false), up.clone(), Event::WindowFocused(true), alt.clone()]);
        h.time += 2.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 0);
        for extra in [Modifiers::MAC_CMD | Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::CTRL] {
            h.frame(vec![up.clone(), alt.clone(), Event::ModifiersChanged(Modifiers::ALT | extra), alt.clone()]);
            h.time += 1.0;
            h.frame(vec![]);
            assert_eq!(h.starts, 0);
        }
        h.frame(vec![up, alt]);
        h.time += 0.25;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
    }

    #[test]
    fn a_release_and_new_option_in_one_pass_end_the_shortcut_and_reconnect_latches() {
        let mut h = Harness::new();
        let alt = Event::ModifiersChanged(Modifiers::ALT);
        let up = Event::ModifiersChanged(Modifiers::NONE);
        h.frame(vec![Event::PointerMoved(pos2(90.0, 26.0)), alt.clone(), key(Key::ArrowLeft, true), key(Key::ArrowLeft, false)]);
        h.time += 1.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 0);
        for expected in 1..=2 {
            h.frame(vec![up.clone(), alt.clone()]);
            h.time += 0.3;
            h.frame(vec![]);
            assert_eq!(h.starts, expected);
            h.room.ready = false;
            h.frame(vec![]);
            h.room.ready = true;
            h.time += 1.0;
            h.frame(vec![]);
            assert!(h.st.private.is_none());
        }
    }

    #[test]
    fn button_requires_an_unbroken_hold_and_release_always_wins() {
        let at = pos2(300.0, 26.0);
        for input in [None, Some(Key::Space), Some(Key::Enter)] {
            let event = |down| input.map_or_else(|| press(at, down, Modifiers::NONE), |k| key(k, down));
            for ms in [1499, 1500, 1501] {
                for release in [true, false] {
                    let mut h = Harness::new();
                    if input.is_some() {
                        h.ctx.memory_mut(|m| m.request_focus(Id::unique("listen")));
                        h.frame(vec![]);
                    }
                    h.time = 1.0;
                    h.frame(vec![Event::PointerMoved(at), event(true)]);
                    assert!(h.hint && h.starts == 0);
                    h.time = 1.0 + f64::from(ms) / 1000.0;
                    h.frame(if release { vec![event(false)] } else { vec![] });
                    let starts = usize::from(!release && ms >= 1500);
                    assert_eq!(h.starts, starts, "{input:?} {ms} release={release}");
                    assert_eq!(h.hint, !release && ms < 1500);
                    if !release { h.frame(vec![event(false)]); }
                    h.time += 20.0;
                    h.frame(vec![]);
                    assert!(!h.hint && h.st.private.is_none() && h.st.hold.is_none());
                    assert_eq!((h.starts, h.clicks), (starts, 0));
                }
            }
        }
    }

    #[test]
    fn interrupted_hold_never_starts_late() {
        let at = pos2(300.0, 26.0);
        for reason in ["focus", "track", "leave", "rejoin"] {
            let mut h = Harness::new();
            h.frame(vec![Event::PointerMoved(at), press(at, true, Modifiers::NONE)]);
            let mut events = vec![];
            match reason {
                "focus" => events.push(Event::WindowFocused(false)),
                "track" => h.track.id = "another".into(),
                "leave" => events.extend([Event::PointerGone, Event::PointerMoved(at)]),
                _ => h.room.ready = false,
            }
            h.frame(events);
            h.room.ready = true;
            h.time += 2.0;
            h.frame(vec![Event::WindowFocused(true)]);
            assert!(!h.hint && h.st.hold.is_none());
            h.frame(vec![press(at, false, Modifiers::NONE)]);
            assert_eq!((h.starts, h.clicks), (0, 0), "{reason}");
        }
    }

    #[test]
    fn holding_the_button_never_clicks_the_parent_and_leaving_disarms_it() {
        let mut h = Harness::new();
        let at = pos2(300.0, 26.0);
        h.frame(vec![Event::PointerMoved(at), press(at, true, Modifiers::NONE)]);
        h.time += BUTTON_HOLD;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        h.frame(vec![Event::PointerMoved(pos2(120.0, 26.0))]);
        assert!(h.st.private.is_none());
        h.frame(vec![Event::PointerMoved(at)]);
        h.frame(vec![press(at, false, Modifiers::NONE)]);
        assert_eq!((h.starts, h.clicks), (1, 0));
        h.frame(vec![press(at, true, Modifiers::NONE)]);
        h.frame(vec![press(at, false, Modifiers::NONE)]);
        assert!(h.st.private.is_none());
        assert_eq!((h.starts, h.clicks), (1, 0));
    }

    #[test]
    fn keyboard_hold_ends_on_release_or_focus_loss_without_repeating() {
        for k in [Key::Space, Key::Enter] {
            let mut h = Harness::new();
            h.ctx.memory_mut(|m| m.request_focus(Id::unique("listen")));
            h.frame(vec![]);
            h.frame(vec![key(k, true)]);
            h.time += BUTTON_HOLD;
            h.frame(vec![key(k, true)]);
            assert_eq!(h.starts, 1);
            h.frame(vec![key(k, false)]);
            assert!(h.st.private.is_none());
            h.frame(vec![key(k, true)]);
            h.frame(vec![Event::WindowFocused(false)]);
            h.time += BUTTON_HOLD;
            h.frame(vec![Event::WindowFocused(true)]);
            assert_eq!(h.starts, 1);
            assert!(h.st.private.is_none() && !h.hint);
            assert_eq!(h.clicks, 0);
        }
    }
}
