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

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, pos2, vec2};
use pdfcraft_engine::defined_words::{self as dw, Look, Occurrences, Tagged};

use crate::canvas::PageXform;
use crate::persist::defined_words::WordEntry;
use crate::theme::{self, Tokens};
use crate::{PdfCraftApp, icons};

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
    /// The underline look changed: redraw the document's underlines in it once the scan is done.
    restyle: bool,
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

    /// The underline under `p` (view space) on `page`: its mark, by index among the page's, and its
    /// word.
    pub(crate) fn underline_at(&self, page: usize, p: [f32; 2]) -> Option<(usize, usize)> {
        let marks = self.hits.get(&page)?;
        let mark = marks.iter().rposition(|(_, r)| p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3] + 3.0)?;
        marks.get(mark).map(|&(word, _)| (mark, word))
    }

    /// The word and occurrence of `page`'s underline `mark`, as [`Self::underline_at`] numbers them.
    pub(crate) fn mark(&self, page: usize, mark: usize) -> Option<(usize, [f32; 4])> {
        self.hits.get(&page)?.get(mark).copied()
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
        underline(painter, s.x_range(), s.bottom() + scale, stroke, look.wavy, scale);
    }
}

/// A straight or wavy line from `x.min` to `x.max` at `y`; `scale` is screen points per PDF point.
pub(crate) fn underline(painter: &egui::Painter, x: egui::Rangef, y: f32, stroke: Stroke, wavy: bool, scale: f32) {
    if !wavy {
        painter.line_segment([Pos2::new(x.min, y), Pos2::new(x.max, y)], stroke);
        return;
    }
    let (amp, step) = (1.5 * scale, 2.0 * scale);
    let mut points = Vec::new();
    let mut at = x.min;
    let mut up = true;
    while at <= x.max {
        points.push(Pos2::new(at, if up { y - amp } else { y + amp }));
        up = !up;
        at += step;
    }
    if points.len() > 1 {
        painter.add(egui::Shape::line(points, stroke));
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
        let active = self.active == Some(i);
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
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if marks {
            rebuild_marks(v, &doc.info);
        }
        // Words waiting to be saved are written once found, into the document in front: one in
        // another tab keeps them until it is in front again.
        if active && v.scan.is_none() {
            finished = std::mem::take(&mut v.pending);
        }
        for w in finished {
            self.write_underlines(i, w);
        }
        self.restyle_if_due(i);
    }

    /// Change the underline settings: with saving turned on, the words only drawn on screen are
    /// written into their documents; with a new look, the documents' underlines are redrawn in it.
    pub fn set_underline_prefs(&mut self, prefs: crate::ai_define::UnderlinePrefs) {
        let old = std::mem::replace(&mut self.ai.underline, prefs);
        let new_look = (old.color, old.wavy, old.medium) != (prefs.color, prefs.wavy, prefs.medium);
        let start_saving = prefs.on && prefs.save && !old.save;
        for i in 0..self.views.len() {
            let Some(view) = self.views.get_mut(i) else { continue };
            let v = &mut view.defined;
            if new_look {
                v.restyle = true;
            }
            if start_saving && !v.readonly && !v.screen.is_empty() {
                let words = std::mem::take(&mut v.screen);
                v.pending.extend(words);
                v.stale = true;
                self.remember_screen_words(i);
            }
        }
    }

    /// Redraw view `i`'s saved underlines in the current look, in place and as one undoable step:
    /// when saving is on, it is the active view and no button is held (a colour being dragged).
    /// With saving off the document is left as it is.
    fn restyle_if_due(&mut self, i: usize) {
        let held = self.ctx.as_ref().is_some_and(|c| c.input(|input| input.pointer.any_down()));
        let u = self.ai.underline;
        if self.active != Some(i) || held || !u.on {
            return;
        }
        let Some(view) = self.views.get_mut(i) else { return };
        if !std::mem::take(&mut view.defined.restyle) || view.defined.readonly || !u.save {
            return;
        }
        let edit = self.session.get(view.id).and_then(|doc| dw::restyle_edit(&doc.info.annotations, u.look()));
        if let Some(edit) = edit {
            self.apply_edit(edit);
        }
    }

    /// Write `w`'s underlines into view `i`'s document, now that the scan found them; on screen
    /// only when that fails.
    fn write_underlines(&mut self, i: usize, w: WordEntry) {
        let Some(view) = self.views.get(i) else { return };
        let edit = match (self.session.get(view.id), view.defined.occurrences(&w.phrase)) {
            (Some(doc), Some(occ)) => dw::underline_edit(&w.phrase, &w.answer, self.ai.underline.look(), &doc.info, occ),
            _ => None,
        };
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

    /// Remember the on-screen words of every view of document `id` under its path (after Save As).
    pub(crate) fn remember_defined_words_of(&mut self, id: pdfcraft_engine::DocId) {
        for i in 0..self.views.len() {
            if self.views.get(i).is_some_and(|v| v.id == id && !v.defined.screen.is_empty()) {
                self.remember_screen_words(i);
            }
        }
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

    /// How many times `phrase` appears in view `i`, when it is a defined word there.
    pub(crate) fn defined_count(&self, i: usize, phrase: &str) -> Option<usize> {
        let phrase = dw::normalize(phrase)?;
        let v = &self.views.get(i)?.defined;
        v.index_of(&phrase)?;
        Some(v.occurrences(&phrase).map_or(0, Occurrences::count))
    }

    /// Remove `phrase`'s underlines (every word's, for `None`) in view `i`; on-screen ones it took
    /// are said in the notice with an Undo that puts them back. The document's come back with Ctrl+Z.
    pub(crate) fn remove_defined_with_notice(&mut self, i: usize, phrase: Option<&str>) {
        let removed = self.remove_defined(i, phrase);
        if removed.is_empty() {
            return;
        }
        let Some(id) = self.views.get(i).map(|v| v.id) else { return };
        self.notify(tl!("Underlines removed"));
        self.toast_undo = Some((id, removed));
    }

    /// The notice's Undo: put back the on-screen words its removal took.
    pub(crate) fn undo_defined_removal(&mut self) {
        let Some((id, words)) = self.toast_undo.take() else { return };
        if let Some(i) = self.views.iter().position(|v| v.id == id) {
            self.restore_screen_words(i, words);
        }
        self.toast = None;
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

/// What a click in the list asks for.
enum ListAction {
    Jump(String),
    Remove(String),
    RemoveAll,
}

/// The mode bar's "Defined words" button, with the count of the active document's words, and the
/// list it opens under it.
pub(crate) fn top_bar_button(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let active = app.active;
    let count = active.and_then(|i| app.views.get(i)).map_or(0, |v| v.defined.words.len());
    let resp = icons::button(ui, "book-a", 32.0, false, tl!("Defined words"));
    if count > 0 {
        let text = count.to_string();
        let galley = ui.painter().layout_no_wrap(text, theme::semibold(10.0), Color32::WHITE);
        let width = (galley.size().x + 8.0).max(16.0);
        let badge = Rect::from_min_size(pos2(resp.rect.right() - 2.0 - width, resp.rect.top() + 1.0), vec2(width, 16.0));
        ui.painter().rect_filled(badge, CornerRadius::same(8), t.accent);
        ui.painter().galley(badge.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }
    let id = ui.make_persistent_id("defined-words-list");
    if resp.clicked() {
        egui::Popup::toggle_id(ui.ctx(), id);
    }
    let Some(i) = active else { return };
    let mut action = None;
    egui::Popup::new(id, ui.ctx().clone(), egui::PopupAnchor::ParentRect(resp.rect), ui.layer_id())
        .open_memory(None)
        .kind(egui::PopupKind::Popup)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::BOTTOM_END)
        .width(LIST_WIDTH)
        .frame(egui::Frame::popup(ui.style()).inner_margin(0).fill(t.card).corner_radius(CornerRadius::same(10)))
        .show(|ui| {
            action = list_popover(app, i, ui);
            if matches!(action, Some(ListAction::Jump(_))) {
                ui.close();
            }
        });
    match action {
        Some(ListAction::Jump(phrase)) => {
            if let Some(page) = app.next_defined_page(i, &phrase)
                && let Some(view) = app.views.get_mut(i)
            {
                view.go_to_page(page);
            }
        }
        Some(ListAction::Remove(phrase)) => app.remove_defined_with_notice(i, Some(&phrase)),
        Some(ListAction::RemoveAll) => app.remove_defined_with_notice(i, None),
        None => {}
    }
}

/// The list's width.
const LIST_WIDTH: f32 = 340.0;
/// A row's height.
const ROW: f32 = 36.0;

/// The list of view `i`'s defined words: each with how often it appears, a click to go to its next
/// place and ✕ (shown on hover) to remove it; then where the underlines live and Remove all.
fn list_popover(app: &PdfCraftApp, i: usize, ui: &mut egui::Ui) -> Option<ListAction> {
    let t = Tokens::get(ui.ctx());
    let words = app.defined_words(i);
    let view = app.views.get(i)?;
    let v = &view.defined;
    let mut action = None;
    ui.set_width(LIST_WIDTH);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    // Header: the title and the count.
    let (head, _) = ui.allocate_exact_size(vec2(LIST_WIDTH, 34.0), Sense::hover());
    let title = ui.painter().layout_no_wrap(tl!("Defined words").to_owned(), theme::semibold(14.0), t.text);
    let title_at = pos2(head.left() + 16.0, head.top() + 12.0);
    let title_w = title.size().x;
    ui.painter().galley(title_at, title, t.text);
    if !words.is_empty() {
        ui.painter().text(
            pos2(title_at.x + title_w + 6.0, title_at.y),
            Align2::LEFT_TOP,
            words.len().to_string(),
            theme::regular(14.0),
            t.text_faint,
        );
    }
    if words.is_empty() {
        egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 20 }).show(ui, |ui| {
            ui.set_width(LIST_WIDTH - 32.0);
            ui.add(egui::Label::new(
                egui::RichText::new(tl!(
                    "No words underlined yet. Select a word and choose Define — it and every other place it appears get underlined."
                ))
                .font(theme::regular(13.0))
                .color(t.text_muted),
            ));
        });
        return None;
    }
    let accent = v.look.map_or(t.accent, |l| {
        let [r, g, b] = l.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        Color32::from_rgb(r, g, b)
    });
    for (k, (phrase, n, pages)) in words.iter().enumerate() {
        let (row, resp) = ui.allocate_exact_size(vec2(LIST_WIDTH, ROW), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, phrase));
        let x = Rect::from_center_size(pos2(row.right() - 8.0 - 12.0, row.center().y), vec2(24.0, 24.0));
        let x_resp = ui.interact(x, ui.scope_id().with(("remove", k)), Sense::click());
        let remove_label = crate::i18n::fmt(tl!("Remove \"{word}\""), &[("word", phrase)]);
        x_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &remove_label));
        let hot = resp.hovered() || x_resp.hovered();
        if hot {
            ui.painter().rect_filled(row, CornerRadius::ZERO, t.hover);
        }
        let word = ui.painter().layout_no_wrap(phrase.clone(), theme::regular(14.0), t.text);
        let word_at = pos2(row.left() + 16.0, row.center().y - word.size().y / 2.0);
        let word_w = word.size().x;
        ui.painter().galley(word_at, word, t.text);
        let base = word_at.y + 17.0;
        ui.painter().line_segment([pos2(word_at.x, base), pos2(word_at.x + word_w, base)], Stroke::new(1.0, accent));
        let count = count_text(*n, *pages, v.occurrences(phrase).and_then(|o| o.pages.keys().next().copied()));
        let galley = ui.painter().layout_no_wrap(count.clone(), theme::regular(12.0), t.text_faint);
        let count_rect = Rect::from_min_size(pos2(x.left() - 8.0 - galley.size().x, row.center().y - galley.size().y / 2.0), galley.size());
        ui.painter().galley(count_rect.min, galley, t.text_faint);
        ui.interact(count_rect, ui.scope_id().with(("count", k)), Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &count));
        if hot {
            if x_resp.hovered() {
                ui.painter().rect_filled(x, CornerRadius::same(5), t.pressed);
            }
            icons::paint(ui, x, "x", 14.0, if x_resp.hovered() { t.text } else { t.text_faint });
        }
        if x_resp.clicked() {
            action = Some(ListAction::Remove(phrase.clone()));
        } else if resp.clicked() {
            action = Some(ListAction::Jump(phrase.clone()));
        }
        theme::hand(resp);
        theme::hand(x_resp).on_hover_text(&remove_label);
    }
    // Footer: where the underlines live, and Remove all.
    let (line, _) = ui.allocate_exact_size(vec2(LIST_WIDTH, 1.0), Sense::hover());
    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, t.divider));
    let status = if v.readonly {
        tl!("Shown in PdfLens only — this file can't be changed")
    } else if app.ai.underline.save {
        tl!("Saved in the PDF on Ctrl+S")
    } else {
        tl!("Shown in PdfLens only")
    };
    egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 10, top: 8, bottom: 10 }).show(ui, |ui| {
        ui.set_width(LIST_WIDTH - 26.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(status).font(theme::regular(12.0)).color(t.text_faint)).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = egui::Button::new(egui::RichText::new(tl!("Remove all")).font(theme::regular(12.5)).color(t.text))
                    .corner_radius(CornerRadius::same(14))
                    .stroke(Stroke::new(1.0, t.border))
                    .fill(Color32::TRANSPARENT);
                if ui.add(button).clicked() {
                    action = Some(ListAction::RemoveAll);
                }
            });
        });
    });
    action
}

/// "{n} on {pages} pages", or "1 on page {page}" / "{n} on page {page}" on one page (`first`,
/// 0-based).
fn count_text(n: usize, pages: usize, first: Option<usize>) -> String {
    let n_text = n.to_string();
    match (pages, first) {
        (1, Some(page)) => {
            let page = (page + 1).to_string();
            if n == 1 {
                crate::i18n::fmt(tl!("1 on page {page}"), &[("page", &page)])
            } else {
                crate::i18n::fmt(tl!("{n} on page {page}"), &[("n", &n_text), ("page", &page)])
            }
        }
        _ => crate::i18n::fmt(tl!("{n} on {pages} pages"), &[("n", &n_text), ("pages", &pages.to_string())]),
    }
}
