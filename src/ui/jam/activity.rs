//! Membership comes from the relay. Playback actions come from the host, after
//! permission and queue checks. The feed itself lives only for this session.
use std::collections::VecDeque;
use std::time::Instant;

use super::{Member, Session, section_label, settings_card};
use crate::jam::{Activity, ActivityKind as Kind, MAX_ACTIVITY_BATCH};
use crate::theme::{self, icon};
use crate::ui::widgets::{chip, icon_at, text_at};
use egui::{Align2, Sense, Ui, pos2, vec2};

const LIMIT: usize = 30;
const PREVIEW: usize = 4;

struct Timestamp {
    at: Instant,
    clock: String,
}

impl Timestamp {
    fn now() -> Self {
        // Keep the original local time even if the offset changes during a long jam.
        let clock = local_clock(crate::unix_secs(), crate::ytmapi::utc_offset_minutes());
        Self { at: Instant::now(), clock }
    }

    fn label(&self, now: Instant) -> (String, std::time::Duration) {
        let elapsed = now.duration_since(self.at);
        let minutes = elapsed.as_secs() / 60;
        let label = match minutes {
            0 => crate::tr!("jam-activity-now").to_owned(),
            1..60 => crate::tr!("jam-activity-minutes", count = minutes),
            _ => crate::tr!("jam-activity-hours", hours = minutes / 60, minutes = format!("{:02}", minutes % 60), time = self.clock.as_str()),
        };
        let next = std::time::Duration::from_secs((minutes + 1) * 60);
        (label, next - elapsed)
    }
}

fn local_clock(seconds: u64, offset_minutes: i32) -> String {
    let minutes = ((seconds / 60) as i64 + i64::from(offset_minutes)).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[derive(Default)]
pub(super) struct Feed {
    rows: VecDeque<(Timestamp, char, String)>,
    pending: Vec<Activity>,
    expanded: bool,
    pub(super) requester: Option<String>,
}

impl Feed {
    pub(super) fn take_pending(&mut self) -> Vec<Activity> {
        std::mem::take(&mut self.pending)
    }

    pub(super) fn members(&mut self, before: &[Member], after: &[Member], new_host: Option<&str>) {
        for m in before.iter().filter(|m| !after.iter().any(|a| a.id == m.id)) {
            self.push(icon::LOG_OUT, crate::tr!("jam-activity-leave", name = m.name.as_str()));
        }
        for m in after.iter().filter(|m| !before.iter().any(|b| b.id == m.id)) {
            self.join(m);
        }
        if let Some(m) = after.iter().find(|m| Some(m.id.as_str()) == new_host) {
            self.push(icon::CROWN, crate::tr!("jam-activity-host", name = m.name.as_str()));
        }
    }

    pub(super) fn join(&mut self, m: &Member) {
        self.push(icon::USERS, crate::tr!("jam-activity-join", name = m.name.as_str()));
    }

    pub(super) fn receive(&mut self, members: &[Member], a: &Activity) {
        let Some(actor) = members.iter().find(|m| m.id == a.actor) else { return };
        let name = actor.name.as_str();
        let title = a.title.as_str();
        let (glyph, text) = match a.kind {
            Kind::Skip => (icon::SKIP_FORWARD, crate::tr!("jam-activity-skip", name = name, title = title)),
            Kind::Back => (icon::SKIP_BACK, crate::tr!("jam-activity-back", name = name, title = title)),
            Kind::Pause => (icon::PAUSE, crate::tr!("jam-activity-pause", name = name)),
            Kind::Resume => (icon::PLAY, crate::tr!("jam-activity-resume", name = name)),
            Kind::Pick => (icon::MUSIC, crate::tr!("jam-guest-playing", name = name, title = title)),
            Kind::Add => (icon::LIST_PLUS, crate::tr!("jam-guest-added", name = name, title = title)),
            Kind::Next => (icon::LIST_MUSIC, crate::tr!("jam-guest-queued-next", name = name, title = title)),
            Kind::Edit => (icon::LIST_CHECKS, crate::tr!("jam-guest-edited", name = name)),
            Kind::Unknown => return,
        };
        self.push(glyph, text);
    }

    fn push(&mut self, glyph: char, text: String) {
        self.rows.push_front((Timestamp::now(), glyph, text));
        self.rows.truncate(LIMIT);
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        if self.rows.is_empty() { return; }
        section_label(ui, crate::tr!("jam-activity"), None);
        settings_card(ui, |ui| {
            ui.add_space(6.0);
            let count = if self.expanded { LIMIT } else { PREVIEW };
            let now = Instant::now();
            for (timestamp, glyph, text) in self.rows.iter().take(count) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                if !ui.is_rect_visible(r) { continue; }
                let y = r.center().y;
                // A paused room can sit idle past the next minute boundary.
                let (age, refresh_in) = timestamp.label(now);
                ui.ctx().request_repaint_after(refresh_in);
                let end = ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, age, theme::regular(12.0), theme::text_dim()).left();
                icon_at(ui, pos2(r.left() + 10.0, y), *glyph, 15.0, theme::text_dim());
                text_at(ui, pos2(r.left() + 30.0, y - 9.0), text, theme::regular(14.0), theme::text(), (end - r.left() - 42.0).max(0.0));
            }
            if self.rows.len() > PREVIEW {
                let label = if self.expanded { crate::tr!("jam-activity-hide") } else { crate::tr!("jam-activity-show") };
                if chip(ui, label, false).clicked() { self.expanded = !self.expanded; }
            }
            ui.add_space(6.0);
        });
    }
}

impl Session {
    pub(in crate::ui) fn record(&mut self, kind: Kind, title: &str) {
        if !self.is_host() || !self.welcomed || self.reconnecting { return; }
        let actor = self.feed.requester.as_ref().unwrap_or(&self.you).clone();
        let title = title.chars().filter(|c| !c.is_control()).take(100).collect();
        let event = Activity { actor, kind, title };
        self.feed.receive(&self.members, &event);
        if self.members.len() > 1 && self.feed.pending.len() < MAX_ACTIVITY_BATCH {
            self.feed.pending.push(event);
            self.sent_sig = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_switches_to_hours_and_the_original_clock_at_sixty_minutes() {
        let at = Instant::now();
        let timestamp = Timestamp { at, clock: local_clock((16 * 60 + 27) * 60, -180) };
        let label = |seconds| timestamp.label(at + std::time::Duration::from_secs(seconds)).0;
        let (_, refresh) = timestamp.label(at + std::time::Duration::from_millis(3_599_750));
        assert_eq!(refresh, std::time::Duration::from_millis(250));
        assert_eq!(label(59), "Now");
        assert_eq!(label(60), "1 min ago");
        assert_eq!(label(3599), "59 min ago");
        assert_eq!(label(3600), "1h 00m ago - 13:27");
        assert_eq!(label(62 * 60), "1h 02m ago - 13:27");
        assert_eq!(label(90 * 60), "1h 30m ago - 13:27");
        assert_eq!(label(453 * 60), "7h 33m ago - 13:27");
    }

    #[test]
    fn local_clock_wraps_at_midnight_in_both_directions() {
        assert_eq!(local_clock(30 * 60, -180), "21:30");
        assert_eq!(local_clock(23 * 3600 + 5 * 60, 60), "00:05");
    }

    fn member(id: &str) -> Member {
        serde_json::from_value(serde_json::json!({"id": id, "name": id})).unwrap()
    }

    #[test]
    fn only_the_thirty_most_recent_interactions_remain() {
        let mut feed = Feed::default();
        for i in 1..=100 { feed.push(icon::PLAY, i.to_string()); }
        assert_eq!(feed.rows.len(), 30);
        assert_eq!(feed.rows.front().unwrap().2, "100");
        assert_eq!(feed.rows.back().unwrap().2, "71");
    }

    #[test]
    fn membership_changes_are_by_id_not_position_or_name() {
        let mut feed = Feed::default();
        let before = [member("A"), member("B")];
        let mut after = [member("B"), member("A")];
        after[0].name = "Bee".into();
        feed.members(&before, &after, None);
        assert!(feed.rows.is_empty());
        feed.members(&after, &[member("B"), member("C")], Some("B"));
        assert_eq!(feed.rows.len(), 3);
    }

    #[test]
    fn skip_names_the_requester_not_the_host_and_only_travels_once() {
        let (conn, _) = crate::jam::Jam::test_connection();
        let mut session = Session { conn: Some(conn), welcomed: true, host: "A".into(), you: "A".into(), members: vec![member("A"), member("B")], ..Default::default() };
        session.feed.requester = Some("B".into());
        session.record(Kind::Skip, "First");
        session.feed.requester = None;
        session.record(Kind::Pause, "");
        let actions = session.feed.take_pending();
        assert_eq!((&*actions[0].actor, actions[0].kind, &*actions[0].title), ("B", Kind::Skip, "First"));
        assert_eq!(actions[1].actor, "A");
        assert!(session.feed.take_pending().is_empty());
        let mut guest = Feed::default();
        for action in &actions { guest.receive(&session.members, action); }
        assert_eq!(guest.rows[1].2, session.feed.rows[1].2);
        for _ in 0..100 { session.record(Kind::Edit, ""); }
        assert_eq!(session.feed.rows.len(), LIMIT);
        assert_eq!(session.feed.pending.len(), MAX_ACTIVITY_BATCH);
    }
}