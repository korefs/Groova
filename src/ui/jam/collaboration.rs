//! Guest changes go to the host. A row is identified by its snapshot revision
//! and offset, not by video ID: the same song can occur more than once.

use super::super::{Dialog, queue::Queue};
use super::{App, Cmd, Edit, Entry, Order, Target, Track, host_tick, request};
use crate::jam::MAX_LIST;

pub(super) fn pick(app: &mut App, track: Track) {
    let cmd = if app.jam.can_play_now() { Cmd::PlayNow { track } } else { Cmd::Add { track } };
    request(app, cmd);
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Replace(bool), // shuffle before sharing
    Add(bool),     // next rather than at the end
}

pub(super) struct PendingList {
    revision: String,
    placement: Placement,
    rx: crossbeam_channel::Receiver<Vec<Track>>,
}

pub(in crate::ui) struct ListProposal {
    revision: String,
    placement: Placement,
    tracks: Vec<Track>,
}

impl ListProposal {
    pub(in crate::ui) fn heading(&self) -> &'static str {
        match self.placement {
            Placement::Replace(_) => crate::tr!("jam-set-list"),
            Placement::Add(true) => crate::tr!("player-play-next"),
            Placement::Add(false) => crate::tr!("ui-add-queue"),
        }
    }

    pub(in crate::ui) fn body(&self) -> String {
        let count = self.tracks.len();
        match self.placement {
            Placement::Replace(_) => crate::tr!("jam-confirm-replace", count = count),
            Placement::Add(_) => crate::tr!("jam-confirm-append", count = count),
        }
    }

    pub(in crate::ui) fn send(&mut self, app: &mut App) {
        if !app.jam.can_edit() || app.jam.revision.as_ref() != Some(&self.revision) {
            app.toast(crate::tr!("jam-stale"));
            return;
        }
        let mut tracks = std::mem::take(&mut self.tracks);
        // One cover per song keeps most lists within the relay's frame limit.
        for track in &mut tracks {
            track.thumbs = crate::model::pick_thumb(&track.thumbs, 512).cloned().into_iter().collect();
        }
        let change = match self.placement {
            Placement::Replace(shuffle) => {
                if shuffle {
                    super::super::shuffle(&mut tracks, &[], |t| t);
                }
                Edit::Replace { tracks }
            }
            Placement::Add(true) => Edit::Next { tracks },
            Placement::Add(false) => Edit::Append { tracks },
        };
        edit(app, change);
    }
}

pub(in crate::ui) fn cancel_list(app: &mut App) {
    app.jam.pending_list = None;
    if matches!(app.dialog, Some(Dialog::ConfirmJamList(_) | Dialog::ConfirmEndJam | Dialog::TransferJam(_))) {
        app.dialog = None;
    }
}

pub(super) fn load(app: &mut App, target: Target, placement: Placement) {
    if !app.jam.can_edit() {
        app.toast(crate::tr!("jam-add-one"));
        return;
    }
    if let Target::Playlist(id) | Target::Album(id) = &target
        && let Some(opened) = app.opened(id).filter(|o| o.complete)
    {
        return propose(app, opened.c.tracks.clone(), placement);
    }
    app.toast(crate::tr!("jam-loading-list"));
    app.jam.pending_list = Some(PendingList {
        revision: app.jam.revision.clone().unwrap_or_default(),
        placement,
        rx: app.backend.jam_list(target),
    });
}

pub(super) fn poll_list(app: &mut App) {
    if app.dialog.is_some() {
        return;
    }
    let Some(list) = &app.jam.pending_list else { return };
    let placement = list.placement;
    if Some(&list.revision) != app.jam.revision.as_ref() || !app.jam.can_edit() {
        app.jam.pending_list = None;
        app.toast(crate::tr!("jam-stale"));
        return;
    }
    match list.rx.try_recv() {
        Ok(tracks) => propose(app, tracks, placement),
        Err(crossbeam_channel::TryRecvError::Disconnected) => {
            app.jam.pending_list = None;
            app.toast(crate::tr!("jam-unavailable"));
        }
        Err(crossbeam_channel::TryRecvError::Empty) => {}
    }
}

pub(super) fn propose(app: &mut App, tracks: Vec<Track>, placement: Placement) {
    app.jam.pending_list = None;
    if !app.jam.can_edit() {
        app.toast(crate::tr!("jam-add-one"));
    } else if tracks.len() > MAX_LIST {
        app.toast(crate::tr!("jam-list-large"));
    } else if tracks.is_empty() || tracks.iter().any(|t| !crate::jam::is_video_id(&t.id) || t.stands_for.as_deref().is_some_and(|id| !crate::jam::is_video_id(id))) {
        app.toast(crate::tr!("jam-unavailable"));
    } else if let Some(revision) = app.jam.edit_revision().map(str::to_owned) {
        app.dialog = Some(Dialog::ConfirmJamList(ListProposal { revision, placement, tracks }));
    }
}

pub(super) fn edit(app: &mut App, edit: Edit) {
    if let Some(revision) = app.jam.edit_revision().map(str::to_owned) {
        request(app, Cmd::Edit { revision, edit });
    } else {
        app.toast(crate::tr!("jam-host-only-queue"));
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    Start,
    Refresh,
}

/// Bulk imports are the room's playlist, not individual listener requests.
/// Keep them out of the per-listener cap and rotation, like the host's lists.
fn apply(queue: &mut Queue, range: std::ops::Range<usize>, edit: Edit) -> Option<Change> {
    let next = matches!(edit, Edit::Next { .. });
    let row = |i: usize| (i < range.len()).then(|| range.start + i);
    match edit {
        Edit::Clear => queue.clear().map(|_| Change::Refresh),
        Edit::Shuffle => {
            super::shuffle_upcoming(queue);
            Some(Change::Refresh)
        }
        Edit::Move { from, gap } => {
            let from = row(from)?;
            if gap > range.len() || Some(from) == queue.index {
                return None;
            }
            queue.move_track(from, range.start + gap).then_some(Change::Refresh)
        }
        Edit::Remove { rows } => {
            let rows = rows.into_iter().map(row).collect::<Option<Vec<_>>>()?;
            queue.remove_many(&rows).map(|_| Change::Refresh)
        }
        Edit::Replace { tracks } => queue.replace(tracks, 0, None).then_some(Change::Start),
        Edit::Append { tracks } | Edit::Next { tracks } => {
            let entries: Vec<_> = tracks.into_iter().filter(|t| !queue.hide_explicit || !t.explicit).map(Entry::from).collect();
            if entries.is_empty() {
                return None;
            }
            Some(if queue.add_many(entries, next) { Change::Start } else { Change::Refresh })
        }
    }
}

pub(super) fn current_window(app: &App, from: &str, revision: &str) -> Option<std::ops::Range<usize>> {
    // Several commands can arrive in one UI frame, before host_send runs again.
    let (range, _, _, sig) = host_tick(app);
    if app.jam.revision.as_deref() == Some(revision) && app.jam.queue_sig == sig {
        return Some(range);
    }
    if app.jam.party && let Some(c) = &app.jam.conn {
        c.reject(from, "stale");
    }
    None
}

pub(super) fn host_edit(app: &mut App, from: String, name: String, revision: String, edit: Edit) {
    let Some(range) = current_window(app, &from, &revision) else { return };
    let clear = matches!(edit, Edit::Clear);
    let Some(change) = apply(&mut app.queue, range, edit) else {
        if let Some(c) = &app.jam.conn {
            c.reject(&from, "unavailable");
        }
        return;
    };
    app.jam.revision = None;
    app.jam.sent_sig = 0;
    app.queue.clear_shuffle();
    app.smart_seed = None;
    app.jam.order = Order::Added;
    super::forget_queue_actions(app);
    app.jam.record(super::Activity::Edit, "");
    app.toast(crate::tr!("jam-guest-edited", name = name.as_str()));
    if clear || change == Change::Start {
        // A pending radio for the retained song must not refill a cleared queue.
        app.drop_pending_play();
        app.queue_pending.clear();
        app.radio_pending = None;
        app.queue_source = None;
        app.queue_list = None;
    }
    match change {
        Change::Refresh => app.prefetch_next(),
        Change::Start => app.play_current(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::queue::Repeat;

    fn songs(ids: &str) -> Vec<Track> {
        ids.chars().map(|id| Track { id: id.to_string().repeat(11), ..Default::default() }).collect()
    }

    fn ids(queue: &Queue) -> String {
        queue.entries.iter().map(|e| e.track.id.chars().next().unwrap()).collect()
    }

    #[test]
    fn full_list_replaces_old_requests_and_keeps_duplicates() {
        let mut q = Queue::new(Repeat::Off);
        q.replace(songs("xyz"), 1, None);
        assert_eq!(apply(&mut q, 0..3, Edit::Replace { tracks: songs("aba") }), Some(Change::Start));
        assert_eq!(ids(&q), "aba");
        assert_eq!(q.index, Some(0));
        assert_eq!(apply(&mut q, 0..3, Edit::Next { tracks: songs("cd") }), Some(Change::Refresh));
        assert_eq!(apply(&mut q, 0..5, Edit::Append { tracks: songs("ef") }), Some(Change::Refresh));
        assert_eq!(ids(&q), "acdbaef");
        q.play_now(songs("z").pop().unwrap());
        assert_eq!(ids(&q), "azcdbaef");
        assert_eq!(q.index, Some(1));
    }

    #[test]
    fn edits_address_only_the_advertised_window_and_preserve_playback() {
        let mut q = Queue::new(Repeat::Off);
        q.replace(songs("xababz"), 1, None);
        for edit in [
            Edit::Move { from: 0, gap: 4 },
            Edit::Move { from: 2, gap: usize::MAX },
            Edit::Remove { rows: vec![1, 4] },
            Edit::Remove { rows: vec![usize::MAX] },
        ] {
            assert_eq!(apply(&mut q, 1..5, edit), None);
        }
        assert_eq!(ids(&q), "xababz");
        assert_eq!(apply(&mut q, 1..5, Edit::Move { from: 2, gap: 4 }), Some(Change::Refresh));
        assert_eq!(ids(&q), "xabbaz");
        assert_eq!(apply(&mut q, 1..5, Edit::Remove { rows: vec![0, 3] }), Some(Change::Refresh));
        assert_eq!(ids(&q), "xabbz");
        assert_eq!(q.index, Some(1));
    }

    #[test]
    fn shuffle_and_clear_apply_beyond_the_visible_rows_and_keep_the_current_song() {
        let mut q = Queue::new(Repeat::Off);
        q.replace(songs("xyzabc"), 2, None);
        assert_eq!(apply(&mut q, 1..4, Edit::Shuffle), Some(Change::Refresh));
        assert!(ids(&q).starts_with("xyz"));
        assert_eq!(q.entries.len(), 6);
        assert_eq!(apply(&mut q, 1..4, Edit::Clear), Some(Change::Refresh));
        assert_eq!(ids(&q), "z");
        assert_eq!(q.index, Some(0));
    }

    #[test]
    fn host_filter_never_replaces_queue_with_an_empty_list() {
        let mut q = Queue::new(Repeat::Off);
        q.hide_explicit = true;
        assert_eq!(apply(&mut q, 0..0, Edit::Append { tracks: songs("ab") }), Some(Change::Start));
        let mut tracks = songs("cd");
        tracks.iter_mut().for_each(|t| t.explicit = true);
        assert_eq!(apply(&mut q, 0..2, Edit::Replace { tracks: tracks.clone() }), None);
        assert_eq!(apply(&mut q, 0..2, Edit::Next { tracks }), None);
        assert_eq!(ids(&q), "ab");
    }
}
