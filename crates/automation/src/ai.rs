//! `ai_define`: the meaning of a word in its sentence, from the user's own model. `ai_models`:
//! the models Preferences ▸ AI offers for a provider. `ask`: a question about a whole document.

use super::error::{Result, ToolError, failed};
use super::json::Args;
use super::{Automation, Value, json};
use pdfcraft_ai::ask::{DocText, Role, Turn, estimate_tokens, one_shot};
use pdfcraft_ai::{ProviderConfig, ProviderKind, Request, define, is_definable};
use std::sync::atomic::AtomicBool;

impl Automation {
    /// Asks the chosen provider for the meaning of `word` in `sentence`. Nothing is cached here:
    /// the cache belongs to the app.
    pub(crate) fn ai_define(&self, a: &Args) -> Result<Value> {
        let word = a.str("word")?;
        if !is_definable(word) {
            return Err(ToolError::InvalidArgs("word must be 1–3 words on one line".into()));
        }
        let id = a.opt_str("provider")?.unwrap_or("claude");
        let kind = ProviderKind::from_id(id)
            .ok_or_else(|| ToolError::InvalidArgs(format!("provider {id:?} is unknown; use one of claude, codex, custom")))?;
        let custom = a.opt_str("command")?.unwrap_or_default();
        if kind == ProviderKind::Custom && custom.trim().is_empty() {
            return Err(ToolError::InvalidArgs("provider custom needs command, the command line to run".into()));
        }
        let mut cfg =
            ProviderConfig { kind, program: a.opt_str("program")?.unwrap_or_default().into(), custom: custom.into(), ..ProviderConfig::default() };
        if let Some(model) = a.opt_str("model")? {
            cfg.model = model.into();
        } else if kind != ProviderKind::Claude {
            cfg.model.clear();
        }
        let req =
            Request { word: word.trim().into(), sentence: a.str("sentence")?.into(), language: a.opt_str("language")?.unwrap_or("English").into() };
        let answer = define(&req, &cfg, None, &AtomicBool::new(false)).map_err(failed)?;
        let respelling = answer.respelling.map(|r| json!({ "text": r.text(), "syllables": r.syllables, "stressed": r.stressed }));
        Ok(json!({ "meaning": answer.text, "respelling": respelling }))
    }

    /// The models Preferences ▸ AI lists for `provider`: Claude's aliases, or the models Codex's own
    /// cache on this machine lists. `default` is what an empty model means for it.
    pub(crate) fn ai_models(&self, a: &Args) -> Result<Value> {
        let id = a.str("provider")?;
        let (models, default) = match ProviderKind::from_id(id) {
            Some(ProviderKind::Claude) => (pdfcraft_ai::claude_models(), ProviderConfig::default().model),
            Some(ProviderKind::Codex) => (pdfcraft_ai::codex_models(), String::new()),
            _ => return Err(ToolError::InvalidArgs(format!("provider {id:?} has no model list; use one of claude, codex"))),
        };
        let models: Vec<Value> = models.into_iter().map(|m| json!({ "id": m.id, "label": m.label, "note": m.note, "efforts": m.efforts, "default_effort": m.default_effort, "context_window": m.context_window })).collect();
        Ok(json!({ "models": models, "default": default }))
    }
    /// Asks the chosen provider `question` about the document, in one run (the app keeps a
    /// session; a headless run doesn't). Pages that don't fit under [`ASK_LIMIT`] are left out,
    /// first ones first kept, and `partial` says so.
    pub(crate) fn ask(&self, a: &Args) -> Result<Value> {
        let question = a.str("question")?.trim();
        if question.is_empty() {
            return Err(ToolError::InvalidArgs("question must not be empty".into()));
        }
        let cfg = provider_config(a)?;
        let doc = self.doc_to_copy(a)?;
        let pages = match a.opt_ints("pages")? {
            Some(_) => self.pages(a, "pages")?,
            None => (0..doc.info.pages.len()).collect(),
        };
        let mut ex = pdfcraft_engine::export::Exporter::new(doc);
        let mut text = DocText::default();
        let (mut partial, mut tokens) = (false, 0usize);
        for p in pages {
            let page = ex.text(p).unwrap_or_default();
            tokens = tokens.saturating_add(estimate_tokens(&page));
            if tokens > ASK_LIMIT && !text.pages.is_empty() {
                partial = true;
                break;
            }
            text.pages.push((p, page));
        }
        let read: Vec<usize> = text.pages.iter().map(|(p, _)| p.saturating_add(1)).collect();
        let note = partial.then(|| {
            format!(
                "The document is too large to send whole; only pages {}–{} were read.",
                read.first().copied().unwrap_or(1),
                read.last().copied().unwrap_or(1)
            )
        });
        let turn = Turn { role: Role::User, text: question.to_owned(), quote: None };
        let prompt = one_shot(&text, note.as_deref(), &[], &turn);
        let answer = ask_provider(&cfg, &prompt)?;
        Ok(json!({ "answer": answer.trim(), "pages_read": read, "partial": partial }))
    }
}

/// The most of a document `ask` sends, in estimated tokens.
const ASK_LIMIT: usize = 150_000;

/// The provider an `ask` or `ai_define` call names.
fn provider_config(a: &Args) -> Result<ProviderConfig> {
    let id = a.opt_str("provider")?.unwrap_or("claude");
    let kind =
        ProviderKind::from_id(id).ok_or_else(|| ToolError::InvalidArgs(format!("provider {id:?} is unknown; use one of claude, codex, custom")))?;
    let custom = a.opt_str("command")?.unwrap_or_default();
    if kind == ProviderKind::Custom && custom.trim().is_empty() {
        return Err(ToolError::InvalidArgs("provider custom needs command, the command line to run".into()));
    }
    let mut cfg =
        ProviderConfig { kind, program: a.opt_str("program")?.unwrap_or_default().into(), custom: custom.into(), ..ProviderConfig::default() };
    match a.opt_str("model")? {
        Some(model) => cfg.model = model.into(),
        None if kind == ProviderKind::Claude => cfg.model = "sonnet".into(),
        None => cfg.model.clear(),
    }
    Ok(cfg)
}

#[cfg(not(target_arch = "wasm32"))]
fn ask_provider(cfg: &ProviderConfig, prompt: &str) -> Result<String> {
    pdfcraft_ai::one_shot(cfg, prompt, &AtomicBool::new(false)).map_err(failed)
}

#[cfg(target_arch = "wasm32")]
fn ask_provider(_: &ProviderConfig, _: &str) -> Result<String> {
    Err(failed(pdfcraft_ai::AiError::Unsupported))
}
