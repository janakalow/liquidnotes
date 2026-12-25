use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use liquidnote_core::{Id, Rect};
use liquidnote_pdf::{Image, PdfService, RenderRequest};
use std::collections::{HashMap, HashSet};

/// Images kept in memory once they are out of sight.
const KEEP: usize = 24;

type Key = (Id, usize, Option<[u32; 4]>);

fn key(r: &RenderRequest) -> Key {
    let bits = |c: Rect| [c.x0, c.y0, c.x1, c.y1].map(f32::to_bits);
    (r.doc, r.page, r.crop.map(bits))
}

struct Entry {
    texture: TextureHandle,
    scale: f32,
    used: u64,
}

/// Page images on the graphics card. Asking for one that is missing, or drawn
/// for another zoom level, queues it; the old image is shown meanwhile.
#[derive(Default)]
pub struct Images {
    entries: HashMap<Key, Entry>,
    wanted: Vec<RenderRequest>,
    failed: HashSet<Key>,
    frame: u64,
}

impl Images {
    pub fn get(&mut self, r: RenderRequest) -> Option<TextureId> {
        let k = key(&r);
        let frame = self.frame;
        let entry = self.entries.get_mut(&k);
        let current = entry.as_ref().is_some_and(|e| (e.scale / r.scale - 1.0).abs() < 0.01);
        if !current && !self.failed.contains(&k) && !self.wanted.contains(&r) {
            self.wanted.push(r);
        }
        entry.map(|e| {
            e.used = frame;
            e.texture.id()
        })
    }

    /// The image of a whole page, if there is one, at whatever scale it is.
    pub fn page(&self, doc: Id, page: usize) -> Option<TextureId> {
        self.entries.get(&(doc, page, None)).map(|e| e.texture.id())
    }

    pub fn insert(&mut self, ctx: &egui::Context, r: RenderRequest, image: Image) {
        let pixels = ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
        let texture = ctx.load_texture("page", pixels, TextureOptions::LINEAR);
        self.entries.insert(key(&r), Entry { texture, scale: r.scale, used: self.frame });
    }

    pub fn fail(&mut self, r: &RenderRequest) {
        self.failed.insert(key(r));
    }

    pub fn forget(&mut self, doc: Id) {
        self.entries.retain(|k, _| k.0 != doc);
        self.failed.retain(|k| k.0 != doc);
    }

    pub fn end_frame(&mut self, pdf: &PdfService) {
        pdf.want(std::mem::take(&mut self.wanted));
        let mut idle: Vec<(u64, Key)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.used != self.frame)
            .map(|(k, e)| (e.used, *k))
            .collect();
        if idle.len() > KEEP {
            idle.sort_unstable();
            for (_, k) in &idle[..idle.len() - KEEP] {
                self.entries.remove(k);
            }
        }
        self.frame += 1;
    }
}
