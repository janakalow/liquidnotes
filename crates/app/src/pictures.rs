//! Pictures the user adds: reading them, pasting them, and showing them.

use crate::{app::App, platform};
use eframe::egui::{self, ColorImage, Event, Key, TextureHandle, TextureId, TextureOptions};
use image::{
    codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder},
    imageops::FilterType,
    metadata::Orientation,
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
};
use liquidnote_core::{picture::Bytes, CardKind, Id, Picture};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
};

/// Pictures kept ready once they are out of sight.
const KEEP: usize = 24;
/// The longest side ever sent to the graphics card.
const LARGEST: f32 = 4096.0;
/// Holding Ctrl+V repeats within this time, and must paste only once.
const REPEAT: f64 = 1.2;

// ---- Reading ----

pub fn is_picture(path: &Path) -> bool {
    ImageFormat::from_path(path).is_ok_and(|f| f.reading_enabled())
}

/// The picture the right way up; phones store photos sideways with a note.
fn decode(data: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(data)).with_guessed_format()?.into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turn);
    Ok(picture)
}

fn as_png(pixels: &RgbaImage) -> Option<Picture> {
    let mut data = Vec::new();
    let png = PngEncoder::new_with_quality(&mut data, CompressionType::Fast, PngFilter::Adaptive);
    pixels.write_with_encoder(png).ok()?;
    let (width, height) = pixels.dimensions();
    Some(Picture { width, height, format: "png".into(), data: data.into() })
}

pub fn from_pixels(width: usize, height: usize, rgba: Vec<u8>) -> Option<Picture> {
    let pixels = RgbaImage::from_raw(width.try_into().ok()?, height.try_into().ok()?, rgba)?;
    (width > 0 && height > 0).then(|| as_png(&pixels)).flatten()
}

pub fn from_file(path: &Path) -> Option<Picture> {
    let data = std::fs::read(path).ok()?;
    let format = image::guess_format(&data).ok()?;
    let picture = decode(&data).ok()?;
    match format {
        // These are small already, and stay exactly as they were.
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP => {
            Some(Picture {
                width: picture.width(),
                height: picture.height(),
                format: format.extensions_str()[0].into(),
                data: data.into(),
            })
        }
        _ => as_png(&picture.into_rgba8()),
    }
}

// ---- Pasting ----

/// Recognises a paste. egui says nothing when the clipboard holds files, so
/// that case shows only as Ctrl+V being let go without ever going down.
#[derive(Default)]
pub struct PasteKeys {
    v_down: bool,
    command_at: f64,
    pasted_at: Option<f64>,
}

enum Pasted {
    Text,
    Pixels(std::sync::Arc<ColorImage>),
    Unknown,
}

impl PasteKeys {
    fn look(&mut self, i: &egui::InputState) -> Option<Pasted> {
        let mut found = None;
        if i.modifiers.command {
            self.command_at = i.time;
        }
        for e in &i.events {
            let now = match e {
                Event::Paste(_) => Pasted::Text,
                Event::PasteImage(p) => Pasted::Pixels(p.clone()),
                Event::Key { key: Key::V, pressed: true, .. } => {
                    self.v_down = true;
                    continue;
                }
                Event::Key { key: Key::V, pressed: false, .. } => {
                    let explained = std::mem::take(&mut self.v_down);
                    if self.pasted_at.take().is_some()
                        || explained
                        || i.time - self.command_at > 0.3
                    {
                        continue;
                    }
                    found = Some(Pasted::Unknown);
                    continue;
                }
                _ => continue,
            };
            let repeat = self.pasted_at.is_some_and(|t| i.time - t < REPEAT);
            self.pasted_at = Some(i.time);
            if !repeat {
                found = Some(now);
            }
        }
        found
    }
}

impl App {
    /// Put a pasted picture in the workspace. Text being written keeps Ctrl+V
    /// for text, but can still be interrupted by a picture.
    pub fn paste_keys(&mut self, ctx: &egui::Context) {
        let Some(pasted) = ctx.input(|i| self.paste_keys.look(i)) else { return };
        let editing = self.workspace.editing.is_some();
        let writing = editing || ctx.text_edit_focused();
        if writing && (!editing || matches!(pasted, Pasted::Text)) {
            return;
        }
        let pictures = match pasted {
            Pasted::Pixels(p) => {
                let rgba = p.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                from_pixels(p.resolution()[0], p.resolution()[1], rgba).into_iter().collect()
            }
            _ => platform::clipboard_pictures(),
        };
        if !pictures.is_empty() {
            let at = ctx.input(|i| i.pointer.latest_pos());
            self.add_pictures(ctx, pictures, at);
        } else if !editing {
            self.say(ctx, NOTHING);
        }
    }

    /// For the Paste button.
    pub fn paste(&mut self, ctx: &egui::Context) {
        let pictures = platform::clipboard_pictures();
        if pictures.is_empty() {
            self.say(ctx, NOTHING);
        } else {
            self.add_pictures(ctx, pictures, None);
        }
    }

    pub fn add_picture_files(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        let pictures: Vec<_> = files.iter().filter_map(|f| from_file(f)).collect();
        if pictures.len() < files.len() {
            self.say(ctx, "Some pictures could not be read.");
        }
        self.add_pictures(ctx, pictures, None);
    }

    /// As one step to undo. `at` is where the mouse is, on screen.
    fn add_pictures(
        &mut self,
        ctx: &egui::Context,
        pictures: Vec<Picture>,
        mut at: Option<egui::Pos2>,
    ) {
        self.finish_note();
        if pictures.is_empty() {
            return;
        }
        self.selection = None;
        let before = self.project.clone();
        for p in pictures {
            let width = (p.width as f32 / ctx.pixels_per_point()).clamp(140.0, 420.0);
            let id = self.project.add_card(CardKind::Picture(p), 0.0, 0.0, width);
            self.workspace.measure(ctx, &mut self.project, id);
            self.workspace.place(&mut self.project, id, at.take());
            self.workspace.reveal(&self.project, id);
        }
        self.commit(before);
    }
}

const NOTHING: &str = "There is no picture to paste. Copy one first.";

// ---- Showing ----

struct Shown {
    texture: Option<TextureHandle>,
    width: u32,
    used: u64,
}

/// Pictures on the graphics card, made on other threads at about the size
/// they are shown. The old size stays up until the new one is ready.
pub struct Pictures {
    shown: HashMap<Id, Shown>,
    busy: HashSet<Id>,
    done: (Sender<Made>, Receiver<Made>),
    frame: u64,
}

type Made = (Id, u32, Option<ColorImage>);

impl Default for Pictures {
    fn default() -> Self {
        Self { shown: HashMap::new(), busy: HashSet::new(), done: channel(), frame: 0 }
    }
}

/// The width to prepare: halvings of the original, so that zooming does not
/// make it again for every notch, and never less than is needed.
fn width_for(p: &Picture, needed: f32) -> u32 {
    let (w, h) = (p.width.max(1) as f32, p.height.max(1) as f32);
    let mut scale = (LARGEST / w.max(h)).min(1.0);
    while w * scale / 2.0 >= needed {
        scale /= 2.0;
    }
    (w * scale).round().max(1.0) as u32
}

fn make(data: &Bytes, width: u32) -> Option<ColorImage> {
    let picture = decode(data).ok()?;
    let height = (width as f32 * picture.height() as f32 / picture.width() as f32).round();
    let picture = if width < picture.width() {
        picture.resize_exact(width, height.max(1.0) as u32, FilterType::Triangle)
    } else {
        picture
    };
    let rgba = picture.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, &rgba))
}

impl Pictures {
    /// The picture of a card, to be drawn `needed` pixels wide.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        id: Id,
        p: &Picture,
        needed: f32,
    ) -> Option<TextureId> {
        let width = width_for(p, needed);
        let frame = self.frame;
        let shown = self.shown.get_mut(&id);
        if shown.as_ref().is_none_or(|s| s.width != width) && self.busy.insert(id) {
            let (data, send, ctx) = (p.data.clone(), self.done.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                // A damaged picture must not leave the card waiting for ever.
                let made = std::panic::catch_unwind(|| make(&data, width)).ok().flatten();
                let _ = send.send((id, width, made));
                ctx.request_repaint();
            });
        }
        shown.and_then(|s| {
            s.used = frame;
            s.texture.as_ref().map(TextureHandle::id)
        })
    }

    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        while let Ok((id, width, made)) = self.done.1.try_recv() {
            self.busy.remove(&id);
            let texture = made.map(|m| ctx.load_texture("picture", m, TextureOptions::LINEAR));
            self.shown.insert(id, Shown { texture, width, used: self.frame });
        }
        let mut idle: Vec<(u64, Id)> =
            self.shown.iter().filter(|s| s.1.used < self.frame).map(|s| (s.1.used, *s.0)).collect();
        if idle.len() > KEEP {
            idle.sort_unstable();
            for (_, id) in &idle[..idle.len() - KEEP] {
                self.shown.remove(id);
            }
        }
        self.frame += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_size_is_enough_but_not_excessive() {
        let p = from_pixels(1000, 10, vec![9; 40_000]).unwrap();
        assert_eq!(width_for(&p, 1500.0), 1000);
        assert_eq!(width_for(&p, 600.0), 1000);
        assert_eq!(width_for(&p, 300.0), 500);
        assert_eq!(make(&p.data, 500).unwrap().resolution(), [500, 5]);
        assert!(make(&vec![1, 2, 3].into(), 5).is_none());
    }

    #[test]
    fn files_keep_their_own_format_when_it_is_compact() {
        let dir = std::env::temp_dir().join(format!("liquidnote-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pixels = DynamicImage::ImageRgb8(image::RgbImage::new(30, 20));
        for (name, kept) in [
            ("a.png", "png"),
            ("a.jpg", "jpg"),
            ("a.gif", "gif"),
            ("a.webp", "webp"),
            ("a.bmp", "png"),
            ("a.tiff", "png"),
        ] {
            let path = dir.join(name);
            pixels.save(&path).unwrap();
            let p = from_file(&path).unwrap();
            assert_eq!((p.width, p.height, p.format.as_str()), (30, 20, kept));
            assert!(is_picture(&path));
        }
        assert!(!is_picture(Path::new("a.pdf")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
