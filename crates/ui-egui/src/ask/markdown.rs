//! The Markdown Ask answers are written in: a small, bounded subset drawn with egui. Paragraphs,
//! headings 1–3, flat bullet and numbered lists, fenced code, pipe tables, and bold, italic and
//! code spans. Page references ("p. 4", "pages 3–5") become links to the page.

use egui::{CornerRadius, RichText, Stroke, vec2};

use crate::theme::{self, Tokens};

/// At most this many blocks are parsed.
const MAX_BLOCKS: usize = 2_000;
/// Longer lines are cut, in characters.
const MAX_LINE: usize = 10_000;

/// A run of text in a line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Span {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
    /// A page reference: what the answer wrote, and the 0-based page.
    Page {
        label: String,
        page: usize,
    },
}

/// A block of the answer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    Para(Vec<Span>),
    Heading(u8, Vec<Span>),
    List { ordered: bool, items: Vec<Vec<Span>> },
    Code(String),
    Table(Vec<Vec<String>>),
}

fn cut(line: &str) -> &str {
    match line.char_indices().nth(MAX_LINE) {
        Some((i, _)) => line.get(..i).unwrap_or(line),
        None => line,
    }
}

/// A bullet or numbered list item's text, and whether it is numbered.
fn list_item(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    for b in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some((false, rest));
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = t.get(digits..)?;
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, r));
        }
    }
    None
}

fn table_row(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !t.starts_with('|') || t.len() < 2 {
        return None;
    }
    let inner = t.trim_start_matches('|').trim_end_matches('|');
    Some(inner.split('|').map(|c| c.trim().to_owned()).collect())
}

fn is_rule_row(cells: &[String]) -> bool {
    !cells.is_empty() && cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

/// The blocks of `md`; page references beyond `page_count` stay plain text.
pub(crate) fn parse(md: &str, page_count: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut list: Option<(bool, Vec<Vec<Span>>)> = None;
    let mut table: Vec<Vec<String>> = Vec::new();
    let mut code: Option<String> = None;
    let flush_para = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Para(spans(&para.join(" "), page_count)));
            para.clear();
        }
    };
    let flush_list = |list: &mut Option<(bool, Vec<Vec<Span>>)>, blocks: &mut Vec<Block>| {
        if let Some((ordered, items)) = list.take() {
            blocks.push(Block::List { ordered, items });
        }
    };
    let flush_table = |table: &mut Vec<Vec<String>>, blocks: &mut Vec<Block>| {
        if !table.is_empty() {
            blocks.push(Block::Table(std::mem::take(table)));
        }
    };
    for raw in md.lines() {
        if blocks.len() >= MAX_BLOCKS {
            break;
        }
        let line = cut(raw);
        if let Some(buf) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                blocks.push(Block::Code(std::mem::take(buf)));
                code = None;
            } else {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(line);
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            flush_para(&mut para, &mut blocks);
            flush_list(&mut list, &mut blocks);
            flush_table(&mut table, &mut blocks);
            code = Some(String::new());
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para, &mut blocks);
            flush_list(&mut list, &mut blocks);
            flush_table(&mut table, &mut blocks);
            continue;
        }
        if let Some(row) = table_row(trimmed) {
            flush_para(&mut para, &mut blocks);
            flush_list(&mut list, &mut blocks);
            if !is_rule_row(&row) {
                table.push(row);
            }
            continue;
        }
        flush_table(&mut table, &mut blocks);
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes)
            && let Some(rest) = trimmed.get(hashes..).and_then(|r| r.strip_prefix(' '))
        {
            flush_para(&mut para, &mut blocks);
            flush_list(&mut list, &mut blocks);
            blocks.push(Block::Heading(hashes.min(3) as u8, spans(rest, page_count)));
            continue;
        }
        if let Some((ordered, rest)) = list_item(line) {
            flush_para(&mut para, &mut blocks);
            match list.as_mut() {
                Some((o, items)) if *o == ordered => items.push(spans(rest, page_count)),
                _ => {
                    flush_list(&mut list, &mut blocks);
                    list = Some((ordered, vec![spans(rest, page_count)]));
                }
            }
            continue;
        }
        if list.is_some() && raw.starts_with("  ") {
            // A continuation line of the last item.
            if let Some((_, items)) = list.as_mut()
                && let Some(last) = items.last_mut()
            {
                last.push(Span::Text(" ".into()));
                last.extend(spans(trimmed, page_count));
            }
            continue;
        }
        flush_list(&mut list, &mut blocks);
        para.push(trimmed.trim_start_matches("> "));
    }
    if let Some(buf) = code {
        blocks.push(Block::Code(buf));
    }
    flush_para(&mut para, &mut blocks);
    flush_list(&mut list, &mut blocks);
    flush_table(&mut table, &mut blocks);
    blocks.truncate(MAX_BLOCKS);
    blocks
}

/// The spans of one line: emphasis and code first, then page references in the plain text.
pub(crate) fn spans(line: &str, page_count: usize) -> Vec<Span> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        let found = [("**", 0u8), ("__", 0), ("`", 2), ("*", 1), ("_", 1)].into_iter().find_map(|(m, kind)| {
            let after = rest.strip_prefix(m)?;
            // `_` only at a word start: snake_case stays as written.
            if m == "_" && plain.chars().last().is_some_and(char::is_alphanumeric) {
                return None;
            }
            let end = after.find(m)?;
            let inner = after.get(..end)?;
            if inner.is_empty() || inner.starts_with(' ') {
                return None;
            }
            Some((m.len(), end, kind, inner))
        });
        match found {
            Some((len, end, kind, inner)) => {
                push_plain(&mut out, &std::mem::take(&mut plain), page_count);
                out.push(match kind {
                    0 => Span::Bold(inner.to_owned()),
                    1 => Span::Italic(inner.to_owned()),
                    _ => Span::Code(inner.to_owned()),
                });
                rest = rest.get(len.saturating_mul(2).saturating_add(end)..).unwrap_or("");
            }
            None => {
                let Some(c) = rest.chars().next() else { break };
                plain.push(c);
                rest = rest.get(c.len_utf8()..).unwrap_or("");
            }
        }
    }
    push_plain(&mut out, &plain, page_count);
    out
}

fn push_plain(out: &mut Vec<Span>, text: &str, page_count: usize) {
    if text.is_empty() {
        return;
    }
    let mut at = 0;
    for (range, page) in pdfcraft_ai::ask::page_refs(text, page_count) {
        if let (Some(before), Some(label)) = (text.get(at..range.start), text.get(range.clone())) {
            if !before.is_empty() {
                out.push(Span::Text(before.to_owned()));
            }
            out.push(Span::Page { label: label.to_owned(), page });
            at = range.end;
        }
    }
    if let Some(after) = text.get(at..)
        && !after.is_empty()
    {
        out.push(Span::Text(after.to_owned()));
    }
}

/// Draws one line of spans; returns a page when its link was clicked.
fn draw_spans(ui: &mut egui::Ui, spans: &[Span], size: f32, strong: bool, t: &Tokens) -> Option<usize> {
    let mut go = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for s in spans {
            match s {
                Span::Text(x) => {
                    let text = RichText::new(x).font(if strong { theme::semibold(size) } else { theme::regular(size) }).color(t.text);
                    ui.label(text);
                }
                Span::Bold(x) => {
                    ui.label(RichText::new(x).font(theme::semibold(size)).color(t.text));
                }
                Span::Italic(x) => {
                    ui.label(RichText::new(x).font(theme::regular(size)).italics().color(t.text));
                }
                Span::Code(x) => {
                    ui.label(RichText::new(x).font(egui::FontId::monospace(size - 1.0)).color(t.text).background_color(t.field));
                }
                Span::Page { label, page } => {
                    let text = RichText::new(label).font(theme::medium(size - 1.0)).color(t.accent);
                    let r = ui.add(
                        egui::Button::new(text)
                            .fill(t.accent_soft)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(4))
                            .min_size(vec2(0.0, 0.0)),
                    );
                    let r = r.on_hover_text(crate::i18n::fmt("Go to page {n}", &[("n", &page.saturating_add(1).to_string())]));
                    if r.clicked() {
                        go = Some(*page);
                    }
                }
            }
        }
    });
    go
}

/// Draws `blocks`; returns a page to go to when a page link was clicked.
pub(crate) fn show(ui: &mut egui::Ui, blocks: &[Block], t: &Tokens) -> Option<usize> {
    let mut go = None;
    ui.spacing_mut().item_spacing.y = 6.0;
    for b in blocks {
        let clicked = match b {
            Block::Para(s) => draw_spans(ui, s, 13.5, false, t),
            Block::Heading(level, s) => draw_spans(
                ui,
                s,
                match level {
                    1 => 17.0,
                    2 => 15.5,
                    _ => 14.0,
                },
                true,
                t,
            ),
            Block::List { ordered, items } => {
                let mut go = None;
                for (n, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        let mark = if *ordered { format!("{}.", n.saturating_add(1)) } else { "•".to_owned() };
                        ui.add_sized(vec2(18.0, 18.0), egui::Label::new(RichText::new(mark).font(theme::regular(13.5)).color(t.text_muted)));
                        ui.vertical(|ui| {
                            if let Some(p) = draw_spans(ui, item, 13.5, false, t) {
                                go = Some(p);
                            }
                        });
                    });
                }
                go
            }
            Block::Code(code) => {
                egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(6)).inner_margin(8).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(code).font(egui::FontId::monospace(12.0)).color(t.text)).wrap());
                });
                None
            }
            Block::Table(rows) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0).min(12);
                egui::Grid::new(ui.next_auto_id()).striped(true).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                    for (r, row) in rows.iter().enumerate() {
                        for c in 0..cols {
                            let cell = row.get(c).map_or("", String::as_str);
                            let font = if r == 0 { theme::semibold(12.5) } else { theme::regular(12.5) };
                            ui.label(RichText::new(cell).font(font).color(t.text));
                        }
                        ui.end_row();
                    }
                });
                None
            }
        };
        if clicked.is_some() {
            go = clicked;
        }
    }
    go
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Span {
        Span::Text(s.into())
    }

    #[test]
    fn bold_italic_code_spans() {
        assert_eq!(
            spans("a **b** *c* `d` _e_ snake_case", 10),
            [
                text("a "),
                Span::Bold("b".into()),
                text(" "),
                Span::Italic("c".into()),
                text(" "),
                Span::Code("d".into()),
                text(" "),
                Span::Italic("e".into()),
                text(" snake_case")
            ]
        );
    }

    #[test]
    fn bullets_and_numbers() {
        let b = parse("- one\n- two\n\n1. first\n2) second", 10);
        assert_eq!(
            b,
            [
                Block::List { ordered: false, items: vec![vec![text("one")], vec![text("two")]] },
                Block::List { ordered: true, items: vec![vec![text("first")], vec![text("second")]] }
            ]
        );
    }

    #[test]
    fn headings_levels_1_to_3() {
        let b = parse("# A\n## B\n### C\n#### D", 10);
        assert_eq!(
            b,
            [
                Block::Heading(1, vec![text("A")]),
                Block::Heading(2, vec![text("B")]),
                Block::Heading(3, vec![text("C")]),
                Block::Heading(3, vec![text("D")])
            ]
        );
    }

    #[test]
    fn fenced_code_kept_verbatim() {
        assert_eq!(parse("```rust\nlet **x** = 1;\n  y\n```", 10), [Block::Code("let **x** = 1;\n  y".into())]);
    }

    #[test]
    fn pipe_table_rows() {
        let b = parse("| a | b |\n|---|:-:|\n| 1 | 2 |", 10);
        assert_eq!(b, [Block::Table(vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]])]);
    }

    #[test]
    fn page_ref_becomes_link_in_range_only() {
        assert_eq!(spans("See p. 2 and p. 99.", 5), [text("See "), Span::Page { label: "p. 2".into(), page: 1 }, text(" and p. 99.")]);
    }

    #[test]
    fn unclosed_markers_are_plain_text() {
        assert_eq!(spans("a **b and `c", 10), [text("a **b and `c")]);
    }

    #[test]
    fn huge_input_is_bounded() {
        let star = "*".repeat(1_000_000);
        let start = std::time::Instant::now();
        let b = parse(&star, 10);
        assert!(b.len() <= MAX_BLOCKS);
        let many = "x\n\n".repeat(10_000);
        assert_eq!(parse(&many, 10).len(), MAX_BLOCKS);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }
}
