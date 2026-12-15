//! `defined_words`, `defined_word_add`, `defined_word_remove`: a word or phrase underlined
//! wherever it appears, as text-markup annotations tagged `Defined word: <phrase>` with its meaning
//! as their text. The app can also draw them on screen only; that list is the app's own, not here.

use std::collections::BTreeMap;

use super::error::{Result, ToolError, failed};
use super::json::Args;
use super::pages::extract_parallel;
use super::{Automation, Value, json};
use pdfcraft_engine::defined_words::{self as dw, Look, Occurrences};

/// The default underline colour, `#1B63E0`.
const BLUE: [f32; 3] = [27.0 / 255.0, 99.0 / 255.0, 224.0 / 255.0];

impl Automation {
    /// Where each of `phrases` appears in the document `a` names.
    fn find_defined(&mut self, a: &Args, phrases: &[String]) -> Result<Vec<Occurrences>> {
        let doc = self.doc(a)?;
        let (id, n) = (doc.id, doc.info.pages.len());
        let pages: Vec<usize> = (0..n).collect();
        let texts = self.page_text_results(id, &pages, &mut extract_parallel)?;
        let texts: Vec<_> = texts.into_iter().filter_map(|(p, t)| t.ok().map(|t| (p, t))).collect();
        Ok(phrases.iter().map(|p| dw::occurrences(texts.iter().cloned(), p)).collect())
    }

    /// The defined words the document's own underlines record, with where each appears.
    pub(crate) fn defined_words(&mut self, a: &Args) -> Result<Value> {
        let tagged = dw::tagged(&self.doc(a)?.info.annotations);
        let mut words: BTreeMap<String, String> = BTreeMap::new();
        // In document order, the first underline's text is the word's meaning.
        let mut order = Vec::new();
        for t in tagged {
            if let std::collections::btree_map::Entry::Vacant(e) = words.entry(t.phrase) {
                order.push(e.key().clone());
                e.insert(t.contents);
            }
        }
        let occ = self.find_defined(a, &order)?;
        let capped = occ.iter().any(|o| o.capped);
        let list: Vec<Value> = order
            .iter()
            .zip(&occ)
            .map(|(phrase, o)| {
                let contents = words.get(phrase).cloned().unwrap_or_default();
                let meaning = pdfcraft_ai::parse_answer(&contents).map(|a| a.meaning).unwrap_or(contents);
                json!({ "text": phrase, "occurrences": o.count(), "pages": o.pages.len(), "meaning": meaning })
            })
            .collect();
        Ok(json!({ "words": list, "capped": capped }))
    }

    /// Underline every occurrence of `text`; with `save` (the default) as tagged annotations, one
    /// undo step, otherwise only counted.
    pub(crate) fn defined_word_add(&mut self, a: &Args) -> Result<Value> {
        let phrase = dw::normalize(a.str("text")?).ok_or_else(|| ToolError::InvalidArgs("text must be one to three words".into()))?;
        let look = look(a)?;
        let meaning = a.opt_str("meaning")?.unwrap_or_default().to_owned();
        let save = a.opt_bool("save")?.unwrap_or(true);
        if save && dw::tagged(&self.doc(a)?.info.annotations).iter().any(|t| t.phrase == phrase) {
            return Err(ToolError::InvalidArgs(format!(
                "\"{}\" is already a defined word; remove it with defined_word_remove first to change it",
                a.str("text")?.trim()
            )));
        }
        let occ = self.find_defined(a, std::slice::from_ref(&phrase))?.pop().unwrap_or_default();
        if occ.pages.is_empty() {
            return Err(ToolError::InvalidArgs(format!("\"{}\" does not appear in the document", a.str("text")?.trim())));
        }
        let (count, pages, capped) = (occ.count(), occ.pages.len(), occ.capped);
        if save {
            let doc = self.doc(a)?;
            let edit = dw::underline_edit(&phrase, &meaning, look, &doc.info, &occ).ok_or_else(|| failed("there was nothing to underline"))?;
            self.apply(a, edit)?;
        }
        Ok(json!({ "text": phrase, "occurrences": count, "pages": pages, "capped": capped, "saved": save }))
    }

    /// Remove the underlines of `text`, or of every defined word with `all`, as one undo step.
    pub(crate) fn defined_word_remove(&mut self, a: &Args) -> Result<Value> {
        let all = a.opt_bool("all")?.unwrap_or(false);
        let text = a.opt_str("text")?;
        let phrase = match (all, text) {
            (true, _) => None,
            (false, Some(t)) => Some(t),
            (false, None) => return Err(ToolError::InvalidArgs("give text, the defined word to remove, or all: true".into())),
        };
        let edit = dw::removal_edit(&self.doc(a)?.info.annotations, phrase);
        let Some(edit) = edit else {
            return match phrase {
                Some(t) => Err(ToolError::InvalidArgs(format!("\"{}\" is not a defined word", t.trim()))),
                None => Ok(json!({ "removed": 0 })),
            };
        };
        let removed = match &edit {
            pdfcraft_engine::Edit::Batch { edits, .. } => edits.len(),
            _ => 1,
        };
        self.apply(a, edit)?;
        Ok(json!({ "removed": removed }))
    }
}

/// The underline look `a` asks for: `color` (`#RRGGBB`), `style` (solid or wavy), `width` (thin or
/// medium).
fn look(a: &Args) -> Result<Look> {
    let color = match a.opt_str("color")? {
        None => BLUE,
        Some(c) => parse_hex(c).ok_or_else(|| ToolError::InvalidArgs(format!("color {c:?} is not #RRGGBB")))?,
    };
    let wavy = match a.opt_str("style")?.unwrap_or("solid") {
        "solid" => false,
        "wavy" => true,
        other => return Err(ToolError::InvalidArgs(format!("style {other:?} is unknown; use solid or wavy"))),
    };
    let width = match a.opt_str("width")?.unwrap_or("thin") {
        "thin" => 1.0,
        "medium" => 2.0,
        other => return Err(ToolError::InvalidArgs(format!("width {other:?} is unknown; use thin or medium"))),
    };
    Ok(Look { color, wavy, width })
}

fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok().map(|b| f32::from(b) / 255.0);
    Some([byte(0)?, byte(2)?, byte(4)?])
}
