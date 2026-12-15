//! Which pages an Ask question needs when the document is too large to send whole: the pages it
//! names, the quoted passage's page, the page on screen, then the pages that best match its words.
//! No I/O here.

use std::collections::{HashMap, HashSet};

use crate::ask::{DocText, estimate_tokens, page_refs};

/// The most pages one question adds, in estimated tokens.
pub const QUESTION_BUDGET: usize = 12_000;
/// Pages either side of the page on screen and of the quoted passage's page.
pub const NEARBY: usize = 3;
/// The most pages one named range ("pp. 40–42") adds.
const RANGE_CAP: usize = 20;
/// The most pages a where-line lists before "and N more".
const WHERE_CAP: usize = 200;

/// What one question asks for.
#[derive(Clone, Copy, Debug)]
pub struct PageRequest<'a> {
    pub question: &'a str,
    /// The passage the question quotes.
    pub quote: Option<&'a str>,
    /// The quoted passage's page (0-based).
    pub quote_page: Option<usize>,
    /// The page on screen (0-based).
    pub current: Option<usize>,
    /// Pages the provider already has (0-based).
    pub have: &'a [usize],
    /// The most the new pages may add, in estimated tokens.
    pub budget: usize,
}

/// The pages chosen for a question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PagePick {
    /// New pages, sorted, 0-based.
    pub pages: Vec<usize>,
    /// How many of them came from matching the question's words.
    pub searched: usize,
    /// Each matched word and every page it is on (0-based), rarest word first.
    pub hits: Vec<(String, Vec<usize>)>,
}

/// Every word in `text`, lower-cased: runs of letters and digits.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().nth(1).is_some() && !w.chars().all(|c| c.is_ascii_digit())).map(str::to_lowercase)
}

/// The words a search looks for: lower-cased, at least two characters, not all digits, each once.
pub fn terms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words(text) {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The pages `question` names ("p. 7", "pp. 40–42"), 0-based, in the order named; a range adds
/// at most twenty pages.
pub fn named_pages(question: &str, page_count: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for (range, first) in page_refs(question, page_count) {
        let text = question.get(range).unwrap_or_default();
        let end = text
            .split(['\u{2013}', '\u{2014}', '-'])
            .nth(1)
            .and_then(|d| d.get(..d.len().min(7)))
            .and_then(|d| d.parse::<usize>().ok())
            .map(|n| n.saturating_sub(1))
            .filter(|e| *e > first)
            .unwrap_or(first)
            .min(first.saturating_add(RANGE_CAP - 1))
            .min(page_count.saturating_sub(1));
        for p in first..=end {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// `center` first, then the pages after and before it in turn, up to [`NEARBY`] away.
fn around(center: usize) -> Vec<usize> {
    let mut out = vec![center];
    for d in 1..=NEARBY {
        out.extend(center.checked_add(d));
        out.extend(center.checked_sub(d));
    }
    out
}

/// The matched words (rarest first, with every page each is on) and the pages to read in order:
/// the first page of each word, then pages by score.
fn search(doc: &DocText, req: &PageRequest) -> (Vec<(String, Vec<usize>)>, Vec<usize>) {
    let mut weight: Vec<(String, f64)> = terms(req.question).into_iter().map(|t| (t, 1.0)).collect();
    for t in terms(req.quote.unwrap_or_default()) {
        match weight.iter_mut().find(|(w, _)| *w == t) {
            Some(entry) => entry.1 = 2.0,
            None => weight.push((t, 2.0)),
        }
    }
    if weight.is_empty() || doc.pages.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let wanted: HashSet<&str> = weight.iter().map(|(w, _)| w.as_str()).collect();
    // For each page, how often each wanted word is on it.
    let counts: Vec<(usize, HashMap<String, usize>)> = doc
        .pages
        .iter()
        .map(|(p, text)| {
            let mut c: HashMap<String, usize> = HashMap::new();
            for w in words(text).filter(|w| wanted.contains(w.as_str())) {
                let n = c.entry(w).or_insert(0);
                *n = n.saturating_add(1);
            }
            (*p, c)
        })
        .collect();
    let n = counts.len();
    // Words on no page, or on more than half of them, say nothing about where to look.
    let mut matched: Vec<(String, f64, f64, Vec<usize>)> = weight
        .into_iter()
        .filter_map(|(w, wt)| {
            let on: Vec<usize> = counts.iter().filter(|(_, c)| c.contains_key(&w)).map(|(p, _)| *p).collect();
            let df = on.len();
            (df > 0 && df.saturating_mul(2) <= n).then(|| {
                let idf = ((n as f64 + 1.0) / (df as f64 + 0.5)).ln();
                (w, wt, idf, on)
            })
        })
        .collect();
    matched.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut scored: Vec<(usize, f64)> = counts
        .iter()
        .filter_map(|(p, c)| {
            let mut sum = 0.0;
            let mut distinct = 0.0;
            for (w, wt, idf, _) in &matched {
                if let Some(tf) = c.get(w) {
                    sum += wt * idf * (1.0 + (*tf as f64).ln());
                    distinct += 1.0;
                }
            }
            (distinct > 0.0).then_some((*p, sum * distinct))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut order: Vec<usize> = matched.iter().filter_map(|(_, _, _, on)| on.first().copied()).collect();
    order.extend(scored.into_iter().map(|(p, _)| p));
    (matched.into_iter().map(|(w, _, _, on)| (w, on)).collect(), order)
}

/// The new pages for one question, in priority order, each taken only when it fits what is left of
/// the budget: pages it names, the quote's page and those near it, the page on screen and those
/// near it, then pages matching its words. Pages in `have` are skipped.
pub fn pick_pages(doc: &DocText, req: &PageRequest) -> PagePick {
    let cost: HashMap<usize, usize> = doc.pages.iter().map(|(p, t)| (*p, estimate_tokens(t))).collect();
    let page_count = doc.pages.iter().map(|(p, _)| p.saturating_add(1)).max().unwrap_or(0);
    let have: HashSet<usize> = req.have.iter().copied().collect();
    let mut chosen: Vec<usize> = Vec::new();
    let mut left = req.budget;
    let mut take = |p: usize, chosen: &mut Vec<usize>| -> bool {
        if have.contains(&p) || chosen.contains(&p) {
            return false;
        }
        match cost.get(&p) {
            Some(c) if *c <= left => {
                left = left.saturating_sub(*c);
                chosen.push(p);
                true
            }
            _ => false,
        }
    };
    for p in named_pages(req.question, page_count) {
        take(p, &mut chosen);
    }
    for center in [req.quote_page, req.current].into_iter().flatten() {
        for p in around(center) {
            take(p, &mut chosen);
        }
    }
    let (hits, order) = search(doc, req);
    let mut searched = 0usize;
    for p in order {
        if take(p, &mut chosen) {
            searched = searched.saturating_add(1);
        }
    }
    chosen.sort_unstable();
    PagePick { pages: chosen, searched, hits }
}

/// Sorted 0-based pages as the reader counts them, neighbours joined: "1–4, 30".
pub fn page_runs(pages: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &p in pages {
        match runs.last_mut() {
            Some((_, end)) if end.checked_add(1) == Some(p) => *end = p,
            _ => runs.push((p, p)),
        }
    }
    let shown: Vec<String> = runs
        .into_iter()
        .map(|(a, b)| if a == b { a.saturating_add(1).to_string() } else { format!("{}–{}", a.saturating_add(1), b.saturating_add(1)) })
        .collect();
    shown.join(", ")
}

/// One line per matched word telling the model every page it is on (1-based), so it can name
/// pages it wasn't sent.
pub fn where_lines(hits: &[(String, Vec<usize>)]) -> String {
    let mut out = String::new();
    for (word, on) in hits {
        let listed: Vec<String> = on.iter().take(WHERE_CAP).map(|p| p.saturating_add(1).to_string()).collect();
        let more = on.len().saturating_sub(WHERE_CAP);
        let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
        let noun = if on.len() == 1 { "page" } else { "pages" };
        out.push_str(&format!("\"{word}\" appears on {} {noun}: {}{tail}.\n", on.len(), listed.join(", ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(texts: Vec<String>) -> DocText {
        DocText { pages: texts.into_iter().enumerate().collect() }
    }

    fn req<'a>(question: &'a str, have: &'a [usize], budget: usize) -> PageRequest<'a> {
        PageRequest { question, quote: None, quote_page: None, current: None, have, budget }
    }

    /// `n` pages of the same length: "lorem ipsum" plus `extra(i)` padded to 20 characters.
    fn same_size(n: usize, extra: impl Fn(usize) -> String) -> (DocText, usize) {
        let doc = pages((0..n).map(|i| format!("lorem ipsum {:<20}", extra(i))).collect());
        let each = crate::ask::estimate_tokens(&doc.pages[0].1);
        (doc, each)
    }

    #[test]
    fn terms_lowercase_and_skip_short_and_numbers() {
        assert_eq!(terms("Who is Anil? p. 12 a"), ["who", "is", "anil"]);
        assert_eq!(terms("Anil anil ANIL"), ["anil"]);
    }

    #[test]
    fn common_word_pulls_in_nothing() {
        let doc = pages((0..10).map(|i| if i == 6 { "the who is anil".to_owned() } else { "the who is".to_owned() }).collect());
        let pick = pick_pages(&doc, &req("who is anil", &[], 100_000));
        assert_eq!(pick.pages, [6]);
        assert_eq!(pick.searched, 1);
        let words: Vec<&str> = pick.hits.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(words, ["anil"]);
    }

    #[test]
    fn word_on_many_pages_sends_best_few() {
        let (doc, each) = same_size(300, |i| match i {
            150 => "anil brother".to_owned(),
            100..200 => "anil".to_owned(),
            _ => String::new(),
        });
        let pick = pick_pages(&doc, &req("anil brother", &[], each * 3));
        assert!(pick.pages.len() <= 3, "{:?}", pick.pages);
        assert!(pick.pages.contains(&150), "{:?}", pick.pages);
        assert!(pick.pages.contains(&100), "the first mention: {:?}", pick.pages);
        let anil = pick.hits.iter().find(|(w, _)| w == "anil").map(|(_, p)| p.len());
        assert_eq!(anil, Some(100));
    }

    #[test]
    fn named_pages_expand_ranges() {
        assert_eq!(named_pages("what do pp. 40–42 and page 7 say", 100), [39, 40, 41, 6]);
        assert!(named_pages("page 500", 100).is_empty());
        assert_eq!(named_pages("pp. 1-1000", 2000).len(), 20, "a range is capped");
        assert_eq!(named_pages("pp. 9-3", 20), [8], "a backwards range is its first page");
    }

    #[test]
    fn named_then_quote_then_screen_order_under_budget() {
        let (doc, each) = same_size(100, |_| String::new());
        let r = PageRequest { quote: Some("lorem"), quote_page: Some(19), current: Some(70), ..req("what does page 50 say", &[], each * 2) };
        assert_eq!(pick_pages(&doc, &r).pages, [19, 49]);
    }

    #[test]
    fn already_had_pages_are_skipped() {
        let (doc, each) = same_size(10, |_| String::new());
        let r = PageRequest { current: Some(1), ..req("", &[0, 1, 2], each * 100) };
        assert_eq!(pick_pages(&doc, &r).pages, [3, 4]);
    }

    #[test]
    fn budget_smaller_than_any_page_sends_nothing() {
        let (doc, _) = same_size(10, |i| if i == 3 { "anil".to_owned() } else { String::new() });
        let r = PageRequest { quote: Some("anil"), quote_page: Some(3), current: Some(5), ..req("page 2 anil", &[], 1) };
        let pick = pick_pages(&doc, &r);
        assert!(pick.pages.is_empty());
        assert_eq!(pick.searched, 0);
    }

    #[test]
    fn empty_document_is_fine() {
        let r = PageRequest { quote_page: Some(3), current: Some(usize::MAX), ..req("page 1 anil", &[], 1000) };
        let pick = pick_pages(&DocText::default(), &r);
        assert!(pick.pages.is_empty() && pick.hits.is_empty());
    }

    #[test]
    fn page_runs_join_neighbours() {
        assert_eq!(page_runs(&[0, 1, 2, 3, 29]), "1–4, 30");
        assert_eq!(page_runs(&[5]), "6");
        assert_eq!(page_runs(&[]), "");
    }

    #[test]
    fn where_lines_are_one_based() {
        assert_eq!(where_lines(&[("anil".into(), vec![274, 275])]), "\"anil\" appears on 2 pages: 275, 276.\n");
        assert_eq!(where_lines(&[("anil".into(), vec![0])]), "\"anil\" appears on 1 page: 1.\n");
    }
}
