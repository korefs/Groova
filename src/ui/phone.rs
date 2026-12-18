//! Export a single selection to the user's own device, not a remote access service.
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::model::Track;
use crate::phone_link::{Export, Link, PORT, Role, Song};
use super::{App, notes, widgets};

// Discover only on an explicit send. Never advertise or broadcast the code,
// and never try it against multiple candidates. The address isn't trusted:
// the receiver must still prove knowledge of the one-time code.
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

pub(super) struct Transfer {
    list: Export,
    address: String,
    code: String,
    sending: Option<mpsc::Receiver<bool>>,
    failed: bool,
}

impl Transfer {
    pub(super) fn new(name: String, tracks: Vec<Track>) -> Self {
        let tracks = tracks.into_iter().map(|t| Song { artist: t.artist_line(), id: t.id, title: t.title }).collect();
        Self { list: Export { name, tracks }, address: String::new(), code: String::new(), sending: None, failed: false }
    }

    fn send(&mut self, ctx: egui::Context, address: Option<Ipv4Addr>) {
        let (tx, rx) = mpsc::channel();
        self.sending = Some(rx);
        self.failed = false;
        let code = std::mem::take(&mut self.code);
        let list = self.list.clone();
        std::thread::spawn(move || {
            let send = || -> std::io::Result<bool> {
                let ip = address.or_else(discover).ok_or(std::io::ErrorKind::AddrNotAvailable)?;
                let socket = TcpStream::connect_timeout(&SocketAddr::from((ip, PORT)), Duration::from_secs(5))?;
                let mut link = Link::pair(socket, Role::Desktop, &code)?;
                link.send(&serde_json::to_vec(&list)?)?;
                Ok(link.receive(2)? == b"ok")
            };
            let _ = tx.send(send().unwrap_or(false));
            ctx.request_repaint();
        });
    }
}

pub(super) fn dialog(app: &mut App, ctx: &egui::Context) {
    let Some(t) = &mut app.phone else { return };
    if let Some(rx) = &t.sending {
        match rx.try_recv() {
            Ok(true) => {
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
        ui.label(tr!("phone-instructions"));
        if t.sending.is_some() {
            ui.spinner();
            return;
        }
        ui.add(egui::TextEdit::singleline(&mut t.code).hint_text(tr!("phone-code")).password(true).char_limit(8));
        ui.label(tr!("phone-manual"));
        ui.add(egui::TextEdit::singleline(&mut t.address).hint_text(tr!("phone-ip")).char_limit(15));
        if t.failed {
            ui.label(tr!("phone-failed"));
        }
        let ip = t.address.trim().parse::<Ipv4Addr>().ok().filter(Ipv4Addr::is_private);
        let ready = (t.address.trim().is_empty() || ip.is_some()) && t.code.len() == 8 && t.code.bytes().all(|b| b.is_ascii_digit());
        ui.horizontal(|ui| {
            close = widgets::pill(ui, tr!("ui-cancel"), None, false).clicked();
            ui.add_enabled_ui(ready, |ui| {
                if widgets::pill(ui, tr!("phone-send"), None, true).clicked() {
                    t.send(ctx.clone(), ip);
                }
            });
        });
    });
    if t.sending.is_none() && (close || modal.should_close()) {
        app.phone = None;
    }
}
