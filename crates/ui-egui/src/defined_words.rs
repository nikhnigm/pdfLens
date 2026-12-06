//! Defined words: every occurrence of a word the reader looked up with Define, underlined.
//!
//! With "Save underlines in the PDF" on, the underlines are annotations in the document (one
//! undoable edit per word, saved with Ctrl+S); otherwise, or when the file can't be changed, they
//! are drawn on screen only and remembered by the file's path (`persist::defined_words`). Either
//! way a scan on its own thread finds where each word appears, and the view draws what no
//! annotation already covers and routes a click on any occurrence to its Define card.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Pos2, Rect, Stroke};
use pdfcraft_engine::defined_words::{self as dw, Look, Occurrences, Tagged};

use crate::PdfCraftApp;
use crate::canvas::PageXform;
use crate::persist::defined_words::WordEntry;

/// What the scan thread reports.
enum ScanMsg {
    /// Each phrase's (index in the scan's list) rectangles on a page.
    Page(usize, Vec<(usize, Vec<[f32; 4]>)>),
    Done,
}

/// A scan of the whole document on its own thread. Dropping it stops the thread.
struct ScanJob {
    receiver: mpsc::Receiver<ScanMsg>,
    cancel: Arc<AtomicBool>,
    phrases: Vec<String>,
    fresh: BTreeMap<String, Occurrences>,
}

impl Drop for ScanJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// One view's defined words.
#[derive(Default)]
pub struct ViewWords {
    /// Every defined word, in the order defined: the document's own underlines first.
    pub(crate) words: Vec<WordEntry>,
    /// The words underlined on screen only.
    screen: Vec<WordEntry>,
    /// The document's defined-word underlines.
    tagged: Vec<Tagged>,
    /// Where each phrase appears.
    occ: BTreeMap<String, Occurrences>,
    scan: Option<ScanJob>,
    /// Words to write into the document once the scan has found them: (phrase, answer).
    pending: Vec<WordEntry>,
    /// The document's edit generation this was read at, once read.
    seen: Option<u64>,
    /// Read the document again next frame (a word was added or removed).
    stale: bool,
    /// The file can't take annotations: underlines are on screen only.
    pub(crate) readonly: bool,
    /// Drawn on screen: per page, (word index, rectangle) not covered by an annotation.
    draw: BTreeMap<usize, Vec<(usize, [f32; 4])>>,
    /// Clickable: per page, (word index, rectangle), drawn or annotated.
    hits: BTreeMap<usize, Vec<(usize, [f32; 4])>>,
    pub(crate) look: Option<Look>,
    /// A click on an occurrence: (word index, its rectangle on screen).
    pub(crate) clicked: Option<(usize, Rect)>,
}

impl ViewWords {
    fn index_of(&self, phrase: &str) -> Option<usize> {
        self.words.iter().position(|w| w.phrase == phrase)
    }

    fn occurrences(&self, phrase: &str) -> Option<&Occurrences> {
        self.occ.get(phrase).or_else(|| self.scan.as_ref().and_then(|s| s.fresh.get(phrase)))
    }

    /// The word whose occurrence is under `p` (view space) on `page`, with that occurrence.
    pub(crate) fn hit(&self, page: usize, p: [f32; 2]) -> Option<(usize, [f32; 4])> {
        self.hits.get(&page)?.iter().rev().find(|(_, r)| p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3] + 3.0).copied()
    }
}

/// Recompute what is drawn and what is clickable from the words, their occurrences and the tagged
/// annotations.
fn rebuild_marks(v: &mut ViewWords, info: &pdfcraft_render::DocInfo) {
    v.draw.clear();
    v.hits.clear();
    if v.look.is_none() {
        return;
    }
    for (i, w) in v.words.iter().enumerate() {
        let Some(occ) = v.occ.get(&w.phrase).or_else(|| v.scan.as_ref().and_then(|s| s.fresh.get(&w.phrase))) else { continue };
        for (&page, rects) in &occ.pages {
            let Some(page_info) = info.pages.get(page) else { continue };
            for r in rects {
                v.hits.entry(page).or_default().push((i, *r));
                if !dw::covered(&v.tagged, &w.phrase, page, *r, page_info) {
                    v.draw.entry(page).or_default().push((i, *r));
                }
            }
        }
    }
}

/// Draw the on-screen underlines of `page`.
pub(crate) fn paint(ui: &egui::Ui, v: &ViewWords, page: usize, xf: PageXform) {
    let (Some(look), Some(rects)) = (v.look, v.draw.get(&page)) else { return };
    let [r, g, b] = look.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    let scale = xf.view_rect([0.0, 0.0, 1.0, 1.0]).width().max(0.01);
    let stroke = Stroke::new((look.width * scale).max(1.0), egui::Color32::from_rgb(r, g, b));
    let painter = ui.painter();
    for (_, rect) in rects {
        let s = xf.view_rect(*rect);
        let y = s.bottom() + scale;
        if look.wavy {
            let (amp, step) = (1.5 * scale, 2.0 * scale);
            let mut points = Vec::new();
            let mut x = s.left();
            let mut up = true;
            while x <= s.right() {
                points.push(Pos2::new(x, if up { y - amp } else { y + amp }));
                up = !up;
                x += step;
            }
            if points.len() > 1 {
                painter.add(egui::Shape::line(points, stroke));
            }
        } else {
            painter.line_segment([Pos2::new(s.left(), y), Pos2::new(s.right(), y)], stroke);
        }
    }
}

impl PdfCraftApp {
    /// Bring every view's defined words up to date, take in scan results, and open the card of an
    /// occurrence clicked. Once a frame.
    pub(crate) fn defined_words_frame(&mut self) {
        for i in 0..self.views.len() {
            self.sync_defined(i);
        }
        let clicked = self.views.iter().enumerate().find_map(|(i, v)| v.defined.clicked.map(|c| (i, c)));
        for v in &mut self.views {
            v.defined.clicked = None;
        }
        if let Some((i, (word, rect))) = clicked {
            self.open_defined_card(i, word, rect);
        }
    }

    fn sync_defined(&mut self, i: usize) {
        let Some(view) = self.views.get(i) else { return };
        let Some(doc) = self.session.get(view.id) else { return };
        let on = self.ai.underline.on;
        let look = on.then(|| self.ai.underline.look());
        let generation = doc.edit_generation();
        let changed = view.defined.stale || view.defined.seen != Some(generation);
        let mut finished = Vec::new();
        let Some(view) = self.views.get_mut(i) else { return };
        let v = &mut view.defined;
        let mut marks = v.look != look;
        v.look = look;
        if changed {
            if v.seen.is_none()
                && let Some(path) = doc.path.as_deref()
            {
                v.screen = self.defined_lists.get(Path::new(path)).to_vec();
            }
            v.seen = Some(generation);
            v.stale = false;
            v.readonly = doc.read_only_reason.is_some() || !doc.allows_annotation();
            v.tagged = dw::tagged(&doc.info.annotations);
            let mut words: Vec<WordEntry> = Vec::new();
            for t in &v.tagged {
                if !words.iter().any(|w| w.phrase == t.phrase) {
                    words.push(WordEntry { phrase: t.phrase.clone(), answer: t.contents.clone() });
                }
            }
            for w in v.screen.iter().chain(&v.pending) {
                if !words.iter().any(|x| x.phrase == w.phrase) {
                    words.push(w.clone());
                }
            }
            v.words = words;
            // Pages may have moved: look again for everything.
            v.scan = None;
            marks = true;
        }
        let missing = v.words.iter().any(|w| !v.occ.contains_key(&w.phrase) && !v.scan.as_ref().is_some_and(|s| s.phrases.contains(&w.phrase)));
        if v.scan.is_none() && (changed || missing) && !v.words.is_empty() {
            v.scan = start_scan(doc, v.words.iter().map(|w| w.phrase.clone()).collect(), self.ctx.clone());
        }
        if let Some(scan) = &mut v.scan {
            loop {
                match scan.receiver.try_recv() {
                    Ok(ScanMsg::Page(page, found)) => {
                        for (k, rects) in found {
                            if let Some(phrase) = scan.phrases.get(k) {
                                scan.fresh.entry(phrase.clone()).or_default().add(page, rects);
                            }
                        }
                        marks = true;
                    }
                    Ok(ScanMsg::Done) | Err(mpsc::TryRecvError::Disconnected) => {
                        let mut fresh = std::mem::take(&mut scan.fresh);
                        for phrase in &scan.phrases {
                            fresh.entry(phrase.clone()).or_default();
                        }
                        v.occ = fresh;
                        v.scan = None;
                        marks = true;
                        finished = std::mem::take(&mut v.pending);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if marks {
            rebuild_marks(v, &doc.info);
        }
        for w in finished {
            self.write_underlines(i, w);
        }
    }

    /// Write `w`'s underlines into view `i`'s document, now that the scan found them; on screen
    /// only when that fails.
    fn write_underlines(&mut self, i: usize, w: WordEntry) {
        let Some(view) = self.views.get(i) else { return };
        let Some(doc) = self.session.get(view.id) else { return };
        let Some(occ) = view.defined.occurrences(&w.phrase) else { return };
        let edit = dw::underline_edit(&w.phrase, &w.answer, self.ai.underline.look(), &doc.info, occ);
        let written = match edit {
            Some(edit) if self.active == Some(i) => self.apply_edit(edit),
            _ => false,
        };
        if !written {
            self.keep_on_screen(i, w);
        }
    }

    fn keep_on_screen(&mut self, i: usize, w: WordEntry) {
        let Some(view) = self.views.get_mut(i) else { return };
        let v = &mut view.defined;
        if !v.screen.iter().any(|x| x.phrase == w.phrase) {
            v.screen.push(w.clone());
        }
        if !v.words.iter().any(|x| x.phrase == w.phrase) {
            v.words.push(w);
        }
        self.remember_screen_words(i);
    }

    fn remember_screen_words(&mut self, i: usize) {
        let Some(view) = self.views.get(i) else { return };
        let words = view.defined.screen.clone();
        if let Some(path) = self.session.get(view.id).and_then(|d| d.path.clone()) {
            self.defined_lists.set(Path::new(&path), words);
        }
    }

    /// Define answered `answer` for `phrase` in view `i`: underline it everywhere, unless
    /// underlining is off or it already is.
    pub(crate) fn define_succeeded(&mut self, i: usize, phrase: &str, answer: &pdfcraft_ai::Answer) {
        self.underline_word(i, phrase, answer.to_cached());
    }

    /// Underline every occurrence of `phrase` in view `i`, with `answer` (the cached form) as its
    /// meaning: in the document when saving is on and it can take it, on screen otherwise.
    pub(crate) fn underline_word(&mut self, i: usize, phrase: &str, answer: String) {
        if !self.ai.underline.on {
            return;
        }
        let Some(phrase) = dw::normalize(phrase) else { return };
        let save = self.ai.underline.save;
        let Some(view) = self.views.get_mut(i) else { return };
        let v = &mut view.defined;
        if v.index_of(&phrase).is_some() {
            return;
        }
        let w = WordEntry { phrase, answer };
        if save && !v.readonly {
            v.pending.push(w.clone());
            v.words.push(w);
            // Found by the next scan, then written.
            v.scan = None;
            v.occ.remove(&v.words.last().map(|w| w.phrase.clone()).unwrap_or_default());
        } else {
            self.keep_on_screen(i, w);
            if let Some(view) = self.views.get_mut(i) {
                view.defined.scan = None;
            }
        }
        if let Some(view) = self.views.get_mut(i) {
            // Scan again so the new word is found (the others come back the same).
            view.defined.stale = true;
        }
    }

    /// Remove the underlines of `phrase` (of every word, for `None`) in view `i`: the document's in
    /// one undoable edit, the on-screen ones from the list. Returns the on-screen entries removed.
    #[expect(dead_code, reason = "the defined-words list uses it")]
    pub(crate) fn remove_defined(&mut self, i: usize, phrase: Option<&str>) -> Vec<WordEntry> {
        let wanted = phrase.and_then(dw::normalize);
        if phrase.is_some() && wanted.is_none() {
            return Vec::new();
        }
        let matches = |w: &WordEntry| wanted.as_ref().is_none_or(|p| *p == w.phrase);
        let Some(view) = self.views.get_mut(i) else { return Vec::new() };
        let v = &mut view.defined;
        let removed: Vec<WordEntry> = v.screen.iter().filter(|w| matches(w)).cloned().collect();
        v.screen.retain(|w| !matches(w));
        v.pending.retain(|w| !matches(w));
        v.words.retain(|w| !matches(w));
        v.stale = true;
        let id = view.id;
        self.remember_screen_words(i);
        let edit = self.session.get(id).and_then(|d| dw::removal_edit(&d.info.annotations, wanted.as_deref()));
        if let Some(edit) = edit
            && self.active == Some(i)
        {
            self.apply_edit(edit);
        }
        removed
    }

    /// Put back on-screen words a removal took (the Undo of its notice).
    #[expect(dead_code, reason = "the defined-words list uses it")]
    pub(crate) fn restore_screen_words(&mut self, i: usize, words: Vec<WordEntry>) {
        for w in words {
            self.keep_on_screen(i, w);
        }
        if let Some(view) = self.views.get_mut(i) {
            view.defined.stale = true;
        }
    }

    /// View `i`'s defined words: (phrase, occurrences, pages), in the order defined.
    pub fn defined_words(&self, i: usize) -> Vec<(String, usize, usize)> {
        let Some(view) = self.views.get(i) else { return Vec::new() };
        let v = &view.defined;
        v.words
            .iter()
            .map(|w| {
                (w.phrase.clone(), v.occurrences(&w.phrase).map_or(0, Occurrences::count), v.occurrences(&w.phrase).map_or(0, |o| o.pages.len()))
            })
            .collect()
    }

    /// Whether `phrase` is a defined word in view `i`.
    pub fn is_defined(&self, i: usize, phrase: &str) -> bool {
        dw::normalize(phrase).is_some_and(|p| self.views.get(i).is_some_and(|v| v.defined.index_of(&p).is_some()))
    }

    /// Whether the scan of view `i` is still running.
    pub fn defined_scanning(&self, i: usize) -> bool {
        self.views.get(i).is_some_and(|v| v.defined.scan.is_some() || !v.defined.pending.is_empty())
    }

    /// The first page after the current one (wrapping) where `phrase` appears in view `i`.
    #[expect(dead_code, reason = "the defined-words list uses it")]
    pub(crate) fn next_defined_page(&self, i: usize, phrase: &str) -> Option<usize> {
        let view = self.views.get(i)?;
        let pages: Vec<usize> = view.defined.occurrences(phrase)?.pages.keys().copied().collect();
        pages.iter().find(|p| **p > view.current).or(pages.first()).copied()
    }

    /// Open the Define card of word `word` of view `i` from its stored answer, at `rect`.
    fn open_defined_card(&mut self, i: usize, word: usize, rect: Rect) {
        let Some(w) = self.views.get(i).and_then(|v| v.defined.words.get(word)).cloned() else { return };
        crate::ai_define::open_stored(self, i, &w.phrase, &w.answer, rect);
    }
}

/// Start scanning `doc` for `phrases` on a thread; `None` when the thread can't start.
fn start_scan(doc: &pdfcraft_engine::Document, phrases: Vec<String>, ctx: Option<egui::Context>) -> Option<ScanJob> {
    let (sender, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let bytes = doc.bytes.clone();
    let password: Option<Arc<str>> = doc.password.as_deref().map(Arc::from);
    let pages = doc.info.pages.len();
    let list = phrases.clone();
    let work = move || {
        let repaint = || {
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        };
        let done = dw::scan(bytes, password, pages, &list, &flag, |page, found| {
            let _ = sender.send(ScanMsg::Page(page, found));
            repaint();
        });
        if done {
            let _ = sender.send(ScanMsg::Done);
        }
        repaint();
    };
    match std::thread::Builder::new().name("pdfcraft-defined-words".into()).spawn(work) {
        Ok(_) => Some(ScanJob { receiver, cancel, phrases, fresh: BTreeMap::new() }),
        Err(e) => {
            log::warn!("could not scan for defined words: {e}");
            None
        }
    }
}
