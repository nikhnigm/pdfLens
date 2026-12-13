# Defined Words Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** After Define, every occurrence of the defined word in the document is underlined.
Underlines are saved as tagged PDF annotations when saving is on, and drawn on screen otherwise.
A top-bar list, a card toggle and Preferences control them.

**Architecture:** The pure logic lives in a new engine module, `pdfcraft_engine::defined_words`:
- phrase normalisation;
- the subject tag;
- whole-word matching on `PageText`;
- a whole-document scan;
- building edits to add and remove underlines.

That module is shared by the automation tools and the UI. The UI keeps per-view state: the words,
their meanings, and an occurrence index filled by a scan thread. It draws the on-screen underline,
routes clicks through the page router as a new `Owner::DefinedWord`, and adds the list popover and
the Preferences rows. One new engine edit, `Edit::AddTaggedAnnotation`, writes the `/Subj` tag.

**Tech Stack:** Rust, egui 0.37 fork, egui_kittest, pdfcraft_engine / annot / render.

**Spec:** `docs/superpowers/specs/2026-12-06-defined-words-design.md`

## Global Constraints

- No `unwrap`/`expect`/`panic!`/`unsafe` outside tests. Every input-derived number is checked.
- Subject tag: exactly `Defined word: <phrase>`, as `SUBJECT_PREFIX = "Defined word: "`.
- `/Contents` = `pdfcraft_ai::Answer::to_cached()` of the word's answer (`Say: *fu*·koh\n<meaning>`, or the meaning alone).
- Matching is whole-word and case-insensitive: `PageText::find_opts(needle, false, true)`.
- A phrase is 1 to 3 words, compared after `fold_case` and collapsing whitespace.
- Solid is `Markup::Underline` and Wavy is `Markup::Squiggly`. There is no Dashed.
- Default colour is `#1B63E0`. The swatches are `#1B63E0`, `#1E9E6A`, `#D9480F`, `#9C36B5` and `#E8B10C`, plus Custom.
- Thickness: Thin = 1.0 pt, Medium = 2.0 pt.
- Prefs defaults: underline on, save in PDF on.
- The scan caps at `MAX_OCCURRENCES = 50_000` per phrase and reports `capped`.
- Per-document lists (saving off) are keyed by path, capped at `MAX_DOCUMENTS = 100`, with the oldest dropped.
- Copy, verbatim:
  - "Defined words"
  - "Remove all"
  - "Saved in the PDF on Ctrl+S"
  - "Shown in PdfLens only"
  - "Shown in PdfLens only — this file can't be changed"
  - "No words underlined yet. Select a word and choose Define — it and every other place it appears get underlined."
  - "Underline defined words"
  - "Every place a defined word appears"
  - "Underline look"
  - "Save underlines in the PDF"
  - "Written as Underline annotations on Ctrl+S"
  - `Remove underline from all {n} "{word}"`
  - `Underline every "{word}"`
  - "{n} on {pages} pages"
  - "1 on page {page}"
  - "{n} on page {page}"
- Icons: Lucide `book-a` and `underline` from lucide-static 1.49.0, each with an `ATTRIBUTION.toml` entry. Run `cargo xtask assets --write`.
- Page modules use `PagePointer`, `PageKeys`, `view.cursor.claim` and the router only.
- Gates per task: `cargo fmt --check`; `cargo clippy -p <crate> --all-targets --no-deps -- -D warnings`; the tests of each touched crate.
- No CI changes. Commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Words at the edges.** A phrase whose occurrence spans a line break, or a phrase inside
   punctuation (`"Foucault's"`, `(Foucault)`), is still underlined. Test in Task 2:
   `matches_across_lines_and_punctuation`.
2. **Documents with no text** (scans, empty pages, extraction failures). Defining or scanning
   underlines nothing, and nothing panics. Test in Task 2: `scan_skips_pages_without_text`.
3. **Read-only or change-forbidden files** with saving on. Define falls back to on-screen
   underlines, with the footer copy. Test in Task 6: `a_locked_file_shows_underlines_on_screen_only`.
4. **Undo after Define with saving on.** One Ctrl+Z removes all of that word's annotations, and the
   word leaves the list. Test in Task 5: `undo_takes_back_the_underlines`.
5. **Hand-edited tagged annotations.** If a user deletes one tagged underline, the rest still list,
   and the overlay draws the missing occurrence. Test in Task 2:
   `an_occurrence_without_its_annotation_is_still_drawn`.

---

### Task 1: Tagged annotations in the engine

**Files:**
- Modify: `crates/engine/src/edit.rs`. Add the variant next to `AddAnnotation` (line 158).
- Modify: `crates/engine/src/edit/run.rs`. Add it to the permission arm at line 51 and the apply arm at line 613.
- Modify: `crates/engine/src/edit/labels.rs:224`, `crates/engine/src/history.rs:60`.
- Modify: `crates/render/src/inspect/model.rs:338`, `crates/render/src/inspect/annotations.rs:308`, `crates/annot/src/info.rs:15`, `crates/engine/src/comments.rs`. Add `subject: Option<String>` and fill it from `/Subj`. Update the struct literals in `render/src/inspect/tests.rs` and `ui-egui/src/tools/comments/tests.rs`.
- Test: `crates/engine/src/tests.rs`.

**Interfaces:**
- Produces:
  - `Edit::AddTaggedAnnotation { annotation: NewAnnotation, subject: String }`. It adds the annotation, then overwrites `/Subj` with `subject` on the returned index. The label, permissions and history scope are the same as `AddAnnotation`.
  - `pdfcraft_render::Annotation.subject: Option<String>` and `pdfcraft_annot::Summary.subject: Option<String>`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn a_tagged_annotation_keeps_its_subject() {
    let (mut session, id) = one_page_with_text(); // existing helper or a 1-page fixture
    let quads = vec![[72.0, 700.0, 120.0, 700.0, 72.0, 690.0, 120.0, 690.0]];
    let annotation = NewAnnotation { page: 0, shape: Shape::TextMarkup { kind: Markup::Underline, quads }, style: Style::default(), contents: "A French philosopher.".into(), author: String::new() };
    session.apply(id, Edit::AddTaggedAnnotation { annotation, subject: "Defined word: foucault".into() }).unwrap();
    let a = &session.get(id).unwrap().info.annotations[0];
    assert_eq!(a.subject.as_deref(), Some("Defined word: foucault"));
    assert_eq!(a.contents.as_deref(), Some("A French philosopher."));
    assert!(session.undo(id).is_ok());
    assert!(session.get(id).unwrap().info.annotations.is_empty());
}
```

- [ ] **Step 2: Run it to make sure it fails**

Run: `cargo test -p pdfcraft-engine a_tagged_annotation_keeps_its_subject`. Expected: a compile error (no variant `AddTaggedAnnotation`).

- [ ] **Step 3: Implement the variant and the `subject` fields** as described under Files.

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `cargo test -p pdfcraft-engine -p pdfcraft-annot -p pdfcraft-render`. Expected: all pass.

- [ ] **Step 5: Commit**: `feat(engine): tagged annotations and annotation subjects`.

---

### Task 2: `defined_words` engine module

**Files:**
- Create: `crates/engine/src/defined_words.rs`, with `pub mod defined_words;` in `crates/engine/src/lib.rs`.
- Test: `#[cfg(test)] mod tests` in that file.

**Interfaces:**
- Consumes: `Edit::AddTaggedAnnotation`, `Annotation.subject` (Task 1).
- Produces:
  - `pub const SUBJECT_PREFIX: &str = "Defined word: ";`
  - `pub const MAX_OCCURRENCES: usize = 50_000;`
  - `pub fn normalize(phrase: &str) -> Option<String>`. It folds case, collapses whitespace, and returns `None` when the phrase is empty or longer than 3 words.
  - `pub fn phrase_of(subject: &str) -> Option<String>`. It returns the normalised phrase of a tagged subject.
  - `pub struct Tagged { pub phrase: String, pub contents: String, pub page: usize, pub index: usize, pub quads: Vec<[f32; 8]> }`
  - `pub fn tagged(annotations: &[pdfcraft_render::Annotation]) -> Vec<Tagged>`
  - `pub fn find_on_page(text: &PageText, phrase: &str) -> Vec<std::ops::Range<usize>>`
  - `pub struct Occurrences { pub pages: std::collections::BTreeMap<usize, Vec<[f32; 4]>>, pub capped: bool }`. The values are view-space line rects, one per line of each match.
  - `pub fn occurrences(texts: impl IntoIterator<Item = (usize, Arc<PageText>)>, phrase: &str) -> Occurrences`
  - `pub fn scan(bytes: Arc<Vec<u8>>, password: Option<Arc<str>>, pages: usize, phrases: &[String], cancel: &AtomicBool, each_page: impl FnMut(usize, Vec<(usize, Vec<[f32; 4]>)>)) -> bool`. It extracts each page's text with `PageRenderer` (as `automation::pages::extract_parallel` does, on the calling thread). It calls `each_page(page, [(phrase_index, rects)])`, and returns `false` when cancelled.
  - `#[derive(Clone, Copy, Debug, PartialEq)] pub struct Look { pub color: [f32; 3], pub wavy: bool, pub width: f32 }`
  - `pub fn underline_edit(phrase: &str, contents: &str, look: Look, info: &DocInfo, occ: &Occurrences) -> Option<Edit>`. It returns one `Edit::Batch` labelled "Underline defined word", with one `AddTaggedAnnotation` per page. The quads come from `PageInfo::view_rect_to_quad`. It returns `None` when there are no occurrences.
  - `pub fn removal_edit(annotations: &[pdfcraft_render::Annotation], phrase: Option<&str>) -> Option<Edit>`. `None` as the phrase removes all. It returns one `Edit::Batch` labelled "Remove defined-word underlines", deleting from the highest index down on each page.
  - `pub fn covered(tagged: &[Tagged], phrase: &str, page: usize, rect: [f32; 4], info: &PageInfo) -> bool`. It is true when a tagged quad of that phrase covers the rect's centre.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn normalize_folds_and_limits() {
    assert_eq!(normalize("  Foucault "), Some("foucault".into()));
    assert_eq!(normalize("care  of\nthe"), Some("care of the".into()));
    assert_eq!(normalize("a b c d"), None);
    assert_eq!(normalize(" "), None);
}
#[test] fn subjects_round_trip() {
    assert_eq!(phrase_of("Defined word: Foucault"), Some("foucault".into()));
    assert_eq!(phrase_of("Underline"), None);
}
#[test] fn matches_across_lines_and_punctuation() {
    // PageText built from "Foucault's view (Foucault) and\nMichel Foucault" with a line break between "and" and "Michel"
    let t = page_text("Foucault's view (Foucault) and\nMichel Foucault");
    assert_eq!(find_on_page(&t, "foucault").len(), 3);
    assert_eq!(find_on_page(&t, "and michel").len(), 1);
    assert!(find_on_page(&t, "foucaul").is_empty(), "whole words only");
}
#[test] fn scan_skips_pages_without_text() {
    let occ = occurrences([(0, Arc::new(PageText::default()))], "foucault");
    assert!(occ.pages.is_empty() && !occ.capped);
}
#[test] fn removal_deletes_from_the_highest_index_down() {
    // annotations on page 0 at indices 1 and 3 tagged foucault, index 2 tagged other
    let edit = removal_edit(&three_tagged(), Some("foucault")).unwrap();
    let Edit::Batch { edits, .. } = edit else { panic!() };
    assert_eq!(edits, vec![Edit::DeleteAnnotation { page: 0, index: 3 }, Edit::DeleteAnnotation { page: 0, index: 1 }]);
    assert_eq!(removal_edit(&three_tagged(), None).map(|e| batch_len(&e)), Some(3));
}
#[test] fn an_occurrence_without_its_annotation_is_still_drawn() {
    // two occurrences, one covered by a tagged quad
    assert!(covered(&tagged_one(), "foucault", 0, covered_rect(), &page_info()));
    assert!(!covered(&tagged_one(), "foucault", 0, other_rect(), &page_info()));
}
#[test] fn wavy_underlines_are_squiggly() {
    let e = underline_edit("foucault", "Say: *fu*·koh\nA French philosopher.", Look { color: [0.1, 0.4, 0.9], wavy: true, width: 1.0 }, &doc_info(), &one_occurrence()).unwrap();
    // first inner edit is AddTaggedAnnotation with Markup::Squiggly, subject "Defined word: foucault"
}
```

Test helpers (`page_text`, `three_tagged`, `tagged_one`, `doc_info`, …) build synthetic values in the test module. `PageText` has public fields (`render/src/text.rs:107`).

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p pdfcraft-engine defined_words`. Expected: a compile error (no module).

- [ ] **Step 3: Implement the module** with the signatures above.

`scan` stops a phrase's collection once it reaches `MAX_OCCURRENCES` rects (the cap applies to rects) and sets `capped`. It reports per page through `each_page` so the UI can paint as results arrive.

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `cargo test -p pdfcraft-engine defined_words`. Expected: PASS.

- [ ] **Step 5: Commit**: `feat(engine): find and tag defined words`.

---

### Task 3: Automation tools

**Files:**
- Create: `crates/automation/src/defined_words.rs`.
- Modify: `crates/automation/src/lib.rs`, `dispatch.rs` and `tools.rs` (beside `comment_*`).
- Test: `crates/automation/tests/it/defined_words.rs`, registered in `tests/it/main.rs`.

**Interfaces:**
- Consumes: everything in Task 2.
- Produces:
  - `defined_words {doc}`, read-only. Returns `{"words":[{"text","occurrences","pages","meaning"}],"capped":bool}`. The words come from the tagged annotations, and the occurrences from a scan.
  - `defined_word_add {doc, text, meaning?, save?=true, color?="#1B63E0", style?="solid"|"wavy", width?="thin"|"medium"}`. With `save:true` it applies `underline_edit`. With `save:false` it returns the count without changing the document. Errors (`InvalidArgs`):
    - text that isn't 1 to 3 words: "text must be one to three words";
    - no occurrences: "\"{text}\" does not appear in the document".
  - `defined_word_remove {doc, text?|all:true}`. It applies `removal_edit`. If the phrase isn't defined: "\"{text}\" is not a defined word".

- [ ] **Step 1: Write the failing end-to-end tests**

```rust
#[test] fn defined_words_survive_save_and_reopen() {
    // open fixture with "Foucault" on 2 pages; defined_word_add {text:"Foucault", meaning:"A French philosopher."}
    // doc_save to temp; doc_open it; defined_words -> words[0] == {text:"foucault", occurrences:3, pages:2, meaning:"A French philosopher."}
}
#[test] fn removing_a_word_removes_every_underline() { /* add, remove {text}, defined_words -> [] ; comment_list has no "Defined word: " subjects */ }
#[test] fn wavy_is_saved_as_squiggly() { /* add style:"wavy"; comment_list types all "squiggly" */ }
#[test] fn a_word_not_in_the_document_is_refused() { /* err InvalidArgs contains "does not appear" */ }
#[test] fn a_scanned_page_defines_nothing() { /* image-only fixture: add -> InvalidArgs "does not appear"; no panic */ }
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p pdfcraft-automation --test it defined_words`. Expected: unknown tool.

- [ ] **Step 3: Implement the tools.** They follow the `comment_add` / `comment_list` patterns, with the `tools.rs` descriptions taken from the interface lines above.

- [ ] **Step 4: Run the tests and make sure they pass**: the same command. Expected: PASS.

- [ ] **Step 5: Commit**: `feat(automation): defined_words tools`.

---

### Task 4: Preferences model and per-document store

**Files:**
- Modify: `crates/ui-egui/src/ai_define.rs`. Add `AiPrefs.underline: UnderlinePrefs` and include it in `to_json`/`from_json` under the key `"underline"`.
- Create: `crates/ui-egui/src/persist/defined_words.rs`. It holds the per-path lists, like `last_view.rs`.
- Modify: `crates/ui-egui/src/app/prefs.rs` (persist and restore under the key `"defined_words"`).

**Interfaces:**
- Produces:
  - `#[derive(Clone, Debug, PartialEq)] pub struct UnderlinePrefs { pub on: bool, pub color: [u8; 3], pub wavy: bool, pub medium: bool, pub save: bool }`. Its `Default` is `{on: true, color: [0x1B,0x63,0xE0], wavy: false, medium: false, save: true}`.
  - `UnderlinePrefs::look(&self) -> pdfcraft_engine::defined_words::Look`.
  - `pub(crate) struct WordEntry { pub phrase: String, pub answer: String }`. `answer` is `to_cached()` text.
  - `pub(crate) struct SavedLists`, with:
    - `get(&self, path: &Path) -> &[WordEntry]`;
    - `set(&mut self, path: &Path, words: Vec<WordEntry>)`, which moves that path to most recent and drops the oldest past `MAX_DOCUMENTS`;
    - `rename(&mut self, from: &Path, to: &Path)`;
    - `to_json`/`from_json`.

- [ ] **Step 1: Write the failing tests** (unit tests in each file)

```rust
#[test] fn underline_prefs_default_and_round_trip() {
    let p = AiPrefs::default();
    assert_eq!(p.underline, UnderlinePrefs { on: true, color: [0x1B, 0x63, 0xE0], wavy: false, medium: false, save: true });
    let mut q = p.clone(); q.underline.wavy = true; q.underline.save = false;
    assert_eq!(AiPrefs::from_json(&q.to_json()), q);
    assert_eq!(AiPrefs::from_json(&json!({"underline": {"color": "nope"}})).underline.color, [0x1B, 0x63, 0xE0]);
}
#[test] fn saved_lists_cap_and_rename() {
    let mut s = SavedLists::default();
    for i in 0..101 { s.set(Path::new(&format!("{i}.pdf")), vec![entry("x")]); }
    assert!(s.get(Path::new("0.pdf")).is_empty(), "oldest dropped");
    s.rename(Path::new("100.pdf"), Path::new("new.pdf"));
    assert_eq!(s.get(Path::new("new.pdf")).len(), 1);
}
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p pdfcraft-ui-egui --lib underline_prefs saved_lists`. Expected: compile errors.

- [ ] **Step 3: Implement.** Save As calls `SavedLists::rename` where the view's path changes (in `crates/ui-egui/src/editing/save.rs`).

- [ ] **Step 4: Run the tests and make sure they pass**: the same command. Expected: PASS.

- [ ] **Step 5: Commit**: `feat(define): underline preferences and per-document word lists`.

---

### Task 5: Underlines on the page, and Define adds them

**Files:**
- Create: `crates/ui-egui/src/defined_words.rs`. It holds the per-view state, the scan thread, the add and remove actions, and the painting.
- Modify:
  - `crates/ui-egui/src/lib.rs`: add `mod defined_words;`.
  - The `DocView` struct: add the field `pub(crate) defined: defined_words::ViewWords`.
  - `crates/ui-egui/src/ai_define.rs`: when the answer arrives with `cached` or fresh, call `app.define_succeeded(index, &word, &answer)`.
  - `crates/ui-egui/src/canvas/page_input.rs`:
    - in `text_layer`, call `crate::defined_words::paint(ui, view, info, i, xf, &app_look)` after `paint_text_marks`;
    - add a hit next to `text_link_hit`.
  - `crates/ui-egui/src/canvas/page_router.rs`: add `Owner::DefinedWord { word: usize, page: usize, rect: usize }`.
- Test: `crates/ui-egui/tests/it/defined_words.rs`, registered in `tests/it/main.rs`.

**Interfaces:**
- Consumes: Tasks 2 and 4.
- Produces:
  - `pub(crate) struct ViewWords { pub words: Vec<WordEntry>, pub occ: Vec<Occurrences>, pub tagged: Vec<Tagged>, scan: Option<ScanJob>, pub readonly: bool }`.
  - On `PdfCraftApp`:
    - `define_succeeded(&mut self, view: usize, phrase: &str, answer: &pdfcraft_ai::Answer)`;
    - `underline_word(&mut self, view: usize, phrase: &str)`, which puts the underlines back;
    - `remove_defined(&mut self, view: usize, phrase: Option<&str>)`, where `None` removes all;
    - `defined_words(&self, view: usize) -> Vec<(String, usize, usize)>`, which returns (phrase, occurrences, pages);
    - `is_defined(&self, view: usize, phrase: &str) -> bool`.
  - A click on an occurrence opens the Define card for that phrase, from the stored answer, anchored to the occurrence's rect: `DefineState::Answer`, with the respelling parsed by `parse_answer`, and no job.
  - When a document opens, its words are the union of `tagged(&info.annotations)` (answer = `/Contents`) and `SavedLists::get(path)`. This is re-read after `document_changed`, so undo and redo keep the list right. Changes to on-screen-only words are written back to `SavedLists` when the view has a path.
  - The scan restarts on `document_changed` and when a phrase is added. It runs on a thread named `pdfcraft-defined-words`. Its results come over an mpsc channel and are drained each frame. Dropping the job cancels it.
  - Saving on, and the document permits annotations (`command_enabled` for comment edits): when the scan for the new phrase completes, apply `underline_edit` through `apply_edit`. Otherwise keep the overlay and set `readonly` when the document refuses changes.

- [ ] **Step 1: Write the failing tests** (kittest, with a fake provider that answers through `cmd /C type` / `cat` as in `crates/ai/tests/run.rs`, and a fixture with "Foucault" on 2 pages)

```rust
#[test] fn defining_underlines_every_occurrence() {
    // select "Foucault", Define, wait for the answer; wait_until app.defined_words(0) == [("foucault", 3, 2)]
    // saving on: comment list has 2 annotations with subject "Defined word: foucault"; doc is dirty
}
#[test] fn with_saving_off_the_document_is_untouched() { /* prefs.underline.save=false; Define; words listed; no annotations; not dirty */ }
#[test] fn undo_takes_back_the_underlines() { /* saving on; Define; ctrl+z; annotations gone and defined_words(0) empty */ }
#[test] fn clicking_an_underline_reopens_its_card() { /* close card; click centre of an occurrence rect on page 2; card shows "Foucault", meaning, no provider call (fake provider counts calls == 1) */ }
#[test] fn underline_off_draws_and_adds_nothing() { /* prefs.underline.on=false; Define; defined_words(0) empty */ }
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test -p pdfcraft-ui-egui --test it defined_words`. Expected: compile errors.

- [ ] **Step 3: Implement** the state, the scan, painting and routing.

Painting draws each occurrence's rect with `painter.line_segment` at `rect.bottom() + 1.0`, in the look's colour and width. Wavy draws a zigzag of 2 px amplitude and a 4 px period along the same line. Skip rects that are `covered` by tagged annotations.

The hit is `Hit { declines_drag: true, ..Hit::new(Owner::DefinedWord{..}, Layer::Link, CursorIcon::PointingHand) }`. It applies only with `QuickTool::Select`, so a drag still selects text. It is handled where `TextLink` clicks are handled (`page_input.rs:1065`).

- [ ] **Step 4: Run the tests and make sure they pass**, together with `cargo test -p pdfcraft-ui-egui --test it define::`. Expected: PASS.

- [ ] **Step 5: Commit**: `feat(define): underline every occurrence of a defined word`.

---

### Task 6: The card toggle, the top-bar list and the Undo notice

**Files:**
- Add icons: `assets/icons/underline.svg` and `assets/icons/book-a.svg` (lucide-static 1.49.0), their `ATTRIBUTION.toml` entries, and their `icon_data.rs` lines. Run `cargo xtask assets --write`.
- Modify: `crates/ui-egui/src/ai_define.rs`, the footer at about lines 613-623. Add a `quiet_button` with id `id.with("underline")` after Copy. It is tinted `t.accent_text` on `t.accent_soft` while the word is defined.
- Modify: `crates/ui-egui/src/chrome.rs:640-661`. Add the button after Info, before `add_space(8.0)`, and set `MODE_BAR_RIGHT = 4.0 * 32.0 + 4.0 * 4.0 + 8.0`. The popover is drawn in `crates/ui-egui/src/defined_words.rs::list_popover`, with `egui::Popup` anchored to the button, as in `comments_panel.rs:705`.
- Modify: `crates/ui-egui/src/app.rs` / `widgets.rs::toast`. Add an optional action, `notify_with_undo(&mut self, msg: String, undo: UndoList)`, which draws an "Undo" text button in the toast. It is used only for removals while saving is off.
- Test: `crates/ui-egui/tests/it/defined_words.rs`.

**Interfaces:**
- Consumes: the `PdfCraftApp` methods from Task 5.
- Produces:
  - The accessible names used by the tests:
    - the top-bar button is "Defined words";
    - each row's word button is named by its phrase;
    - each row's remove button is `Remove "{word}"`;
    - "Remove all";
    - the card toggle uses the Global Constraints copy.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_card_toggle_removes_and_restores() { /* Define; click `Remove underline from all 3 "Foucault"`; defined_words empty; label now `Underline every "Foucault"`; click; back to 3 */ }
#[test] fn the_list_shows_words_and_removes_them() { /* two words defined; click "Defined words"; rows "foucault" "3 on 2 pages", "ephemeral" "1 on page 1"; click `Remove "foucault"`; one row left; "Remove all"; empty-state copy shown */ }
#[test] fn the_list_footer_says_where_underlines_live() { /* save on: "Saved in the PDF on Ctrl+S"; save off: "Shown in PdfLens only" */ }
#[test] fn a_locked_file_shows_underlines_on_screen_only() { /* fixture with /P forbidding annotation changes; Define; words listed, no annotations; footer "Shown in PdfLens only — this file can't be changed" */ }
#[test] fn removing_with_saving_off_can_be_undone_from_the_notice() { /* save off; Remove all; toast "Undo" click; words back */ }
#[test] fn a_row_jumps_to_the_next_occurrence() { /* click row twice; current page goes 1 then 2 */ }
```

- [ ] **Step 2: Run them to make sure they fail**: `cargo test -p pdfcraft-ui-egui --test it defined_words`.
- [ ] **Step 3: Implement** to match the approved mockup (`.superpowers/brainstorm/1438-1796549159/content/defined-words-ui-v2.html`).
  - Badge: an accent circle with a 16 px minimum, white `semibold(10)` text, at the button's top-right. It is hidden at 0.
  - Popover: 340 px wide.
  - Rows: hovering a row shows its ✕.
  - Counts: faint `regular(12)`.
- [ ] **Step 4: Run the tests and make sure they pass.** Check by eye with opt-in renders in light and dark (`PDFCRAFT_DEFINE_SHOTS`, as in Pronounce).
- [ ] **Step 5: Commit**: `feat(define): defined-words list and card toggle`.

---

### Task 7: Preferences rows, look changes, parity

**Files:**
- Modify: `crates/ui-egui/src/dialogs/preferences.rs`. In `card_ai`, after `ai_voice_rows`, add `ai_underline_rows`.
- Modify: `parity/acrobat-features.toml`. Add `misc.defined_words`, with status `shipped`, milestone `none`, tier P3, and evidence from the Task 3, 5 and 6 tests.
- Modify: `GLOSSARY.md`. Add "Defined word" and "Defined-word underline".
- Test: `crates/ui-egui/tests/it/define.rs` (the prefs tests sit beside `ai_preferences_offer_the_pronunciation_voice`).

**Interfaces:**
- Consumes: `UnderlinePrefs`, and `app.apply_edit`.
- Produces:
  - Row labels: "Underline defined words" (a switch); "Underline look" (5 swatches named by colour, "Custom…", a "Style" combo with Solid and Wavy, a "Thickness" combo with Thin and Medium, and a sample word); "Save underlines in the PDF" (a switch).
  - A look change rewrites each open document's tagged annotations, as one `Edit::Batch` labelled "Restyle defined-word underlines" made of `removal_edit` plus `underline_edit` for each word.
  - Turning saving on adds annotations for words that only had the overlay.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn ai_preferences_offer_the_underline_settings() { /* open AI prefs; switches "Underline defined words" on, "Save underlines in the PDF" on; "Style" value "Solid"; "Thickness" value "Thin" */ }
#[test] fn changing_the_look_restyles_saved_underlines() { /* Define (saving on); set Style Wavy; annotations now squiggly, still subject-tagged; one undo step restores underline */ }
```

- [ ] **Step 2: Run them to make sure they fail**: `cargo test -p pdfcraft-ui-egui --test it define::ai_preferences_offer_the_underline_settings define::changing_the_look`.
- [ ] **Step 3: Implement.** The Custom… swatch uses `egui::color_picker::color_edit_button_srgb`. Combos are `labelled_by` their row label (the accessibility check).
- [ ] **Step 4: Run the tests, `cargo xtask parity` and `cargo xtask assets`.** Expected: PASS.
- [ ] **Step 5: Commit**: `feat(define): underline preferences; parity`.
