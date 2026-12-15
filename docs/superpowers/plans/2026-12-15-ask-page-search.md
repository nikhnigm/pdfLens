# Ask Page Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When a document is too large to send whole, every Ask question (first and follow-ups) sends the pages it most likely needs that the provider doesn't have yet: pages it names, the quote's page, the page on screen, and word-search hits.

**Architecture:** Pure page picking in a new `pdfcraft_ai::page_search` module (no I/O). The app's `ask_document`/`outgoing` use it per question and keep `pages_read` cumulative per session; the headless `ask` tool uses the same picker.

**Tech Stack:** Rust, egui/kittest tests, the existing custom-command echo provider for end-to-end tests.

**Spec:** `docs/superpowers/specs/2026-12-15-ask-page-search-design.md`

## Global Constraints

- No `unwrap`/`expect`/`panic`/indexing by input-derived numbers in non-test code; checked/saturating arithmetic (AGENTS.md §4).
- Documents that fit under the limit behave exactly as today (whole document once, follow-ups send only the question).
- Per-question page budget: `QUESTION_BUDGET = 12_000` estimated tokens, never more than the provider's limit minus tokens already sent in the session.
- Pages either side of the screen page and the quote page: 3 (`NEARBY`).
- Terms: lower-cased runs of letters/digits, at least 2 characters, not all digits. A term on more than half the pages is ignored.
- Page numbers shown to the model and the user are 1-based; stored pages are 0-based.
- No CI changes; clippy `-D warnings`; `cargo fmt`.

## Review Focus

1. A word on most pages ("the", "who") must not pull in pages: it is ignored.
2. A word on 100 of 300 pages: only the best few within budget go; the where-line lists all 100.
3. Budget smaller than one page (small Codex window): nothing panics; named/quote pages that don't fit are skipped, not truncated.
4. Restored conversation (`pages_read` loaded from disk, session resumed): follow-ups don't resend those pages.
5. Retry and notice-cancel keep the quote's page (today they reset it to 0).

---

### Task 1: `pdfcraft_ai::page_search`

**Files:**
- Create: `crates/ai/src/page_search.rs`
- Modify: `crates/ai/src/lib.rs` (`pub mod page_search;`)

**Interfaces:**
- Produces:
  ```rust
  pub const QUESTION_BUDGET: usize = 12_000;
  pub const NEARBY: usize = 3;
  pub struct PageRequest<'a> {
      pub question: &'a str,
      pub quote: Option<&'a str>,
      pub quote_page: Option<usize>,
      pub current: Option<usize>,
      pub have: &'a [usize],
      pub budget: usize,
  }
  pub struct PagePick {
      pub pages: Vec<usize>,                 // new pages, sorted, 0-based
      pub searched: usize,                   // how many came from search hits
      pub hits: Vec<(String, Vec<usize>)>,   // each matched term and every page it is on
  }
  pub fn terms(text: &str) -> Vec<String>;
  pub fn named_pages(question: &str, page_count: usize) -> Vec<usize>;
  pub fn pick_pages(doc: &DocText, req: &PageRequest) -> PagePick;
  pub fn where_lines(hits: &[(String, Vec<usize>)]) -> String; // "\"anil\" appears on 3 pages: 275, 276, 290.\n"
  ```

Picking order, skipping `have` and pages already chosen, a page taken only when its tokens fit what is left of `budget`: named pages; quote page ± NEARBY (quote page first); current ± NEARBY (current first); search hits. Search: weight quote terms 2, question terms 1; `idf = ln((n + 1) / (df + 0.5))`; page score = (Σ weight·idf·(1 + ln tf)) × (distinct terms matched); hit order = first page of each matched term by idf descending, then pages by score descending (ties: lower page first). `named_pages` uses `ask::page_refs` and expands ranges ("pp. 40–42"), at most 20 pages per range.

- [ ] **Step 1: Write failing tests** in `page_search.rs` `#[cfg(test)]`:
  - `terms_lowercase_and_skip_short_and_numbers`: `terms("Who is Anil? p. 12 a")` == `["who","is","anil"]`.
  - `common_word_pulls_in_nothing`: 10 pages all saying "the who is", page 7 also "anil"; question "who is anil" with current None, budget large → `pages == [6]`, `hits` has only "anil".
  - `word_on_many_pages_sends_best_few`: 300 pages, "anil" on pages 100..200, page 150 also "brother"; question "anil brother"; budget fits 3 pages → `pages.len() <= 3`, contains 150 and 100 (first mention); `hits` "anil" lists 100 pages.
  - `named_pages_expand_ranges`: `named_pages("what do pp. 40–42 and page 7 say", 100) == [39, 40, 41, 6]`; out-of-range page ignored.
  - `named_then_quote_then_screen_order_under_budget`: budget for 2 pages, named page 50, quote page 20 → pages == [19, 49] (named and quote page first, screen pages left out).
  - `already_had_pages_are_skipped`: `have = [0,1,2]`, current 1 → pages are 3,4 only.
  - `budget_smaller_than_any_page_sends_nothing`: budget 1 → `pages` empty, no panic.
  - `where_lines_are_one_based`: `where_lines(&[("anil".into(), vec![274, 275])])` == `"\"anil\" appears on 2 pages: 275, 276.\n"`.
- [ ] **Step 2: Run** `cargo test -p pdfcraft-ai page_search` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement** the module per the interface.
- [ ] **Step 4: Run** `cargo test -p pdfcraft-ai page_search` — Expected: PASS. `cargo clippy --no-deps -p pdfcraft-ai --all-targets -- -D warnings` clean.

### Task 2: Messages that carry new pages

**Files:** Modify `crates/ai/src/ask.rs`.

**Interfaces:**
- Produces: `pub fn follow_up_with_pages(pages: &DocText, note: Option<&str>, question: &Turn) -> String` — `follow_up(question)` alone when `pages` is empty and no note; otherwise "More of the document:\n" + `document_block(pages)` + note line + "\nQuestion:\n" + `follow_up(question)`.

- [ ] **Step 1: Failing test** `follow_up_with_pages_puts_pages_before_question`: pages `[(275, "Anil was here")]`, note `"\"anil\" appears on 1 page: 276."` → message contains `<page n="276">`, the note, and `Question:\nwho is anil?` after the page block; with empty pages and no note it equals `follow_up(question)`.
- [ ] **Step 2–4:** run `cargo test -p pdfcraft-ai follow_up_with_pages` (FAIL, then implement, PASS).
- [ ] **Step 5: Commit** tasks 1–2: `feat(ai): pick the pages each Ask question needs`.

### Task 3: The app sends them per question

**Files:**
- Modify: `crates/ui-egui/src/ask/mod.rs` (`AskState`, `ask_send`, `ask_notice_cancel`, `ask_retry`, `ask_document`, `ask_dispatch`, `outgoing`, tests module)
- Test: `crates/ui-egui/tests/it/ask.rs`

**Interfaces:**
- Consumes: Task 1 and 2 functions.
- Produces: `AskState::quote_page: Option<usize>` (the last question's quote page; kept for retry/cancel); `pages_read` = every page the current session has (extended on follow-ups, replaced on a fresh first message).

Behaviour: when the whole document fits, unchanged. Otherwise, per question: request from the last user turn (question, quote), `quote_page`, view's current page, `have` = `pages_read` when the message is a follow-up (custom command: always empty, it keeps nothing), budget = `min(QUESTION_BUDGET, limit − tokens(have))`. Model note = where-lines (and on a first message the existing "too large" sentence). A follow-up sends `follow_up_with_pages(new, note, question)`; `fresh` = `first_message_with_history(have ∪ new, …)`. Thread note (only when new pages were sent): `"This document is too large to send whole. For this question Ask read pages {range}."`, plus `" {n} of them mention your question's words."` when `searched > 0`, inserted before the question as today (no longer deduplicated). The notice size counts the first send.

- [ ] **Step 1: Failing tests** (it/ask.rs; helper `many_pages(n, |i| text)` building an n-page fixture, echo provider, `set_ask_limit_for_tests(small)`):
  - `too_large_question_finds_a_far_page`: 40 pages, "Anil" only on page 30, screen on page 1, ask "Who is Anil?" → echoed prompt contains `<page n="30">` and `"anil" appears on 1 page: 30.`
  - `quote_sends_its_page`: quote "ephemeral" on page 25 (`ask_quote(0, "ephemeral", 24)`) → prompt contains `<page n="25">`.
  - `retry_keeps_the_quote_page`: as above, then `ask_retry` → second prompt still contains `<page n="25">`.
  - unit test in `mod.rs` tests: `follow_up_sends_only_new_pages`: restored state with `pages_read = [0..7]`, current page 20 → `outgoing` message contains `<page n="21">`, not `<page n="1">`, and `pages_read` after dispatch includes both sets (test through the function that computes the part; adapt `outgoing`'s signature to take `new` and `have` parts).
- [ ] **Step 2: Run** `cargo test -p pdfcraft-ui-egui --test it ask::` and `--lib ask` — Expected: new tests FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** both — Expected: all PASS; existing too-large tests updated only where the note wording changed.
- [ ] **Step 5: Commit** `feat(ask): each question sends the pages it needs`.

### Task 4: Headless `ask` tool

**Files:** Modify `crates/automation/src/ai.rs`, the `ask` description in `crates/automation/src/tools.rs`; test `crates/automation/tests/it/ask.rs`.

Behaviour: whole document under `ASK_LIMIT` unchanged. Otherwise `pick_pages` (current None, quote None, budget `ASK_LIMIT`), then the remaining pages in order while they fit; note = "too large" sentence + where-lines; `pages_read` as sent, `partial` true. Description: "partial is true when the document was too large (over about 150,000 tokens): then the pages the question names, the pages that best match its words, and its first pages were sent".

- [ ] **Step 1: Failing test** `ask_too_large_sends_pages_matching_the_question`: a fixture over `ASK_LIMIT` (320 pages of ~2,000 characters, no test-only limit switch), "Anil" only on page 300, question "Who is Anil?" → `pages_read` contains 300, `partial` true.
- [ ] **Step 2–4:** `cargo test -p pdfcraft-automation --test it ask` FAIL → implement → PASS.
- [ ] **Step 5: Commit** `feat(automation): ask sends the pages matching the question`.

### Task 5: Gates and live check

- [ ] `cargo fmt --check`; clippy `--no-deps -D warnings` for pdfcraft-ai, pdfcraft-ui-egui, pdfcraft-automation; `cargo xtask wasm`.
- [ ] Live: real Claude session on a long PDF: ask on page 1 about a name from a far page; follow-up after moving pages. Record results in the PR.
