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
}

impl Kind {
    fn filter(self) -> &'static str {
        match self {
            Self::Song => "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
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

#[derive(Clone, Default)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Default)]
pub struct Page {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    pub next: Option<String>,
}

#[derive(Clone)]
pub enum Request {
    Home,
    Search(String, Kind),
    Collection(String),
}

pub fn load(api: &Visitor, request: &Request, next: Option<&str>) -> Result<Page, Error> {
    let (endpoint, mut body) = match request {
        Request::Home => ("browse", json!({"browseId":"FEmusic_home"})),
        Request::Search(query, kind) if !query.trim().is_empty() => ("search", json!({"query":query.trim(), "params":kind.filter()})),
        Request::Collection(id) => ("browse", json!({"browseId":id})),
        _ => return Err(Error::Invalid),
    };
    if let Some(token) = next { body = json!({"continuation":token}); }
    let response = api.call(endpoint, body)?;
    let mut page = parse(&response)?;
    if matches!(request, Request::Collection(_)) && next.is_none() {
        let header = &response["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]["musicResponsiveHeaderRenderer"];
        let title = text(&header["title"]);
        if !title.is_empty() { page.title = Some(title); }
        if matches!(request, Request::Collection(id) if id.starts_with("MPRE")) {
            page.fill_album(header);
        }
    }
    if page.next.as_deref() == next { page.next = None; }
    Ok(page)
}

/// Resolve links locally. Never fetch the URL pasted into Search.
pub fn playlist_link(input: &str) -> Option<Item> {
    let url = reqwest::Url::parse(input.trim()).ok()?;
    if url.scheme() != "https" || !matches!(url.host_str()?, "music.youtube.com" | "www.youtube.com" | "youtube.com" | "youtu.be" | "m.youtube.com") { return None; }
    let (_, id) = url.query_pairs().find(|(k, _)| k == "list")?;
    if id.is_empty() || id.len() > 150 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_'|b'-')) { return None; }
    Some(Item { kind: Kind::Playlist, id: format!("VL{id}"), title: id.into_owned(), ..Default::default() })
}

fn text(value: &Value) -> String {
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
        } else { return None; }
    };
    let title = text(title);
    if title.is_empty() { return None; }
    let mut subtitle = text(detail);
    if kind == Kind::Song {
        subtitle = subtitle.split('•').map(str::trim).find(|name| !matches!(*name, "Song" | "Video" | "Episode" | "")).unwrap_or_default().to_owned();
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

    fn shelf(&mut self, shelf: &Value, carousel: bool) {
        let title = if carousel { text(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]) } else { String::new() };
        if let Some(rows) = shelf["contents"].as_array() { self.rows(title, rows); }
        if !carousel && self.next.is_none() { self.next = continuation(shelf); }
    }
}

fn parse(value: &Value) -> Result<Page, Error> {
    let mut page = Page::default();
    if let Some(rows) = value.pointer("/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems").and_then(Value::as_array) {
        page.rows(String::new(), rows);
        return Ok(page);
    }
    let more = &value["continuationContents"];
    for key in ["musicPlaylistShelfContinuation", "musicShelfContinuation"] {
        if let Some(shelf) = more.get(key) {
            page.shelf(shelf, false);
            return Ok(page);
        }
    }
    let sections = [
        &value["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"],
        &value["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"],
        &value["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"],
        &more["sectionListContinuation"],
    ].into_iter().find(|s| s["contents"].is_array()).ok_or(Error::Invalid)?;
    page.next = continuation(sections);
    for section in sections["contents"].as_array().unwrap() {
        for key in ["musicCarouselShelfRenderer", "musicShelfRenderer", "musicPlaylistShelfRenderer"] {
            if let Some(shelf) = section.get(key) { page.shelf(shelf, key == "musicCarouselShelfRenderer"); }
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
    fn skips_bad_rows_and_preserves_artists_and_pagination() {
        let mut hidden = row();
        hidden["musicResponsiveListItemRenderer"]["musicItemRendererDisplayPolicy"] = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
        let rows = json!([row(), hidden, {}, {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"more"}}}}]);
        for value in [json!({"contents":{"twoColumnBrowseResultsRenderer":{"secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{"contents":rows}}]}}}}}),
            json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":rows}}]}),
            json!({"continuationContents":{"musicShelfContinuation":{"contents":rows}}})] {
            let page = parse(&value).unwrap();
            assert_eq!(page.sections[0].items.len(), 1);
            let song = &page.sections[0].items[0];
            assert_eq!(song.subtitle, "Emily & Sandy");
            assert_eq!(song.title, "Hello World");
            assert_eq!(page.next.as_deref(), Some("more"));
        }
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
        let page = parse(&data).unwrap();
        assert_eq!(page.sections[0].title, "Featured");
        let rows = &page.sections[0].items;
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].kind, rows[1].kind), (Kind::Playlist, Kind::Album));
        assert_eq!(page.next.as_deref(), Some("next"));
    }

    #[test]
    fn only_reads_playlist_ids_from_known_links() {
        assert_eq!(playlist_link("https://music.youtube.com/watch?v=abc&list=PLabc-01").unwrap().id,"VLPLabc-01");
        for link in ["https://evil.com/?list=PL123", "https://youtube.com/?list=../x", "abc"] { assert!(playlist_link(link).is_none()); }
        assert!(parse(&json!({"error":{}})).is_err());
    }

    #[test]
    #[ignore = "uses the live public catalog and reads a short audio range"]
    fn public_catalog_and_audio() {
        let api = Visitor::new();
        assert!(!api.id(false).expect("bootstrap").is_empty());
        eprintln!("visitor ready");
        let home = load(&api, &Request::Home, None).expect("home");
        eprintln!("home: {} sections", home.sections.len());
        assert!(!home.sections.is_empty());
        for kind in [Kind::Playlist, Kind::Album, Kind::Song] {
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
                let page = load(&api, &Request::Collection(first.id.clone()), None).expect("collection");
                assert!(page.sections.iter().flat_map(|s| &s.items).any(|i| i.kind == Kind::Song));
            } else {
                let url = crate::resolve::resolve_audio(&api, &first.id).expect("resolve");
                let response = api.http.get(url).header("Range", "bytes=0-65535").send().and_then(|r| r.error_for_status()).map_err(|_| "media request failed").unwrap();
                let mut header = [0; 65536];
                std::io::Read::read_exact(&mut {response}, &mut header).expect("audio bytes");
                assert_eq!(&header[4..8], b"ftyp");
            }
        }
    }
}
