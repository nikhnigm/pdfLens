//! Ask: a conversation with the user's own AI provider about the open document, in a right panel.
//!
//! One [`AskState`] per open document. The document's text is read on a thread the first time the
//! panel shows it. Claude and Codex keep a long-running provider session (`pdfcraft_ai::Session`),
//! which gets the document once; a custom command runs once per question with everything in one
//! prompt. Conversations are saved per document in the AI cache folder ([`AskStore`]).

pub(crate) mod markdown;
pub(crate) mod panel;
pub mod picker;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use pdfcraft_ai::ProviderKind;
use pdfcraft_ai::ask::{DocText, Role, Turn, doc_tokens};
use pdfcraft_ai::page_search::{PageRequest, QUESTION_BUDGET, named_pages, page_runs, pick_pages, where_lines};
use pdfcraft_engine::DocId;

use crate::PdfCraftApp;
use crate::persist::ask::{AskStore, StoredConversation};
use crate::state::RightPanel;

/// The most of a document sent whole, in estimated tokens.
pub(crate) const DOC_LIMIT: usize = 150_000;
/// The longest quoted passage kept, in characters.
const MAX_QUOTE: usize = 1_000;

/// Which provider, model and reasoning level Ask uses.
#[derive(Clone, Debug, PartialEq)]
pub struct AskChoice {
    pub provider: ProviderKind,
    pub model: String,
    pub effort: Option<String>,
}

/// The document text as far as Ask has read it.
pub enum TextState {
    Unread,
    Reading(ReadJob),
    Ready(Arc<DocText>, u64),
    /// Read, and there is no text (a scanned document).
    Empty,
}

/// What a reading thread sends back: the text (`None` when stopped) and the document's key.
type ReadResult = (Option<DocText>, Option<String>);

/// A thread reading the document's text. Dropping it stops the thread.
pub struct ReadJob {
    receiver: Receiver<ReadResult>,
    cancel: Arc<AtomicBool>,
    /// The document's bytes it reads (to notice a change).
    bytes: usize,
}

impl Drop for ReadJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// One row of the thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Turn(Turn),
    /// A line from PdfLens, not the model (the too-large note, a provider switch).
    Note(String),
}

/// What a question is waiting for before it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// The document's text.
    Text,
    /// The user's OK in the notice card.
    Notice,
}

/// A custom command's run: its answer (or error) arrives here; the flag stops it.
type OneShot = (Receiver<Result<String, String>>, Arc<AtomicBool>);

/// A long-running provider session. The browser build has no processes to start, so there it
/// is a type with no values: `start_session` always fails, and the methods are never reached.
#[cfg(not(target_arch = "wasm32"))]
pub type ProviderSession = pdfcraft_ai::Session;
#[cfg(target_arch = "wasm32")]
pub type ProviderSession = NoSession;

/// No session can exist in the browser build.
#[cfg(target_arch = "wasm32")]
pub enum NoSession {}

#[cfg(target_arch = "wasm32")]
impl NoSession {
    fn send(&self, _: &str, _: &str, _: Option<&str>) {
        match *self {}
    }
    fn set_model(&self, _: &str) -> bool {
        match *self {}
    }
    fn interrupt(&self) {
        match *self {}
    }
    fn events(&self) -> &Receiver<pdfcraft_ai::Event> {
        match *self {}
    }
}

/// An answer on its way.
pub struct Running {
    /// A custom command's thread; `None` for a session.
    one_shot: Option<OneShot>,
    /// The session was resumed and nothing has come back yet: a failure starts afresh once.
    resuming: bool,
    /// The message a fresh session would get instead (document, earlier turns, question).
    fresh_message: String,
    /// The program Preferences named, for that fresh session.
    program: String,
    pub stopped: bool,
    /// Something has arrived for this answer.
    got_any: bool,
    /// [`AskState::pages_read`] before this question, for when it never reaches the provider.
    pages_before: Vec<usize>,
}

impl Drop for Running {
    /// Clear, a closed tab or a new question: a custom command still running stops too.
    fn drop(&mut self) {
        if let Some((_, cancel)) = &self.one_shot {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// A banner over the thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Banner {
    /// The document's text changed since it was sent.
    Changed,
}

/// Ask's state for one open document.
pub struct AskState {
    pub text: TextState,
    pub items: Vec<Item>,
    pub draft: String,
    /// The passage the next question is about, and its page (0-based).
    pub quote: Option<(String, usize)>,
    /// The page of the passage the last question quoted (0-based), kept for Retry and Cancel.
    pub quote_page: Option<usize>,
    pub running: Option<Running>,
    pub waiting: Option<Waiting>,
    pub banner: Option<Banner>,
    pub session: Option<ProviderSession>,
    pub choice: AskChoice,
    /// The last error, shown inline with Retry.
    pub error: Option<String>,
    /// The provider's session id, to resume.
    pub session_id: Option<String>,
    /// The provider has the document (a session got the first message).
    pub context_sent: bool,
    /// The next first message carries the earlier turns (after a switch or refresh).
    pub hand_off: bool,
    /// The document's key (`/ID`).
    pub key: Option<String>,
    /// Pages the provider has (0-based): everything the current session was sent.
    pub pages_read: Vec<usize>,
    /// The thread note the last question added (which pages it read), so Retry can take it away.
    page_note: Option<String>,
    /// The stored conversation was looked up.
    loaded: bool,
    /// The document's bytes when its text was read.
    read_bytes: usize,
    /// A second read, to see whether the text changed.
    check: Option<ReadJob>,
    /// The fingerprint of the text that was sent.
    pub sent_fingerprint: Option<u64>,
    /// Move the keyboard to the input.
    pub focus_input: bool,
    /// The Clear confirmation is showing.
    pub confirm_clear: bool,
    /// The model picker's own state.
    pub picker: picker::PickerState,
}

impl AskState {
    fn new(choice: AskChoice) -> Self {
        Self {
            text: TextState::Unread,
            items: Vec::new(),
            draft: String::new(),
            quote: None,
            quote_page: None,
            running: None,
            waiting: None,
            banner: None,
            session: None,
            choice,
            error: None,
            session_id: None,
            context_sent: false,
            hand_off: false,
            key: None,
            pages_read: Vec::new(),
            page_note: None,
            loaded: false,
            read_bytes: 0,
            check: None,
            sent_fingerprint: None,
            focus_input: false,
            confirm_clear: false,
            picker: picker::PickerState::default(),
        }
    }

    /// The questions and answers, in order.
    pub fn turns(&self) -> Vec<Turn> {
        self.items.iter().filter_map(|i| if let Item::Turn(t) = i { Some(t.clone()) } else { None }).collect()
    }

    /// Whether an answer is on its way or a question waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.waiting == Some(Waiting::Text)
    }

    /// Whether the thread has no questions yet.
    pub fn is_empty(&self) -> bool {
        !self.items.iter().any(|i| matches!(i, Item::Turn(_)))
    }

    /// Stops the provider: its process ends with the session.
    fn end_session(&mut self) {
        self.session = None;
        self.running = None;
    }
}

/// A thread reading `doc`'s text and key.
fn start_read(doc: &pdfcraft_engine::Document, ctx: Option<egui::Context>) -> Option<ReadJob> {
    let (sender, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let bytes = doc.bytes.clone();
    let ptr = Arc::as_ptr(&doc.bytes) as usize;
    let password: Option<Arc<str>> = doc.password.as_deref().map(Arc::from);
    let pages = doc.info.pages.len();
    let work = move || {
        let key = pdfcraft_engine::ask::document_key(bytes.clone());
        let text = pdfcraft_engine::ask::document_text(bytes, password, pages, &flag);
        let _ = sender.send((text, key));
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    };
    match std::thread::Builder::new().name("pdfcraft-ask-read".into()).spawn(work) {
        Ok(_) => Some(ReadJob { receiver, cancel, bytes: ptr }),
        Err(e) => {
            log::warn!("could not read the document for Ask: {e}");
            None
        }
    }
}

/// A shortened passage: at most [`MAX_QUOTE`] characters, whitespace collapsed.
fn clamp_quote(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(MAX_QUOTE).collect()
}

/// The provider's name, as the notice and the switch line say it.
pub(crate) fn provider_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Claude => "Claude",
        ProviderKind::Codex => "Codex",
        ProviderKind::Custom => "Custom",
    }
}

/// The program that keeps its own copy of the conversation, if any.
pub(crate) fn provider_cli(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Claude => Some("Claude Code"),
        ProviderKind::Codex => Some("Codex"),
        ProviderKind::Custom => None,
    }
}

/// "pages 3–9" style range of 1-based pages.
impl PdfCraftApp {
    /// Whether the Ask panel is open.
    pub fn ask_open(&self) -> bool {
        self.right == Some(RightPanel::Ask)
    }

    /// Ask's state for view `view`, if it has one (for tests).
    pub fn ask_state(&self, view: usize) -> Option<&AskState> {
        let id = self.views.get(view)?.id;
        self.asks.get(&id)
    }

    /// View `view`'s Ask state, for tests to change.
    pub fn ask_state_for_tests(&mut self, view: usize) -> Option<&mut AskState> {
        self.ask_state_mut(view)
    }

    /// How many documents have a saved conversation.
    pub fn ask_saved_count(&mut self) -> usize {
        self.ask_store().len()
    }

    /// The conversations saved on disk (loaded the first time).
    pub(crate) fn ask_store(&mut self) -> &mut AskStore {
        let dir = self.ai_cache.dir().map(PathBuf::from);
        self.ask_store.get_or_insert_with(|| dir.as_deref().map(AskStore::load).unwrap_or_default())
    }

    fn save_ask_store(&mut self) {
        let Some(dir) = self.ai_cache.dir().map(PathBuf::from) else { return };
        if let Some(store) = &self.ask_store
            && let Err(e) = store.save(&dir)
        {
            log::warn!("could not save Ask conversations: {e}");
        }
    }

    /// The choice a new conversation starts with: the last one used for the provider in
    /// Preferences, else that provider's own model.
    fn default_ask_choice(&self) -> AskChoice {
        let p = &self.ai.provider;
        match self.ai.ask_choices.get(p.kind.id()) {
            Some((model, effort)) => AskChoice { provider: p.kind, model: model.clone(), effort: effort.clone() },
            None => AskChoice { provider: p.kind, model: p.model.clone(), effort: None },
        }
    }

    /// View `view`'s Ask state, made on first use.
    pub(crate) fn ask_state_mut(&mut self, view: usize) -> Option<&mut AskState> {
        let id = self.views.get(view)?.id;
        let choice = self.default_ask_choice();
        Some(self.asks.entry(id).or_insert_with(|| AskState::new(choice)))
    }

    /// The grey suggestion shown in the empty input, which Tab takes.
    pub fn ask_suggestion(&self, view: usize) -> Option<&'static str> {
        let s = self.ask_state(view)?;
        if !s.draft.is_empty() {
            return None;
        }
        if s.quote.is_some() {
            Some("Explain this passage")
        } else if s.is_empty() {
            Some("Summarise this document")
        } else {
            None
        }
    }

    /// Open or close the Ask panel (Ctrl+Shift+A).
    pub(crate) fn toggle_ask(&mut self) {
        if self.ask_open() {
            self.choose_right_panel(None);
        } else {
            self.open_ask();
        }
    }

    fn open_ask(&mut self) {
        self.choose_right_panel(Some(RightPanel::Ask));
        if let Some(i) = self.active
            && let Some(s) = self.ask_state_mut(i)
        {
            s.focus_input = true;
        }
    }

    /// Opens Ask with `text` (on 0-based `page`) as the passage the next question is about.
    pub fn ask_quote(&mut self, view: usize, text: &str, page: usize) {
        let quote = clamp_quote(text);
        if quote.is_empty() {
            return;
        }
        self.open_ask();
        if let Some(s) = self.ask_state_mut(view) {
            s.quote = Some((quote, page));
            s.focus_input = true;
        }
    }

    /// Ask in chat: the text selected in view `view` becomes the quote.
    pub fn ask_quote_selection(&mut self, view: usize) {
        let Some(v) = self.views.get(view) else { return };
        let Some(text) = v.selected_text() else { return };
        let page = v.selected_glyphs().map_or(v.current, |(page, _, _)| page);
        self.ask_quote(view, &text, page);
    }

    /// Sends what is in the input of view `view`.
    pub(crate) fn ask_send_draft(&mut self, view: usize) {
        let Some(s) = self.ask_state_mut(view) else { return };
        let text = s.draft.trim().to_owned();
        if text.is_empty() || s.busy() || s.waiting.is_some() {
            return;
        }
        s.draft.clear();
        self.ask_send(view, &text);
    }

    /// Asks `question` (with the quote, if any) in view `view`.
    pub fn ask_send(&mut self, view: usize, question: &str) {
        let notice = self.ai.ask_notice;
        let Some(id) = self.views.get(view).map(|v| v.id) else { return };
        let noticed = self.ask_noticed.contains(&id);
        let Some(s) = self.ask_state_mut(view) else { return };
        if s.busy() || s.waiting.is_some() {
            return;
        }
        let (quote, page) = s.quote.take().unzip();
        s.quote_page = page;
        s.error = None;
        s.items.push(Item::Turn(Turn { role: Role::User, text: question.to_owned(), quote }));
        // A provider that has the document needs no notice.
        s.waiting = if matches!(s.text, TextState::Unread | TextState::Reading(_)) {
            Some(Waiting::Text)
        } else if notice && !noticed && !s.context_sent {
            Some(Waiting::Notice)
        } else {
            None
        };
        if s.waiting.is_none() {
            self.ask_dispatch(view);
        }
    }

    /// The notice card's Send.
    pub fn ask_notice_ok(&mut self, view: usize) {
        let Some(id) = self.views.get(view).map(|v| v.id) else { return };
        self.ask_noticed.insert(id);
        if let Some(s) = self.ask_state_mut(view)
            && s.waiting == Some(Waiting::Notice)
        {
            s.waiting = None;
            self.ask_dispatch(view);
        }
    }

    /// The notice card's Cancel: the question goes back into the input.
    pub(crate) fn ask_notice_cancel(&mut self, view: usize) {
        let Some(s) = self.ask_state_mut(view) else { return };
        s.waiting = None;
        if let Some(Item::Turn(t)) = s.items.last().cloned()
            && t.role == Role::User
        {
            s.items.pop();
            s.draft = t.text;
            let page = s.quote_page.unwrap_or(0);
            s.quote = t.quote.map(|q| (q, page));
        }
    }

    /// What the last question in view `view` sends of `doc`; `follow` when it goes to a session
    /// that already has [`AskState::pages_read`].
    fn ask_document(&self, view: usize, doc: &DocText, follow: bool) -> Option<Sending> {
        let s = self.ask_state(view)?;
        let limit = self.ask_limit(Some(&s.choice));
        let current = self.views.get(view).map_or(0, |v| v.current);
        Some(sending(s, doc, limit, current, follow))
    }

    /// The most of a document sent whole for `choice`.
    pub(crate) fn ask_limit(&self, choice: Option<&AskChoice>) -> usize {
        if let Some(limit) = self.ask_limit_override {
            return limit;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(c) = choice.filter(|c| c.provider == ProviderKind::Codex) {
            let window = pdfcraft_ai::codex_models().into_iter().find(|m| m.id == c.model).and_then(|m| m.context_window);
            if let Some(w) = window {
                let w = usize::try_from(w).unwrap_or(usize::MAX);
                return (w / 10).saturating_mul(6).clamp(4_000, DOC_LIMIT);
            }
        }
        let _ = choice;
        DOC_LIMIT
    }

    /// For tests: a small document limit.
    pub fn set_ask_limit_for_tests(&mut self, limit: usize) {
        self.ask_limit_override = Some(limit);
    }

    /// The size the notice states: estimated tokens and pages of what would be sent.
    pub fn ask_notice_size(&self, view: usize) -> Option<(usize, usize)> {
        let s = self.ask_state(view)?;
        // Working it out searches a large document: only while the notice shows.
        if s.waiting != Some(Waiting::Notice) {
            return None;
        }
        let TextState::Ready(doc, _) = &s.text else { return None };
        let send = self.ask_document(view, doc, false)?;
        Some((doc_tokens(&send.new), send.new.pages.len()))
    }

    /// Sends the last question of view `view` to the provider.
    fn ask_dispatch(&mut self, view: usize) {
        let Some(id) = self.views.get(view).map(|v| v.id) else { return };
        let Some(s) = self.asks.get(&id) else { return };
        let TextState::Ready(doc, fingerprint) = &s.text else { return };
        let (doc, fingerprint) = (doc.clone(), *fingerprint);
        // A custom command keeps nothing between runs: every question is a first message.
        let follow = s.context_sent && !s.hand_off && s.choice.provider != ProviderKind::Custom;
        let Some(send) = self.ask_document(view, &doc, follow) else { return };
        let provider = self.ai.provider.clone();
        let Some(s) = self.asks.get_mut(&id) else { return };
        let turns = s.turns();
        let Some((question, history)) = turns.split_last() else { return };
        let choice = s.choice.clone();
        let Some(out) = outgoing(s, &send, follow) else { return };
        if let Some(note) = &send.thread_note {
            let at = s.items.len().saturating_sub(1);
            s.items.insert(at, Item::Note(note.clone()));
        }
        s.page_note = send.thread_note.clone();
        let pages_before = s.pages_read.clone();
        record_sent(s, &send, follow);
        if !follow {
            s.sent_fingerprint = Some(fingerprint);
        }
        match choice.provider {
            ProviderKind::Custom => {
                let prompt = pdfcraft_ai::ask::one_shot(&send.all, send.first_note.as_deref(), history, question);
                let cfg =
                    pdfcraft_ai::ProviderConfig { kind: ProviderKind::Custom, model: String::new(), program: String::new(), custom: provider.custom };
                match start_one_shot(cfg, prompt, self.ctx.clone()) {
                    Some(job) => {
                        s.running = Some(Running {
                            one_shot: Some(job),
                            resuming: false,
                            fresh_message: String::new(),
                            program: String::new(),
                            stopped: false,
                            got_any: false,
                            pages_before,
                        })
                    }
                    None => {
                        s.pages_read = pages_before;
                        s.error = Some(tl!("Couldn't start the command").to_owned());
                    }
                }
            }
            kind => {
                let program = if provider.kind == kind { provider.program.clone() } else { String::new() };
                let resuming = s.session.is_none() && s.session_id.is_some() && !s.hand_off;
                if s.session.is_none() {
                    let resume = if resuming { s.session_id.clone() } else { None };
                    match start_session(kind, &program, &choice, resume.as_deref()) {
                        Ok(session) => s.session = Some(session),
                        Err(e) => {
                            s.pages_read = pages_before;
                            s.error = Some(e);
                            return;
                        }
                    }
                }
                if let Some(session) = &s.session {
                    session.send(&out.message, &choice.model, choice.effort.as_deref());
                }
                s.running =
                    Some(Running { one_shot: None, resuming, fresh_message: out.fresh, program, stopped: false, got_any: false, pages_before });
            }
        }
    }

    /// Stop the answer on its way in view `view`: what came is kept.
    pub fn ask_stop(&mut self, view: usize) {
        let Some(s) = self.ask_state_mut(view) else { return };
        let Some(run) = s.running.as_mut() else { return };
        run.stopped = true;
        if let Some((_, cancel)) = &run.one_shot {
            cancel.store(true, Ordering::Relaxed);
            s.running = None;
        } else if let Some(session) = &s.session {
            session.interrupt();
        }
    }

    /// Ask the last question again, replacing its answer.
    pub fn ask_retry(&mut self, view: usize) {
        let Some(s) = self.ask_state_mut(view) else { return };
        if s.busy() {
            return;
        }
        if matches!(s.items.last(), Some(Item::Turn(t)) if t.role == Role::Assistant) {
            s.items.pop();
        }
        let Some(Item::Turn(last)) = s.items.last().cloned() else { return };
        if last.role != Role::User {
            return;
        }
        s.items.pop();
        // The pages the failed try read: the new try says its own.
        if let (Some(Item::Note(n)), Some(p)) = (s.items.last(), &s.page_note)
            && n == p
        {
            s.items.pop();
        }
        let question = last.text.clone();
        let page = s.quote_page.unwrap_or(0);
        s.quote = last.quote.map(|q| (q, page));
        s.error = None;
        // A failed session starts again from the document.
        if s.session.is_none() && s.session_id.is_none() {
            s.context_sent = false;
        }
        self.ask_send(view, &question);
    }

    /// Change provider, model or reasoning level in view `view`.
    pub fn ask_choose(&mut self, view: usize, choice: AskChoice) {
        self.ai.ask_choices.insert(choice.provider.id().to_owned(), (choice.model.clone(), choice.effort.clone()));
        let Some(s) = self.ask_state_mut(view) else { return };
        if s.choice == choice {
            return;
        }
        let old = std::mem::replace(&mut s.choice, choice.clone());
        if old.provider != choice.provider {
            s.end_session();
            s.session_id = None;
            if !s.is_empty() {
                s.hand_off = true;
                s.context_sent = false;
                let model = if choice.model.is_empty() { tl!("default model").to_owned() } else { choice.model.clone() };
                s.items.push(Item::Note(crate::i18n::fmt(
                    "Switched to {provider} · {model}. It got the document and your earlier messages.",
                    &[("provider", provider_name(choice.provider)), ("model", &model)],
                )));
            }
        } else if old.model != choice.model
            && let Some(session) = &s.session
            && !session.set_model(&choice.model)
        {
            // The provider can't switch in place: resume the same conversation with the new model.
            s.session = None;
        }
    }

    /// Refresh context: the current text goes to a new session with the conversation so far.
    pub(crate) fn ask_refresh(&mut self, view: usize) {
        let ctx = self.ctx.clone();
        let Some(id) = self.views.get(view).map(|v| v.id) else { return };
        let Some(doc) = self.session.get(id) else { return };
        let job = start_read(doc, ctx);
        let Some(s) = self.asks.get_mut(&id) else { return };
        s.banner = None;
        s.end_session();
        s.session_id = None;
        s.context_sent = false;
        s.hand_off = true;
        s.check = None;
        if let Some(job) = job {
            s.read_bytes = job.bytes;
            s.text = TextState::Reading(job);
        }
        s.items.push(Item::Note(tl!("Context refreshed from the current document.").to_owned()));
    }

    /// Forget view `view`'s conversation, here and on disk; the provider's process ends.
    pub(crate) fn ask_clear(&mut self, view: usize) {
        let Some(id) = self.views.get(view).map(|v| v.id) else { return };
        let path = self.ask_path(id);
        let Some(s) = self.asks.get_mut(&id) else { return };
        s.end_session();
        let key = s.key.clone();
        s.items.clear();
        s.session_id = None;
        s.context_sent = false;
        s.hand_off = false;
        s.error = None;
        s.waiting = None;
        s.banner = None;
        s.quote = None;
        s.quote_page = None;
        self.ask_store().remove(key.as_deref(), std::path::Path::new(&path));
        self.save_ask_store();
    }

    /// Forget every saved conversation (Preferences ▸ AI).
    pub fn ask_clear_all(&mut self) {
        for s in self.asks.values_mut() {
            s.end_session();
            s.items.clear();
            s.session_id = None;
            s.context_sent = false;
            s.error = None;
            s.waiting = None;
        }
        self.ask_store().clear();
        self.save_ask_store();
    }

    /// Where document `id` is kept (its path, or its name when it has none).
    fn ask_path(&self, id: DocId) -> String {
        self.session.get(id).map(|d| d.path.clone().unwrap_or_else(|| d.name.clone())).unwrap_or_default()
    }

    fn ask_save_conversation(&mut self, id: DocId) {
        let path = self.ask_path(id);
        let Some(s) = self.asks.get(&id) else { return };
        let turns = s.turns();
        if turns.is_empty() {
            return;
        }
        let c = StoredConversation {
            key: s.key.clone(),
            path,
            provider: s.choice.provider.id().to_owned(),
            model: s.choice.model.clone(),
            effort: s.choice.effort.clone(),
            session: s.session_id.clone(),
            fingerprint: s.sent_fingerprint.unwrap_or(0),
            pages_read: s.pages_read.clone(),
            turns,
        };
        self.ask_store().put(c);
        self.save_ask_store();
    }

    /// Each frame: read text, take answers, notice changes; end the sessions of closed documents.
    pub(crate) fn poll_asks(&mut self, ctx: &egui::Context) {
        let open: Vec<DocId> = self.views.iter().map(|v| v.id).collect();
        self.asks.retain(|id, _| open.contains(id));
        // The panel reads the text of the document it shows.
        if self.ask_open()
            && let Some(i) = self.active
        {
            let _ = self.ask_state_mut(i);
            let id = self.views.get(i).map(|v| v.id);
            if let Some(id) = id
                && let Some(doc) = self.session.get(id)
                && let Some(s) = self.asks.get_mut(&id)
                && matches!(s.text, TextState::Unread)
                && let Some(job) = start_read(doc, Some(ctx.clone()))
            {
                s.read_bytes = job.bytes;
                s.text = TextState::Reading(job);
            }
        }
        let ids: Vec<DocId> = self.asks.keys().copied().collect();
        for id in ids {
            self.poll_ask(id, ctx);
        }
    }

    fn poll_ask(&mut self, id: DocId, ctx: &egui::Context) {
        let path = self.ask_path(id);
        let bytes_now = self.session.get(id).map(|d| Arc::as_ptr(&d.bytes) as usize);
        let mut dispatch = false;
        let mut save = false;
        let mut stored = None;
        let mut start_check = false;
        if let Some(s) = self.asks.get_mut(&id) {
            // The text arrived.
            if let TextState::Reading(job) = &s.text {
                match job.receiver.try_recv() {
                    Ok((text, key)) => {
                        s.key = key;
                        s.text = match text {
                            Some(t) if pdfcraft_engine::ask::has_text(&t) => {
                                let f = pdfcraft_engine::ask::fingerprint(&t);
                                TextState::Ready(Arc::new(t), f)
                            }
                            Some(_) => TextState::Empty,
                            None => TextState::Unread,
                        };
                        if !s.loaded {
                            s.loaded = true;
                            stored = Some(s.key.clone());
                        }
                        if s.waiting == Some(Waiting::Text) {
                            s.waiting = None;
                            dispatch = matches!(s.text, TextState::Ready(..));
                            if !dispatch {
                                // Nothing to ask about: the question goes back.
                                if let Some(Item::Turn(t)) = s.items.pop() {
                                    s.draft = t.text;
                                }
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => s.text = TextState::Unread,
                }
            }
            // A change to the document: read it again and compare.
            if let Some(job) = &s.check {
                if let Ok((Some(text), _)) = job.receiver.try_recv() {
                    let f = pdfcraft_engine::ask::fingerprint(&text);
                    if s.sent_fingerprint.is_some_and(|sent| sent != f) {
                        s.banner = Some(Banner::Changed);
                    }
                    s.check = None;
                }
            } else if let Some(now) = bytes_now
                && matches!(s.text, TextState::Ready(..))
                && now != s.read_bytes
            {
                s.read_bytes = now;
                start_check = !s.is_empty() && s.sent_fingerprint.is_some();
            }
            // The answer.
            if s.running.is_some() {
                save = take_answer(s);
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }
        if let Some(key) = stored {
            let found = self.ask_store().find(key.as_deref(), std::path::Path::new(&path)).cloned();
            if let (Some(c), Some(s)) = (found, self.asks.get_mut(&id))
                && s.is_empty()
            {
                restore(s, c);
                // Edited while it was closed: the provider's copy is out of date.
                if let TextState::Ready(_, now) = &s.text
                    && s.sent_fingerprint.is_some_and(|sent| sent != *now)
                {
                    s.banner = Some(Banner::Changed);
                }
            }
        }
        if start_check
            && let Some(doc) = self.session.get(id)
            && let Some(job) = start_read(doc, Some(ctx.clone()))
            && let Some(s) = self.asks.get_mut(&id)
        {
            s.check = Some(job);
        }
        if save {
            self.ask_save_conversation(id);
        }
        if dispatch {
            let notice = self.ai.ask_notice && !self.ask_noticed.contains(&id);
            let view = self.views.iter().position(|v| v.id == id);
            if let (Some(view), Some(s)) = (view, self.asks.get_mut(&id)) {
                if notice && !s.context_sent {
                    s.waiting = Some(Waiting::Notice);
                } else {
                    self.ask_dispatch(view);
                }
            }
        }
    }
}

/// What a question sends.
struct Outgoing {
    /// To the provider now.
    message: String,
    /// What a new session would get instead: the document, the earlier turns and the question.
    fresh: String,
}

/// What one question sends of the document.
#[derive(Clone, Debug, Default)]
struct Sending {
    /// The pages the message adds (none for a follow-up when the provider has the whole document).
    new: DocText,
    /// What a new session gets: the pages the provider has and `new`.
    all: DocText,
    /// For the model, with a first message: the document is partial, and where the words appear.
    first_note: Option<String>,
    /// For the model, with a follow-up: where the question's words appear.
    follow_note: Option<String>,
    /// For the thread: which pages this question read.
    thread_note: Option<String>,
}

/// `doc`'s pages that are in `pages`.
fn pages_of(doc: &DocText, pages: &[usize]) -> DocText {
    DocText { pages: doc.pages.iter().filter(|(p, _)| pages.contains(p)).cloned().collect() }
}

/// What the last question in `s` sends of `doc`: the whole document when it fits under `limit`
/// (once: a follow-up adds nothing), otherwise the pages the question needs that the session
/// doesn't have, at most [`QUESTION_BUDGET`] at a time. `current` is the page on screen.
fn sending(s: &AskState, doc: &DocText, limit: usize, current: usize, follow: bool) -> Sending {
    if doc_tokens(doc) <= limit {
        // A session started when the document didn't fit gets the pages it lacks.
        let new =
            if follow { DocText { pages: doc.pages.iter().filter(|(p, _)| !s.pages_read.contains(p)).cloned().collect() } } else { doc.clone() };
        return Sending { new, all: doc.clone(), ..Sending::default() };
    }
    let have: Vec<usize> = if follow { s.pages_read.clone() } else { Vec::new() };
    let cap = QUESTION_BUDGET.min(limit);
    let left = limit.saturating_sub(doc_tokens(&pages_of(doc, &have)));
    let budget = cap.min(left);
    let turns = s.turns();
    let question = turns.iter().rev().find(|t| t.role == Role::User);
    let req = PageRequest {
        question: question.map_or("", |t| t.text.as_str()),
        quote: question.and_then(|t| t.quote.as_deref()),
        quote_page: s.quote_page,
        current: Some(current),
        have: &have,
        budget,
    };
    let pick = pick_pages(doc, &req);
    let mut new_pages = pick.pages.clone();
    // The conversation has had as much as the limit allows: the pages the question names and the
    // quote's page still go.
    let full = follow && left < cap;
    if full {
        let page_count = doc.pages.iter().map(|(p, _)| p.saturating_add(1)).max().unwrap_or(0);
        let mut used = doc_tokens(&pages_of(doc, &new_pages));
        for p in named_pages(req.question, page_count).into_iter().chain(s.quote_page) {
            if have.contains(&p) || new_pages.contains(&p) {
                continue;
            }
            let cost = doc.pages.iter().find(|(q, _)| *q == p).map(|(_, t)| pdfcraft_ai::ask::estimate_tokens(t));
            if let Some(c) = cost.filter(|c| used.saturating_add(*c) <= cap) {
                used = used.saturating_add(c);
                new_pages.push(p);
            }
        }
        new_pages.sort_unstable();
    }
    let mut all_pages = have.clone();
    all_pages.extend(&new_pages);
    all_pages.sort_unstable();
    all_pages.dedup();
    let total = doc.pages.len().to_string();
    let wheres = where_lines(&pick.hits);
    let first_note = format!(
        "The document is too large to send whole: these are its pages {} of {total}. Later questions may bring more pages.\n{wheres}",
        page_runs(&all_pages)
    );
    let range = page_runs(&new_pages);
    let read_note = (!new_pages.is_empty()).then(|| {
        if pick.searched > 0 {
            crate::i18n::fmt(
                "This document is too large to send whole. For this question Ask read pages {range}; {n} of them mention your question's words.",
                &[("range", &range), ("n", &pick.searched.to_string())],
            )
        } else {
            crate::i18n::fmt("This document is too large to send whole. For this question Ask read pages {range}.", &[("range", &range)])
        }
    });
    let full_note = full.then(|| {
        crate::i18n::fmt("This conversation has had as much of the document as it can take; Refresh starts it again from the pages you need.", &[])
    });
    let thread_note = match (read_note, full_note) {
        (Some(r), Some(f)) => Some(format!("{r} {f}")),
        (r, f) => r.or(f),
    };
    Sending {
        new: pages_of(doc, &new_pages),
        all: pages_of(doc, &all_pages),
        first_note: Some(first_note.trim_end().to_owned()),
        follow_note: Some(wheres.trim_end().to_owned()).filter(|w| !w.is_empty()),
        thread_note,
    }
}

/// After a question is sent: a follow-up adds its pages to what the session has; a first message
/// (or a custom command's run) replaces it.
fn record_sent(s: &mut AskState, send: &Sending, follow: bool) {
    if follow {
        s.pages_read.extend(send.new.pages.iter().map(|(p, _)| *p));
        s.pages_read.sort_unstable();
        s.pages_read.dedup();
    } else {
        s.pages_read = send.all.pages.iter().map(|(p, _)| *p).collect();
    }
}

/// The message for the last question in `s`; `None` without one. `follow` when the session
/// already has the document (or some of its pages).
fn outgoing(s: &AskState, send: &Sending, follow: bool) -> Option<Outgoing> {
    let turns = s.turns();
    let (question, history) = turns.split_last()?;
    // Always with the earlier turns: a new session, first or after a failed resume, has none.
    let fresh = pdfcraft_ai::ask::first_message_with_history(&send.all, send.first_note.as_deref(), history, question);
    let message = if follow { pdfcraft_ai::ask::follow_up_with_pages(&send.new, send.follow_note.as_deref(), question) } else { fresh.clone() };
    Some(Outgoing { message, fresh })
}

/// Marks an answer that ended early, so a saved thread doesn't show it as whole.
fn mark_cut_off(s: &mut AskState) {
    if let Some(Item::Turn(t)) = s.items.last_mut()
        && t.role == Role::Assistant
    {
        t.text.push_str("\n\n*");
        t.text.push_str(tl!("(answer cut off)"));
        t.text.push('*');
    }
}

/// A saved conversation back in the panel.
fn restore(s: &mut AskState, c: StoredConversation) {
    s.items = c.turns.into_iter().map(Item::Turn).collect();
    s.session_id = c.session;
    s.context_sent = s.session_id.is_some();
    s.hand_off = s.session_id.is_none();
    s.sent_fingerprint = Some(c.fingerprint);
    s.pages_read = c.pages_read;
    if let Some(kind) = ProviderKind::from_id(&c.provider) {
        s.choice = AskChoice { provider: kind, model: c.model, effort: c.effort };
    }
}

/// Takes what has arrived for the answer on its way. `true` when it finished well (to save).
fn take_answer(s: &mut AskState) -> bool {
    let Some(run) = s.running.as_mut() else { return false };
    if let Some((receiver, _)) = &run.one_shot {
        return match receiver.try_recv() {
            Ok(Ok(answer)) => {
                s.items.push(Item::Turn(Turn { role: Role::Assistant, text: answer.trim().to_owned(), quote: None }));
                s.running = None;
                true
            }
            Ok(Err(e)) => {
                s.error = Some(e);
                if let Some(r) = s.running.take() {
                    s.pages_read = r.pages_before.clone();
                }
                false
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                s.running = None;
                false
            }
        };
    }
    let Some(session) = &s.session else {
        s.running = None;
        return false;
    };
    let mut events = Vec::new();
    while let Ok(e) = session.events().try_recv() {
        events.push(e);
    }
    let mut finished = None;
    for e in events {
        match e {
            pdfcraft_ai::Event::Started { session } => s.session_id = Some(session),
            pdfcraft_ai::Event::Delta(d) => {
                run.got_any = true;
                match s.items.last_mut() {
                    Some(Item::Turn(t)) if t.role == Role::Assistant => t.text.push_str(&d),
                    _ => s.items.push(Item::Turn(Turn { role: Role::Assistant, text: d, quote: None })),
                }
            }
            pdfcraft_ai::Event::Done { text } => {
                match s.items.last_mut() {
                    Some(Item::Turn(t)) if t.role == Role::Assistant => {
                        if t.text.trim().is_empty() {
                            t.text = text;
                        }
                    }
                    _ => s.items.push(Item::Turn(Turn { role: Role::Assistant, text, quote: None })),
                }
                finished = Some(Ok(()));
                break;
            }
            pdfcraft_ai::Event::Failed(why) => {
                finished = Some(Err(why));
                break;
            }
        }
    }
    let run_stopped = run.stopped;
    let got_any = run.got_any;
    let resuming = run.resuming && !run.got_any;
    let fresh = run.fresh_message.clone();
    let program = run.program.clone();
    let pages_before = run.pages_before.clone();
    match finished {
        Some(Ok(())) => {
            s.running = None;
            s.context_sent = true;
            s.hand_off = false;
            true
        }
        Some(Err(_)) if run_stopped => {
            s.running = None;
            s.context_sent = true;
            if got_any {
                mark_cut_off(s);
            }
            true
        }
        Some(Err(why)) if resuming => {
            // The provider lost the conversation: a new session gets the document and the turns.
            log::info!("Ask could not resume, starting afresh: {why}");
            let choice = s.choice.clone();
            s.session = None;
            s.session_id = None;
            match start_session(choice.provider, &program, &choice, None) {
                Ok(session) => {
                    session.send(&fresh, &choice.model, choice.effort.as_deref());
                    s.session = Some(session);
                    if let Some(r) = s.running.as_mut() {
                        r.resuming = false;
                    }
                }
                Err(e) => {
                    s.pages_read = pages_before;
                    s.error = Some(e);
                    s.running = None;
                }
            }
            false
        }
        Some(Err(why)) => {
            if got_any {
                mark_cut_off(s);
            } else {
                // Nothing came back: the provider may never have had this question's pages.
                s.pages_read = pages_before;
            }
            s.error = Some(why);
            s.running = None;
            // A session that failed may be gone: the next question starts a fresh one.
            s.session = None;
            false
        }
        None => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start_session(kind: ProviderKind, program: &str, choice: &AskChoice, resume: Option<&str>) -> Result<ProviderSession, String> {
    let spec = pdfcraft_ai::SessionSpec::new(kind, program, &choice.model, choice.effort.as_deref(), resume);
    pdfcraft_ai::Session::start(&spec, &pdfcraft_ai::ask::system_instructions()).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn start_session(_: ProviderKind, _: &str, _: &AskChoice, _: Option<&str>) -> Result<ProviderSession, String> {
    Err(tl!("Ask needs the desktop app").to_owned())
}

/// A custom command's run on a thread.
#[cfg(not(target_arch = "wasm32"))]
fn start_one_shot(cfg: pdfcraft_ai::ProviderConfig, prompt: String, ctx: Option<egui::Context>) -> Option<OneShot> {
    let (sender, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let work = move || {
        let answer = pdfcraft_ai::one_shot(&cfg, &prompt, &flag).map_err(|e| e.to_string());
        if !flag.load(Ordering::Relaxed) {
            let _ = sender.send(answer);
        }
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    };
    match std::thread::Builder::new().name("pdfcraft-ask".into()).spawn(work) {
        Ok(_) => Some((receiver, cancel)),
        Err(e) => {
            log::warn!("could not start Ask: {e}");
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn start_one_shot(_: pdfcraft_ai::ProviderConfig, _: String, _: Option<egui::Context>) -> Option<OneShot> {
    None
}

/// Every open document's Ask state.
pub(crate) type Asks = HashMap<DocId, AskState>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_is_clamped_and_collapsed() {
        assert_eq!(clamp_quote("  a \n b  "), "a b");
        assert_eq!(clamp_quote(&"é".repeat(5000)).chars().count(), MAX_QUOTE);
    }

    fn restored() -> AskState {
        let mut s = AskState::new(AskChoice { provider: ProviderKind::Claude, model: String::new(), effort: None });
        let turn = |role, text: &str| Item::Turn(Turn { role, text: text.into(), quote: None });
        s.items = vec![turn(Role::User, "What is ephemeral?"), turn(Role::Assistant, "Short-lived."), turn(Role::User, "And page 2?")];
        s.session_id = Some("old-session".into());
        s.context_sent = true;
        s
    }

    fn doc() -> DocText {
        DocText { pages: vec![(0, "It was an ephemeral joy.".into()), (1, "Goodbye.".into())] }
    }

    #[test]
    fn fallback_message_carries_earlier_turns() {
        // A resumed session that turns out to be gone gets a new one: it needs the thread too.
        let mut s = restored();
        s.pages_read = vec![0, 1];
        let send = sending(&s, &doc(), DOC_LIMIT, 0, true);
        let out = outgoing(&s, &send, true).unwrap();
        assert_eq!(out.message, "And page 2?", "a follow-up sends only the question");
        assert!(out.fresh.contains("What is ephemeral?") && out.fresh.contains("Short-lived."), "{}", out.fresh);
        assert!(out.fresh.contains("ephemeral joy"), "a new session gets the document: {}", out.fresh);
    }

    #[test]
    fn follow_up_sends_only_new_pages() {
        let long = DocText { pages: (0..30).map(|i| (i, format!("Page {i} is about the weather."))).collect() };
        let mut s = restored();
        s.pages_read = (0..7).collect();
        let send = sending(&s, &long, 100, 20, true);
        let out = outgoing(&s, &send, true).unwrap();
        assert!(out.message.contains("<page n=\"21\">"), "{}", out.message);
        assert!(!out.message.contains("<page n=\"1\">"), "the provider has page 1: {}", out.message);
        assert!(out.fresh.contains("<page n=\"1\">") && out.fresh.contains("<page n=\"21\">"), "a new session gets both");
        record_sent(&mut s, &send, true);
        assert!(s.pages_read.contains(&0) && s.pages_read.contains(&20), "{:?}", s.pages_read);
    }

    #[test]
    fn full_conversation_still_sends_named_pages() {
        // The session has as much as the limit allows: a named page still goes, and the thread says
        // how to start over.
        let long = DocText { pages: (0..30).map(|i| (i, format!("Page {i} is about the weather."))).collect() };
        let mut s = restored();
        s.items.push(Item::Turn(Turn { role: Role::User, text: "What does page 25 say?".into(), quote: None }));
        s.pages_read = (0..15).collect();
        let send = sending(&s, &long, 100, 3, true);
        assert_eq!(send.new.pages.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [24]);
        assert!(send.thread_note.as_deref().is_some_and(|n| n.contains("Refresh")), "{:?}", send.thread_note);
    }

    #[test]
    fn fitting_document_fills_in_pages_the_session_lacks() {
        // Started on a smaller model: the session has page 1 only. Now the document fits.
        let mut s = restored();
        s.pages_read = vec![0];
        let send = sending(&s, &doc(), DOC_LIMIT, 0, true);
        assert_eq!(send.new.pages.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn dropping_a_run_cancels_its_command() {
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let run = Running {
            one_shot: Some((rx, cancel.clone())),
            resuming: false,
            fresh_message: String::new(),
            program: String::new(),
            stopped: false,
            got_any: false,
            pages_before: Vec::new(),
        };
        drop(run);
        assert!(cancel.load(Ordering::Relaxed), "Clear or closing the tab stops the command");
    }

    #[test]
    fn cut_off_answer_is_marked() {
        let mut s = restored();
        s.items.push(Item::Turn(Turn { role: Role::Assistant, text: "Page 2 says".into(), quote: None }));
        mark_cut_off(&mut s);
        let Some(Item::Turn(t)) = s.items.last() else { panic!() };
        assert!(t.text.starts_with("Page 2 says") && t.text.contains("cut off"), "{}", t.text);
        // Only an answer is marked: a question that got nothing back stays as it was.
        let mut q = restored();
        mark_cut_off(&mut q);
        assert_eq!(q.turns().last().map(|t| t.text.as_str()), Some("And page 2?"));
    }
}
