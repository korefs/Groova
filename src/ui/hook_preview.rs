//! Outside a jam the hook replaces playback for a moment. In a jam only the local
//! output hears a second stream; neither the queue nor the transport is involved.

use std::time::Duration;

use egui::{Context, Event, Id, Key, LayerId, Modifiers, PointerButton, RawInput, Rect, Response, Ui, vec2};

use crate::audio::{AudioCmd, PreviewHandle, PreviewState};
use crate::backend::Req;
use crate::model::Track;
use crate::theme::{self, icon};

use super::{App, mini, shell, widgets};

/// A tap auditions two seconds of audio. Don't let a slow request start long after release.
pub(super) const MIN_PLAY: Duration = Duration::from_secs(2);
/// Only explicit button holds wait. No backend work before the deadline.
const BUTTON_HOLD: f64 = 1.5;
pub(super) const PREVIEW_KEY: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };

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
    tip: Option<Id>,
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

struct Card {
    track: Track,
    private: bool,
    state: PreviewState,
    elapsed: Duration,
}

struct Active {
    source: Gesture,
    requested: f64,
    handle: Option<PreviewHandle>,
    card: Card,
}

impl Active {
    fn refresh(&mut self) {
        if let Some(handle) = &self.handle {
            self.card.state = handle.state();
            self.card.elapsed = handle.elapsed();
            if matches!(self.card.state, PreviewState::Finished | PreviewState::Failed) {
                self.handle = None;
            }
        }
    }

    fn complete_tap(&self, now: f64) -> bool {
        matches!(self.source, Gesture::Hover(_)) && match self.card.state {
            PreviewState::Loading => now - self.requested < MIN_PLAY.as_secs_f64(),
            PreviewState::Playing => self.card.elapsed < MIN_PLAY,
            PreviewState::Failed | PreviewState::Finished => false,
        }
    }
}

#[derive(Default)]
pub(super) struct HookPreview {
    hold: Option<Hold>,
    active: Option<Active>,
    fading: Option<Card>,
    pub(super) tip_seen: bool,
    tip_hover: Option<(Id, f64)>,
    captured: [bool; egui::NUM_POINTER_BUTTONS],
    /// Leaving or reconnecting must not turn a held Alt into another preview,
    /// especially a regular one that pauses playback.
    wait_for_release: bool,
}

impl HookPreview {
    pub(super) fn load(tip_seen: bool) -> Self {
        Self { tip_seen, ..Default::default() }
    }

    /// An automatic scroll can put another row under a stationary pointer,
    /// even for one frame before the scroll offset is clamped. Defer it until
    /// release, including while the preview is loading or has run its course.
    pub(super) fn defer_queue_scroll(&self) -> bool {
        self.active.as_ref().is_some_and(|p| p.card.private) || self.hold.is_some()
    }

    pub(super) fn cancel_private(&mut self) {
        if self.active.as_ref().is_some_and(|p| p.card.private) { self.active = None; }
        self.fading = None;
        self.hold = None;
        self.wait_for_release = true;
    }

    fn begin(&mut self, ctx: &Context, room: Room) {
        if room.active && (!room.ready || !ctx.input(|i| i.focused)) { self.cancel_private(); }
        if ctx.input(|i| i.focused && !i.modifiers.alt) { self.wait_for_release = false; }
        ctx.data_mut(|d| {
            d.insert_temp(row_id(), room);
            let targets = d.get_temp_mut_or_default::<Targets>(row_id());
            targets.rows.clear();
            targets.hovered = None;
            targets.tip = None;
            targets.button = None;
            targets.pill = None;
            targets.held = self.hold;
        });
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
                    let alt = *modifiers == Modifiers::ALT || (modifiers.is_none() && mods == Modifiers::ALT);
                    // An Alt-click isn't a hover, even when the room captures
                    // the click before it reaches the row.
                    if alt { self.wait_for_release = true; }
                    if jam && alt {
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
    if room.active { capture_area(resp); }
    let eligible = if room.active { room.allows(t) } else { regular };
    if eligible && resp.enabled() && resp.visible()
        && let Some((at, mods)) = ctx.input(|i| i.pointer.hover_pos().filter(|_| !i.pointer.any_down()).map(|p| (p, i.modifiers)))
        && screen_rect(resp).contains(at) && ctx.layer_id_at(at).is_none_or(|l| l == resp.layer_id)
    {
        ctx.data_mut(|d| {
            let targets = d.get_temp_mut_or_default::<Targets>(row_id());
            if mods == Modifiers::ALT {
                let key = if room.active { id } else { row_id().with(&t.id) };
                targets.hovered = Some((key, t.clone()));
            } else if mods.is_none() && regular {
                targets.tip = Some(row_id().with(&t.id));
            }
        });
    }
    ctx.data(|d| d.get_temp::<String>(playing_id())).is_some_and(|id| id == t.id)
}

pub(super) fn available(ui: &Ui, t: &Track) -> bool {
    ui.data(|d| d.get_temp::<Room>(row_id())).is_some_and(|room| room.active && room.allows(t))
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
    let hint = crate::tr!("jam-preview-hint", key = PREVIEW_KEY);
    ctx.accesskit_node_builder(resp.id, |node| node.set_description(hint.as_str()));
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
    (!app.jam.active() || app.jam.connected()) && !app.destination.is_remote()
        && !app.window_hidden && app.mini.layout(ctx) != mini::Layout::Blank && ctx.input(|i| i.focused)
}

/// Before layout, including logic-only frames while the window is hidden.
pub(super) fn tick(app: &mut App, ctx: &Context) {
    let room = Room { active: app.jam.active(), ready: ready(app, ctx), hide_explicit: app.hide_explicit };
    if !room.ready {
        end_regular(app);
        app.hook_preview.tip_hover = None;
    }
    app.hook_preview.begin(ctx, room);
    // Track chords even outside the list. Only the replay graph needs a delay.
    shell::alt_alone(ctx, 0.0);
}

pub(super) fn end_regular(app: &mut App) {
    if app.hook_preview.active.as_ref().is_some_and(|p| !p.card.private) {
        app.hook_preview.active = None;
        app.audio.send(AudioCmd::EndPreview);
    }
}

impl HookPreview {
    /// Resolve the row on the same pass as the key press. In a room a shared
    /// song change can replace the track under a stationary pointer.
    fn next(&mut self, ctx: &Context) -> Option<(Gesture, Track)> {
        let (hovered, button) = ctx.data_mut(|d| {
            let targets = d.get_temp_mut_or_default::<Targets>(row_id());
            (targets.hovered.take(), targets.button.take())
        });
        self.hold = button.as_ref().map(|(hold, _)| *hold);
        let now = ctx.input(|i| i.time);
        let want = if let Some((hold, track)) = button {
            (now >= hold.deadline).then_some((hold.source, track))
        } else {
            hovered.filter(|_| !self.wait_for_release && shell::alt_alone(ctx, 0.0))
                .map(|(id, track)| (Gesture::Hover(id), track))
        };
        if let Some(active) = &mut self.active {
            active.refresh();
            if want.as_ref().is_some_and(|(source, _)| *source == active.source) { return None; }
            // Only an ordinary release gets a tail. New previews, clicks,
            // shortcuts and loss of focus take precedence over a tap.
            if want.is_none() && active.complete_tap(now)
                && ctx.input(|i| i.focused && i.modifiers.is_none() && !i.pointer.any_down()
                    && !i.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. })))
            {
                return None;
            }
            self.fading = self.active.take().map(|p| p.card);
        }
        want
    }

    /// After next(), only a tap can still be playing with the modifier up.
    /// Keep the hint out of the fading card and the one-time discovery toast.
    fn tap_hint(&self, ctx: &Context) -> Option<String> {
        let active = self.active.as_ref()?;
        (matches!(active.source, Gesture::Hover(_)) && active.card.state == PreviewState::Playing
            && active.card.elapsed < MIN_PLAY && ctx.input(|i| i.modifiers.is_none()))
            .then(|| crate::tr!("song-preview-hold-tip", key = PREVIEW_KEY))
    }

    /// Wait for a real hover, with a random delay so passing through a list
    /// doesn't always produce a tip at the same point.
    fn tip_due(&mut self, ctx: &Context, row: Option<Id>) -> bool {
        use std::hash::BuildHasher;
        let Some(id) = row else { self.tip_hover = None; return false };
        if self.tip_seen { return false; }
        let now = ctx.input(|i| i.time);
        let due = match self.tip_hover {
            Some((last, due)) if last == id => due,
            _ => {
                let jitter = std::collections::hash_map::RandomState::new().hash_one(id) % 800;
                let due = now + 0.5 + jitter as f64 / 1000.0;
                self.tip_hover = Some((id, due));
                due
            }
        };
        let left = due - now;
        if left > 0.0 {
            ctx.request_repaint_after_secs(left as f32);
            return false;
        }
        self.tip_seen = true;
        true
    }
}

pub(super) fn finish(app: &mut App, ctx: &Context) {
    let private = app.jam.active();
    if !ready(app, ctx) {
        end_regular(app);
        if private { app.hook_preview.cancel_private(); }
        ctx.data_mut(|d| d.remove_temp::<String>(playing_id()));
        return;
    }
    let st = &mut app.hook_preview;
    let regular = st.active.as_ref().is_some_and(|p| !p.card.private);
    let want = st.next(ctx);
    if regular && st.active.is_none() { app.audio.send(AudioCmd::EndPreview); }
    if let Some((source, track)) = want {
        let handle = if private {
            app.backend.private_preview(track.clone())
        } else {
            let (handle, ticket) = PreviewHandle::new(app.audio.status.preview_seq.clone());
            app.backend.request(Req::HookPreview { track: track.clone(), ticket });
            handle
        };
        if matches!(source, Gesture::Hover(_)) { st.tip_seen = true; }
        st.active = Some(Active {
            source, handle: Some(handle), requested: ctx.input(|i| i.time),
            card: Card { track, private, state: PreviewState::Loading, elapsed: Duration::ZERO },
        });
    }
    let card = st.active.as_ref().map(|p| &p.card);
    ctx.data_mut(|d| {
        if let Some(c) = card.filter(|c| c.state == PreviewState::Playing) {
            d.insert_temp(playing_id(), c.track.id.clone());
        } else {
            d.remove_temp::<String>(playing_id());
        }
    });
    if st.active.as_ref().is_some_and(|p| p.handle.is_some()) {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
    let opacity = theme::anim_bool(ctx, "preview-visible", card.is_some(), 0.16);
    if card.is_some() || opacity <= 0.0 { st.fading = None; }
    if let Some(c) = card.or(st.fading.as_ref()) {
        player(ctx, c, st.tap_hint(ctx).as_deref(), app.accent, opacity);
    }
    if !st.tip_seen {
        let row = ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).tip);
        let eligible = st.active.is_none() && app.playing() && app.toast.is_none() && app.dialog.is_none()
            && app.current().is_some_and(|t| Some(row_id().with(&t.id)) != row);
        if app.hook_preview.tip_due(ctx, row.filter(|_| eligible)) {
            app.toast(crate::tr!("song-preview-tip", key = PREVIEW_KEY));
            ctx.request_repaint();
        }
    }
}

fn player(ctx: &Context, p: &Card, hint: Option<&str>, accent: egui::Color32, opacity: f32) {
    let status = match (p.private, p.state) {
        (true, PreviewState::Loading) => crate::tr!("jam-preview-loading"),
        (true, PreviewState::Playing) => crate::tr!("jam-preview-playing"),
        (true, PreviewState::Finished) => crate::tr!("jam-preview-finished"),
        (true, PreviewState::Failed) => crate::tr!("jam-preview-failed"),
        (false, PreviewState::Loading) => crate::tr!("ui-loading"),
        (false, PreviewState::Failed) => crate::tr!("song-preview-failed"),
        (false, _) => "",
    };
    let pill = ctx.data_mut(|d| d.get_temp_mut_or_default::<Targets>(row_id()).pill);
    let screen = pill.unwrap_or_else(|| ctx.content_rect().shrink(12.0));
    let body_h = if p.private { 90.0 } else { 76.0 };
    let hint = hint.filter(|_| screen.height() >= body_h + 34.0);
    let size = vec2(screen.width().min(328.0), screen.height().min(body_h + if hint.is_some() { 34.0 } else { 0.0 }));
    if size.x < 158.0 || size.y < 48.0 { return; }
    let mut pos = screen.right_top() - vec2(size.x, 0.0);
    if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|at| Rect::from_min_size(pos, size).expand(8.0).contains(at)) {
        pos = screen.left_bottom() - vec2(0.0, size.y);
    }
    // Never steal the hover which keeps the preview alive.
    egui::Area::new(Id::unique("hook-preview-card")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos).show(ctx, |ui| {
        ui.set_opacity(opacity);
        let (r, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
        let artist = p.track.artist_line();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{} · {artist} {status} {}", p.track.title, hint.unwrap_or_default())));
        widgets::soft_shadow(ui, r, 14.0, 18.0, 0.25);
        ui.painter().rect_filled(r, 14.0, theme::menu_fill_solid());
        ui.painter().rect_stroke(r, 14.0, egui::Stroke::new(1.0, theme::glass(0.14)), egui::StrokeKind::Inside);
        // Keep the cover, song and private playback status still on release.
        let r = if let Some(hint) = hint {
            let split = r.top() + body_h;
            let footer = r.with_min_y(split).shrink2(vec2(12.0, 0.0));
            ui.painter().hline(footer.x_range(), split, egui::Stroke::new(1.0, theme::glass(0.10)));
            let g = widgets::galley_wrapped(ui, hint, theme::semibold(12.5), theme::text(), footer.width(), 2);
            ui.painter().galley(footer.center() - g.size() / 2.0, g, theme::text());
            r.with_max_y(split)
        } else { r };
        let side = (r.height() - 20.0).min(66.0);
        let cover = Rect::from_min_size(r.left_center() + vec2(10.0, -side / 2.0), vec2(side, side));
        widgets::paint_song_cover(ui, cover, &p.track, 8.0);
        let left = cover.right() + 12.0;
        let width = r.right() - left - 42.0;
        let top = r.top() + if r.height() < 66.0 { (r.height() - 38.0) / 2.0 } else if p.private { 9.0 } else { 12.0 };
        let line = |y, text: &str, font, color| widgets::text_at_elided(ui, egui::pos2(left, y), text, font, color, width);
        line(top, &p.track.title, theme::semibold(15.0), theme::text());
        let extra = !status.is_empty() && r.height() >= 85.0;
        line(top + 20.0, if !extra && !status.is_empty() { status } else { &artist }, theme::regular(13.0), theme::text_dim());
        if extra { line(top + 38.0, status, theme::regular(12.0), accent); }
        let center = r.right_center() - vec2(23.0, 4.0);
        if p.state == PreviewState::Playing {
            widgets::equalizer(ui, Rect::from_center_size(center, vec2(18.0, 18.0)), ctx.input(|i| i.time), true, accent);
        } else {
            widgets::icon_at(ui, center, icon::HEADPHONES, 18.0, accent);
        }
        if r.height() >= 66.0 {
            let bar = Rect::from_min_size(egui::pos2(left, r.bottom() - 15.0), vec2(r.right() - left - 14.0, 3.0));
            ui.painter().rect_filled(bar, 2.0, theme::glass(0.14));
            let duration = p.track.duration.filter(|&s| s > 0).unwrap_or(crate::hook::PREVIEW_SECS).min(crate::hook::PREVIEW_SECS);
            let progress = (p.elapsed.as_secs_f32() / duration as f32).min(1.0);
            if progress > 0.0 {
                ui.painter().rect_filled(bar.with_max_x(left + bar.width() * progress), 2.0, accent);
            }
        }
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
                shell::alt_alone(&ctx, 0.0);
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
                if let Some((source, t)) = self.st.next(&ctx) {
                    self.starts += 1;
                    self.st.active = Some(Active {
                        source, requested: ctx.input(|i| i.time), handle: None,
                        card: Card { track: t, private: self.room.active, state: PreviewState::Failed, elapsed: Duration::ZERO },
                    });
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
    fn both_cards_show_the_song_and_artist_but_only_a_room_mentions_private_playback() {
        let ctx = Context::default();
        theme::install_fonts(&ctx, "", &[]);
        for private in [false, true] {
            let track = Track {
                title: "First song".into(),
                artists: vec![crate::model::Link { name: "First artist".into(), id: None }],
                ..Default::default()
            };
            let card = Card { track, private, state: PreviewState::Playing, elapsed: Duration::from_secs(1) };
            let draw = || {
                let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
                let mut output = ctx.run_ui(input, |_| player(&ctx, &card, None, theme::RED, 1.0));
                output.textures_delta.clear();
                output
            };
            // The first pass sizes the floating area.
            let _ = draw();
            let output = draw();
            let labels: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            }).collect();
            assert!(labels.contains(&"First song") && labels.contains(&"First artist"), "{labels:?}");
            assert_eq!(labels.contains(&crate::tr!("jam-preview-playing")), private);
        }
    }

    #[test]
    fn a_tap_plays_two_seconds_from_audio_start_and_a_long_hold_ends_on_release() {
        for private in [false, true] {
            for elapsed in [0, 1999, 2000, 2100] {
                let mut h = Harness::new();
                h.room.active = private;
                h.frame(vec![Event::PointerMoved(pos2(90.0, 26.0)), Event::ModifiersChanged(Modifiers::ALT)]);
                assert_eq!(h.starts, 1);
                let card = &mut h.st.active.as_mut().unwrap().card;
                card.state = PreviewState::Playing;
                card.elapsed = Duration::from_millis(elapsed);
                assert!(h.st.tap_hint(&h.ctx).is_none());
                // Loading time doesn't count toward the two audible seconds.
                h.time += 3.0;
                h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
                assert_eq!(h.st.active.is_some(), elapsed < 2000);
                assert_eq!(h.st.tap_hint(&h.ctx).is_some(), elapsed < 2000);
                if let Some(p) = &mut h.st.active {
                    p.card.elapsed = MIN_PLAY;
                    h.frame(vec![]);
                    assert!(h.st.active.is_none());
                    assert!(h.st.tap_hint(&h.ctx).is_none());
                }
                assert_eq!(h.starts, 1);
            }
        }
    }

    #[test]
    fn the_tap_hint_waits_for_sound_and_disappears_on_repress_without_restarting() {
        for private in [false, true] {
            let mut h = Harness::new();
            h.room.active = private;
            h.st.tip_seen = true;
            let alt = Event::ModifiersChanged(Modifiers::ALT);
            h.frame(vec![Event::PointerMoved(pos2(90.0, 26.0)), alt.clone()]);
            h.st.active.as_mut().unwrap().card.state = PreviewState::Loading;
            h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
            assert!(h.st.tap_hint(&h.ctx).is_none());
            h.st.active.as_mut().unwrap().card.state = PreviewState::Playing;
            h.frame(vec![]);
            assert_eq!(h.st.tap_hint(&h.ctx), Some(crate::tr!("song-preview-hold-tip", key = PREVIEW_KEY)));
            h.frame(vec![alt]);
            assert!(h.st.tap_hint(&h.ctx).is_none());
            assert_eq!(h.starts, 1);
        }
    }

    #[test]
    fn pending_taps_expire_and_another_song_or_shortcut_interrupts_the_tail() {
        let mut h = Harness::new();
        h.room.active = false;
        let alt = Event::ModifiersChanged(Modifiers::ALT);
        let release = Event::ModifiersChanged(Modifiers::NONE);
        h.frame(vec![Event::PointerMoved(pos2(90.0, 26.0)), alt.clone()]);
        h.st.active.as_mut().unwrap().card.state = PreviewState::Loading;
        h.frame(vec![release.clone()]);
        assert!(h.st.active.is_some());
        h.time += 2.0;
        h.frame(vec![]);
        assert!(h.st.active.is_none());

        h.frame(vec![alt.clone()]);
        h.st.active.as_mut().unwrap().card.state = PreviewState::Playing;
        h.frame(vec![release]);
        h.track.id = "second".into();
        h.frame(vec![alt]);
        assert_eq!(h.starts, 3);
        let card = &mut h.st.active.as_mut().unwrap().card;
        assert_eq!(card.track.id, "second");
        card.state = PreviewState::Playing;
        h.frame(vec![key(Key::ArrowLeft, true)]);
        assert!(h.st.active.is_none());
    }

    #[test]
    fn the_tip_needs_a_continuous_hover_and_is_not_repeated_after_reload() {
        let mut h = Harness::new();
        let row = Some(Id::unique("song"));
        assert!(!h.st.tip_due(&h.ctx, row));
        h.time += 2.0;
        h.frame(vec![]);
        assert!(!h.st.tip_due(&h.ctx, None));
        assert!(!h.st.tip_due(&h.ctx, row));
        h.time += 2.0;
        h.frame(vec![]);
        assert!(h.st.tip_due(&h.ctx, row));
        assert!(!h.st.tip_due(&h.ctx, row));
        h.st = HookPreview::load(h.st.tip_seen);
        assert!(!h.st.tip_due(&h.ctx, row));
        h.time += 2.0;
        h.frame(vec![]);
        assert!(!h.st.tip_due(&h.ctx, row));
    }

    #[test]
    fn hover_is_one_request_even_after_failure_or_a_shared_song_change() {
        let mut h = Harness::new();
        let at = pos2(40.0, 24.0);
        h.frame(vec![Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at)]);
        assert_eq!(h.starts, 1);
        h.time += 0.4;
        h.frame(vec![]);
        h.track.id = "second".into();
        h.time += 1.0;
        h.frame(vec![]);
        assert_eq!(h.starts, 1);
        assert_eq!(h.st.active.as_ref().unwrap().card.track.id, "first");
        h.frame(vec![Event::PointerGone]);
        assert!(h.st.active.is_none());
        h.frame(vec![Event::PointerMoved(at)]);
        h.time += 0.4;
        h.frame(vec![]);
        assert_eq!(h.starts, 2);
        h.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(h.st.active.is_none());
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
        assert!(h.st.active.is_none());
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
            h.st.active.as_mut().unwrap().card.state = PreviewState::Finished;
            h.time += f64::from(crate::hook::PREVIEW_SECS) + 1.0;
            h.frame(vec![]);
            assert_eq!(h.starts, 2 * cycle + 1);
            h.frame(vec![Event::WindowFocused(false), Event::PointerGone]);
            h.track.id = format!("page-{cycle}");
            h.frame(vec![Event::WindowFocused(true), Event::ModifiersChanged(Modifiers::ALT), Event::PointerMoved(at)]);
            h.time += 1.0;
            h.frame(vec![]);
            assert!(h.st.active.is_none());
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
        assert!(h.st.active.is_none());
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
        assert_eq!(h.starts, 1);
        for extra in [Modifiers::MAC_CMD | Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::CTRL] {
            h.frame(vec![up.clone(), alt.clone(), Event::ModifiersChanged(Modifiers::ALT | extra), alt.clone()]);
            h.time += 1.0;
            h.frame(vec![]);
            assert_eq!(h.starts, 1);
        }
        h.frame(vec![up, alt]);
        h.time += 0.25;
        h.frame(vec![]);
        assert_eq!(h.starts, 2);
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
            assert!(h.st.active.is_none());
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
                    assert!(!h.hint && h.st.active.is_none() && h.st.hold.is_none());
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
        assert!(h.st.active.is_none());
        h.frame(vec![Event::PointerMoved(at)]);
        h.frame(vec![press(at, false, Modifiers::NONE)]);
        assert_eq!((h.starts, h.clicks), (1, 0));
        h.frame(vec![press(at, true, Modifiers::NONE)]);
        h.frame(vec![press(at, false, Modifiers::NONE)]);
        assert!(h.st.active.is_none());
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
            assert!(h.st.active.is_none());
            h.frame(vec![key(k, true)]);
            h.frame(vec![Event::WindowFocused(false)]);
            h.time += BUTTON_HOLD;
            h.frame(vec![Event::WindowFocused(true)]);
            assert_eq!(h.starts, 1);
            assert!(h.st.active.is_none() && !h.hint);
            assert_eq!(h.clicks, 0);
        }
    }
}
