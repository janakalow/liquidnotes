use crate::{Image, RenderRequest};
use liquidnote_core::{Id, PageText, Rect, TextChar};
use pdfium_render::prelude::*;
use std::{collections::HashMap, path::Path, sync::OnceLock};

/// Limit on the pixels in one rendered page, about 48 MB of memory.
const MAX_PIXELS: f32 = 12_000_000.0;
/// Graphics cards are only sure to accept images up to this size.
const MAX_SIDE: f32 = 8192.0;

pub struct Engine {
    pdfium: &'static Pdfium,
    docs: HashMap<Id, PdfDocument<'static>>,
}

impl Engine {
    pub fn new() -> Result<Self, String> {
        // PDFium can only be started once in a program.
        static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();
        let pdfium = PDFIUM.get_or_init(|| bind().map(Pdfium::new)).as_ref();
        Ok(Self { pdfium: pdfium.map_err(Clone::clone)?, docs: HashMap::new() })
    }

    pub fn open(&mut self, doc: Id, path: &Path) -> Result<Vec<(f32, f32)>, String> {
        let pdf = self.pdfium.load_pdf_from_file(path, None).map_err(|e| match e {
            PdfiumError::IoError(e) if e.kind() == std::io::ErrorKind::NotFound => {
                "the file is no longer where it was".into()
            }
            PdfiumError::IoError(e) => e.to_string(),
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                "it is protected by a password".into()
            }
            _ => "it is damaged or is not a PDF".into(),
        })?;
        let sizes: Vec<_> = pdf
            .pages()
            .page_sizes()
            .map_err(|_| "its pages could not be read".to_string())?
            .iter()
            .map(|s| (side(s.width().value), side(s.height().value)))
            .collect();
        if sizes.is_empty() {
            return Err("it has no pages".into());
        }
        self.docs.insert(doc, pdf);
        Ok(sizes)
    }

    pub fn close(&mut self, doc: Id) {
        self.docs.remove(&doc);
    }

    fn page(&self, doc: Id, page: usize) -> Option<PdfPage<'static>> {
        self.docs.get(&doc)?.pages().get(page.try_into().ok()?).ok()
    }

    pub fn render(&self, r: &RenderRequest) -> Option<Image> {
        let page = self.page(r.doc, r.page)?;
        let (w, h) = (page.width().value, page.height().value);
        let scale =
            r.scale.min((MAX_PIXELS / (w * h).max(1.0)).sqrt()).min(MAX_SIDE / w.max(h).max(1.0));
        let config = PdfRenderConfig::new().set_fixed_size(
            ((w * scale).round() as i32).max(1),
            ((h * scale).round() as i32).max(1),
        );
        let bitmap = page.render_with_config(&config).ok()?;
        let full = Image {
            width: bitmap.width() as usize,
            height: bitmap.height() as usize,
            rgba: bitmap.as_rgba_bytes(),
        };
        match r.crop {
            Some(c) => crop(&full, c, scale),
            None => Some(full),
        }
    }

    pub fn text(&self, doc: Id, page: usize) -> Option<PageText> {
        let page = self.page(doc, page)?;
        let map = PageMap::new(&page)?;
        let text = page.text().ok()?;
        let chars = text
            .chars()
            .iter()
            .filter_map(|c| {
                let u = c.unicode_char()?;
                let rect = c.loose_bounds().map(|b| map.rect(&b)).unwrap_or_default();
                Some(TextChar { c: u, rect })
            })
            .collect();
        Some(PageText { chars })
    }
}

/// A page size that can be worked with, whatever a damaged file says.
fn side(points: f32) -> f32 {
    if points.is_finite() {
        points.clamp(1.0, 20_000.0)
    } else {
        600.0
    }
}

/// Converts PDF coordinates to points from the top left of the page as shown,
/// which also accounts for rotated and cropped pages.
struct PageMap {
    origin: (f32, f32),
    x_axis: (f32, f32),
    y_axis: (f32, f32),
}

impl PageMap {
    fn new(page: &PdfPage) -> Option<Self> {
        // PDFium answers in whole pixels, so measure at a large size.
        const SCALE: f32 = 10.0;
        const SPAN: f32 = 1000.0;
        let config = PdfRenderConfig::new().set_fixed_size(
            (page.width().value * SCALE).round() as i32,
            (page.height().value * SCALE).round() as i32,
        );
        let at = |x: f32, y: f32| {
            page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config)
                .ok()
                .map(|(x, y)| (x as f32 / SCALE, y as f32 / SCALE))
        };
        let o = at(0.0, 0.0)?;
        let (x, y) = (at(SPAN, 0.0)?, at(0.0, SPAN)?);
        Some(Self {
            origin: o,
            x_axis: ((x.0 - o.0) / SPAN, (x.1 - o.1) / SPAN),
            y_axis: ((y.0 - o.0) / SPAN, (y.1 - o.1) / SPAN),
        })
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.origin.0 + x * self.x_axis.0 + y * self.y_axis.0,
            self.origin.1 + x * self.x_axis.1 + y * self.y_axis.1,
        )
    }

    fn rect(&self, r: &PdfRect) -> Rect {
        let a = self.point(r.left().value, r.top().value);
        let b = self.point(r.right().value, r.bottom().value);
        Rect::new(a.0, a.1, b.0, b.1)
    }
}

fn crop(full: &Image, area: Rect, scale: f32) -> Option<Image> {
    let clamp = |v: f32, max: usize| (v * scale).round().clamp(0.0, max as f32) as usize;
    let (x0, x1) = (clamp(area.x0, full.width), clamp(area.x1, full.width));
    let (y0, y1) = (clamp(area.y0, full.height), clamp(area.y1, full.height));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut rgba = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        rgba.extend_from_slice(&full.rgba[(y * full.width + x0) * 4..(y * full.width + x1) * 4]);
    }
    Some(Image { width: x1 - x0, height: y1 - y0, rgba })
}

/// Look for PDFium next to the program, then where a Mac app bundle keeps
/// libraries, then in the folder named by PDFIUM_DIR (for development).
fn bind() -> Result<Box<dyn PdfiumLibraryBindings>, String> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        dirs.push(dir.to_path_buf());
        dirs.push(dir.join("../Frameworks"));
    }
    if let Some(dir) = std::env::var_os("PDFIUM_DIR") {
        dirs.push(dir.into());
    }
    let mut last = String::new();
    for dir in &dirs {
        match Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(dir)) {
            Ok(b) => return Ok(b),
            Err(e) => last = format!("{e:?}"),
        }
    }
    Err(format!(
        "{} was not found next to the program. ({last})",
        Pdfium::pdfium_platform_library_name().to_string_lossy()
    ))
}
