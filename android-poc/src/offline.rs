//! User-selected M4A copies only. Never accept a path or a URI from a catalog,
//! playlist, or playback command. All reads are scoped to one private directory.
use std::io::{self, Read};
#[cfg(any(target_os = "android", target_os = "ios", test))]
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::resolve::{ResolveError, Stream};
use crate::search::Item;

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
const PREFIX: &str = "groova-local:";

pub fn init(dir: &Path) { let _ = DIRECTORY.set(dir.join("offline")); }

fn key(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX).filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn local(id: &str) -> bool { key(id).is_some() }

fn path(id: &str) -> io::Result<PathBuf> {
    let name = key(id).ok_or(io::ErrorKind::InvalidInput)?;
    Ok(DIRECTORY.get().ok_or(io::ErrorKind::NotFound)?.join(format!("{name}.m4a")))
}

// Native pickers use a fresh UUID for every copy. A playlist is a short-lived
// staging file, never a playable source, even if the same ID is requested.
pub fn take_list(key: &str) -> io::Result<Vec<u8>> {
    let file = path(&format!("{PREFIX}{key}"))?.with_extension("list");
    let result = std::fs::File::open(&file).and_then(|input| {
        let mut bytes = vec![];
        input.take(6 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    std::fs::remove_file(file)?;
    result
}

pub fn remove(id: &str) -> io::Result<()> {
    match std::fs::remove_file(path(id)?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn imported(result: &str) -> io::Result<Item> {
    let (name, title) = result.split_once(':').ok_or(io::ErrorKind::InvalidData)?;
    let id = format!("{PREFIX}{name}");
    let title = title.trim().chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    let valid = std::fs::File::open(path(&id)?).and_then(|mut file| {
        let mut header = [0; 8];
        file.read_exact(&mut header)?;
        Ok(&header[4..] == b"ftyp" && file.metadata()?.len() <= 256 * 1024 * 1024)
    });
    if !matches!(valid, Ok(true)) || title.is_empty() {
        let _ = remove(&id);
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Item { id, title, ..Default::default() })
}

pub fn stream(id: &str) -> Result<Stream, ResolveError> {
    let length = path(id).and_then(std::fs::metadata).map_err(|_| ResolveError::RequestFailed)?.len();
    Ok(Stream { url: id.to_owned(), length })
}

#[cfg(any(target_os = "android", target_os = "ios", test))]
pub fn read(id: &str, start: u64, size: usize) -> io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path(id)?)?;
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_scoped_seekable_and_never_resolved_online() {
        let dir = std::env::temp_dir().join(format!("groova-local-{}", std::process::id()));
        init(&dir);
        std::fs::create_dir_all(dir.join("offline")).unwrap();
        for id in ["groova-local:../private", "groova-local:", "file:///x", "https://bad"] {
            assert!(!local(id));
            assert!(path(id).is_err());
        }
        let name = "a0".repeat(16);
        std::fs::write(dir.join(format!("offline/{name}.m4a")), b"....ftypM4A ").unwrap();
        let staging = dir.join(format!("offline/{name}.list"));
        std::fs::write(&staging, b"Video ID\nmZdfvOuRvFc").unwrap();
        assert_eq!(crate::list_file::read(&format!("{name}:List")).unwrap().items[0].id, "mZdfvOuRvFc");
        assert!(!staging.exists());
        assert!(take_list("../private").is_err());
        let item = imported(&format!("{name}:Song: live")).unwrap();
        assert_eq!(item.title, "Song: live");
        assert_eq!(stream(&item.id).unwrap().length, 12);
        assert_eq!(crate::resolve::read_range(&item.id, 4, 4).unwrap(), b"ftyp");
        assert!(crate::resolve::read_range(&item.id, 11, 2).is_err());
        let mut library = crate::library::Library::open(Some(dir.clone()));
        library.add_audio(&format!("{name}:Song: live")).unwrap();
        library.save_queue("Local", &[item.clone(), item.clone()]).unwrap();
        let online = Item { id: "_l3v7ZyJZUI".into(), ..Default::default() };
        library.save_queue("Mixed", &[online.clone(), item.clone()]).unwrap();
        library.toggle(item.clone()).unwrap();
        library.remember(item.clone()).unwrap();
        library.delete_audio(&item.id).unwrap();
        library.remember(item.clone()).unwrap();
        assert!(stream(&item.id).is_err());
        let library = crate::library::Library::open(Some(dir.clone()));
        assert!(library.offline().is_empty() && library.history().is_empty() && !library.saved(&item));
        assert_eq!(library.playlists().len(), 1);
        assert_eq!(library.playlists()[0].items, [online]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
