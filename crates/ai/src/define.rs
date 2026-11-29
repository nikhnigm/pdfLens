//! A lookup from request to answer.

use crate::respelling::{Respelling, parse_answer};
use crate::{AiError, Cache, ProviderConfig, Request};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

/// A meaning, how to say the word when the provider gave a good respelling, and whether it came
/// from the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub text: String,
    pub respelling: Option<Respelling>,
    pub cached: bool,
}

/// The meaning of `req.word` in `req.sentence`, from `cache` when it has it, otherwise from the
/// provider (which then fills the cache). A poisoned cache lock is treated as no cache. Cached and
/// fresh answers are read the same way, so both carry the respelling.
pub fn define(req: &Request, cfg: &ProviderConfig, cache: Option<&Mutex<Cache>>, cancel: &AtomicBool) -> Result<Definition, AiError> {
    let key = Cache::key(req, cfg);
    if let Some(text) = cache.and_then(|c| c.lock().ok()).and_then(|c| c.get(&key).map(str::to_owned))
        && let Ok(answer) = parse_answer(&text)
    {
        return Ok(Definition { text: answer.meaning, respelling: answer.respelling, cached: true });
    }
    let answer = parse_answer(&ask(req, cfg, cancel)?)?;
    if let Some(mut c) = cache.and_then(|c| c.lock().ok()) {
        c.insert(key, answer.to_cached());
    }
    Ok(Definition { text: answer.meaning, respelling: answer.respelling, cached: false })
}

#[cfg(not(target_arch = "wasm32"))]
fn ask(req: &Request, cfg: &ProviderConfig, cancel: &AtomicBool) -> Result<String, AiError> {
    crate::run(&crate::invocation(cfg)?, &crate::prompt(req), crate::TIMEOUT, cancel)
}

#[cfg(target_arch = "wasm32")]
fn ask(_: &Request, _: &ProviderConfig, _: &AtomicBool) -> Result<String, AiError> {
    Err(AiError::Unsupported)
}
