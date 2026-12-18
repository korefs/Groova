//! Fetch visible thumbnails only. Keep both outstanding work and GPU memory bounded.
use std::{collections::VecDeque, io::{Cursor, Read}, sync::mpsc};
use eframe::egui::{self, ColorImage, TextureHandle};
use reqwest::blocking::Client;

#[derive(Default)]
pub struct Covers {
    textures: VecDeque<(String, Option<TextureHandle>)>,
    pending: Vec<(String, mpsc::Receiver<Option<ColorImage>>)>,
}

impl Covers {
    // Don't keep an offline failure after the user retries a catalog request.
    pub fn retry_failed(&mut self) { self.textures.retain(|(_, image)| image.is_some()); }

    pub fn get(&mut self, ctx: &egui::Context, http: &Client, url: &str) -> Option<egui::TextureId> {
        if let Some(index) = self.textures.iter().position(|(key, _)| key == url) {
            let entry = self.textures.remove(index)?;
            let id = entry.1.as_ref().map(TextureHandle::id);
            self.textures.push_front(entry);
            return id;
        }
        if self.pending.len() >= 4 || self.pending.iter().any(|(key, _)| key == url) { return None; }
        let (send, receive) = mpsc::channel();
        self.pending.push((url.into(), receive));
        let (ctx, http, url) = (ctx.clone(), http.clone(), url.to_owned());
        std::thread::spawn(move || {
            let _ = send.send(download(&http, &url));
            ctx.request_repaint();
        });
        None
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.pending.retain(|(url, rx)| {
            let image = match rx.try_recv() {
                Ok(image) => image,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(_) => None,
            };
            self.textures.push_front((url.clone(), image.map(|pixels| ctx.load_texture("cover", pixels, egui::TextureOptions::LINEAR))));
            self.textures.truncate(96);
            false
        });
    }
}

#[test]
fn retry_forgets_failed_cover_lookups() {
    let mut covers = Covers::default();
    covers.textures.push_back(("offline".into(), None));
    covers.retry_failed();
    assert!(covers.textures.is_empty());
}

fn download(http: &Client, url: &str) -> Option<ColorImage> {
    let url = reqwest::Url::parse(url).ok()?;
    if url.scheme() != "https" || ![".ytimg.com", ".googleusercontent.com", ".ggpht.com"].iter().any(|domain| url.host_str().is_some_and(|host| host.ends_with(domain))) { return None; }
    let mut bytes = vec![];
    http.get(url).send().ok()?.error_for_status().ok()?.take(2 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.resize_to_fill(176, 176, image::imageops::FilterType::Triangle).into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([176, 176], &rgba))
}
