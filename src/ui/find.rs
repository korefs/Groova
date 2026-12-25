//! Find in a song list: the box above a list, narrowing it to the songs that match, and
//! the order it's sorted in. Rows keep their numbers in the whole list, for selecting and
//! removing. Explicit songs, when hidden, are left out here too.

use std::cell::RefCell;
use std::sync::Arc;

use egui::{Rect, Sense, Ui, Vec2, pos2, vec2};

use super::lists::Opened;
use super::widgets::{icon_at, named};
use super::{LibTab, Page};
use crate::model::{Card, Target, Track};
use crate::theme::{self, icon};

/// Lists shorter than this are easy enough to look through: no box.
const MIN_SONGS: usize = 12;
pub const BOX_W: f32 = 260.0;
const BOX_H: f32 = 38.0;
/// How many lists' sorts are remembered; the ones sorted longest ago are forgotten first.
const KEEP_SORTS: usize = 100;

/// The order a list is shown in. `Default` is the list's own: a playlist's, or most
/// recent first in History, Liked songs, Downloads and the Library grids.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    #[default]
    Default,
    /// A to Z.
    Title,
    /// Z to A (the Library grids).
    TitleDesc,
    Artist,
    Album,
    /// Shortest first.
    Duration,
    /// The list's own order turned around: oldest first, where it comes newest first.
    Reversed,
}

/// What's being looked for, in one list at a time: another list starts empty. Sorts
/// are each list's own, and remembered.
#[derive(Default)]
pub struct ListFind {
    page: Option<Page>,
    query: String,
    pub hide_explicit: bool,
    /// Each list's sort but the default, by [`list_id`]; the most recently sorted first.
    pub sorts: Vec<(String, Sort)>,
    /// A list whose sort waits until all of it is in.
    held: Option<Page>,
    /// A kept list can change without moving in memory or changing length.
    opened: Option<(u64, u64)>,
    memo: RefCell<Memo>,
    card_memo: CardMemo,
}

#[derive(Default)]
struct Memo {
    page: Option<Page>,
    list: (usize, usize),
    clean: usize,
    query: String,
    hide_explicit: bool,
    sort: Sort,
    view: View,
}

/// The header, rows and selection bar share the same order. `None` means the list's own.
#[derive(Clone, Default)]
pub(super) struct View {
    pub rows: Option<Arc<[usize]>>,
    /// Play takes the whole list in this order, even while searching.
    pub sorted: Option<Arc<[usize]>>,
    pub plays_col: bool,
    pub seconds: u64,
    pub duration_known: bool,
    total: usize,
    /// A drag or a held Unlike button mustn't carry over to a different set of rows.
    pub revision: u64,
}

#[derive(Default)]
struct CardMemo {
    sort: Sort,
    titles: Vec<String>,
    pinned: Vec<String>,
    playlists: Vec<Option<String>>,
    rows: Vec<usize>,
}

impl ListFind {
    /// Called before drawing a kept list. A new load or an edit invalidates even a
    /// same-size reorder, or a rename that keeps all the song IDs.
    pub fn opened(&mut self, page: &Page, opened: &Opened) {
        self.hold(page, !opened.complete);
        if self.opened != Some(opened.revision()) {
            self.opened = Some(opened.revision());
            self.invalidate_tracks();
        }
    }

    /// History, Uploads and Downloads don't have `Opened` revisions. Invalidate when
    /// replacing those lists; removing rows alone also changes the length checked below.
    pub fn invalidate_tracks(&mut self) {
        self.memo.get_mut().page = None;
    }

    pub(super) fn view(&self, page: &Page, tracks: &[Track]) -> View {
        let asked = if self.page.as_ref() == Some(page) { self.query.trim() } else { "" };
        let sort = self.sort(page);
        let list = (tracks.as_ptr() as usize, tracks.len());
        let mut m = self.memo.borrow_mut();
        let changed = m.page.as_ref() != Some(page) || m.list != list;
        if !changed && m.query == asked && m.hide_explicit == self.hide_explicit && m.sort == sort {
            return m.view.clone();
        }
        if changed {
            m.page = Some(page.clone());
            m.list = list;
            m.clean = 0;
            m.view.plays_col = false;
            m.view.seconds = 0;
            m.view.duration_known = true;
            for t in tracks {
                m.view.duration_known &= t.duration.is_some_and(|seconds| seconds > 0);
                m.clean += usize::from(!t.explicit);
                m.view.plays_col |= t.plays.is_some();
                m.view.seconds += u64::from(t.duration.unwrap_or_default());
            }
        }
        if changed || m.sort != sort {
            m.sort = sort;
            m.view.sorted = (sort != Sort::Default).then(|| {
                let mut order: Vec<usize> = (0..tracks.len()).collect();
                sort_rows(&mut order, tracks, sort);
                Arc::from(order)
            });
        }
        asked.clone_into(&mut m.query);
        m.hide_explicit = self.hide_explicit;
        m.view.revision += 1;
        m.view.total = if self.hide_explicit { m.clean } else { tracks.len() };
        m.view.rows = if asked.is_empty() && m.view.total == tracks.len() {
            m.view.sorted.clone()
        } else {
            // Filtering the full order keeps ties stable without sorting on each keystroke.
            let query = fold(asked);
            let words: Vec<&str> = query.split_whitespace().collect();
            let keep = |&i: &usize| !(self.hide_explicit && tracks[i].explicit) && matches(&tracks[i], &words);
            let rows: Vec<_> = match &m.view.sorted {
                Some(order) => order.iter().copied().filter(keep).collect(),
                None => (0..tracks.len()).filter(keep).collect(),
            };
            Some(Arc::from(rows))
        };
        m.view.clone()
    }

    /// Something is looked for in `page`'s list.
    pub fn searching(&self, page: &Page) -> bool {
        self.page.as_ref() == Some(page) && !self.query.trim().is_empty()
    }

    /// `page`'s list is shown in another order than its own.
    pub fn reordered(&self, page: &Page) -> bool {
        self.sort(page) != Sort::Default
    }

    /// How `page`'s list is sorted.
    pub fn sort(&self, page: &Page) -> Sort {
        if self.held.as_ref() == Some(page) {
            return Sort::Default;
        }
        list_id(page).and_then(|id| self.sorts.iter().find(|(k, _)| k == id)).map_or(Sort::Default, |(_, s)| *s)
    }

    /// Sort `page`'s list, remembered for next time.
    pub fn set_sort(&mut self, page: &Page, sort: Sort) {
        let Some(id) = list_id(page) else { return };
        self.sorts.retain(|(k, _)| k != id);
        if sort != Sort::Default {
            self.sorts.insert(0, (id.to_owned(), sort));
            self.sorts.truncate(KEEP_SORTS);
        }
    }

    /// `held`: `page`'s list is still coming in, so it keeps its own order for now (and
    /// plays as it arrives).
    fn hold(&mut self, page: &Page, held: bool) {
        if held != self.holding(page) {
            self.held = held.then(|| page.clone());
        }
    }

    /// `page`'s list is held in its own order for now.
    pub fn holding(&self, page: &Page) -> bool {
        self.held.as_ref() == Some(page)
    }

    /// The Library grid, including pinned playlists. Cards have no load number: compare
    /// just the fields the order depends on, including in-place renames.
    pub fn cards(&mut self, page: &Page, cards: &[Card], pinned: &[String]) -> &[usize] {
        let sort = self.sort(page);
        let by_title = matches!(sort, Sort::Title | Sort::TitleDesc);
        fn playlist(c: &Card) -> Option<&str> {
            match &c.target {
                Target::Playlist(id) => Some(id),
                _ => None,
            }
        }
        let m = &mut self.card_memo;
        if m.sort != sort || m.rows.len() != cards.len() || m.pinned != pinned
            || (by_title && !m.titles.iter().eq(cards.iter().map(|c| &c.title)))
            || (!pinned.is_empty() && !m.playlists.iter().map(Option::as_deref).eq(cards.iter().map(playlist)))
        {
            m.sort = sort;
            pinned.clone_into(&mut m.pinned);
            m.titles.clear();
            if by_title {
                m.titles.extend(cards.iter().map(|c| c.title.clone()));
            }
            m.rows.clear();
            m.rows.extend(0..cards.len());
            match sort {
                Sort::Title => m.rows.sort_by_cached_key(|&i| fold(&cards[i].title)),
                Sort::TitleDesc => m.rows.sort_by_cached_key(|&i| std::cmp::Reverse(fold(&cards[i].title))),
                _ => {}
            }
            m.playlists.clear();
            if !pinned.is_empty() {
                m.playlists.extend(cards.iter().map(|c| playlist(c).map(str::to_owned)));
                m.rows = super::collections::pinned_first(pinned, cards, std::mem::take(&mut m.rows));
            }
        }
        &m.rows
    }

    /// The box, for a list of `tracks`, with how many match inside it: true when what's
    /// looked for changed.
    pub fn show(&mut self, ui: &mut Ui, page: &Page, tracks: &[Track]) -> bool {
        if self.page.as_ref() != Some(page) {
            self.page = Some(page.clone());
            self.query.clear();
        }
        let view = self.view(page, tracks);
        if view.total < MIN_SONGS && self.query.is_empty() {
            return false;
        }
        let w = ui.available_width().min(BOX_W);
        let (rect, field) = ui.allocate_exact_size(vec2(w, BOX_H), Sense::click());
        let field = field.on_hover_cursor(egui::CursorIcon::Text);
        ui.painter().rect_filled(rect, BOX_H / 2.0, theme::glass(0.09));
        icon_at(ui, pos2(rect.left() + 18.0, rect.center().y), icon::SEARCH, 15.0, theme::text_dim());
        let clearable = !self.query.is_empty();
        let end = rect.right() - if clearable { 36.0 } else { 12.0 };
        let count = view.rows.filter(|_| self.searching(page)).map(|s| ui.painter().layout_no_wrap(crate::tr!("ui-find-count", found = s.len(), total = view.total), theme::regular(12.5), theme::text_faint()));
        let count_w = count.as_ref().map_or(0.0, |g| g.size().x + 8.0);
        let inner = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top() + 3.0), pos2((end - count_w).max(rect.left() + 60.0), rect.bottom() - 3.0));
        if let Some(g) = count {
            let at = pos2(end - g.size().x, rect.center().y - g.size().y / 2.0);
            ui.painter().galley(at, g, theme::text_faint());
        }
        // In a child, so what comes after the box (the Sort button) isn't drawn over it.
        let edit = ui.new_child(egui::UiBuilder::new().id_salt("find-field").max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center))).add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text(egui::RichText::new(crate::tr!("ui-find-list")).color(theme::text_faint()))
                .font(theme::regular(14.0))
                .frame(egui::Frame::NONE)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(inner.width()),
        );
        let mut changed = edit.changed();
        if clearable {
            let x = Rect::from_center_size(pos2(rect.right() - 19.0, rect.center().y), Vec2::splat(26.0));
            let resp = named(ui.interact(x, ui.scope_id().with("find-clear"), Sense::click()), crate::tr!("settings-clear")).on_hover_cursor(egui::CursorIcon::PointingHand);
            let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
            if h > 0.0 {
                ui.painter().circle_filled(x.center(), 13.0, theme::glass(0.10 * h));
            }
            icon_at(ui, x.center(), icon::X, 14.0, theme::lerp_color(theme::text_dim(), theme::text(), h));
            if resp.clicked() {
                self.query.clear();
                changed = true;
                edit.request_focus();
            }
        }
        if field.clicked() || ui.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::F)) {
            edit.request_focus();
        }
        changed
    }
}

/// Where a list's sort is remembered: a playlist by its id (Liked Music is "LM"), a
/// Library tab by its name. Albums keep their track order and aren't sorted.
fn list_id(page: &Page) -> Option<&str> {
    let tab = match page {
        Page::Playlist(id) => return Some(id),
        Page::Library(LibTab::Songs) => super::LIKED_MUSIC,
        Page::Library(LibTab::Saved) => "library-songs",
        Page::Library(LibTab::History) => "history",
        Page::Library(LibTab::Uploads) => "uploads",
        Page::Library(LibTab::Downloads) => "downloads",
        Page::Library(LibTab::Playlists) => "playlists",
        Page::Library(LibTab::Albums) => "albums",
        Page::Library(LibTab::Artists) => "artists",
        Page::Library(LibTab::Podcasts) => "podcasts",
        _ => return None,
    };
    Some(tab)
}

/// Put `rows` of `tracks` in `sort`'s order. Each song's key is made once, and songs
/// alike keep the list's own order. Songs without an artist, album or length go last.
fn sort_rows(rows: &mut [usize], tracks: &[Track], sort: Sort) {
    match sort {
        Sort::Default => {}
        Sort::Reversed => rows.reverse(),
        Sort::Duration => rows.sort_by_key(|&i| tracks[i].duration.unwrap_or(u32::MAX)),
        Sort::TitleDesc => rows.sort_by_cached_key(|&i| std::cmp::Reverse(fold(&tracks[i].title))),
        Sort::Title | Sort::Artist | Sort::Album => rows.sort_by_cached_key(|&i| {
            let t = &tracks[i];
            let by = match sort {
                Sort::Artist => t.artists.first().map(|a| fold(&a.name)),
                Sort::Album => t.album.as_ref().map(|a| fold(&a.name)),
                _ => None,
            };
            (sort != Sort::Title && by.is_none(), by, fold(&t.title))
        }),
    }
}

/// Lowercase without accents, so "Été" sorts among the e's.
pub(super) fn fold(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    s.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

/// The rows a Shift-click picks: from `from` to `to` in the order on screen (`shown`, or
/// the whole list when that's `None`). Just `to` when `from` isn't on show.
pub fn run(shown: Option<&[usize]>, from: usize, to: usize) -> Vec<usize> {
    let Some(s) = shown else { return (from.min(to)..=from.max(to)).collect() };
    match (s.iter().position(|&r| r == from), s.iter().position(|&r| r == to)) {
        (Some(a), Some(b)) => s[a.min(b)..=a.max(b)].to_vec(),
        _ => vec![to],
    }
}

/// Whether every word of `query` is somewhere in `text`, case and accents aside. An empty
/// query matches everything.
pub(super) fn has_words(text: &str, query: &str) -> bool {
    let text = fold(text);
    fold(query).split_whitespace().all(|w| text.contains(w))
}

/// Every word (folded) is somewhere in the song's title, artists or album, accents aside.
fn matches(t: &Track, words: &[&str]) -> bool {
    if words.is_empty() {
        return true;
    }
    let title = fold(&t.title);
    let artists: Vec<String> = t.artists.iter().map(|a| fold(&a.name)).collect();
    let album = t.album.as_ref().map(|a| fold(&a.name));
    words.iter().all(|w| title.contains(w) || artists.iter().any(|a| a.contains(w)) || album.as_ref().is_some_and(|a| a.contains(w)))
}

#[cfg(test)]
mod tests {
    use super::{Arc, KEEP_SORTS, LibTab, ListFind, Page, Sort, Track, has_words, run};
    use crate::model::{Card, Link, Target};

    /// The playlist picker's search: each word anywhere in the name, case and accents aside.
    #[test]
    fn a_playlist_is_found_by_any_of_its_words() {
        assert!(has_words("Chill Évening Mix", ""));
        assert!(has_words("Chill Évening Mix", "mix evening"));
        assert!(has_words("Chill Évening Mix", "  CHILL  "));
        assert!(!has_words("Chill Évening Mix", "chill morning"));
    }

    fn link(name: &str) -> Link {
        Link { name: name.into(), id: None }
    }

    fn track(title: &str, artist: &str, album: &str) -> Track {
        Track { id: title.into(), title: title.into(), artists: vec![link(artist)], album: Some(link(album)), ..Default::default() }
    }

    fn songs() -> Vec<Track> {
        vec![track("Around the World", "Daft Punk", "Homework"), track("Levitating", "Dua Lipa", "Future Nostalgia"), track("One More Time", "Daft Punk", "Discovery"), track("ÉTÉ", "Angèle", "Brol")]
    }

    fn find(query: &str) -> Option<Vec<usize>> {
        let f = ListFind { page: Some(Page::Playlist("a".into())), query: query.into(), ..Default::default() };
        f.view(&Page::Playlist("a".into()), &songs()).rows.map(|s| s.to_vec())
    }

    #[test]
    fn finds_by_title_artist_and_album() {
        assert_eq!(find("levitating"), Some(vec![1]));
        assert_eq!(find("daft"), Some(vec![0, 2]));
        assert_eq!(find("Discovery"), Some(vec![2]));
    }

    #[test]
    fn every_word_has_to_match_but_anywhere() {
        assert_eq!(find("punk time"), Some(vec![2]));
        assert_eq!(find("punk levitating"), Some(vec![]));
    }

    #[test]
    fn case_doesnt_matter_in_any_alphabet() {
        assert_eq!(find("été"), Some(vec![3]));
        assert_eq!(find("ANGÈLE"), Some(vec![3]));
    }

    #[test]
    fn nothing_typed_leaves_the_list_whole() {
        assert_eq!(find(""), None);
        assert_eq!(find("   "), None);
    }

    #[test]
    fn clearing_a_search_keeps_sort_order_and_explicit_filter() {
        let page = Page::Playlist("a".into());
        let mut tracks = songs();
        tracks[2].explicit = true;
        let mut f = ListFind { page: Some(page.clone()), hide_explicit: true, ..Default::default() };
        f.set_sort(&page, Sort::Title);
        for query in ["", "  \t ", "daft", "  ", "angele ete", ""] {
            f.query = query.into();
            let expected = match query {
                "daft" => vec![0],
                "angele ete" => vec![3],
                _ => vec![0, 3, 1],
            };
            assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(expected.as_slice()));
        }
        f.hide_explicit = false;
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[0, 3, 1, 2][..]));
    }

    #[test]
    fn the_box_rows_and_play_share_results_even_as_the_query_changes() {
        let page = Page::Playlist("a".into());
        let mut tracks = songs();
        tracks[1].explicit = true;
        let mut f = ListFind { page: Some(page.clone()), ..Default::default() };
        f.set_sort(&page, Sort::TitleDesc);
        let whole = f.view(&page, &tracks);
        let order = whole.sorted.unwrap();
        assert!(Arc::ptr_eq(&order, &whole.rows.unwrap()));
        f.query = "daft".into();
        f.hide_explicit = true;
        let found = f.view(&page, &tracks);
        let again = f.view(&page, &tracks);
        assert_eq!(found.revision, again.revision);
        assert_ne!(found.revision, whole.revision);
        assert_eq!((found.total, whole.total), (3, 4));
        assert_eq!(found.rows.as_deref(), Some(&[2, 0][..]));
        assert!(Arc::ptr_eq(&found.rows.unwrap(), &again.rows.unwrap()));
        assert!(Arc::ptr_eq(&order, &again.sorted.unwrap()));
    }

    #[test]
    fn edits_to_kept_songs_invalidate_even_with_the_same_ids_and_storage() {
        use crate::ui::lists::{LIBRARY_SONGS, tests::library_songs};

        let mut lists = library_songs(&["z", "a"]);
        let page = Page::Library(LibTab::Saved);
        let mut f = ListFind { page: Some(page.clone()), query: "a".into(), hide_explicit: true, ..Default::default() };
        f.set_sort(&page, Sort::Title);
        let mut view = |lists: &crate::ui::lists::Lists| {
            let o = lists.get(LIBRARY_SONGS).unwrap();
            f.opened(&page, o);
            f.view(&page, &o.c.tracks)
        };
        let before = view(&lists);
        assert_eq!(before.revision, view(&lists).revision);
        assert_eq!(before.rows.as_deref(), Some(&[1][..]));
        lists.collection_mut(LIBRARY_SONGS).unwrap().tracks.swap(0, 1);
        assert_eq!(view(&lists).rows.as_deref(), Some(&[0][..]));
        let c = lists.collection_mut(LIBRARY_SONGS).unwrap();
        c.tracks[0].explicit = true;
        c.tracks[1].title = "aardvark".into();
        c.tracks[1].duration = Some(42);
        c.tracks[1].plays = Some(3);
        let after = view(&lists);
        assert_eq!(after.rows.as_deref(), Some(&[1][..]));
        assert_eq!((after.total, after.seconds, after.plays_col), (1, 42, true));
        assert!(!after.duration_known);
        lists.collection_mut(LIBRARY_SONGS).unwrap().tracks[0].duration = Some(12);
        assert!(view(&lists).duration_known);
    }

    #[test]
    fn replacing_or_shortening_a_library_listing_updates_the_order() {
        let page = Page::Library(LibTab::Downloads);
        let mut tracks = songs();
        let mut f = ListFind::default();
        f.set_sort(&page, Sort::Title);
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[0, 3, 1, 2][..]));
        tracks[0].title = "Z".into();
        f.invalidate_tracks();
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[3, 1, 2, 0][..]));
        tracks.truncate(2);
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[1, 0][..]));
    }

    #[test]
    fn it_belongs_to_one_list() {
        let f = ListFind { page: Some(Page::Playlist("a".into())), query: "daft".into(), ..Default::default() };
        assert_eq!(f.view(&Page::Playlist("b".into()), &songs()).rows, None);
    }

    #[test]
    fn hidden_explicit_songs_are_left_out() {
        let mut tracks = songs();
        tracks[2].explicit = true;
        let page = Page::Playlist("a".into());
        let mut f = ListFind { page: Some(page.clone()), query: String::new(), hide_explicit: true, ..Default::default() };
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[0, 1, 3][..]));
        f.query = "daft".into();
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[0][..]));
        // Another list's search doesn't apply, but hiding still does.
        assert_eq!(f.view(&Page::Playlist("b".into()), &tracks).rows.as_deref(), Some(&[0, 1, 3][..]));
        assert_eq!(f.view(&page, &songs()[..2]).rows.as_deref(), Some(&[0][..]));
    }

    fn sorted(sort: Sort, query: &str, tracks: &[Track]) -> Option<Vec<usize>> {
        let page = Page::Playlist("a".into());
        let mut f = ListFind { page: Some(page.clone()), query: query.into(), ..Default::default() };
        f.set_sort(&page, sort);
        f.view(&page, tracks).rows.map(|s| s.to_vec())
    }

    #[test]
    fn sorts_by_title_artist_album_and_length() {
        let mut tracks = songs();
        for (t, secs) in tracks.iter_mut().zip([300, 200, 320, 180]) {
            t.duration = Some(secs);
        }
        // Accents don't count: "ÉTÉ" is among the e's, before "Levitating".
        assert_eq!(sorted(Sort::Title, "", &tracks), Some(vec![0, 3, 1, 2]));
        assert_eq!(sorted(Sort::TitleDesc, "", &tracks), Some(vec![2, 1, 3, 0]));
        // One artist's songs by title.
        assert_eq!(sorted(Sort::Artist, "", &tracks), Some(vec![3, 0, 2, 1]));
        assert_eq!(sorted(Sort::Album, "", &tracks), Some(vec![3, 2, 1, 0]));
        assert_eq!(sorted(Sort::Duration, "", &tracks), Some(vec![3, 1, 0, 2]));
        assert_eq!(sorted(Sort::Default, "", &tracks), None);
        assert_eq!(sorted(Sort::Reversed, "", &tracks), Some(vec![3, 2, 1, 0]));
        // Found songs turn around too.
        assert_eq!(sorted(Sort::Reversed, "daft", &tracks), Some(vec![2, 0]));
        // Nor in what's looked for.
        assert_eq!(sorted(Sort::Default, "ete", &tracks), Some(vec![3]));
    }

    #[test]
    fn songs_without_an_album_or_length_go_last() {
        let mut tracks = songs();
        tracks[3].album = None;
        assert_eq!(sorted(Sort::Album, "", &tracks), Some(vec![2, 1, 0, 3]));
        tracks[1].duration = Some(10);
        assert_eq!(sorted(Sort::Duration, "", &tracks), Some(vec![1, 0, 2, 3]));
    }

    #[test]
    fn found_songs_are_sorted_too() {
        assert_eq!(sorted(Sort::Title, "daft", &songs()), Some(vec![0, 2]));
        assert_eq!(sorted(Sort::TitleDesc, "daft", &songs()), Some(vec![2, 0]));
    }

    #[test]
    fn each_list_keeps_its_own_sort() {
        let (a, b) = (Page::Playlist("a".into()), Page::Library(LibTab::History));
        let mut f = ListFind::default();
        f.set_sort(&a, Sort::Title);
        f.set_sort(&b, Sort::Duration);
        assert_eq!((f.sort(&a), f.sort(&b)), (Sort::Title, Sort::Duration));
        // Albums keep their track order.
        f.set_sort(&Page::Album("c".into()), Sort::Title);
        assert_eq!(f.sort(&Page::Album("c".into())), Sort::Default);
        // Back to the default is forgotten, and only so many are remembered.
        f.set_sort(&a, Sort::Default);
        assert_eq!(f.sorts.len(), 1);
        for i in 0..KEEP_SORTS {
            f.set_sort(&Page::Playlist(i.to_string()), Sort::Album);
        }
        assert_eq!(f.sorts.len(), KEEP_SORTS);
        assert_eq!(f.sort(&b), Sort::Default);
    }

    #[test]
    fn a_list_coming_in_keeps_its_own_order() {
        let page = Page::Playlist("a".into());
        let mut f = ListFind::default();
        f.set_sort(&page, Sort::Title);
        f.hold(&page, true);
        let tracks = songs();
        assert_eq!(f.view(&page, &tracks).rows, None);
        assert!(!f.reordered(&page));
        f.hold(&page, false);
        assert_eq!(f.view(&page, &tracks).rows.as_deref(), Some(&[0, 3, 1, 2][..]));
    }

    #[test]
    fn play_takes_the_whole_list_sorted() {
        let page = Page::Playlist("a".into());
        let mut f = ListFind { page: Some(page.clone()), query: "daft".into(), ..Default::default() };
        let tracks = songs();
        assert_eq!(f.view(&page, &tracks).sorted, None);
        f.set_sort(&page, Sort::TitleDesc);
        assert_eq!(f.view(&page, &tracks).sorted.as_deref(), Some(&[2, 1, 3, 0][..]));
    }

    #[test]
    fn a_shift_click_picks_the_rows_between_on_screen() {
        // In the list's own order: the numbers between.
        assert_eq!(run(None, 4, 1), vec![1, 2, 3, 4]);
        // Sorted: the rows between as they're shown, not the numbers between.
        let shown = [5, 0, 3, 1, 4];
        assert_eq!(run(Some(&shown), 0, 4), vec![0, 3, 1, 4]);
        assert_eq!(run(Some(&shown), 1, 5), vec![5, 0, 3, 1]);
        // From a row no longer on show: just the one clicked.
        assert_eq!(run(Some(&shown), 2, 3), vec![3]);
    }

    fn card(title: &str) -> Card {
        Card { title: title.into(), subtitle: String::new(), thumbs: vec![], target: Target::Playlist(title.into()), round: false, links: vec![], album: None }
    }

    #[test]
    fn library_grids_sort_and_follow_their_cards() {
        let page = Page::Library(LibTab::Playlists);
        let mut f = ListFind::default();
        let mut cards = vec![card("chill"), card("Été"), card("bangers")];
        assert_eq!(f.cards(&page, &cards, &[]), &[0, 1, 2]);
        f.set_sort(&page, Sort::Title);
        assert_eq!(f.cards(&page, &cards, &[]), &[2, 0, 1]);
        f.set_sort(&page, Sort::TitleDesc);
        assert_eq!(f.cards(&page, &cards, &[]), &[1, 0, 2]);
        // A renamed playlist isn't left in its old place.
        cards[1].title = "Aardvark".into();
        assert_eq!(f.cards(&page, &cards, &[]), &[0, 2, 1]);
    }

    #[test]
    fn the_grid_tracks_pin_order_and_targets_even_when_the_titles_match() {
        let page = Page::Library(LibTab::Playlists);
        let mut f = ListFind::default();
        let mut cards = vec![card("a"), card("b"), card("c")];
        cards[1].title = "a".into();
        let mut pins = ["b".into(), "c".into()];
        assert_eq!(f.cards(&page, &cards, &pins), &[1, 2, 0]);
        pins.reverse();
        assert_eq!(f.cards(&page, &cards, &pins), &[2, 1, 0]);
        cards.swap(0, 1);
        assert_eq!(f.cards(&page, &cards, &pins), &[2, 0, 1]);
        assert_eq!(f.cards(&page, &cards, &[]), &[0, 1, 2]);
    }

    #[test]
    fn artist_grid_sorts_by_name() {
        let page = Page::Library(LibTab::Artists);
        let mut f = ListFind::default();
        let cards = vec![card("Radiohead"), card("ABBA"), card("Zappa")];
        f.set_sort(&page, Sort::Title);
        assert_eq!(f.sort(&page), Sort::Title);
        assert_eq!(f.cards(&page, &cards, &[]), &[1, 0, 2]);
    }
}
