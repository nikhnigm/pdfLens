//! Ask: talking with the user's provider about the whole open document. What goes to the
//! provider (the document with page markers, the instructions, a quoted handoff of earlier turns)
//! and what comes back (page references in an answer). No I/O here.

use std::ops::Range;

/// The cap on how much of earlier turns a handoff quotes, in estimated tokens.
pub const HANDOFF_TOKENS: usize = 16_000;

/// A document's text, page by page: (0-based page index, text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocText {
    pub pages: Vec<(usize, String)>,
}

/// Who said a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

/// One question or answer, with the passage a question quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub role: Role,
    pub text: String,
    pub quote: Option<String>,
}

/// A rough token count: one per four characters, rounded up.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// The estimated tokens of all of `doc`'s text.
pub fn doc_tokens(doc: &DocText) -> usize {
    doc.pages.iter().map(|(_, t)| estimate_tokens(t)).fold(0, usize::saturating_add)
}

/// The document as the provider reads it: each page in a `<page n="…">` element (1-based).
pub fn document_block(doc: &DocText) -> String {
    let mut out = String::from("<document>\n");
    for (i, text) in &doc.pages {
        out.push_str(&format!("<page n=\"{}\">\n{}\n</page>\n", i.saturating_add(1), text.trim_end()));
    }
    out.push_str("</document>\n");
    out
}

/// What the provider is told before the document.
pub fn system_instructions() -> String {
    "You answer questions about the document below. Answer from the document only; if it doesn't say, say so. \
Cite pages as \"p. N\" or \"pp. N–M\" when that helps the reader find the passage. Answer in the language of the \
question. Use Markdown for structure. You cannot change the document."
        .to_owned()
}

/// A question as sent: the quoted passage, if any, as Markdown quote lines, then the question.
pub fn follow_up(question: &Turn) -> String {
    match question.quote.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => {
            let quoted: Vec<String> = q.lines().map(|l| format!("> {l}")).collect();
            format!("{}\n\n{}", quoted.join("\n"), question.text)
        }
        None => question.text.clone(),
    }
}

fn opening(doc: &DocText, partial: Option<&str>) -> String {
    let mut out = format!("{}\n\n{}", system_instructions(), document_block(doc));
    if let Some(note) = partial.filter(|n| !n.trim().is_empty()) {
        out.push_str(&format!("\nNote: {note}\n"));
    }
    out
}

/// The first message of a provider session: instructions, the document, then the question.
pub fn first_message(doc: &DocText, partial: Option<&str>, question: &Turn) -> String {
    format!("{}\nQuestion:\n{}", opening(doc, partial), follow_up(question))
}

/// A later question in a session, with the pages it needs that the provider doesn't have yet and
/// a note (where its words appear) before it. Just the question when there is neither.
pub fn follow_up_with_pages(pages: &DocText, note: Option<&str>, question: &Turn) -> String {
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    if pages.pages.is_empty() && note.is_none() {
        return follow_up(question);
    }
    let mut out = String::new();
    if !pages.pages.is_empty() {
        out.push_str("More of the document:\n");
        out.push_str(&document_block(pages));
    }
    if let Some(n) = note {
        out.push_str(&format!("\nNote: {n}\n"));
    }
    format!("{out}\nQuestion:\n{}", follow_up(question))
}

/// The first message of a session that takes over a conversation: as [`first_message`], with the
/// earlier turns quoted before the question.
pub fn first_message_with_history(doc: &DocText, partial: Option<&str>, history: &[Turn], question: &Turn) -> String {
    let h = handoff(history, HANDOFF_TOKENS);
    if h.is_empty() {
        return first_message(doc, partial, question);
    }
    format!("{}\nEarlier in this conversation:\n\n{}Question:\n{}", opening(doc, partial), h, follow_up(question))
}

/// For a custom command, which keeps nothing between runs: everything in one prompt.
pub fn one_shot(doc: &DocText, partial: Option<&str>, history: &[Turn], question: &Turn) -> String {
    first_message_with_history(doc, partial, history, question)
}

fn quoted_turn(t: &Turn) -> String {
    let label = match t.role {
        Role::User => "[Earlier user message]",
        Role::Assistant => "[Earlier answer]",
    };
    format!("{label}\n{}\n\n", follow_up(t))
}

/// Earlier turns quoted word for word, at most `cap_tokens`: the last question, the last answer
/// and the first question first, then newer turns before older ones; written in their order.
pub fn handoff(turns: &[Turn], cap_tokens: usize) -> String {
    let last_user = turns.iter().rposition(|t| t.role == Role::User);
    let last_answer = turns.iter().rposition(|t| t.role == Role::Assistant);
    let first_user = turns.iter().position(|t| t.role == Role::User);
    let mut order: Vec<usize> = [last_user, last_answer, first_user].into_iter().flatten().collect();
    order.extend((0..turns.len()).rev());
    let mut chosen = vec![false; turns.len()];
    let mut used = 0usize;
    for i in order {
        let (Some(t), Some(false)) = (turns.get(i), chosen.get(i).copied()) else { continue };
        let cost = estimate_tokens(&quoted_turn(t));
        if used.saturating_add(cost) <= cap_tokens {
            used = used.saturating_add(cost);
            if let Some(c) = chosen.get_mut(i) {
                *c = true;
            }
        }
    }
    turns.iter().zip(&chosen).filter(|(_, c)| **c).map(|(t, _)| quoted_turn(t)).collect()
}

/// The page references in `answer` ("p. 7", "pp. 11–12", "page 3", "pages 5-6", any case): each
/// one's byte range and the 0-based page it jumps to (a range's first page). Only pages
/// `1..=page_count` count.
pub fn page_refs(answer: &str, page_count: usize) -> Vec<(Range<usize>, usize)> {
    const PREFIXES: [&str; 4] = ["pages", "page", "pp.", "p."];
    // ASCII lowercasing keeps every byte offset the same as in `answer`.
    let lower = answer.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let starts_word = lower.is_char_boundary(at) && !lower.get(..at).and_then(|s| s.chars().next_back()).is_some_and(char::is_alphanumeric);
        let found =
            if starts_word { PREFIXES.iter().find(|p| lower.get(at..).is_some_and(|rest| rest.starts_with(**p))).map(|p| p.len()) } else { None };
        let Some(prefix) = found else {
            at = at.saturating_add(1);
            continue;
        };
        let mut i = at.saturating_add(prefix);
        while bytes.get(i) == Some(&b' ') {
            i = i.saturating_add(1);
        }
        let digits_start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i = i.saturating_add(1);
        }
        let number = lower.get(digits_start..i).filter(|d| (1..=7).contains(&d.len())).and_then(|d| d.parse::<usize>().ok());
        let Some(n) = number.filter(|n| (1..=page_count).contains(n)) else {
            at = i.max(at.saturating_add(1));
            continue;
        };
        let mut end = i;
        // A range: "11–12", "5-6", "5—6".
        for dash in ["\u{2013}", "\u{2014}", "-"] {
            if let Some(rest) = lower.get(end..).filter(|r| r.starts_with(dash)) {
                let digits = rest.get(dash.len()..).map_or(0, |r| r.bytes().take_while(u8::is_ascii_digit).count());
                if digits > 0 {
                    end = end.saturating_add(dash.len()).saturating_add(digits);
                }
                break;
            }
        }
        out.push((at..end, n.saturating_sub(1)));
        at = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(pages: &[&str]) -> DocText {
        DocText { pages: pages.iter().enumerate().map(|(i, t)| (i, (*t).to_owned())).collect() }
    }

    fn turn(role: Role, text: &str) -> Turn {
        Turn { role, text: text.to_owned(), quote: None }
    }

    #[test]
    fn estimate_rounds_up() {
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(doc_tokens(&doc(&["abcd", "abcd"])), 2);
    }

    #[test]
    fn document_block_marks_pages() {
        let b = document_block(&doc(&["first", "second"]));
        let one = b.find("<page n=\"1\">").unwrap();
        let two = b.find("<page n=\"2\">").unwrap();
        assert!(one < two);
        assert!(b.starts_with("<document>") && b.trim_end().ends_with("</document>"));
    }

    #[test]
    fn first_message_carries_quote_and_partial() {
        let q = Turn { role: Role::User, text: "What is it?".into(), quote: Some("sixty days".into()) };
        let m = first_message(&doc(&["x"]), Some("Only pages 1-2 were read."), &q);
        assert!(m.contains("> sixty days"));
        assert!(m.contains("Only pages 1-2 were read."));
        assert!(m.contains(&system_instructions()));
        assert!(m.trim_end().ends_with("What is it?"));
    }

    #[test]
    fn follow_up_is_question_with_quote() {
        let q = Turn { role: Role::User, text: "Why?".into(), quote: Some("a\nb".into()) };
        assert_eq!(follow_up(&q), "> a\n> b\n\nWhy?");
        assert_eq!(follow_up(&turn(Role::User, "Why?")), "Why?");
    }

    #[test]
    fn handoff_keeps_priority_under_cap() {
        let turns: Vec<Turn> = (0..10)
            .map(|i| {
                let role = if i % 2 == 0 { Role::User } else { Role::Assistant };
                turn(role, &format!("T{i}{}", "x".repeat(1000)))
            })
            .collect();
        let h = handoff(&turns, 800);
        assert!(h.contains("T8x"), "last user turn");
        assert!(h.contains("T9x"), "last answer");
        assert!(h.contains("T0x"), "first user turn");
        assert!(!h.contains("T4x"), "older turns don't fit");
    }

    #[test]
    fn handoff_is_chronological() {
        let turns = vec![turn(Role::User, "first"), turn(Role::Assistant, "middle"), turn(Role::User, "q2"), turn(Role::Assistant, "last")];
        let h = handoff(&turns, 16_000);
        assert!(h.find("first").unwrap() < h.find("last").unwrap());
        assert!(h.contains("[Earlier user message]") && h.contains("[Earlier answer]"));
        assert_eq!(handoff(&[], 100), "");
    }

    #[test]
    fn one_shot_puts_history_before_question() {
        let history = vec![turn(Role::User, "old q"), turn(Role::Assistant, "old a")];
        let m = one_shot(&doc(&["x"]), None, &history, &turn(Role::User, "new q"));
        assert!(m.find("old a").unwrap() < m.find("new q").unwrap());
        assert!(m.contains("<page n=\"1\">"));
    }

    #[test]
    fn page_refs_find_forms() {
        let s = "see p. 7 and pp. 11–12, page 3, P.4 and pages 5-6";
        let targets: Vec<usize> = page_refs(s, 20).into_iter().map(|(_, p)| p).collect();
        assert_eq!(targets, [6, 10, 2, 3, 4]);
        let (range, _) = page_refs("see p. 7.", 20).remove(0);
        assert_eq!(&"see p. 7."[range], "p. 7");
    }

    #[test]
    fn page_refs_ignore_out_of_range() {
        assert!(page_refs("p. 99999", 20).is_empty());
        assert!(page_refs("p. 0", 20).is_empty());
        assert!(page_refs("p. 99999999999999999999999", 20).is_empty());
        assert!(page_refs("map. 3", 20).is_empty(), "inside a word");
        assert!(page_refs("p.", 20).is_empty());
    }

    #[test]
    fn page_refs_handle_unicode() {
        let s = "é p. 2 ü";
        let refs = page_refs(s, 5);
        assert_eq!(refs.len(), 1);
        let (range, page) = refs[0].clone();
        assert_eq!(&s[range], "p. 2");
        assert_eq!(page, 1);
    }

    #[test]
    fn follow_up_with_pages_puts_pages_before_question() {
        let q = turn(Role::User, "who is anil?");
        let pages = DocText { pages: vec![(275, "Anil was here".into())] };
        let note = "\"anil\" appears on 1 page: 276.";
        let m = follow_up_with_pages(&pages, Some(note), &q);
        let page = m.find("<page n=\"276\">").unwrap();
        let noted = m.find(note).unwrap();
        let question = m.find("Question:\nwho is anil?").unwrap();
        assert!(page < question && noted < question, "{m}");
        assert_eq!(follow_up_with_pages(&DocText::default(), None, &q), follow_up(&q));
        assert_eq!(follow_up_with_pages(&DocText::default(), Some("  "), &q), follow_up(&q));
    }
}
