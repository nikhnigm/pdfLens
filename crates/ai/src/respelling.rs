//! How to say the defined word, written in plain letters ("fu·koh"), from the provider's
//! `Say:` line, and the answer it heads.

use crate::{AiError, tidy_answer};

/// Between syllables, as shown.
const DOT: char = '\u{00B7}';
/// Also read as a syllable dot (the hyphenation point some models write).
const OTHER_DOT: char = '\u{2027}';
/// The most syllables kept.
const MAX_SYLLABLES: usize = 12;
/// The longest syllable, in characters.
const MAX_SYLLABLE: usize = 12;
/// The longest respelling, in characters, dots and marks included.
const MAX_RESPELLING: usize = 64;

/// How to say a word: its syllables, and which one is stressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Respelling {
    pub syllables: Vec<String>,
    pub stressed: Option<usize>,
}

impl Respelling {
    /// The syllables joined by `·`, as shown.
    pub fn text(&self) -> String {
        self.syllables.join(&DOT.to_string())
    }

    /// As the provider writes it, the stressed syllable between `*`.
    pub fn marked(&self) -> String {
        let parts: Vec<String> =
            self.syllables.iter().enumerate().map(|(i, s)| if Some(i) == self.stressed { format!("*{s}*") } else { s.clone() }).collect();
        parts.join(&DOT.to_string())
    }
}

/// The respelling on a `Say:` line, or `None` when the line is not one or is not well formed.
pub fn parse_respelling(line: &str) -> Option<Respelling> {
    let line = line.trim();
    let head = line.get(..4)?;
    if !head.eq_ignore_ascii_case("say:") {
        return None;
    }
    let body = line.get(4..)?.trim();
    if body.is_empty() || body.chars().count() > MAX_RESPELLING {
        return None;
    }
    let mut syllables = Vec::new();
    let mut stressed = None;
    for (i, part) in body.split([DOT, OTHER_DOT]).enumerate() {
        let (text, marked) = match part.strip_prefix('*').and_then(|p| p.strip_suffix('*')) {
            Some(inner) => (inner, true),
            None => (part, false),
        };
        let len = text.chars().count();
        let clean = !text.chars().any(|c| c.is_whitespace() || matches!(c, '*' | '`' | '#' | '[' | ']'));
        if len == 0 || len > MAX_SYLLABLE || !clean || i >= MAX_SYLLABLES {
            return None;
        }
        if marked {
            if stressed.is_some() {
                return None;
            }
            stressed = Some(i);
        }
        syllables.push(text.to_owned());
    }
    Some(Respelling { syllables, stressed })
}

/// A provider's answer: the respelling when it gave a good one, and the meaning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub respelling: Option<Respelling>,
    pub meaning: String,
}

impl Answer {
    /// The text the cache keeps, which [`parse_answer`] reads back to the same answer.
    pub fn to_cached(&self) -> String {
        match &self.respelling {
            Some(r) => format!("Say: {}\n{}", r.marked(), self.meaning),
            None => self.meaning.clone(),
        }
    }
}

/// The answer in `raw`: a first `Say:` line becomes the respelling (dropped when malformed), the
/// rest is the meaning, cleaned by [`tidy_answer`]. No meaning is [`AiError::Empty`].
pub fn parse_answer(raw: &str) -> Result<Answer, AiError> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("```")).peekable();
    let says = lines.peek().and_then(|l| l.get(..4)).is_some_and(|h| h.eq_ignore_ascii_case("say:"));
    let respelling = if says { lines.next().and_then(parse_respelling) } else { None };
    let rest: Vec<&str> = lines.collect();
    let meaning = tidy_answer(&rest.join("\n"))?;
    Ok(Answer { respelling, meaning })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stressed_syllable_is_marked() {
        let r = parse_respelling("Say: *fu*·koh").unwrap();
        assert_eq!(r.syllables, ["fu", "koh"]);
        assert_eq!(r.stressed, Some(0));
        assert_eq!(r.text(), "fu·koh");
        assert_eq!(r.marked(), "*fu*·koh");
    }

    #[test]
    fn one_syllable_and_no_stress_are_fine() {
        let r = parse_respelling("say:  kat ").unwrap();
        assert_eq!((r.syllables.as_slice(), r.stressed), (&["kat".to_owned()][..], None));
        let r = parse_respelling("Say: ih·*fem*·uh·ruhl").unwrap();
        assert_eq!(r.stressed, Some(1));
    }

    #[test]
    fn other_scripts_are_kept() {
        let r = parse_respelling("Say: *फू*·को").unwrap();
        assert_eq!(r.text(), "फू·को");
    }

    #[test]
    fn a_broken_respelling_is_dropped() {
        let long = format!("Say: {}", "a·".repeat(40));
        for line in [
            "Say: ",
            "Say: ·",
            "Say: fu··koh",
            "Say: **fu**·koh",
            "Say: *fu*·*koh*",
            "Say: fu koh",
            "Say: `fu`",
            "Say: [fu]",
            "Say: #fu",
            "Say: abcdefghijklm",
            long.as_str(),
            "fu·koh",
        ] {
            assert!(parse_respelling(line).is_none(), "{line}");
        }
    }

    #[test]
    fn the_meaning_follows_the_say_line() {
        let a = parse_answer("Say: *fu*·koh\nA French philosopher.").unwrap();
        assert_eq!(a.respelling.map(|r| r.text()), Some("fu·koh".to_owned()));
        assert_eq!(a.meaning, "A French philosopher.");
    }

    #[test]
    fn an_answer_without_a_say_line_is_all_meaning() {
        let a = parse_answer("Lasting a very short time.").unwrap();
        assert_eq!((a.respelling, a.meaning.as_str()), (None, "Lasting a very short time."));
    }

    #[test]
    fn a_broken_respelling_is_dropped_not_the_meaning() {
        let a = parse_answer("```\nSay: **fu**·koh\nMeaning: A French philosopher.\n```").unwrap();
        assert_eq!((a.respelling, a.meaning.as_str()), (None, "A French philosopher."));
    }

    #[test]
    fn a_say_line_alone_is_no_answer() {
        assert!(matches!(parse_answer("Say: *fu*·koh"), Err(AiError::Empty)));
    }

    #[test]
    fn the_cached_form_reads_back_the_same() {
        let a = parse_answer("Say: ih·*fem*·uh·ruhl\nLasting a very short time.").unwrap();
        assert_eq!(parse_answer(&a.to_cached()).unwrap(), a);
        let plain = parse_answer("Brief.").unwrap();
        assert_eq!(plain.to_cached(), "Brief.");
    }
}
