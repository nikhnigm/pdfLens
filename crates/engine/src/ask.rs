//! What Ask reads from a document: every page's text in reading order, a key that finds the
//! document's saved conversation again after a move (its trailer `/ID`), and a fingerprint that
//! tells when the text has changed since Ask read it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pdfcraft_ai::ask::DocText;
use pdfcraft_render::{PageRenderer, RenderConfig, RenderRequest, RequestKind};

/// The longest document key kept, in hex characters.
const MAX_KEY: usize = 64;

/// The text of each of `pages` pages of the document in `bytes`, in order; a page whose text
/// can't be read is empty. `None` when `cancel` stopped it.
pub fn document_text(bytes: Arc<Vec<u8>>, password: Option<Arc<str>>, pages: usize, cancel: &AtomicBool) -> Option<DocText> {
    let mut renderer = PageRenderer::new(bytes, RenderConfig { password, ..Default::default() });
    let mut out = DocText::default();
    for page in 0..pages {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let r = renderer.render(RenderRequest { page, kind: RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false });
        let text = r.text.filter(|_| r.error.is_none()).map(|t| t.plain_text()).unwrap_or_default();
        out.pages.push((page, text));
    }
    Some(out)
}

/// Whether `doc` has any text at all (a scanned document has none until OCR).
pub fn has_text(doc: &DocText) -> bool {
    doc.pages.iter().any(|(_, t)| !t.trim().is_empty())
}

/// The document's permanent identifier (the first string of its trailer `/ID`), as lowercase hex;
/// `None` when it has none or can't be read.
pub fn document_key(bytes: Arc<Vec<u8>>) -> Option<String> {
    let doc = pdfcraft_cos::Document::open(bytes).ok()?;
    let id = doc.trailer().get(b"ID").map(|o| doc.resolve(o))?;
    let pdfcraft_cos::Object::Array(parts) = &*id else { return None };
    let first = parts.first().map(|o| doc.resolve(o))?;
    let pdfcraft_cos::Object::String(s) = &*first else { return None };
    let hex: String = s.bytes.iter().map(|b| format!("{b:02x}")).collect::<String>().chars().take(MAX_KEY).collect();
    (!hex.is_empty()).then_some(hex)
}

/// A fingerprint of `doc`'s text (FNV-1a over each page's index and text).
pub fn fingerprint(doc: &DocText) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(PRIME);
        }
    };
    for (page, text) in &doc.pages {
        feed(&(*page as u64).to_le_bytes());
        feed(text.as_bytes());
        feed(&[0xff]);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfcraft_testkit::Pdf;

    const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

    /// A document with one page per entry of `texts` (an empty entry draws nothing), and `id` as its
    /// trailer `/ID` when given.
    fn pdf(texts: &[&str], id: Option<&str>) -> Arc<Vec<u8>> {
        let n = texts.len();
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
        let mut p =
            Pdf::new().obj("<< /Type /Catalog /Pages 2 0 R >>").obj(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" "))).obj(FONT);
        for (i, t) in texts.iter().enumerate() {
            p = p.obj(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                5 + i * 2
            ));
            let body = if t.is_empty() { String::new() } else { format!("BT /F1 12 Tf 20 100 Td ({t}) Tj ET") };
            p = p.stream("", body);
        }
        if let Some(id) = id {
            p = p.trailer_entry(&format!("/ID [<{id}> <{id}>]"));
        }
        Arc::new(p.build())
    }

    #[test]
    fn text_per_page_in_order() {
        let t = document_text(pdf(&["First page", "Second page"], None), None, 2, &AtomicBool::new(false)).unwrap();
        assert_eq!(t.pages.len(), 2);
        assert_eq!((t.pages[0].0, t.pages[1].0), (0, 1));
        assert!(t.pages[0].1.contains("First"), "{:?}", t.pages);
        assert!(t.pages[1].1.contains("Second"), "{:?}", t.pages);
        assert!(has_text(&t));
    }

    #[test]
    fn cancelled_gives_none() {
        assert!(document_text(pdf(&["x"], None), None, 1, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn scanned_has_no_text() {
        let t = document_text(pdf(&[""], None), None, 1, &AtomicBool::new(false)).unwrap();
        assert!(!has_text(&t));
    }

    #[test]
    fn key_from_trailer_id() {
        assert_eq!(document_key(pdf(&["x"], Some("0123ABCD"))).as_deref(), Some("0123abcd"));
    }

    #[test]
    fn no_id_no_key() {
        assert_eq!(document_key(pdf(&["x"], None)), None);
        assert_eq!(document_key(Arc::new(b"not a pdf".to_vec())), None);
    }

    #[test]
    fn fingerprint_changes_with_text() {
        let a = DocText { pages: vec![(0, "one".into())] };
        let b = DocText { pages: vec![(0, "one!".into())] };
        let c = DocText { pages: vec![(1, "one".into())] };
        assert_eq!(fingerprint(&a), fingerprint(&a.clone()));
        assert_ne!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&c));
    }
}
