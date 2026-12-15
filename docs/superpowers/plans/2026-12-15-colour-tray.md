# Customisable colour tray Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One saved colour set, edited in Settings, shown by every colour tray in the app.

**Architecture:** `PdfCraftApp.colour_tray: ColourPalette` is the truth and is persisted with the settings. `logic_unguarded` takes any "Save to tray" requests out of egui context data, then publishes the set into context data; `swatch_grid` reads it (default ten when absent). Settings edits the app field directly.

**Tech Stack:** Rust, egui 0.3x, egui_kittest, serde_json.

**Spec:** `docs/superpowers/specs/2026-12-15-colour-tray-design.md`

## Global Constraints

- No `unwrap`/`expect`/`panic!`/indexing by input-derived numbers outside tests; `unsafe` forbidden.
- `MAX_COLOURS = 20`, at least 1 colour; default set = current `SWATCHES` in its order.
- Components clamped to 0.0–1.0; non-finite dropped; near-duplicates (`same_colour`, 0.02) dropped.
- Settings key `colour_tray` (array of `[r,g,b]`), written only when the set differs from the default.
- UI option key `colour-tray`: `default` or 1–20 comma-separated `#RRGGBB`; errors change nothing.
- New user-facing strings via `tl!`. No CI changes. Gates: fmt, clippy `-D warnings` on `pdfcraft-ui-egui`, its tests, `cargo xtask layers`, `assets`, `wasm`.

## Review Focus

- Settings file with `colour_tray` of 10 000 entries or nested junk: capped at 20, no slow-down, no panic. (Task 2 test)
- Settings file with `colour_tray: []` or every entry invalid: tray shows the default ten, never empty. (Task 1 + 2 tests)
- "Save to tray" when the set is already 20: button disabled; a forced request is ignored. (Task 3 test)
- Removing down to one colour in Settings: Remove disabled; the model refuses too. (Task 1 + 4 tests)
- A colour saved via "+" that already exists in the set: applied, not duplicated. (Task 3 test)

---

### Task 1: Palette model

**Files:**
- Create: `crates/ui-egui/src/tools/comments/palette.rs` (mod declared in `tools/comments.rs`, re-exported `pub use palette::ColourPalette`)
- Test: `crates/ui-egui/src/tools/comments/palette.rs` (`#[cfg(test)] mod tests`)

**Interfaces — Produces:**
- `pub const MAX_COLOURS: usize = 20;`
- `#[derive(Clone, Debug, PartialEq)] pub struct ColourPalette { colours: Vec<Rgb> }` with `Default` = `SWATCHES` colours.
- `pub fn new(colours: impl IntoIterator<Item = Rgb>) -> Self` (sanitise, dedupe, cap; empty → default)
- `pub fn colours(&self) -> &[Rgb]`, `pub fn is_default(&self) -> bool`, `pub fn is_full(&self) -> bool`
- `pub fn add(&mut self, c: Rgb) -> bool` (false when full, non-finite or duplicate)
- `pub fn set(&mut self, i: usize, c: Rgb) -> bool` (false out of range / non-finite / would duplicate another)
- `pub fn remove(&mut self, i: usize) -> bool` (false at one colour or out of range)
- `pub fn move_left(&mut self, i: usize) -> bool`, `pub fn move_right(&mut self, i: usize) -> bool`
- `pub fn contains(&self, c: &Rgb) -> bool`
- `pub fn name(c: &Rgb) -> String` (translated built-in name if it matches a `SWATCHES` colour, else `#RRGGBB`)
- `pub fn parse(s: &str) -> Result<Self, String>` (`default` or comma list of `#RRGGBB`, 1–20; error text names both forms)
- `pub fn to_hex_list(&self) -> String`
- `pub fn to_json(&self) -> serde_json::Value`, `pub fn from_json(v: &serde_json::Value) -> Self` (reads at most the first 64 array entries)
- `pub fn publish(&self, ctx: &egui::Context)`, `pub fn published(ctx: &egui::Context) -> Self` (default when absent)
- `pub fn request_save(ctx: &egui::Context, c: Rgb)`, `pub fn take_saved(ctx: &egui::Context) -> Vec<Rgb>`

- [ ] Step 1: tests `new_sanitises_dedupes_caps_and_never_empties` (NaN entry dropped; `[1.7,-0.5,0.25]` → `[1.0,0.0,0.25]`; two near-equal → one; 30 distinct → 20; `[]` → default), `edits_respect_bounds` (remove at len 1 false; move_left(0)/move_right(last) false; set to an existing colour false; add when full false), `parse_accepts_hex_and_default_and_rejects_junk` (`"#FFF000, #00aaff"` → 2 colours; `"default"` → default; `""`, `"red"`, `"#FFF"`, 21 colours → Err), `json_round_trips_and_survives_junk` (round-trip; `{}`/`"x"`/`[[1,2]]`/10 000 entries → valid, ≤20).
- [ ] Step 2: run `cargo test -p pdfcraft-ui-egui --lib palette` — FAIL (module missing).
- [ ] Step 3: implement.
- [ ] Step 4: run again — PASS.
- [ ] Step 5: commit `feat(ui): a colour set the colour tray can be given`.

### Task 2: Persist and the UI option

**Files:** Modify `crates/ui-egui/src/lib.rs` (field `pub colour_tray: comments::ColourPalette` on `PdfCraftApp`, default), `src/app/prefs.rs` (persist outside the `json!` macro; restore in `restore_comment_prefs`), `src/app/control.rs` (`("colour-tray", _)` arm in `set_option`), `src/app.rs` (`logic_unguarded`: drain `take_saved` into `self.colour_tray.add`, then `publish`).
**Test:** `crates/ui-egui/tests/it/colour_tray.rs` (add `mod colour_tray;` to `tests/it/main.rs`).

- [ ] Step 1: tests `colour_tray_survives_a_restart_and_bad_settings` (set via `set_option("colour-tray", "#112233,#445566")`, `persist`→`restore` gives the same two; default set writes no `colour_tray` key; restore of `"{not json"`, `{"colour_tray": []}`, `{"colour_tray": "x"}`, 10 000 entries leaves a valid set ≤20 and non-empty), `colour_tray_option_rejects_junk_unchanged` (`set_option("colour-tray","red")` is Err and set unchanged; `"default"` restores ten).
- [ ] Step 2: run `cargo test -p pdfcraft-ui-egui --test it colour_tray` — FAIL.
- [ ] Step 3: implement.
- [ ] Step 4: PASS. Commit `feat(ui): the colour tray's set is saved and set with --colour-tray`.

### Task 3: Tray draws the set; "Save to tray"

**Files:** Modify `crates/ui-egui/src/tools/comments/menu.rs` (`swatch_grid` iterates `ColourPalette::published(ui.ctx()).colours()` with `ColourPalette::name` tooltips, "+" after `min(5, len)`-th; picker gains `Save to tray` button disabled with hover text when full; on click: `remember_custom_colour` is not called, `request_save`, return colour; `remember_custom_colour` checks the published set instead of `SWATCHES`).
**Test:** `crates/ui-egui/src/tools/comments/tests.rs`.

- [ ] Step 1: tests `the_tray_shows_the_published_set` (publish 3 colours; grid shows exactly 3 swatches by their hex labels and "Other colour…"), `save_to_tray_applies_and_requests_a_save` (open "+", click "Save to tray": one pick, `take_saved` has it), `save_to_tray_is_disabled_when_full` (publish 20; button disabled), and in `tests/it/colour_tray.rs` `a_colour_saved_from_the_tray_joins_the_set` (app frame drains the request; duplicate not added).
- [ ] Step 2–4: FAIL, implement, PASS. Commit `feat(ui): the colour tray shows the saved set and can save to it`.

### Task 4: Settings card

**Files:** Modify `crates/ui-egui/src/dialogs/preferences.rs` (card "Colour tray", icon `swatch-book`, after "Comment"; fn `card_colour_tray`). Selected index in egui temp data. Controls labelled: swatches by `ColourPalette::name`, "Add colour", "Move left", "Move right", "Remove", "Reset to defaults"; egui colour picker for the selected swatch.
**Test:** `crates/ui-egui/tests/it/colour_tray.rs`.

- [ ] Step 1: test `the_settings_card_adds_moves_removes_and_resets` (open preferences; click "Add colour" → 11; click "Move left" → new colour index 9; click "Remove" → 10; click "Reset to defaults" → default; with a 1-colour set "Remove" disabled; with 20 "Add colour" disabled).
- [ ] Step 2–4: FAIL, implement, PASS. Commit `feat(ui): Settings edits the colour tray`.

### Task 5: Parity, gates, PR

- [ ] Add `[[feature]] id = "comment.colour-tray"` to `parity/acrobat-features.toml`, `status = "shipped"`, evidence = the integration tests above, notes naming `colour-tray` and what is missing (translations of new strings; per-tool sets).
- [ ] Gates: `cargo fmt --check`; `cargo clippy -p pdfcraft-ui-egui --all-targets -- -D warnings`; `cargo test -p pdfcraft-ui-egui`; `cargo xtask layers`; `cargo xtask assets`; `cargo xtask wasm`; `cargo xtask parity`.
- [ ] Ask user to OK push; push `feat/colour-tray` to `origin`; open PR into `next` on nikhnigm/pdfLens.
