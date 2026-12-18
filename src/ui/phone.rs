//! Export a single selection to the user's own device, not a remote access service.
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::Track;
use crate::phone_link::{Digest32, Export, Key, Link, PORT, Role, Song};
use super::{App, notes, widgets};

// Discover only on an explicit send. Never advertise or broadcast the code,
// and never try it against multiple candidates. The address isn't trusted:
// the receiver must still prove knowledge of the one-time code or saved key.
fn discover() -> Option<Ipv4Addr> {
    let daemon = mdns_sd::ServiceDaemon::new().ok()?;
    let mut found = None;
    if let Ok(events) = daemon.browse("_groova-link._tcp.local.") {
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Ok(event) = events.recv_deadline(deadline) {
            if let mdns_sd::ServiceEvent::ServiceResolved(service) = event && service.port == PORT {
                for ip in service.get_addresses_v4().into_iter().filter(Ipv4Addr::is_private) {
                    if found.is_some_and(|other| other != ip) {
                        let _ = daemon.shutdown();
                        return None;
                    }
                    found = Some(ip);
                }
            }
        }
    }
    let _ = daemon.shutdown();
    found
}

const MARKER: &str = "paired-phone.json";
const SECRET: &str = "Groova phone transfer";

type Scope = Option<(String, String)>;

// A profile can remember one phone. The marker alone grants no access, and
// deleting it revokes the pairing even if the credential store is locked.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Paired {
    scope: Digest32,
    fingerprint: Digest32,
}

fn scope_id(scope: &Scope) -> Digest32 {
    Sha256::digest(serde_json::to_vec(scope).expect("serialize profile and channel")).into()
}

impl Paired {
    pub(super) fn load(dir: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(dir.join(MARKER)).ok()?).ok()
    }

    fn save(dir: &Path, scope: &Scope, key: Key) -> io::Result<Self> {
        let marker = Self { scope: scope_id(scope), fingerprint: key.fingerprint() };
        let file = dir.join(MARKER);
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&marker)?)?;
        if crate::vault::set(SECRET, dir, &key.0).is_err() || std::fs::rename(&tmp, file).is_err() {
            let _ = std::fs::remove_file(tmp);
            crate::vault::delete(SECRET, dir);
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(marker)
    }

    fn key(&self, dir: &Path, scope: &Scope) -> Option<Key> {
        if self.scope != scope_id(scope) || Self::load(dir)?.fingerprint != self.fingerprint { return None; }
        let key = Key(crate::vault::get(SECRET, dir)?.try_into().ok()?);
        (key.fingerprint() == self.fingerprint).then_some(key)
    }

    fn remove(dir: &Path) -> io::Result<()> {
        if let Err(e) = std::fs::remove_file(dir.join(MARKER)) && e.kind() != io::ErrorKind::NotFound { return Err(e); }
        crate::vault::delete(SECRET, dir);
        Ok(())
    }
}

pub(super) fn forget(app: &mut App) {
    if Paired::remove(app.backend.data_dir()).is_ok() {
        app.phone = None;
        app.paired_phone = None;
        app.toast(tr!("phone-forgotten"));
    } else { app.toast(tr!("phone-forget-failed")); }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Once, Pair, Update }

enum Outcome { Sent, Paired(Paired), Failed, NotSaved }

pub(super) struct Transfer {
    list: Export,
    id: String,
    epoch: u64,
    scope: Scope,
    mode: Mode,
    address: String,
    code: String,
    sending: Option<mpsc::Receiver<Outcome>>,
    failed: bool,
}

impl Transfer {
    pub(super) fn new(app: &App, id: String, name: String, tracks: Vec<Track>) -> Self {
        let tracks = tracks.into_iter().map(|t| Song { artist: t.artist_line(), id: t.id, title: t.title }).collect();
        Self {
            list: Export { name, tracks }, id, epoch: app.backend.api().epoch(), scope: app.offline_playlist_scope.clone(),
            mode: Mode::Once, address: String::new(), code: String::new(), sending: None, failed: false,
        }
    }

    fn send(&mut self, ctx: egui::Context, address: Option<Ipv4Addr>, backend: crate::backend::Backend, paired: Option<Paired>) {
        let (tx, rx) = mpsc::channel();
        self.sending = Some(rx);
        self.failed = false;
        let code = std::mem::take(&mut self.code);
        let (mode, list, id) = (self.mode, self.list.clone(), self.id.clone());
        let (scope, epoch) = (self.scope.clone(), self.epoch);
        std::thread::spawn(move || {
            let send = || -> io::Result<Outcome> {
                let dir = backend.data_dir();
                let current = || {
                    if backend.api().epoch() != epoch || backend.playlist_cache_scope() != scope { return Err(io::ErrorKind::Interrupted); }
                    Ok(())
                };
                current()?;
                // Unlock before connecting so an OS prompt won't use up the handshake timeout.
                let saved = if mode == Mode::Update {
                    Some(paired.and_then(|p| p.key(dir, &scope)).ok_or(io::ErrorKind::PermissionDenied)?)
                } else { None };
                let ip = address.or_else(discover).ok_or(io::ErrorKind::AddrNotAvailable)?;
                let socket = TcpStream::connect_timeout(&SocketAddr::from((ip, PORT)), Duration::from_secs(5))?;
                let (mut link, key) = match mode {
                    Mode::Once => (Link::pair(socket, Role::Desktop, &code)?, None),
                    Mode::Pair => {
                        let (link, key) = Link::remember(socket, Role::Desktop, &code)?;
                        (link, Some(key))
                    }
                    Mode::Update => (Link::resume(socket, Role::Desktop, saved.as_ref().unwrap())?, saved),
                };
                current()?;
                if let Some(key) = &key { link.send_update(key.source(&id), list)?; }
                else { link.send(&serde_json::to_vec(&list)?)?; }
                if link.receive(2)? != b"ok" { return Ok(Outcome::Failed); }
                if mode == Mode::Pair {
                    current()?;
                    return Ok(Paired::save(dir, &scope, key.unwrap()).map_or(Outcome::NotSaved, Outcome::Paired));
                }
                Ok(Outcome::Sent)
            };
            let _ = tx.send(send().unwrap_or(Outcome::Failed));
            ctx.request_repaint();
        });
    }
}

pub(super) fn dialog(app: &mut App, ctx: &egui::Context) {
    let Some(t) = &mut app.phone else { return };
    if let Some(rx) = &t.sending {
        match rx.try_recv() {
            Ok(Outcome::NotSaved) => {
                app.phone = None;
                app.toast(tr!("phone-pair-failed"));
                return;
            }
            Ok(outcome @ (Outcome::Sent | Outcome::Paired(_))) => {
                if let Outcome::Paired(marker) = outcome { app.paired_phone = Some(marker); }
                app.phone = None;
                app.toast(tr!("phone-sent"));
                return;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            _ => {
                t.sending = None;
                t.failed = true;
            }
        }
    }
    let id = egui::Id::unique("send-to-phone");
    widgets::modal_extras(ctx, id);
    let mut close = false;
    let modal = egui::Modal::new(id).frame(notes::surface().inner_margin(24)).show(ctx, |ui| {
        ui.set_width(390.0);
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.heading(tr!("phone-send"));
        ui.add(egui::Label::new(&t.list.name).truncate());
        if t.sending.is_some() {
            ui.spinner();
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let mut select = |mode, label| {
                if widgets::pill(ui, label, None, t.mode == mode).clicked() && t.mode != mode {
                    t.mode = mode;
                    t.code.clear();
                    t.failed = false;
                }
            };
            select(Mode::Once, tr!("phone-once"));
            match &app.paired_phone {
                None => select(Mode::Pair, tr!("phone-remember")),
                Some(p) if p.scope == scope_id(&t.scope) => select(Mode::Update, tr!("phone-sync")),
                Some(_) => {}
            }
        });
        ui.label(match t.mode {
            Mode::Once => tr!("phone-instructions"),
            Mode::Pair => tr!("phone-pair-help"),
            Mode::Update => tr!("phone-sync-help"),
        });
        if t.mode != Mode::Update {
            ui.add(egui::TextEdit::singleline(&mut t.code).hint_text(tr!("phone-code")).password(true).char_limit(8));
        }
        ui.label(tr!("phone-manual"));
        ui.add(egui::TextEdit::singleline(&mut t.address).hint_text(tr!("phone-ip")).char_limit(15));
        if t.failed {
            ui.label(tr!("phone-failed"));
        }
        let ip = t.address.trim().parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private);
        let valid_code = t.code.len() == 8 && t.code.bytes().all(|b| b.is_ascii_digit());
        let ready = (t.address.trim().is_empty() || ip.is_some()) && (t.mode == Mode::Update || valid_code);
        ui.horizontal(|ui| {
            close = widgets::pill(ui, tr!("ui-cancel"), None, false).clicked();
            ui.add_enabled_ui(ready, |ui| {
                if widgets::pill(ui, tr!("phone-send"), None, true).clicked() {
                    t.send(ctx.clone(), ip, app.backend.clone(), app.paired_phone.clone());
                }
            });
        });
    });
    if t.sending.is_none() && (close || modal.should_close()) {
        app.phone = None;
    }
}

#[test]
fn pairing_is_bound_to_profile_login_and_channel_and_can_be_revoked() {
    let dir = std::env::temp_dir().join(format!("groova-paired-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scope = Some(("profile".to_owned(), "channel".to_owned()));
    let key = Key([42; 32]);
    Paired::save(&dir, &scope, key.clone()).unwrap();
    let marker = Paired::load(&dir).unwrap();
    assert!(marker.key(&dir, &None).is_none());
    assert!(marker.key(&dir, &Some(("profile".into(), "another".into()))).is_none());
    assert!(marker.key(&dir, &Some(("someone".into(), "channel".into()))).is_none());
    assert_eq!(marker.key(&dir, &scope).unwrap().fingerprint(), key.fingerprint());
    assert!(marker.key(&dir.join("other"), &scope).is_none());
    Paired::remove(&dir).unwrap();
    assert!(Paired::load(&dir).is_none());
    assert!(marker.key(&dir, &scope).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
