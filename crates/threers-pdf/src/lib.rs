//! PDF documents read and drawn to pixels, with no system libraries: the
//! file's objects and cross-references (tables, streams, object streams,
//! incremental updates; rebuilt by scanning where they're broken), its
//! filters, and each page's content — paths filled and stroked
//! anti-aliased, clipped, text in its fonts (TrueType, OpenType, CFF and
//! Type 1 embedded, through threers-font; Type 3; the system's faces for
//! those not embedded), images (JPEG through zune-jpeg; masks and soft
//! masks), shadings, tiling patterns, optional content and annotations'
//! appearances.
//!
//! Encrypted files open (RC4, AES-128, AES-256) where the user password
//! is empty, as most are, or with the user's or owner's password. Images
//! in JPEG 2000, CCITT fax and JBIG2 are read with hayro's decoders;
//! transparency has its blend modes, soft masks and groups (knockout
//! groups are drawn as others).
//!
//! ```no_run
//! let doc = threers_pdf::Pdf::open(std::fs::read("paper.pdf").unwrap()).unwrap();
//! let (w, h) = doc.page_size(0).unwrap(); // points, turned as shown
//! let page = doc.render(0, 2.0).unwrap(); // two pixels a point
//! assert_eq!(page.width, (w * 2.0).round() as u32);
//! # let _ = h;
//! ```

mod codecs;
mod color;
mod crypt;
mod document;
mod encoding;
mod filter;
mod font;
mod image;
mod object;
mod raster;
mod render;
mod shading;
mod text;
mod type1;

pub use document::Error;
pub use render::TextChar;
pub use text::PageText;

/// A PDF document, opened.
pub struct Pdf {
    doc: document::Document,
}

/// A page drawn: RGBA, rows from the top, opaque.
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Whether bytes look like a PDF.
pub fn is_pdf(bytes: &[u8]) -> bool {
    object::find(&bytes[..bytes.len().min(1024)], b"%PDF-").is_some()
}

impl Pdf {
    pub fn open(bytes: Vec<u8>) -> Result<Pdf, Error> {
        Ok(Pdf { doc: document::Document::open(bytes, b"")? })
    }

    /// An encrypted file, opened with its user's or its owner's password
    /// ([`Error::Password`] where it isn't).
    pub fn open_with_password(bytes: Vec<u8>, password: &str) -> Result<Pdf, Error> {
        Ok(Pdf { doc: document::Document::open(bytes, password.as_bytes())? })
    }

    pub fn page_count(&self) -> usize {
        self.doc.pages.len()
    }

    /// Page `i`'s size in points, as it's shown (its rotation applied).
    pub fn page_size(&self, i: usize) -> Option<(f64, f64)> {
        let p = self.doc.pages.get(i)?;
        let (w, h) = (p.crop[2] - p.crop[0], p.crop[3] - p.crop[1]);
        Some(if p.rotate % 180 == 90 { (h, w) } else { (w, h) })
    }

    /// Page `i` at `scale` pixels a point (1: 72 dpi).
    pub fn render(&self, i: usize, scale: f64) -> Option<Page> {
        let scale = scale.clamp(0.01, 64.0);
        let (w, h) = self.page_size(i)?;
        // (no larger than 16k pixels a side, nor 200 million in all)
        let k = (16384.0 / (w.max(h) * scale)).min((2e8 / (w * h * scale * scale)).sqrt()).min(1.0);
        let p = render::render(&self.doc, i, scale * k)?;
        Ok::<_, ()>(Page { width: p.width, height: p.height, rgba: p.data }).ok()
    }

    /// Page `i`'s text: its characters, where each is (points, as the
    /// page is shown), and as it reads.
    pub fn text(&self, i: usize) -> PageText {
        let (w, h) = self.page_size(i).unwrap_or((0.0, 0.0));
        PageText::new(render::text(&self.doc, i), w as f32, h as f32)
    }

    /// The document's title, where its information dictionary has one.
    pub fn title(&self) -> Option<String> {
        let info = self.doc.get_dict(&self.doc.trailer, "Info")?;
        let t = self.doc.get(&info, "Title");
        let b = t.as_str()?;
        let s = if b.starts_with(&[0xFE, 0xFF]) {
            String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else {
            b.iter().map(|&c| c as char).collect()
        };
        let s = s.trim().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

#[cfg(test)]
mod tests;
