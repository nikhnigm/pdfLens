//! The line protocols of long-running providers: Claude Code's stream-json mode and Codex's
//! app server (JSON-RPC, one message per line). Pure encoders and decoders; the session runner
//! does the I/O. A line that isn't what we expect is skipped, never trusted.

pub mod claude;
pub mod codex;

/// What a provider said, as Ask uses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The provider's session (Claude) or thread (Codex) id, to resume it later.
    Started { session: String },
    /// More of the answer.
    Delta(String),
    /// The answer is complete.
    Done { text: String },
    /// The turn failed, in the provider's words.
    Failed(String),
}

/// The most characters of a provider's error kept.
pub(crate) const MAX_ERROR: usize = 300;

/// `s` cut to [`MAX_ERROR`] characters, without control characters.
pub(crate) fn short(s: &str) -> String {
    let s: String = s.trim().chars().filter(|c| !c.is_control()).take(MAX_ERROR).collect();
    if s.is_empty() { "The provider failed without saying why.".to_owned() } else { s }
}
