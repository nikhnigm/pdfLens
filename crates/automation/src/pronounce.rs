//! `pronounce`: say a word or short phrase once in an installed voice. `pronounce_voices`: the
//! voices it can use, with their language tags.

use super::error::{Result, ToolError, failed};
use super::json::Args;
use super::{Automation, Value, json};
use pdfcraft_platform::speech::{Chunk, Options, Player, State, Voice};
use std::time::{Duration, Instant};

/// The longest text `pronounce` says, in characters: a word or a short phrase, not a page.
const MAX_TEXT: usize = 200;
/// How long `pronounce` waits for speech to end.
const SPEAK_FOR: Duration = Duration::from_secs(30);
/// How long `pronounce_voices` waits for the voice list.
const LIST_FOR: Duration = Duration::from_secs(5);
/// Between looks at the speech worker.
const POLL: Duration = Duration::from_millis(20);

impl Automation {
    /// Says `text` once, in `voice` when given (else the system's default), and returns when it
    /// has been said.
    pub(crate) fn pronounce(&mut self, a: &Args) -> Result<Value> {
        let text = a.str("text")?.trim();
        let chars = text.chars().count();
        if chars == 0 || chars > MAX_TEXT || text.contains(['\n', '\r']) {
            return Err(ToolError::InvalidArgs(format!("text must be 1–{MAX_TEXT} characters on one line")));
        }
        let voice = a.opt_str("voice")?.map(str::to_owned);
        let options = Options { voice: voice.clone(), ..Options::default() };
        self.speech.start(vec![Chunk { page: 1, text: text.into() }], options).map_err(failed)?;
        let until = Instant::now() + SPEAK_FOR;
        loop {
            let status = self.speech.status();
            match status.state {
                State::Completed => return Ok(json!({ "spoken": true, "voice": voice })),
                State::Error => return Err(failed(status.error.unwrap_or_else(|| "speech failed".into()))),
                _ if Instant::now() >= until => {
                    let _ = self.speech.stop();
                    return Err(failed(format!("speech did not finish within {} s; it was stopped", SPEAK_FOR.as_secs())));
                }
                _ => std::thread::sleep(POLL),
            }
        }
    }

    /// The installed voices, each with id (what `pronounce` takes as voice), name and language.
    pub(crate) fn pronounce_voices(&mut self) -> Result<Value> {
        let supported = self.speech.available();
        let voices = if supported { list_voices(&mut self.speech)? } else { Vec::new() };
        Ok(json!({ "voices": voices, "supported": supported }))
    }
}

/// Asks `player` for its voices and waits for them, up to [`LIST_FOR`]; none found is an empty list.
fn list_voices(player: &mut Player) -> Result<Vec<Voice>> {
    player.refresh_voices().map_err(failed)?;
    let until = Instant::now() + LIST_FOR;
    loop {
        let status = player.status();
        if !status.voices.is_empty() {
            return Ok(status.voices);
        }
        if status.state == State::Error {
            return Err(failed(status.error.unwrap_or_else(|| "could not list the voices".into())));
        }
        if Instant::now() >= until {
            return Ok(Vec::new());
        }
        std::thread::sleep(POLL);
    }
}
