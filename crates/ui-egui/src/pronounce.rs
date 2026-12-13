//! Pronounce: saying the defined word aloud once, in an installed voice. Which voice, from the
//! user's choice or the answer language, and the player that speaks.

use pdfcraft_platform::speech::{Chunk, Options, Player, State, Voice};

/// English language names and their ISO 639-1 codes: what "Answer in" is matched against.
const LANGUAGES: &[(&str, &str)] = &[
    ("Arabic", "ar"),
    ("Bengali", "bn"),
    ("Bulgarian", "bg"),
    ("Catalan", "ca"),
    ("Chinese", "zh"),
    ("Croatian", "hr"),
    ("Czech", "cs"),
    ("Danish", "da"),
    ("Dutch", "nl"),
    ("English", "en"),
    ("Estonian", "et"),
    ("Finnish", "fi"),
    ("French", "fr"),
    ("German", "de"),
    ("Greek", "el"),
    ("Gujarati", "gu"),
    ("Hebrew", "he"),
    ("Hindi", "hi"),
    ("Hungarian", "hu"),
    ("Indonesian", "id"),
    ("Italian", "it"),
    ("Japanese", "ja"),
    ("Kannada", "kn"),
    ("Korean", "ko"),
    ("Latvian", "lv"),
    ("Lithuanian", "lt"),
    ("Malay", "ms"),
    ("Malayalam", "ml"),
    ("Marathi", "mr"),
    ("Norwegian", "nb"),
    ("Persian", "fa"),
    ("Polish", "pl"),
    ("Portuguese", "pt"),
    ("Punjabi", "pa"),
    ("Romanian", "ro"),
    ("Russian", "ru"),
    ("Serbian", "sr"),
    ("Slovak", "sk"),
    ("Slovenian", "sl"),
    ("Spanish", "es"),
    ("Swedish", "sv"),
    ("Tamil", "ta"),
    ("Telugu", "te"),
    ("Thai", "th"),
    ("Turkish", "tr"),
    ("Ukrainian", "uk"),
    ("Urdu", "ur"),
    ("Vietnamese", "vi"),
];

/// Region codes and their English names, for the accent in a voice's label.
const REGIONS: &[(&str, &str)] = &[
    ("AU", "Australia"),
    ("BR", "Brazil"),
    ("CA", "Canada"),
    ("CH", "Switzerland"),
    ("CN", "China"),
    ("DE", "Germany"),
    ("ES", "Spain"),
    ("FR", "France"),
    ("GB", "United Kingdom"),
    ("HK", "Hong Kong"),
    ("IE", "Ireland"),
    ("IN", "India"),
    ("IT", "Italy"),
    ("JP", "Japan"),
    ("KR", "Korea"),
    ("MX", "Mexico"),
    ("NZ", "New Zealand"),
    ("PH", "Philippines"),
    ("PT", "Portugal"),
    ("SG", "Singapore"),
    ("TW", "Taiwan"),
    ("US", "United States"),
    ("ZA", "South Africa"),
];

/// The ISO 639-1 code of `name`: an English language name ("Hindi") or a language tag ("pt-BR",
/// "de_DE"), in any case. `None` for a language this doesn't know.
pub(crate) fn language_tag(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if let Some((_, code)) = LANGUAGES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(code);
    }
    let primary = name.split(['-', '_']).next()?;
    LANGUAGES.iter().map(|(_, code)| *code).find(|code| code.eq_ignore_ascii_case(primary))
}

/// The voice to speak in: `saved` when it is installed (or the voices aren't known yet), else the
/// first installed voice for `language`, else `None` for the system's default voice. The flag says
/// `saved` was chosen but is no longer installed.
pub(crate) fn pick_voice(voices: &[Voice], saved: Option<&str>, language: &str) -> (Option<String>, bool) {
    if let Some(id) = saved
        && (voices.is_empty() || voices.iter().any(|v| v.id == id))
    {
        return (Some(id.to_owned()), false);
    }
    let automatic = language_tag(language).and_then(|code| {
        voices.iter().find(|v| v.language.split(['-', '_']).next().is_some_and(|p| p.eq_ignore_ascii_case(code))).map(|v| v.id.clone())
    });
    (automatic, saved.is_some())
}

/// How long Preferences keeps looking for the voice list before taking "none" for an answer.
const VOICES_WAIT_SECS: f64 = 5.0;

/// Whether Preferences should keep looking for the voice list: none yet, this build can speak,
/// listing hasn't failed, and it has waited less than [`VOICES_WAIT_SECS`] (a machine with no
/// voices answers with an empty list, which looks the same as no answer yet).
pub(crate) fn waiting_for_voices(none_yet: bool, available: bool, failed: bool, waited_secs: f64) -> bool {
    none_yet && available && !failed && waited_secs < VOICES_WAIT_SECS
}

/// "Hazel — English (United Kingdom)": the voice's name and, from its tag, its language and
/// region, which is its accent. An unknown tag is shown as it is.
pub(crate) fn voice_label(voice: &Voice) -> String {
    let mut parts = voice.language.split(['-', '_']);
    let language = parts.next().and_then(|p| LANGUAGES.iter().find(|(_, c)| c.eq_ignore_ascii_case(p))).map(|(n, _)| *n);
    let region = parts.find(|p| p.len() == 2).map(|p| REGIONS.iter().find(|(c, _)| c.eq_ignore_ascii_case(p)).map_or(p, |(_, n)| *n));
    match (language, region) {
        (Some(l), Some(r)) => format!("{} \u{2014} {l} ({r})", voice.name),
        (Some(l), None) => format!("{} \u{2014} {l}", voice.name),
        (None, _) => format!("{} \u{2014} {}", voice.name, voice.language),
    }
}

/// The player Pronounce speaks with, apart from anything else that speaks. Idle (no worker, no
/// audio device) until it is first asked for voices or to speak.
pub struct Pronouncer {
    player: Player,
    asked_voices: bool,
    /// Whether what it says now was asked for by the Define card, which stops it on closing.
    for_card: bool,
    /// Why the last request was refused before it reached the voice.
    refused: Option<String>,
}

impl Default for Pronouncer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pronouncer {
    pub fn new() -> Self {
        Self::from_player(Player::new())
    }

    pub(crate) fn from_player(player: Player) -> Self {
        Self { player, asked_voices: false, for_card: false, refused: None }
    }

    /// Asks for the installed voices once; they arrive in [`Self::voices`].
    pub(crate) fn want_voices(&mut self) {
        if !self.asked_voices && self.player.available() {
            self.asked_voices = true;
            if let Err(e) = self.player.refresh_voices() {
                log::warn!("could not list speech voices: {e}");
            }
        }
    }

    /// The installed voices, once known; empty before that.
    pub(crate) fn voices(&self) -> Vec<Voice> {
        self.player.status().voices
    }

    /// Says `text` once, in `voice` (`None`: the system's default voice).
    pub(crate) fn say(&mut self, text: &str, voice: Option<String>) -> Result<(), String> {
        self.for_card = false;
        // Pronounce belongs to no page; the player wants one, from 1.
        let result = self.player.start(vec![Chunk { page: 1, text: text.into() }], Options { voice, ..Options::default() });
        self.refused = result.as_ref().err().cloned();
        result
    }

    /// Says the defined word for the Define card, which stops it when it closes.
    pub(crate) fn say_for_card(&mut self, word: &str, voice: Option<String>) {
        if self.say(word, voice).is_ok() {
            self.for_card = true;
        }
    }

    /// Stops what the Define card asked for, and nothing else (a sample in Preferences goes on).
    pub(crate) fn stop_card(&mut self) {
        if std::mem::take(&mut self.for_card) && self.busy() {
            self.stop();
        }
    }

    /// Whether it is speaking (or about to).
    pub(crate) fn busy(&self) -> bool {
        matches!(self.player.status().state, State::Preparing | State::Speaking)
    }

    pub(crate) fn stop(&mut self) {
        if let Err(e) = self.player.stop() {
            log::warn!("could not stop speech: {e}");
        }
    }

    /// Whether this build can't speak at all.
    pub(crate) fn unavailable(&self) -> bool {
        !self.player.available()
    }

    /// What went wrong the last time, until it speaks again.
    pub(crate) fn last_error(&self) -> Option<String> {
        if let Some(why) = &self.refused {
            return Some(why.clone());
        }
        let status = self.player.status();
        (status.state == State::Error).then(|| status.error.unwrap_or_default())
    }
}

impl crate::PdfCraftApp {
    /// Speak through `backend` instead of the system's voices (tests use a silent stand-in).
    pub fn set_speech_backend(&mut self, backend: Box<dyn pdfcraft_platform::speech::Backend + Send>) {
        self.pronouncer.stop();
        self.pronouncer = Pronouncer::from_player(Player::with_backend(backend));
    }

    /// Whether Pronounce is speaking (or about to).
    pub fn pronouncing(&self) -> bool {
        self.pronouncer.busy()
    }

    /// The installed voices Pronounce can use, once known (Preferences ▸ AI asks for them).
    pub fn pronounce_voices(&self) -> Vec<Voice> {
        self.pronouncer.voices()
    }

    /// The voice Pronounce speaks in now, and whether the chosen one is no longer installed.
    pub(crate) fn pronunciation_voice(&self) -> (Option<String>, bool) {
        pick_voice(&self.pronouncer.voices(), self.ai.voice.as_deref(), &self.ai.language)
    }
}

/// Where the system lets the user add voices, when it has such a page.
pub(crate) fn more_voices_url() -> Option<&'static str> {
    if cfg!(windows) {
        Some("ms-settings:speech")
    } else if cfg!(target_os = "macos") {
        Some("x-apple.systempreferences:com.apple.preference.universalaccess?SpokenContent")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(id: &str, language: &str) -> Voice {
        Voice { id: id.into(), name: id.into(), language: language.into() }
    }

    fn installed() -> Vec<Voice> {
        vec![voice("david", "en-US"), voice("hazel", "en-GB"), voice("kalpana", "hi-IN")]
    }

    #[test]
    fn language_tag_reads_names_and_tags() {
        assert_eq!(language_tag("English"), Some("en"));
        assert_eq!(language_tag(" hindi "), Some("hi"));
        assert_eq!(language_tag("pt-BR"), Some("pt"));
        assert_eq!(language_tag("de_DE"), Some("de"));
        assert_eq!(language_tag("Klingon"), None);
        assert_eq!(language_tag(""), None);
    }

    #[test]
    fn automatic_prefers_a_voice_for_the_answer_language() {
        assert_eq!(pick_voice(&installed(), None, "Hindi"), (Some("kalpana".into()), false));
        assert_eq!(pick_voice(&installed(), None, "English"), (Some("david".into()), false));
    }

    #[test]
    fn automatic_uses_the_default_voice_when_none_matches() {
        assert_eq!(pick_voice(&installed(), None, "French"), (None, false));
        assert_eq!(pick_voice(&installed(), None, "Klingon"), (None, false));
        assert_eq!(pick_voice(&[], None, "English"), (None, false));
    }

    #[test]
    fn a_saved_voice_wins() {
        assert_eq!(pick_voice(&installed(), Some("hazel"), "Hindi"), (Some("hazel".into()), false));
    }

    #[test]
    fn a_missing_saved_voice_falls_back_to_automatic() {
        assert_eq!(pick_voice(&installed(), Some("rishi"), "English"), (Some("david".into()), true));
    }

    #[test]
    fn a_saved_voice_is_kept_until_the_voices_are_known() {
        // Before the voice list arrives the saved voice is not called missing.
        assert_eq!(pick_voice(&[], Some("hazel"), "English"), (Some("hazel".into()), false));
    }

    #[test]
    fn preferences_wait_for_voices_only_while_they_can_come() {
        assert!(waiting_for_voices(true, true, false, 1.0), "asked, nothing yet");
        assert!(!waiting_for_voices(false, true, false, 1.0), "they came");
        assert!(!waiting_for_voices(true, false, false, 1.0), "this build can't speak");
        assert!(!waiting_for_voices(true, true, true, 1.0), "listing failed");
        assert!(!waiting_for_voices(true, true, false, 6.0), "none after 5 s: none installed");
    }

    #[test]
    fn voice_labels_name_the_accent() {
        assert_eq!(voice_label(&voice("Microsoft Hazel", "en-GB")), "Microsoft Hazel — English (United Kingdom)");
        assert_eq!(voice_label(&voice("Kalpana", "hi-IN")), "Kalpana — Hindi (India)");
        assert_eq!(voice_label(&voice("Odd", "xx")), "Odd — xx");
    }
}
