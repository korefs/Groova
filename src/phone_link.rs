//! Local export to the user's own phone. A fresh password-authenticated exchange per
//! connection: the short code is never sent. No credentials, audio, or remote commands.
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use serde::{Deserialize, Serialize};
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

impl Link {
    pub fn pair(mut stream: TcpStream, role: Role, code: &str) -> io::Result<Self> {
        if code.len() != 8 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        stream.set_write_timeout(Some(Duration::from_secs(8)))?;
        let pass = Password::new(code.as_bytes());
        let desktop = Identity::new(b"groova-export-desktop-v1");
        let phone = Identity::new(b"groova-export-android-v1");
        let (exchange, hello) = match role {
            Role::Desktop => Spake2::<Ed25519Group>::start_a(&pass, &desktop, &phone),
            Role::Phone => Spake2::<Ed25519Group>::start_b(&pass, &desktop, &phone),
        };
        stream.write_all(&hello)?;
        let mut peer = [0; 33];
        stream.read_exact(&mut peer)?;
        let key = exchange.finish(&peer).map_err(|_| invalid())?;
        let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|_| invalid())?;
        let outgoing = u64::from(matches!(role, Role::Phone));
        let mut link = Self { stream, cipher, outgoing, incoming: 1 - outgoing };
        // Both directions must demonstrate knowledge of the key before any metadata.
        link.send(b"ready")?;
        if link.receive(5)? != b"ready" {
            return Err(invalid());
        }
        Ok(link)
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
