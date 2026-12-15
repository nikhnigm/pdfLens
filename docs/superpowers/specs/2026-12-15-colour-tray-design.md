# Customisable colour tray — design

## Intent

The colour tray (the popup of round swatches with a "+" that opens from the highlight tool and
every other colour button) shows ten fixed colours. The user wants to choose that set once in
Settings and have every document open with it.

## Decisions (the user's)

- **Scope: everywhere.** One colour set for every picker that shows the tray: comment quick bar,
  Comment Properties, comment context menu, bookmarks, text colour, redaction, links, form fields.
- **Editing: add, remove, change, reorder**, plus **Reset to defaults**. At most 20 colours
  (four rows of five), at least 1.
- **"+" gains "Save to tray"** next to Apply: it applies the colour and adds it to the saved set
  for good. Apply alone stays a one-off and still goes to the session-only "Recent colours" row.

## Goals / non-goals

- Goal: the set survives restarts, is the same in every document and window, and a missing,
  corrupt or hostile settings file can never crash the app or leave an empty tray.
- Goal: reachable without the GUI (AGENTS.md §3).
- Non-goal: per-tool colour sets; naming colours; persisting the "Recent colours" row; changing
  the Comments panel's colour filter (it keeps naming built-in colours by name, others by hex).
- Anti-goal: a tray with zero colours, or a different layout for people who never touch Settings.

## Approaches considered

1. **App owns the set, published to egui context each frame (chosen).** `PdfCraftApp` holds the
   palette, persists it with the other settings, and puts it in egui's context data every frame;
   `swatch_grid` reads it from there and falls back to the built-in ten when absent. "Save to tray"
   leaves a request in context that the app takes at the end of the frame. None of the dozen
   `swatch_grid` callers change.
2. **Thread the palette through every `swatch_grid` call.** Explicit, but touches ~12 call sites
   across bookmarks, redaction, forms, links and dialogs, several of which have no `PdfCraftApp`
   at hand; "Save to tray" would need a return value plumbed back through each.
3. **Global static (`OnceLock<Mutex<…>>`).** Easy to reach, but shared across tests and windows,
   needs lock-poisoning handling, and is invisible state; the codebase already keeps the recent
   colours in egui context data, so approach 1 matches what is there.

## Design

- **Model** (`tools/comments/palette.rs`, new): `ColourPalette { colours: Vec<Rgb> }`.
  `Default` is today's `SWATCHES`. Every way in (`new`, `add`, `set`, `remove`, `move_left/right`,
  `from_json`, `parse` of hex lists) clamps components to 0–1, drops non-finite values, drops
  near-duplicates (the existing `same_colour`), caps at `MAX_COLOURS = 20` and never leaves the set
  empty (an empty result becomes the default set). Tooltip name: a colour matching a built-in one
  uses its translated name, any other its `#RRGGBB`.
- **Persistence** (`app/prefs.rs`): key `colour_tray`, an array of `[r, g, b]`. Written only when
  the set differs from the default (so the default can change in a later version for people who
  never customised it). Restore goes through `ColourPalette::from_json`; a missing key, wrong
  type, bad entries or an empty list give the default. An unreadable file already falls back to
  defaults as a whole.
- **Tray** (`swatch_grid`): draws the published set five per row; "+" stays at the end of the
  first row (after the fifth colour, or after the last if fewer). The picker shows Apply and
  **Save to tray**; Save to tray is disabled with a tooltip when the set is full, and for a colour
  already in the set it just applies it. `remember_custom_colour` skips colours already in the set
  instead of the fixed ten.
- **Settings** (Preferences, new card "Colour tray"): the set as swatches; clicking one selects
  it and shows a colour picker that changes it live, with Move left, Move right and Remove (disabled
  at one colour); "Add colour" (disabled at 20, tooltip says why) adds black-then-select; "Reset to
  defaults" restores the ten. Labels go through the Preferences search like other cards.
- **Headless**: `set_option("colour-tray", value)` (so `pdfcraft --colour-tray …`, the `shot`
  example and the control channel's `ui.set`), where value is `default` or a comma-separated list of
  1–20 `#RRGGBB` colours; anything else returns an error naming the allowed forms and changes
  nothing. `crates/automation` works on documents and has no app settings, so this UI option is
  the headless path, as for the hotbar preferences.
- **Parity**: a new `comment.colour-tray` entry, `shipped`, evidence pointing at the tests below,
  notes naming the `colour-tray` UI option and what is missing.
- **Translations**: new strings use `tl!`; catalogs live in craft-i18n (upstream), so they show in
  English until translated there. Not part of this change.

## Tests (written first)

- Palette model: clamp, non-finite dropped, de-dupe, cap at 20, never empty, move/remove bounds,
  hex parse accepts/rejects.
- Prefs: round-trip of a custom set; missing key, corrupt JSON, wrong types, 1000 entries, NaN,
  empty list all give a valid set and no panic; default set is not written.
- Tray: `swatch_grid` shows the published set (count and order); "Save to tray" adds to the set and
  is refused when full.
- `set_option("colour-tray", …)`: accepts a list and `default`, rejects malformed input unchanged.
- Settings card: add, change, move, remove, reset via the Preferences dialog (kittest).

## Left to the builder

Exact widget layout and spacing in the card; test file placement following existing patterns.
