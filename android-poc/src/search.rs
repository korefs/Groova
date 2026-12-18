//! The catalog shapes and filters follow the desktop parser in src/ytm.rs.
use crate::resolve::valid_video_id;
use crate::visitor::{Error, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Song,
    Playlist,
    Album,
    Artist,
}

impl Kind {
    fn filter(self) -> &'static str {
        match self {
            Self::Song => "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Self::Artist => "EgWKAQIgAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Self::Album => "EgWKAQIYAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Self::Playlist => "EgeKAQQoADgBahIQAxAEEAkQDhAKEAUQERAQEBU%3D",
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub cover: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

/// Local find never sends the query to the catalog. Keep source indices, not
/// cloned rows or video IDs: the same song may occur more than once in a list.
pub struct Matches {
    pub query: String,
    pub rows: Vec<Vec<usize>>,
    pub found: usize,
    pub total: usize,
}

impl Matches {
    pub fn new(query: String, sections: &[Section]) -> Option<Self> {
        use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
        let fold = |s: &str| s.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect::<String>();
        let folded = fold(&query);
        let words: Vec<_> = folded.split_whitespace().collect();
        if words.is_empty() { return None; }
        let rows: Vec<Vec<usize>> = sections.iter().map(|section| {
            section.items.iter().enumerate().filter_map(|(i, item)| {
                let title = fold(&item.title);
                let artist = fold(&item.subtitle);
                words.iter().all(|word| title.contains(word) || artist.contains(word)).then_some(i)
            }).collect()
        }).collect();
        let found = rows.iter().map(Vec::len).sum();
        let total = sections.iter().map(|s| s.items.len()).sum();
        Some(Self { query, rows, found, total })
    }
}

#[derive(Default)]
pub struct Page {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    pub related: Vec<Section>,
    pub next: Option<String>,
}

#[derive(Clone)]
pub enum Request {
    Home,
    Song(String),
    Search(String, Kind),
    Collection(Kind, String),
}

pub fn load(api: &Visitor, request: &Request, next: Option<&str>) -> Result<Page, Error> {
    let (endpoint, mut body) = match request {
        Request::Home => ("browse", json!({"browseId":"FEmusic_home"})),
        Request::Song(id) if valid_video_id(id) => {
            let items = crate::list_file::lookup(api, std::slice::from_ref(id))?;
            let song = items.into_iter().next().ok_or(Error::Invalid)?;
            let section = Section { title: String::new(), items: vec![song] };
            return Ok(Page { sections: vec![section], ..Default::default() });
        }
        Request::Search(query, kind) if !query.trim().is_empty() => ("search", json!({"query":query.trim(), "params":kind.filter()})),
        Request::Collection(_, id) => ("browse", json!({"browseId":id})),
        _ => return Err(Error::Invalid),
    };
    if let Some(token) = next { body = json!({"continuation":token}); }
    let response = api.call(endpoint, body)?;
    let track_list = matches!(request, Request::Collection(Kind::Album | Kind::Playlist, _));
    let mut page = parse(&response, track_list)?;
    if let Request::Collection(kind, _) = request && next.is_none() {
        let header = &response["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]["musicResponsiveHeaderRenderer"];
        let title = text(&header["title"]);
        if !title.is_empty() { page.title = Some(title); }
        if *kind == Kind::Album {
            page.fill_album(header);
        }
    }
    if page.next.as_deref() == next { page.next = None; }
    Ok(page)
}

/// Parse public links locally. Tracking parameters and unsupported URLs must
/// never become search queries or be fetched as-is.
pub fn public_link(input: &str) -> Option<Item> {
    let url = reqwest::Url::parse(input.trim()).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.port().is_some() { return None; }
    let host = url.host_str()?;
    let path = url.path().trim_matches('/');
    let param = |name| url.query_pairs().find(|(key, _)| key == name).map(|(_, v)| v.into_owned());
    let valid = |id: &str| !id.is_empty() && id.len() <= 150 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    let (kind, id) = if host == "youtu.be" {
        (Kind::Song, path.to_owned())
    } else if matches!(host, "music.youtube.com" | "www.youtube.com" | "youtube.com" | "m.youtube.com") {
        match path.split_once('/').unwrap_or((path, "")) {
            ("watch" | "playlist", "") if let Some(list) = param("list").filter(|id| valid(id)) => {
                (Kind::Playlist, format!("VL{}", list.strip_prefix("VL").unwrap_or(&list)))
            }
            ("watch", "") => (Kind::Song, param("v")?),
            ("shorts" | "live" | "embed", id) => (Kind::Song, id.into()),
            ("browse" | "channel", id) if valid(id) && id.starts_with("UC") => (Kind::Artist, id.into()),
            ("browse", id) if valid(id) && id.starts_with("MPRE") => (Kind::Album, id.into()),
            ("browse", id) if valid(id) && id.starts_with("VL") => (Kind::Playlist, id.into()),
            _ => return None,
        }
    } else { return None };
    if kind == Kind::Song && !valid_video_id(&id) { return None; }
    let title = id.strip_prefix("VL").unwrap_or(&id).to_owned();
    Some(Item { kind, id, title, ..Default::default() })
}

pub(crate) fn text(value: &Value) -> String {
    value["simpleText"].as_str().map(str::to_owned).unwrap_or_else(|| {
        value["runs"].as_array().into_iter().flatten().filter_map(|run| run["text"].as_str()).collect::<String>().trim().to_owned()
    })
}

fn cover(thumb: &Value) -> Option<String> {
    let choices = thumb["musicThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array()?;
    let choice = choices.iter().find(|v| v["width"].as_u64().unwrap_or(0) >= 160).or_else(|| choices.last())?;
    choice["url"].as_str().map(str::to_owned)
}

fn item(value: &Value) -> Option<Item> {
    let (row, title, detail, thumb) = if let Some(row) = value.get("musicResponsiveListItemRenderer") {
        let col = |i: usize| &row["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
        (row, col(0), col(1), &row["thumbnail"])
    } else {
        let row = value.get("musicTwoRowItemRenderer")?;
        (row, &row["title"], &row["subtitle"], &row["thumbnailRenderer"])
    };
    if row["musicItemRendererDisplayPolicy"] == "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT" { return None; }
    let nav = &row["navigationEndpoint"];
    let song = [ &row["playlistItemData"]["videoId"], &nav["watchEndpoint"]["videoId"], &row["onTap"]["watchEndpoint"]["videoId"] ]
        .into_iter().chain(title["runs"].as_array().into_iter().flatten().map(|run| &run["navigationEndpoint"]["watchEndpoint"]["videoId"]))
        .filter_map(Value::as_str).find(|id| valid_video_id(id));
    let (kind, id) = if let Some(id) = song {
        (Kind::Song, id.to_owned())
    } else if let Some(id) = nav["watchPlaylistEndpoint"]["playlistId"].as_str() {
        (Kind::Playlist, format!("VL{id}"))
    } else {
        let ep = &nav["browseEndpoint"];
        let id = ep["browseId"].as_str()?;
        let page_type = &ep["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"];
        if id.starts_with("VL") || page_type == "MUSIC_PAGE_TYPE_PLAYLIST" {
            (Kind::Playlist, if id.starts_with("VL") { id.to_owned() } else { format!("VL{id}") })
        } else if id.starts_with("MPRE") || page_type == "MUSIC_PAGE_TYPE_ALBUM" {
            (Kind::Album, id.to_owned())
        } else if id.starts_with("UC") || page_type == "MUSIC_PAGE_TYPE_ARTIST" {
            (Kind::Artist, id.to_owned())
        } else { return None; }
    };
    let title = text(title);
    if title.is_empty() { return None; }
    let mut subtitle = text(detail);
    if kind == Kind::Song {
        subtitle = subtitle.split('•').map(str::trim).find(|name| !matches!(*name,
            "Song" | "Video" | "Episode" | "Música" | "Vídeo" | "Episódio" | "Canción" | "Episodio" | ""
        )).unwrap_or_default().to_owned();
    }
    Some(Item { kind, id, title, subtitle, cover: cover(thumb) })
}

fn continuation(container: &Value) -> Option<String> {
    container["continuations"][0]["nextContinuationData"]["continuation"].as_str().map(str::to_owned)
}

impl Page {
    // Album rows often omit the shared credits and artwork. Don't use a
    // playlist's owner as a song artist or replace a track-specific credit.
    fn fill_album(&mut self, header: &Value) {
        let artist = text(&header["straplineTextOne"]);
        let art = cover(&header["thumbnail"]);
        for track in self.sections.iter_mut().flat_map(|s| &mut s.items).filter(|i| i.kind == Kind::Song) {
            if track.subtitle.is_empty() { track.subtitle.clone_from(&artist); }
            if track.cover.is_none() { track.cover.clone_from(&art); }
        }
    }

    fn rows(&mut self, title: String, rows: &[Value]) {
        let items: Vec<_> = rows.iter().filter_map(item).collect();
        if !items.is_empty() { self.sections.push(Section { title, items }); }
        if self.next.is_none() {
            self.next = rows.iter().find_map(|r| r["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"].as_str().map(str::to_owned));
        }
    }

    fn shelf(&mut self, shelf: &Value) {
        if let Some(rows) = shelf["contents"].as_array() { self.rows(String::new(), rows); }
        if self.next.is_none() { self.next = continuation(shelf); }
    }

    fn carousel(&mut self, shelf: &Value, track_list: bool) {
        // Recommendations can include songs and their own continuation tokens.
        // Neither belongs to the album/playlist, even for an untitled carousel.
        let Some(rows) = shelf["contents"].as_array() else { return };
        let title = text(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]);
        let items: Vec<_> = rows.iter().filter_map(item).collect();
        if items.is_empty() { return; }
        let target = if track_list { &mut self.related } else { &mut self.sections };
        target.push(Section { title, items });
    }
}

fn parse(value: &Value, track_list: bool) -> Result<Page, Error> {
    let mut page = Page::default();
    if let Some(rows) = value.pointer("/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems").and_then(Value::as_array) {
        page.rows(String::new(), rows);
        return Ok(page);
    }
    let more = &value["continuationContents"];
    for key in ["musicPlaylistShelfContinuation", "musicShelfContinuation"] {
        if let Some(shelf) = more.get(key) {
            page.shelf(shelf);
            return Ok(page);
        }
    }
    let sections = [
        &value["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"],
        &value["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"],
        &value["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"],
        &more["sectionListContinuation"],
    ].into_iter().find(|s| s["contents"].is_array()).ok_or(Error::Invalid)?;
    if !track_list { page.next = continuation(sections); }
    for section in sections["contents"].as_array().unwrap() {
        if let Some(shelf) = section.get("musicCarouselShelfRenderer") { page.carousel(shelf, track_list); }
        for key in ["musicShelfRenderer", "musicPlaylistShelfRenderer"] {
            if let Some(shelf) = section.get(key) { page.shelf(shelf); }
        }
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Value {
        json!({"musicResponsiveListItemRenderer": {
            "playlistItemData":{"videoId":"bad"},
            "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Hello "},{"text":"World","navigationEndpoint":{"watchEndpoint":{"videoId":"_l3v7ZyJZUI"}}}]}}},
                {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song • "},{"text":"Emily"},{"text":" & "},{"text":"Sandy"},{"text":" • Album"}]}}}]
        }})
    }

    #[test]
    fn local_find_keeps_occurrences_and_matches_words_across_credits() {
        let song = Item { title: "Canção do Verão".into(), subtitle: "João".into(), ..Default::default() };
        let lists = [Section { title: String::new(), items: vec![Item::default(), song.clone(), Item::default(), song] }, Section::default()];
        let matches = Matches::new("  JOAO  cancao ".into(), &lists).unwrap();
        assert_eq!(matches.rows, [vec![1, 3], vec![]]);
        assert_eq!((matches.found, matches.total), (2, 4));
        assert_eq!(Matches::new("joao outra".into(), &lists).unwrap().found, 0);
        assert!(Matches::new("  ".into(), &lists).is_none());
    }

    #[test]
    fn skips_bad_rows_and_preserves_artists_and_pagination() {
        let mut hidden = row();
        hidden["musicResponsiveListItemRenderer"]["musicItemRendererDisplayPolicy"] = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
        let rows = json!([row(), hidden, {}, {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"more"}}}}]);
        for value in [json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":rows}}]}}}}}),
            json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":rows}}]}),
            json!({"continuationContents":{"musicShelfContinuation":{"contents":rows}}})] {
            let page = parse(&value, true).unwrap();
            assert_eq!(page.sections[0].items.len(), 1);
            let song = &page.sections[0].items[0];
            assert_eq!(song.subtitle, "Emily & Sandy");
            assert_eq!(song.title, "Hello World");
            assert_eq!(page.next.as_deref(), Some("more"));
        }
    }

    #[test]
    fn translated_track_types_do_not_replace_artist_names() {
        for label in ["Música", "Canción", "Vídeo", "Episódio", "Episodio"] {
            let mut translated = row();
            translated["musicResponsiveListItemRenderer"]["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][0]["text"] = json!(format!("{label} • "));
            assert_eq!(item(&translated).unwrap().subtitle, "Emily & Sandy");
        }
    }

    #[test]
    fn album_recommendations_have_their_own_rows_and_never_advance_the_list() {
        let token = |name| json!({"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":name}}}});
        let data = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
            "contents":[
                {"musicCarouselShelfRenderer":{"contents":[row(), token("recommendations")]}},
                {"musicShelfRenderer":{"contents":[row(), row(), token("tracks")]}}
            ], "continuations":[{"nextContinuationData":{"continuation":"sections"}}]
        }}}}});
        let mut page = parse(&data, true).unwrap();
        page.fill_album(&json!({"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"album art"}]}}}}));
        assert_eq!(page.sections.len(), 1);
        assert_eq!(page.sections[0].items.len(), 2);
        assert_eq!(page.sections[0].items[0].cover.as_deref(), Some("album art"));
        assert_eq!(page.related[0].items.len(), 1);
        assert!(page.related[0].items[0].cover.is_none());
        assert_eq!(page.next.as_deref(), Some("tracks"));
    }

    #[test]
    fn multiple_discs_and_continuations_keep_album_order_and_duplicate_occurrences() {
        let song = |id| {
            let mut value = row();
            value["musicResponsiveListItemRenderer"]["playlistItemData"]["videoId"] = json!(id);
            value
        };
        let (a, b) = ("mZdfvOuRvFc", "_l3v7ZyJZUI");
        let data = json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{
            "contents":[
                {"musicShelfRenderer":{"contents":[song(a), song(b)]}},
                {"musicShelfRenderer":{"contents":[song(a)], "continuations":[{"nextContinuationData":{"continuation":"more"}}]}},
                {"musicCarouselShelfRenderer":{"contents":[song(b)]}}
            ]
        }}}}});
        let mut album = crate::Collection::default();
        album.item.kind = Kind::Album;
        let push = |data: &Value, album: &mut crate::Collection| {
            let (tx, rx) = std::sync::mpsc::channel();
            album.catalog.pending = Some(rx);
            assert!(tx.send(parse(data, true)).is_ok());
            album.catalog.poll();
        };
        push(&data, &mut album);
        assert_eq!(album.catalog.next.as_deref(), Some("more"));
        assert!(album.copy_source().is_none());
        assert_eq!(album.catalog.related.len(), 1);
        push(&json!({"continuationContents":{"musicShelfContinuation":{"contents":[song(b), song(b)]}}}), &mut album);
        let tracks = album.copy_source().unwrap();
        assert_eq!(tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), [a, b, a, b, b]);
    }

    #[test]
    fn album_fills_missing_credits_without_overwriting_guest_artists() {
        let mut page = Page::default();
        page.rows(String::new(), &[row(), row()]);
        page.sections[0].items[0].subtitle.clear();
        page.fill_album(&json!({"straplineTextOne":{"runs":[{"text":"Album artist"}]},
            "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"cover"}]}}}}));
        let tracks = &page.sections[0].items;
        assert_eq!(tracks[0].subtitle, "Album artist");
        assert_eq!(tracks[1].subtitle, "Emily & Sandy");
        assert_eq!(tracks[0].cover.as_deref(), Some("cover"));
    }

    #[test]
    fn home_and_collection_cards() {
        let card = |id| json!({"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Hits"}]},"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}});
        let data = json!({"continuationContents":{"sectionListContinuation":{"contents":[{"musicCarouselShelfRenderer":{
            "contents":[card("VLplaylist"),card("MPREalbum"),card("UCartist")],"header":{"musicCarouselShelfBasicHeaderRenderer":{"title":{"runs":[{"text":"Featured"}]}}}}}],"continuations":[{"nextContinuationData":{"continuation":"next"}}]}}});
        let page = parse(&data, false).unwrap();
        assert_eq!(page.sections[0].title, "Featured");
        let rows = &page.sections[0].items;
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].kind, rows[1].kind, rows[2].kind), (Kind::Playlist, Kind::Album, Kind::Artist));
        assert_eq!(page.next.as_deref(), Some("next"));
    }

    #[test]
    fn public_links_keep_only_known_ids() {
        for (link, kind, id) in [
            ("https://music.youtube.com/watch?v=abc&list=PLabc-01", Kind::Playlist, "VLPLabc-01"),
            ("https://youtube.com/playlist?list=VLPL123", Kind::Playlist, "VLPL123"),
            ("https://youtu.be/mZdfvOuRvFc?si=private", Kind::Song, "mZdfvOuRvFc"),
            ("https://music.youtube.com/watch?v=_l3v7ZyJZUI&t=90", Kind::Song, "_l3v7ZyJZUI"),
            ("https://music.youtube.com/browse/MPREabc?si=private", Kind::Album, "MPREabc"),
            ("https://www.youtube.com/channel/UCartist", Kind::Artist, "UCartist"),
        ] {
            let item = public_link(link).unwrap();
            assert_eq!((item.kind, item.id.as_str()), (kind, id));
            assert!(!item.title.contains("private"));
        }
        for link in ["https://evil.com/?list=PL123", "https://youtube.com/playlist?list=../x", "abc",
            "https://music.youtube.com.evil.com/watch?v=mZdfvOuRvFc", "https://youtu.be/invalid", "https://youtube.com/browse/MPREabc/x"] {
            assert!(public_link(link).is_none());
        }
        assert!(parse(&json!({"error":{}}), false).is_err());
    }

    #[test]
    #[ignore = "uses the live public catalog and reads several audio ranges"]
    fn public_catalog_and_audio() {
        let api = Visitor::new();
        assert!(!api.id(false).expect("bootstrap").is_empty());
        eprintln!("visitor ready");
        let home = load(&api, &Request::Home, None).expect("home");
        eprintln!("home: {} sections", home.sections.len());
        assert!(!home.sections.is_empty());
        let linked = load(&api, &Request::Song("mZdfvOuRvFc".into()), None).expect("song link");
        assert_eq!(linked.sections[0].items[0].id, "mZdfvOuRvFc");
        for kind in [Kind::Playlist, Kind::Album, Kind::Artist, Kind::Song] {
            let request = Request::Search("daft punk".into(), kind);
            let page = load(&api, &request, None).expect("search");
            let results = &page.sections[0].items;
            eprintln!("{kind:?}: {} results", results.len());
            let first = results.iter().find(|i| i.kind == kind).expect("matching item");
            if let Some(token) = page.next {
                let more = load(&api, &request, Some(&token)).expect("next page");
                assert!(!more.sections.is_empty());
            }
            if kind != Kind::Song {
                let page = load(&api, &Request::Collection(kind, first.id.clone()), None).expect("collection");
                if kind != Kind::Artist {
                    assert!(page.sections.iter().flat_map(|s| &s.items).all(|i| i.kind == Kind::Song));
                }
                assert!(page.sections.iter().flat_map(|s| &s.items).any(|i| i.kind == Kind::Song));
            } else {
                let stream = crate::resolve::resolve_audio(&api, &first.id).expect("resolve");
                const BLOCK: usize = 256 * 1024;
                assert!(stream.length > (2 * BLOCK) as u64);
                let read = |start, size| crate::resolve::read_range(&stream.url, start, size).expect("AAC range");
                let first = read(0, BLOCK);
                assert_eq!(&first[4..8], b"ftyp");
                let second = read(BLOCK as u64, BLOCK);
                // A seek across a block boundary must return the same bytes as
                // sequential reads. Don't print any audio or URLs on failure.
                let overlap = read((BLOCK - 2048) as u64, 4096);
                assert!(overlap[..2048] == first[BLOCK - 2048..] && overlap[2048..] == second[..2048]);
                assert_eq!(read(stream.length / 2, 4096).len(), 4096);
                assert_eq!(read(stream.length - 4096, 4096).len(), 4096);
            }
        }
    }
}
