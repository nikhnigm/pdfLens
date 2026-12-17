//! Defined words: a word or short phrase the reader looked up with Define, underlined wherever it
//! appears in the document. With saving on, the underlines are ordinary text-markup annotations
//! whose `/Subj` is [`SUBJECT_PREFIX`] plus the phrase and whose `/Contents` is the meaning, so
//! the document itself remembers them; otherwise the interface draws them on screen only.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pdfcraft_annot::{Markup, NewAnnotation, Shape, Style};
use pdfcraft_render::text::fold_case;
use pdfcraft_render::{Annotation, DocInfo, PageInfo, PageRenderer, PageText, RenderConfig, RenderRequest, RequestKind, TextGlyph};

use crate::Edit;

/// The start of a defined-word underline's `/Subj`; the phrase follows.
pub const SUBJECT_PREFIX: &str = "Defined word: ";
/// The most underline rectangles kept for one phrase; past it the list says the count is capped.
pub const MAX_OCCURRENCES: usize = 50_000;
/// The most words a defined phrase has (Define looks up at most three).
pub const MAX_WORDS: usize = 3;
/// The history's name for underlining a word.
pub const ADD_LABEL: &str = "Underline defined word";
/// The history's name for removing defined-word underlines.
pub const REMOVE_LABEL: &str = "Remove defined-word underlines";
/// The history's name for redrawing them in a new look.
pub const RESTYLE_LABEL: &str = "Restyle defined-word underlines";

/// `phrase` as defined words compare it: punctuation around it trimmed, case folded, whitespace
/// runs as one space. `None` for nothing, or for more than [`MAX_WORDS`] words.
pub fn normalize(phrase: &str) -> Option<String> {
    // Punctuation selected with the word ("(Foucault).") is not part of it; inside it stays.
    let phrase = phrase.trim_matches(|c: char| !c.is_alphanumeric());
    let words: Vec<&str> = phrase.split_whitespace().collect();
    if words.is_empty() || words.len() > MAX_WORDS {
        return None;
    }
    Some(fold_case(&words.join(" ")))
}

/// The phrase a defined-word underline's `/Subj` names, normalised; `None` for any other subject.
pub fn phrase_of(subject: &str) -> Option<String> {
    normalize(subject.strip_prefix(SUBJECT_PREFIX)?)
}

/// A defined-word underline found in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct Tagged {
    pub phrase: String,
    /// `/Contents`: the meaning, as the Define cache writes it.
    pub contents: String,
    pub page: usize,
    /// Position in the page's `/Annots`.
    pub index: usize,
    pub quads: Vec<[f32; 8]>,
}

/// The defined-word underlines among `annotations`.
pub fn tagged(annotations: &[Annotation]) -> Vec<Tagged> {
    annotations
        .iter()
        .filter(|a| matches!(a.subtype.as_str(), "Underline" | "Squiggly"))
        .filter_map(|a| {
            let phrase = phrase_of(a.subject.as_deref()?)?;
            Some(Tagged { phrase, contents: a.contents.clone().unwrap_or_default(), page: a.page, index: a.index, quads: a.quads.clone() })
        })
        .collect()
}

/// Glyph ranges of `phrase` on a page: whole words, any case. A footnote marker (a raised, smaller
/// digit) glued to the word does not make it part of a longer word: "system" is found in
/// "system\u{2076}", which a plain whole-word search rejects because the 6 has no space before it.
pub fn find_on_page(text: &PageText, phrase: &str) -> Vec<Range<usize>> {
    let strict = text.find_opts(phrase, false, true);
    let mut found = text.find_opts(phrase, false, false);
    found.retain(|r| strict.contains(r) || !runs_into_word(text, r));
    found
}

/// Whether the word that the match `range` sits in goes on past its start or its end, other than
/// into a footnote marker.
fn runs_into_word(text: &PageText, range: &Range<usize>) -> bool {
    let before = range.start.checked_sub(1).map(|neighbour| (neighbour, range.start));
    let after = range.end.checked_sub(1).map(|edge| (range.end, edge));
    [before, after].into_iter().flatten().any(|(neighbour, edge)| glued_word_glyph(text, neighbour, edge))
}

/// Whether glyph `neighbour`, next to the match's end glyph `edge`, is part of the same word: on
/// its line with no word break between them, a letter or digit, and not a footnote marker.
fn glued_word_glyph(text: &PageText, neighbour: usize, edge: usize) -> bool {
    let (Some(n), Some(e)) = (text.glyphs.get(neighbour), text.glyphs.get(edge)) else { return false };
    let same_line = text.line_of.get(neighbour).is_some_and(|l| text.line_of.get(edge) == Some(l));
    let broken = text.space_before.get(neighbour.max(edge)).copied().unwrap_or(true);
    same_line && !broken && n.text.chars().any(char::is_alphanumeric) && !is_footnote_marker(n, e)
}

/// Whether glyph `g` is a footnote marker beside `next_to`: digits only, drawn smaller (a raised
/// number) or as a superscript character.
fn is_footnote_marker(g: &TextGlyph, next_to: &TextGlyph) -> bool {
    let em = |g: &TextGlyph| {
        let [top, bottom] = [g.quad[0], g.quad[3]];
        (top[0] - bottom[0]).hypot(top[1] - bottom[1])
    };
    let digits = !g.text.is_empty() && g.text.chars().all(char::is_numeric);
    let superscript = g.text.chars().all(|c| matches!(c, '\u{b2}' | '\u{b3}' | '\u{b9}' | '\u{2070}'..='\u{2079}'));
    digits && (superscript || em(g) < em(next_to) * 0.8)
}

/// Where a phrase appears: per page, one view-space rectangle per line of each match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Occurrences {
    pub pages: BTreeMap<usize, Vec<[f32; 4]>>,
    /// More than [`MAX_OCCURRENCES`] rectangles: the rest were not kept.
    pub capped: bool,
}

impl Occurrences {
    /// Matches' rectangles in all.
    pub fn count(&self) -> usize {
        self.pages.values().map(Vec::len).sum()
    }

    /// Add `rects` for `page`, up to [`MAX_OCCURRENCES`] in all.
    pub fn add(&mut self, page: usize, rects: Vec<[f32; 4]>) {
        let room = MAX_OCCURRENCES.saturating_sub(self.count());
        if rects.len() > room {
            self.capped = true;
        }
        let kept: Vec<[f32; 4]> = rects.into_iter().take(room).collect();
        if !kept.is_empty() {
            self.pages.entry(page).or_default().extend(kept);
        }
    }
}

/// The rectangles of `phrase`'s matches in one page's text.
pub fn page_rects(text: &PageText, phrase: &str) -> Vec<[f32; 4]> {
    find_on_page(text, phrase).into_iter().flat_map(|r| text.line_rects(r)).collect()
}

/// Where `phrase` appears in `texts`, (page, text) in any order.
pub fn occurrences(texts: impl IntoIterator<Item = (usize, Arc<PageText>)>, phrase: &str) -> Occurrences {
    let mut occ = Occurrences::default();
    for (page, text) in texts {
        occ.add(page, page_rects(&text, phrase));
    }
    occ
}

/// Read every page of the document in `bytes` and report each phrase's rectangles on it:
/// `each_page(page, [(phrase index, rects)])`, for pages with any. Pages whose text can't be read
/// are skipped. Returns `false` when `cancel` stopped it.
pub fn scan(
    bytes: Arc<Vec<u8>>,
    password: Option<Arc<str>>,
    pages: usize,
    phrases: &[String],
    cancel: &AtomicBool,
    mut each_page: impl FnMut(usize, Vec<(usize, Vec<[f32; 4]>)>),
) -> bool {
    if phrases.is_empty() {
        return true;
    }
    let mut renderer = PageRenderer::new(bytes, RenderConfig { password, ..Default::default() });
    for page in 0..pages {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let out = renderer.render(RenderRequest { page, kind: RequestKind::Text, tile: None, scale: 1.0, tag: 0, preview: false });
        let Some(text) = out.text.filter(|_| out.error.is_none()) else { continue };
        let found: Vec<(usize, Vec<[f32; 4]>)> =
            phrases.iter().enumerate().map(|(i, p)| (i, page_rects(&text, p))).filter(|(_, rects)| !rects.is_empty()).collect();
        if !found.is_empty() {
            each_page(page, found);
        }
    }
    true
}

/// How defined-word underlines look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// RGB, 0–1.
    pub color: [f32; 3],
    /// A wavy line (a Squiggly annotation) rather than a straight one (Underline).
    pub wavy: bool,
    /// Line width in points.
    pub width: f32,
}

/// Underline every occurrence of `phrase` in `occ`, one annotation per page, as one undoable step
/// named [`ADD_LABEL`]. `contents` is the meaning. `None` when there is nothing to underline.
pub fn underline_edit(phrase: &str, contents: &str, look: Look, info: &DocInfo, occ: &Occurrences) -> Option<Edit> {
    let edits = underline_edits(phrase, contents, look, info, occ);
    (!edits.is_empty()).then(|| Edit::Batch { label: ADD_LABEL.into(), edits })
}

fn underline_edits(phrase: &str, contents: &str, look: Look, info: &DocInfo, occ: &Occurrences) -> Vec<Edit> {
    let kind = if look.wavy { Markup::Squiggly } else { Markup::Underline };
    let [r, g, b] = look.color.map(|c| f64::from(c.clamp(0.0, 1.0)));
    let width = if look.width.is_finite() { f64::from(look.width.clamp(0.25, 12.0)) } else { 1.0 };
    occ.pages
        .iter()
        .filter_map(|(&page, rects)| {
            let page_info = info.pages.get(page)?;
            let quads: Vec<[f64; 8]> = rects.iter().map(|r| page_info.view_rect_to_quad(*r)).collect();
            if quads.is_empty() {
                return None;
            }
            let shape = Shape::TextMarkup { kind, quads };
            let style = Style { color: [r, g, b], width, ..Style::default_for(&shape) };
            let annotation = NewAnnotation { page, shape, style, contents: contents.to_owned(), author: String::new() };
            Some(Edit::AddTaggedAnnotation { annotation, subject: format!("{SUBJECT_PREFIX}{phrase}") })
        })
        .collect()
}

/// Delete the defined-word underlines of `phrase` (every phrase's, for `None`), as one undoable
/// step named [`REMOVE_LABEL`]: on each page from the highest index down, so the indices still to
/// delete don't move. `None` when there are none.
pub fn removal_edit(annotations: &[Annotation], phrase: Option<&str>) -> Option<Edit> {
    let edits = removal_edits(annotations, phrase);
    (!edits.is_empty()).then(|| Edit::Batch { label: REMOVE_LABEL.into(), edits })
}

fn removal_edits(annotations: &[Annotation], phrase: Option<&str>) -> Vec<Edit> {
    let wanted = phrase.and_then(normalize);
    if phrase.is_some() && wanted.is_none() {
        return Vec::new();
    }
    let mut found: Vec<(usize, usize)> =
        tagged(annotations).into_iter().filter(|t| wanted.as_ref().is_none_or(|w| *w == t.phrase)).map(|t| (t.page, t.index)).collect();
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    found.dedup();
    found.into_iter().map(|(page, index)| Edit::DeleteAnnotation { page, index }).collect()
}

/// Redraw every defined-word underline in `look`, as one undoable step named [`RESTYLE_LABEL`]:
/// colour and width change in place. Only a change between straight and wavy replaces an
/// underline, by one of the other kind from its own quads, text, author and tag; one with replies
/// keeps its kind (deleting it would take them), and a locked one is left as it is. Nothing is
/// added where no underline was. `None` when there is nothing to restyle.
pub fn restyle_edit(annotations: &[Annotation], look: Look) -> Option<Edit> {
    let kind = if look.wavy { Markup::Squiggly } else { Markup::Underline };
    let color = look.color.map(|c| f64::from(c.clamp(0.0, 1.0)));
    let width = if look.width.is_finite() { f64::from(look.width.clamp(0.25, 12.0)) } else { 1.0 };
    let (mut styles, mut deletes, mut adds) = (Vec::new(), Vec::new(), Vec::new());
    for a in annotations {
        let Some(subject) = a.subject.as_deref().filter(|s| phrase_of(s).is_some()) else { continue };
        if !matches!(a.subtype.as_str(), "Underline" | "Squiggly") || a.locked {
            continue;
        }
        let replied = annotations.iter().any(|o| o.parent == Some((a.page, a.index)));
        if (a.subtype == "Squiggly") == look.wavy || replied {
            styles.push(Edit::StyleAnnotation { page: a.page, index: a.index, color: Some(color), opacity: None, width: Some(width), endings: None });
            continue;
        }
        let quads: Vec<[f64; 8]> = a.quads.iter().map(|q| q.map(f64::from)).collect();
        if quads.is_empty() {
            continue;
        }
        let shape = Shape::TextMarkup { kind, quads };
        let style = Style { color, width, ..Style::default_for(&shape) };
        let author = a.author.clone().unwrap_or_default();
        let annotation = NewAnnotation { page: a.page, shape, style, contents: a.contents.clone().unwrap_or_default(), author };
        deletes.push((a.page, a.index));
        adds.push(Edit::AddTaggedAnnotation { annotation, subject: subject.to_owned() });
    }
    // Styles first, while every index is as listed; then deletions from the highest index down,
    // so those still to delete don't move; additions go at the end of their pages.
    deletes.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut edits = styles;
    edits.extend(deletes.into_iter().map(|(page, index)| Edit::DeleteAnnotation { page, index }));
    edits.extend(adds);
    (!edits.is_empty()).then(|| Edit::Batch { label: RESTYLE_LABEL.into(), edits })
}

/// Whether a defined-word underline of `phrase` on `page` already covers the middle of `rect`
/// (view space), so the on-screen underline isn't drawn twice.
pub fn covered(tagged: &[Tagged], phrase: &str, page: usize, rect: [f32; 4], info: &PageInfo) -> bool {
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    tagged.iter().filter(|t| t.page == page && t.phrase == phrase).flat_map(|t| t.quads.iter()).any(|q| {
        let corners = [0, 2, 4, 6].map(|i| info.user_to_view(q[i], q[i + 1]));
        let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(c[0]), hi.max(c[0])));
        let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(c[1]), hi.max(c[1])));
        (x0..=x1).contains(&cx) && (y0..=y1).contains(&cy)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page whose text is `s`, one 10-point-wide glyph per character; `\n` starts a line.
    fn page_text(s: &str) -> PageText {
        let mut t = PageText::default();
        let (mut line, mut x, mut space) = (0u32, 0.0f32, false);
        for c in s.chars() {
            match c {
                '\n' => {
                    line += 1;
                    x = 0.0;
                    space = false;
                }
                ' ' => space = true,
                _ => {
                    let y = 20.0 * line as f32;
                    t.glyphs.push(TextGlyph {
                        text: c.to_string(),
                        rect: [x, y, x + 10.0, y + 12.0],
                        quad: [[x, y + 12.0], [x + 10.0, y + 12.0], [x + 10.0, y], [x, y]],
                        direction: [1.0, 0.0],
                    });
                    t.line_of.push(line);
                    t.space_before.push(std::mem::take(&mut space));
                    x += 10.0;
                }
            }
        }
        t
    }

    fn annotation(page: usize, index: usize, subject: &str) -> Annotation {
        Annotation {
            page,
            subtype: "Underline".into(),
            author: None,
            contents: Some("A French philosopher.".into()),
            subject: Some(subject.into()),
            modified: None,
            name: None,
            in_reply_to: None,
            parent: None,
            grouped: false,
            rect: [0.0; 4],
            color: None,
            index,
            state: None,
            quads: vec![[0.0, 100.0, 50.0, 100.0, 0.0, 88.0, 50.0, 88.0]],
            locked: false,
            intent: None,
            fill_sign: false,
            no_rotate: false,
            points: Vec::new(),
            text_box: None,
            popup: None,
        }
    }

    fn three_tagged() -> Vec<Annotation> {
        vec![
            annotation(0, 0, "Underline"),
            annotation(0, 1, "Defined word: Foucault"),
            annotation(0, 2, "Defined word: ephemeral"),
            annotation(0, 3, "Defined word: foucault"),
        ]
    }

    fn page_info() -> PageInfo {
        PageInfo { width: 200.0, height: 100.0, label: "1".into(), crop: [0.0, 0.0, 200.0, 100.0], rotation: 0 }
    }

    fn doc_info() -> DocInfo {
        DocInfo { pages: vec![page_info()], ..DocInfo::default() }
    }

    fn batch(edit: Option<Edit>) -> Vec<Edit> {
        match edit {
            Some(Edit::Batch { edits, .. }) => edits,
            other => panic!("expected a batch, got {other:?}"),
        }
    }

    #[test]
    fn normalize_folds_and_limits() {
        assert_eq!(normalize("  Foucault "), Some("foucault".into()));
        assert_eq!(normalize("care  of\nthe"), Some("care of the".into()));
        assert_eq!(normalize("a b c d"), None);
        assert_eq!(normalize(" "), None);
    }

    #[test]
    fn punctuation_around_the_selection_is_not_part_of_the_word() {
        assert_eq!(normalize("(Foucault)."), Some("foucault".into()));
        assert_eq!(normalize("\u{201c}ephemeral,\u{201d}"), Some("ephemeral".into()));
        assert_eq!(normalize("Foucault's"), Some("foucault's".into()), "an apostrophe inside stays");
        assert_eq!(normalize("care, of the"), Some("care, of the".into()), "inside a phrase stays");
        assert_eq!(normalize("--"), None);
    }

    #[test]
    fn subjects_round_trip() {
        assert_eq!(phrase_of("Defined word: Foucault"), Some("foucault".into()));
        assert_eq!(phrase_of("Underline"), None);
        assert_eq!(phrase_of("Defined word: "), None);
    }

    #[test]
    fn matches_across_lines_and_punctuation() {
        let t = page_text("Foucault's view (Foucault) and\nMichel Foucault");
        assert_eq!(find_on_page(&t, "foucault").len(), 3);
        assert_eq!(find_on_page(&t, "and michel").len(), 1);
        assert_eq!(page_rects(&t, "and michel").len(), 2, "one rectangle per line");
        assert!(find_on_page(&t, "foucaul").is_empty(), "whole words only");
    }

    /// Shrink glyph `i` to a superscript: smaller em box, raised to the top of the line.
    fn raise(t: &mut PageText, i: usize) {
        let Some(g) = t.glyphs.get_mut(i) else { panic!("no glyph {i}") };
        let [x0, y0, x1, _] = g.rect;
        g.rect = [x0, y0, x1, y0 + 6.0];
        g.quad = [[x0, y0 + 6.0], [x1, y0 + 6.0], [x1, y0], [x0, y0]];
    }

    #[test]
    fn a_footnote_marker_next_to_the_word_does_not_hide_it() {
        // "system6 of": the 6 is a raised, smaller glyph with no space before it.
        let mut t = page_text("the system6 of it");
        raise(&mut t, 9);
        assert_eq!(find_on_page(&t, "system").len(), 1, "footnote marker after the word");
        // "brutality,3,4and": a marker glued to the front of the next word.
        let mut t = page_text("see 3and more");
        raise(&mut t, 3);
        assert_eq!(find_on_page(&t, "and").len(), 1, "footnote marker before the word");
        // A marker the same size as the text is part of the word: "system6" is another word.
        let t = page_text("the system6 of it");
        assert!(find_on_page(&t, "system").is_empty());
        // Letters still bound the word, raised or not.
        let mut t = page_text("the systemx of it");
        raise(&mut t, 9);
        assert!(find_on_page(&t, "system").is_empty());
    }

    #[test]
    fn scan_skips_pages_without_text() {
        let occ = occurrences([(0, Arc::new(PageText::default()))], "foucault");
        assert!(occ.pages.is_empty() && !occ.capped);
    }

    #[test]
    fn occurrences_are_capped() {
        let mut occ = Occurrences::default();
        occ.add(0, vec![[0.0; 4]; MAX_OCCURRENCES - 1]);
        occ.add(1, vec![[0.0; 4]; 3]);
        assert_eq!(occ.count(), MAX_OCCURRENCES);
        assert!(occ.capped);
    }

    #[test]
    fn tagged_reads_only_defined_word_underlines() {
        let t = tagged(&three_tagged());
        assert_eq!(t.iter().map(|t| (t.phrase.as_str(), t.index)).collect::<Vec<_>>(), [("foucault", 1), ("ephemeral", 2), ("foucault", 3)]);
        assert_eq!(t[0].contents, "A French philosopher.");
    }

    #[test]
    fn removal_deletes_from_the_highest_index_down() {
        assert_eq!(
            batch(removal_edit(&three_tagged(), Some("FOUCAULT"))),
            vec![Edit::DeleteAnnotation { page: 0, index: 3 }, Edit::DeleteAnnotation { page: 0, index: 1 }]
        );
        assert_eq!(batch(removal_edit(&three_tagged(), None)).len(), 3, "not the plain underline");
        assert_eq!(removal_edit(&three_tagged(), Some("nowhere")), None);
    }

    #[test]
    fn an_occurrence_without_its_annotation_is_still_drawn() {
        let tagged = tagged(&three_tagged());
        let info = page_info();
        // The tagged quad spans user x 0–50, y 88–100: view y 0–12 on a 100-high page.
        assert!(covered(&tagged, "foucault", 0, [10.0, 2.0, 40.0, 10.0], &info));
        assert!(!covered(&tagged, "foucault", 0, [110.0, 2.0, 140.0, 10.0], &info));
        assert!(!covered(&tagged, "foucault", 1, [10.0, 2.0, 40.0, 10.0], &info), "another page");
    }

    #[test]
    fn wavy_underlines_are_squiggly_and_tagged() {
        let mut occ = Occurrences::default();
        occ.add(0, vec![[10.0, 2.0, 40.0, 10.0], [10.0, 22.0, 40.0, 30.0]]);
        let look = Look { color: [0.1, 0.4, 0.9], wavy: true, width: 2.0 };
        let edits = batch(underline_edit("foucault", "Say: *fu*\u{b7}koh\nA French philosopher.", look, &doc_info(), &occ));
        let [Edit::AddTaggedAnnotation { annotation, subject }] = edits.as_slice() else { panic!("{edits:?}") };
        assert_eq!(subject, "Defined word: foucault");
        assert_eq!(annotation.contents, "Say: *fu*\u{b7}koh\nA French philosopher.");
        assert!(matches!(&annotation.shape, Shape::TextMarkup { kind: Markup::Squiggly, quads } if quads.len() == 2));
        assert_eq!(annotation.style.width, 2.0);
        let solid = Look { wavy: false, ..look };
        let edits = batch(underline_edit("foucault", "", solid, &doc_info(), &occ));
        assert!(
            matches!(&edits[0], Edit::AddTaggedAnnotation { annotation, .. } if matches!(annotation.shape, Shape::TextMarkup { kind: Markup::Underline, .. }))
        );
        assert_eq!(underline_edit("foucault", "", look, &doc_info(), &Occurrences::default()), None);
    }

    #[test]
    fn a_new_colour_restyles_in_place_and_adds_nothing() {
        let look = Look { color: [0.1, 0.6, 0.4], wavy: false, width: 2.0 };
        let edits = batch(restyle_edit(&three_tagged(), look));
        assert_eq!(edits.len(), 3, "one per tagged underline: {edits:?}");
        for (e, index) in edits.iter().zip([1, 2, 3]) {
            let Edit::StyleAnnotation { page: 0, index: i, color: Some(c), width: Some(w), opacity: None, endings: None } = e else {
                panic!("{e:?}")
            };
            assert_eq!(*i, index);
            assert!((c[1] - 0.6).abs() < 1e-6 && (*w - 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn wavy_replaces_each_underline_from_its_own_quads_and_keeps_replies() {
        let mut all = three_tagged();
        all[1].author = Some("Ana".into());
        all[1].quads = vec![[1.0, 2.0, 3.0, 2.0, 1.0, 0.0, 3.0, 0.0]];
        // A reply to the "ephemeral" underline: that one keeps its kind and only changes colour.
        let mut reply = annotation(0, 4, "Re");
        reply.subtype = "Text".into();
        reply.parent = Some((0, 2));
        all.push(reply);
        all[3].locked = true;
        let look = Look { color: [0.1, 0.6, 0.4], wavy: true, width: 1.0 };
        let edits = batch(restyle_edit(&all, look));
        assert!(matches!(edits[0], Edit::StyleAnnotation { index: 2, .. }), "{edits:?}");
        assert!(matches!(edits[1], Edit::DeleteAnnotation { page: 0, index: 1 }), "{edits:?}");
        let Edit::AddTaggedAnnotation { annotation: added, subject } = &edits[2] else { panic!("{edits:?}") };
        assert_eq!(subject, "Defined word: Foucault");
        assert_eq!((added.contents.as_str(), added.author.as_str()), ("A French philosopher.", "Ana"));
        assert!(matches!(&added.shape, Shape::TextMarkup { kind: Markup::Squiggly, quads } if quads == &[[1.0, 2.0, 3.0, 2.0, 1.0, 0.0, 3.0, 0.0]]));
        assert_eq!(edits.len(), 3, "the locked one is left alone: {edits:?}");
        assert_eq!(restyle_edit(&[annotation(0, 0, "Underline")], look), None);
    }
}
