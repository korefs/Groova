//! Local imports from Groova desktop exports and extracted Google Takeout CSVs.
//! Never follow URLs or accept private audio identifiers supplied by a document.
use serde::Deserialize;
use serde_json::{Value, json};

use crate::resolve::valid_video_id;
use crate::search::{Item, Section, text};
use crate::visitor::Visitor;

#[derive(Deserialize)]
struct DesktopList {
    name: String,
    tracks: Vec<Track>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Track {
    video_id: String,
    title: String,
    artists: Vec<String>,
}

fn song(id: &str, title: &str, artist: &str) -> Option<Item> {
    if !valid_video_id(id) || title.len() + artist.len() > 4096 { return None; }
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = if title.trim().is_empty() { id.to_owned() } else { clean(title) };
    Some(Item { id: id.into(), title, subtitle: clean(artist), ..Default::default() })
}

pub fn read(result: &str) -> Option<Section> {
    let (key, name) = result.split_once(':')?;
    parse(&crate::offline::take_list(key).ok()?, name)
}

fn parse(bytes: &[u8], name: &str) -> Option<Section> {
    if bytes.len() > 6 * 1024 * 1024 { return None; }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii();
    let mut list = Section { title: name.into(), items: vec![] };
    if bytes.starts_with(b"{") {
        let export: DesktopList = serde_json::from_slice(bytes).ok()?;
        if export.tracks.len() > 20_000 { return None; }
        if !export.name.trim().is_empty() { list.title = export.name; }
        for track in export.tracks {
            list.items.push(song(&track.video_id, &track.title, &track.artists.join(", "))?);
        }
    } else {
        let mut reader = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(bytes);
        let headers = reader.headers().ok()?;
        let column = |names: &[&str]| headers.iter().position(|h| names.iter().any(|name| h.eq_ignore_ascii_case(name)));
        let id = column(&["Video ID", "Playlist Video ID", "videoId", "ID do vídeo", "ID del vídeo"])?;
        let title = column(&["Song Title", "Title", "Título da música", "Título de la canción"]);
        let artist = column(&["Artist Name", "Artists", "Nome do artista", "Nombre del artista"]);
        for row in reader.records() {
            if list.items.len() == 20_000 { return None; }
            let row = row.ok()?;
            let field = |col: Option<usize>| col.and_then(|i| row.get(i)).unwrap_or_default();
            list.items.push(song(row.get(id)?, field(title), field(artist))?);
        }
    }
    (!list.items.is_empty() && !list.title.trim().is_empty()).then_some(list)
}

pub fn untitled(track: &Item) -> bool {
    track.kind == crate::Kind::Song && track.title == track.id && valid_video_id(&track.id)
}

pub fn replacement<'a>(track: &Item, titles: &'a [Item]) -> Option<&'a Item> {
    if !untitled(track) { return None; }
    titles.iter().find(|t| t.kind == track.kind && t.id == track.id && !t.title.is_empty() && t.title != t.id)
}

// Move past unavailable items too, so one bad batch cannot block the rest.
pub fn batch(items: &[Item], offset: &mut usize) -> Vec<String> {
    let mut ids = Vec::new();
    for (index, item) in items.iter().enumerate().cycle().skip(*offset).take(items.len()) {
        if untitled(item) && !ids.contains(&item.id) {
            ids.push(item.id.clone());
            *offset = (index + 1) % items.len();
            if ids.len() == 50 { break; }
        }
    }
    ids
}

pub fn lookup(api: &Visitor, ids: &[String]) -> Result<Vec<Item>, crate::visitor::Error> {
    let data = api.call("music/get_queue", json!({"videoIds":ids}))?;
    Ok(titles(&data, ids))
}

fn titles(data: &Value, ids: &[String]) -> Vec<Item> {
    data["queueDatas"].as_array().into_iter().flatten().filter_map(|row| {
        let content = &row["content"];
        let panel = content.get("playlistPanelVideoRenderer").unwrap_or(
            &content["playlistPanelVideoWrapperRenderer"]["primaryRenderer"]["playlistPanelVideoRenderer"]);
        let id = panel["videoId"].as_str()?;
        let title = text(&panel["title"]);
        if title.is_empty() || title == id || !ids.iter().any(|wanted| wanted == id) { return None; }
        let artist = text(&panel["longBylineText"]);
        song(id, &title, artist.split('•').next().unwrap_or_default())
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groova_exports_preserve_names_and_duplicates_but_ignore_urls() {
        let csv = "\u{feff}position,title,artists,album,durationSeconds,videoId,url\r\n1,\"東京, \"\"live\"\"\nEncore\",Björk,,125,mZdfvOuRvFc,https://example.com";
        let list = parse(csv.as_bytes(), "Mix").unwrap();
        assert_eq!(list.items[0].title, "東京, \"live\" Encore");
        assert_eq!(list.items[0].subtitle, "Björk");
        assert!(list.items[0].cover.is_none());
        let track = json!({"videoId":"mZdfvOuRvFc","title":"Track","artists":["A","B"],"url":"file:///private"});
        let json = json!({"name":"Album", "tracks":[track, track]});
        let list = parse(json.to_string().as_bytes(), "File").unwrap();
        assert_eq!(list.title, "Album");
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.items[0], list.items[1]);
        assert_eq!(list.items[0].subtitle, "A, B");
    }

    #[test]
    fn takeout_library_and_playlist_ids_are_not_interchangeable() {
        let csv = b"Video ID,Song Title,Album Title,Artist Name\nmZdfvOuRvFc,Superheroes,Discovery,Daft Punk";
        let list = parse(csv, "Library").unwrap();
        assert_eq!(list.items[0].subtitle, "Daft Punk");
        assert!(!untitled(&list.items[0]));
        let list = parse(b"Video ID,Time Added\nmZdfvOuRvFc,2020\nmZdfvOuRvFc,2021", "List").unwrap();
        assert_eq!(batch(&list.items, &mut 0), ["mZdfvOuRvFc"]);
        for csv in ["Playlist ID\nmZdfvOuRvFc", "Video ID\n", "Video ID\nmZdfvOuRvFc\ninvalid", "Video ID\ngroova-local:0123456789abcdef0123456789abcdef"] {
            assert!(parse(csv.as_bytes(), "Bad").is_none());
        }
        assert!(parse(format!("Video ID\n{}", "mZdfvOuRvFc\n".repeat(20001)).as_bytes(), "Large").is_none());
    }

    #[test]
    fn lookup_is_bounded_and_matches_requested_ids_not_positions() {
        let items: Vec<_> = (0..60).map(|i| song(&format!("{i:011}"), "", "").unwrap()).collect();
        let mut offset = 0;
        let ids = batch(&items, &mut offset);
        assert_eq!(ids.len(), 50);
        assert_eq!(batch(&items, &mut offset)[0], items[50].id);
        let row = |id: &str| json!({"content":{"playlistPanelVideoRenderer":{"videoId":id,"title":{"simpleText":"Song"},"longBylineText":{"simpleText":"Artist • Album"}}}});
        let found = titles(&json!({"queueDatas":[row(&items[59].id),row(&ids[2])]}), &ids);
        assert_eq!(found, [song(&ids[2], "Song", "Artist").unwrap()]);
    }
}
