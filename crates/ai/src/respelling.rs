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

/// What follows `Say:` on `line`, when it is a `Say:` line: list, quote, heading and emphasis
/// marks before it are ignored (`**Say:**`, `- Say:`, `> Say:`), and a fullwidth colon counts.
fn say_body(line: &str) -> Option<&str> {
    const MARKUP: &[char] = &['*', '_', '#', '-', '>', '"', '\'', '\u{201C}', '\u{2018}', ' ', '\t'];
    let line = line.trim().trim_start_matches(MARKUP);
    if !line.get(..3)?.eq_ignore_ascii_case("say") {
        return None;
    }
    let rest = line.get(3..)?;
    let rest = rest.strip_prefix(':').or_else(|| rest.strip_prefix('\u{FF1A}'))?;
    // The closing half of `**Say:**`, not the stress marks of the first syllable.
    Some(rest.strip_prefix("**").or_else(|| rest.strip_prefix("__")).unwrap_or(rest).trim())
}

/// The respelling on a `Say:` line, or `None` when the line is not one or is not well formed.
pub fn parse_respelling(line: &str) -> Option<Respelling> {
    let body = say_body(line)?;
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

/// The most answer lines looked through for the `Say:` line.
const MAX_LINES_SCANNED: usize = 16;

/// The answer in `raw`: the first good `Say:` line, wherever it is, becomes the respelling and
/// the rest is the meaning, cleaned by [`tidy_answer`]. A first `Say:` line that is not a good
/// respelling is dropped when a meaning follows it, and is the meaning when it is all there is
/// (for "utter", the meaning may well start "Say:"). No meaning is [`AiError::Empty`].
pub fn parse_answer(raw: &str) -> Result<Answer, AiError> {
    let mut lines: Vec<&str> = raw.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("```")).take(MAX_LINES_SCANNED).collect();
    let found = lines.iter().enumerate().find_map(|(i, l)| parse_respelling(l).map(|r| (i, r)));
    let respelling = match found {
        Some((i, r)) => {
            lines.remove(i);
            Some(r)
        }
        None => {
            if lines.len() > 1 && lines.first().is_some_and(|l| say_body(l).is_some()) {
                lines.remove(0);
            }
            None
        }
    };
    let meaning = tidy_answer(&lines.join("\n"))?;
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
    fn a_lone_say_line_that_is_not_a_respelling_is_the_meaning() {
        // "utter": the meaning itself starts with "Say:".
        let a = parse_answer("Say: to speak aloud").unwrap();
        assert_eq!((a.respelling, a.meaning.as_str()), (None, "Say: to speak aloud"));
        let a = parse_answer("Say: *fu*\u{b7}koh \u{2014} a French philosopher").unwrap();
        assert_eq!(a.respelling, None);
        assert!(a.meaning.contains("a French philosopher"), "{}", a.meaning);
    }

    #[test]
    fn a_marked_up_say_line_is_found() {
        for raw in [
            "**Say:** *fu*\u{b7}koh\nA French philosopher.",
            "- Say: *fu*\u{b7}koh\nA French philosopher.",
            "> Say: *fu*\u{b7}koh\nA French philosopher.",
            "Say\u{ff1a} *fu*\u{b7}koh\nA French philosopher.",
        ] {
            let a = parse_answer(raw).unwrap();
            assert_eq!(a.respelling.map(|r| r.text()), Some("fu\u{b7}koh".to_owned()), "{raw}");
            assert_eq!(a.meaning, "A French philosopher.", "{raw}");
        }
    }

    #[test]
    fn a_say_line_after_the_meaning_is_found() {
        let a = parse_answer("A French philosopher.\nSay: *fu*\u{b7}koh").unwrap();
        assert_eq!(a.respelling.map(|r| r.text()), Some("fu\u{b7}koh".to_owned()));
        assert_eq!(a.meaning, "A French philosopher.");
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
