//! Local export to the user's own phone. Each connection authenticates afresh.
//! Codes, pairing keys, account credentials and audio never cross the wire.
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};

pub const PORT: u16 = 26542;
const MAX_BYTES: usize = 6 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub name: String,
    pub tracks: Vec<Song>,
}

// Only a derived fingerprint lives in library.json or the desktop profile.
// Keys are never serializable list fields, and don't implement Debug.
#[derive(Clone)]
pub struct Key(pub [u8; 32]);
pub type Digest32 = [u8; 32];

impl Key {
    pub fn fingerprint(&self) -> Digest32 { Sha256::digest(self.0).into() }

    // No raw playlist or account identifier is sent to the phone. Re-pairing
    // starts a new namespace, so a replacement PC can't overwrite old lists.
    #[allow(dead_code)]
    pub fn source(&self, id: &str) -> Digest32 {
        derive(&self.0, b"groova-list-v2", id.as_bytes())
    }
}

fn derive(secret: &[u8], salt: &[u8], info: &[u8]) -> Digest32 {
    let mut output = [0; 32];
    hkdf::Hkdf::<Sha256>::new(Some(salt), secret).expand(info, &mut output).expect("32-byte HKDF output");
    output
}

// Each binary constructs only its own role; loopback tests exercise both sides.
#[allow(dead_code)]
pub enum Role {
    Desktop,
    Phone,
}

pub struct Link {
    stream: TcpStream,
    cipher: ChaCha20Poly1305,
    outgoing: u64,
    incoming: u64,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn check_code(code: &str) -> io::Result<()> {
    if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_digit()) { return Err(invalid()); }
    Ok(())
}

const MAX_SONGS: usize = 20_000;

// A fresh ordered set of references makes moves and deletes cheap, and also
// represents duplicate occurrences. Only changed song metadata is resent.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Entry {
    Keep(u32),
    New(Song),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    name: String,
    tracks: Vec<Entry>,
}

fn digest(song: &Song) -> io::Result<Digest32> {
    Ok(Sha256::digest(serde_json::to_vec(song)?).into())
}

impl Update {
    fn between(list: Export, previous: &[u8]) -> io::Result<Self> {
        let (hashes, remainder) = previous.as_chunks::<32>();
        if !remainder.is_empty() || hashes.len() > MAX_SONGS
            || list.tracks.is_empty() || list.tracks.len() > MAX_SONGS || serde_json::to_vec(&list)?.len() > MAX_BYTES {
            return Err(invalid());
        }
        let mut available = HashMap::<&Digest32, Vec<u32>>::new();
        for (i, hash) in hashes.iter().enumerate() {
            available.entry(hash).or_default().push(i as u32);
        }
        let mut tracks = Vec::with_capacity(list.tracks.len());
        for song in list.tracks {
            let index = available.get_mut(&digest(&song)?).and_then(Vec::pop);
            tracks.push(index.map_or_else(|| Entry::New(song), Entry::Keep));
        }
        Ok(Self { name: list.name, tracks })
    }

    fn apply(self, previous: &[Song]) -> io::Result<Export> {
        if self.tracks.is_empty() || self.tracks.len() > MAX_SONGS { return Err(invalid()); }
        let mut used = vec![false; previous.len()];
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for entry in self.tracks {
            tracks.push(match entry {
                Entry::New(song) => song,
                Entry::Keep(index) => {
                    // Each prior occurrence can be consumed only once: a tiny
                    // frame must not multiply a large title thousands of times.
                    let taken = used.get_mut(index as usize).ok_or_else(invalid)?;
                    if *taken { return Err(invalid()); }
                    *taken = true;
                    previous[index as usize].clone()
                }
            });
        }
        let list = Export { name: self.name, tracks };
        if serde_json::to_vec(&list)?.len() > MAX_BYTES { return Err(invalid()); }
        Ok(list)
    }
}

impl Link {
    pub fn pair(stream: TcpStream, role: Role, code: &str) -> io::Result<Self> {
        check_code(code)?;
        let (link, _) = Self::connect(stream, role, code.as_bytes(), b"groova-export-desktop-v1", b"groova-export-android-v1")?;
        Ok(link)
    }

    // Both screens have to opt in. In particular a one-time import can never
    // silently become a persistent pairing, even with the correct short code.
    pub fn remember(stream: TcpStream, role: Role, code: &str) -> io::Result<(Self, Key)> {
        check_code(code)?;
        Self::connect(stream, role, code.as_bytes(), b"groova-pair-desktop-v2", b"groova-pair-phone-v2")
    }

    pub fn resume(stream: TcpStream, role: Role, key: &Key) -> io::Result<Self> {
        let (link, _) = Self::connect(stream, role, &key.0, b"groova-sync-desktop-v2", b"groova-sync-phone-v2")?;
        Ok(link)
    }

    fn connect(mut stream: TcpStream, role: Role, secret: &[u8], a: &[u8], b: &[u8]) -> io::Result<(Self, Key)> {
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        stream.set_write_timeout(Some(Duration::from_secs(8)))?;
        let pass = Password::new(secret);
        let desktop = Identity::new(a);
        let phone = Identity::new(b);
        let (exchange, hello) = match role {
            Role::Desktop => Spake2::<Ed25519Group>::start_a(&pass, &desktop, &phone),
            Role::Phone => Spake2::<Ed25519Group>::start_b(&pass, &desktop, &phone),
        };
        stream.write_all(&hello)?;
        let mut peer = [0; 33];
        stream.read_exact(&mut peer)?;
        let key = exchange.finish(&peer).map_err(|_| invalid())?;
        let pairing = Key(derive(&key, b"groova-transfer-v2", b"pairing"));
        let session = derive(&key, b"groova-transfer-v2", b"traffic");
        let traffic = if a == b"groova-export-desktop-v1" { key.as_slice() } else { &session };
        let cipher = ChaCha20Poly1305::new_from_slice(traffic).map_err(|_| invalid())?;
        let outgoing = u64::from(matches!(role, Role::Phone));
        let mut link = Self { stream, cipher, outgoing, incoming: 1 - outgoing };
        // Both directions must demonstrate knowledge of the key before any metadata.
        link.send(b"ready")?;
        if link.receive(5)? != b"ready" {
            return Err(invalid());
        }
        Ok((link, pairing))
    }

    #[allow(dead_code)] // Sender only, also exercised in loopback tests.
    pub fn send_update(&mut self, source: Digest32, list: Export) -> io::Result<()> {
        self.send(&source)?;
        let hashes = self.receive(MAX_SONGS * 32)?;
        self.send(&serde_json::to_vec(&Update::between(list, &hashes)?)?)
    }

    #[allow(dead_code)] // Receiver only.
    pub fn receive_update<'a>(&mut self, lookup: impl FnOnce(Digest32) -> Option<&'a Export>) -> io::Result<(Digest32, Export)> {
        let source = self.receive(32)?.try_into().map_err(|_| invalid())?;
        let previous = lookup(source).map_or(&[][..], |list| list.tracks.as_slice());
        if previous.len() > MAX_SONGS { return Err(invalid()); }
        let mut hashes = Vec::with_capacity(previous.len() * 32);
        for song in previous { hashes.extend_from_slice(&digest(song)?); }
        self.send(&hashes)?;
        let update: Update = serde_json::from_slice(&self.receive(MAX_BYTES)?)?;
        Ok((source, update.apply(previous)?))
    }

    // Even nonces for the desktop, odd for the phone, under a single-use key.
    fn nonce(counter: &mut u64) -> Nonce {
        let mut nonce = Nonce::default();
        nonce[4..].copy_from_slice(&counter.to_be_bytes());
        *counter += 2;
        nonce
    }

    pub fn send(&mut self, data: &[u8]) -> io::Result<()> {
        if data.len() > MAX_BYTES {
            return Err(invalid());
        }
        let frame = self.cipher.encrypt(&Self::nonce(&mut self.outgoing), data).map_err(|_| invalid())?;
        self.stream.write_all(&(frame.len() as u32).to_be_bytes())?;
        self.stream.write_all(&frame)
    }

    pub fn receive(&mut self, limit: usize) -> io::Result<Vec<u8>> {
        let mut size = [0; 4];
        self.stream.read_exact(&mut size)?;
        let size = u32::from_be_bytes(size) as usize;
        if !(16..=limit.min(MAX_BYTES) + 16).contains(&size) {
            return Err(invalid());
        }
        let mut frame = vec![0; size];
        self.stream.read_exact(&mut frame)?;
        self.cipher.decrypt(&Self::nonce(&mut self.incoming), frame.as_ref()).map_err(|_| invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn pairing_and_update_require_the_matching_mode_and_key() {
        let connect = || {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let desktop = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (desktop, listener.accept().unwrap().0)
        };
        let (desktop, phone) = connect();
        let receiver = std::thread::spawn(move || Link::pair(phone, Role::Phone, "12345678"));
        assert!(Link::remember(desktop, Role::Desktop, "12345678").is_err());
        assert!(receiver.join().unwrap().is_err());

        let (desktop, phone) = connect();
        let receiver = std::thread::spawn(move || Link::remember(phone, Role::Phone, "12345678").unwrap().1);
        let (_, sender_key) = Link::remember(desktop, Role::Desktop, "12345678").unwrap();
        let phone_key = receiver.join().unwrap();
        assert_eq!(sender_key.fingerprint(), phone_key.fingerprint());
        let source = sender_key.source("LM");
        assert_ne!(source, sender_key.source("other"));
        assert_ne!(source, Key([42; 32]).source("LM"));

        let (desktop, phone) = connect();
        let receiver = std::thread::spawn(move || Link::resume(phone, Role::Phone, &Key([42; 32])));
        assert!(Link::resume(desktop, Role::Desktop, &sender_key).is_err());
        assert!(receiver.join().unwrap().is_err());

        let (desktop, phone) = connect();
        let song = Song { id: "mZdfvOuRvFc".into(), title: "A".into(), artist: "B".into() };
        let old = Export { name: "old".into(), tracks: vec![song.clone()] };
        let receiver = std::thread::spawn(move || {
            let mut link = Link::resume(phone, Role::Phone, &phone_key).unwrap();
            link.receive_update(|id| (id == source).then_some(&old)).unwrap()
        });
        let list = Export { name: "new".into(), tracks: vec![song.clone(), song] };
        Link::resume(desktop, Role::Desktop, &sender_key).unwrap().send_update(source, list.clone()).unwrap();
        assert_eq!(receiver.join().unwrap(), (source, list));
    }

    #[test]
    fn changes_reuse_only_unchanged_occurrences_and_reject_bad_indices() {
        let song = |title: &str| Song { id: "mZdfvOuRvFc".into(), title: title.into(), artist: "B".into() };
        let old = [song("A"), song("B"), song("A"), song("removed")];
        let hashes: Vec<u8> = old.iter().flat_map(|s| digest(s).unwrap()).collect();
        let list = Export { name: "new".into(), tracks: vec![song("B"), song("A"), song("A"), song("C")] };
        let update = Update::between(list.clone(), &hashes).unwrap();
        assert!(matches!(update.tracks.as_slice(), [Entry::Keep(1), Entry::Keep(_), Entry::Keep(_), Entry::New(_)]));
        assert_eq!(update.apply(&old).unwrap(), list);
        for tracks in [vec![Entry::Keep(0), Entry::Keep(0)], vec![Entry::Keep(4)], vec![]] {
            assert!(Update { name: "bad".into(), tracks }.apply(&old).is_err());
        }
        assert!(Update::between(list, &[0; 31]).is_err());
    }

    #[test]
    fn only_a_matching_phone_receives_the_export() {
        for valid in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let receiver = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let link = Link::pair(stream, Role::Phone, "12345678");
                if valid {
                    let mut link = link.unwrap();
                    assert_eq!(link.receive(100).unwrap(), b"metadata");
                    link.send(b"ok").unwrap();
                } else {
                    assert!(link.is_err());
                }
            });
            let stream = TcpStream::connect(addr).unwrap();
            let link = Link::pair(stream, Role::Desktop, if valid { "12345678" } else { "12345679" });
            if valid {
                let mut link = link.unwrap();
                link.send(b"metadata").unwrap();
                assert_eq!(link.receive(2).unwrap(), b"ok");
            } else {
                assert!(link.is_err());
            }
            receiver.join().unwrap();
        }
    }
}
