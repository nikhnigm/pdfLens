# Defined words: underline every occurrence of a defined word

Status: design, awaiting approval. Branch `feature/defined-words`, cut from `feature/pronounce`.

## Intent

When a reader defines a word with Define, every place that word appears in the document gets a
thin underline (blue by default). They can see at a glance which words they have already looked
up, and click one to re-read its meaning. They can change their mind later and take the underline
off a word everywhere at once. The underlines can travel with the file: saved into the PDF with
Ctrl+S, like the highlights and underlines a user adds by hand.

## Goals

- Define a word or phrase: every occurrence in the document is underlined.
- Clicking an underlined occurrence reopens its Define card from the saved answer (no new AI call).
- Remove one word's underlines everywhere, from its Define card or from a word list; remove all.
- A top-bar icon (right of the command search box, before Info) opens the "Defined words" list for
  the active document, with a count badge.
- Preferences ▸ AI: turn the feature off; choose the underline's colour, style and thickness;
  choose whether the underlines are saved in the PDF (default on).
- Headless parity: automation tools for the same actions, and a `parity/` entry.

## Non-goals

- A glossary across documents. Each document has its own defined words.
- Underlining partial words or inflections (`Foucault` does not mark `Foucaultian`; `run` does not
  mark `running`).
- Changing how Define itself asks or answers.

## Anti-goals (a failure even if it works)

- Freezing the app on a long document while occurrences are found.
- Damaging or silently rewriting a PDF the user did not save, or saving underlines into a file when
  the user turned saving off.
- Underlines that cannot all be removed again.

## Constraints

- House rules: no panics or `unsafe`; every feature has an automation tool with an end-to-end test
  and an honest `parity/` entry; icons are Lucide with `ATTRIBUTION.toml` entries; no CI changes.
- Page modules read pointer, keys and cursor only through `PagePointer`, `PageKeys` and
  `view.cursor.claim`, and act on presses only through the page router (`Hit`). Clicking an
  underlined word goes through that router.
- Fidelity: the PDF is the model. Saved underlines are ordinary annotations, added and removed only
  through undoable engine edits.
- Text is loaded lazily on render workers, and the UI keeps at most 24 pages of text
  (`MAX_CACHED_TEXT_PAGES`). Finding every occurrence must not rely on keeping all pages' text.

## The UI (approved mockup)

Approved by the user on 2026-12-06 (`.superpowers/brainstorm/…/defined-words-ui-v2.html`):

1. **Page.** Each occurrence of a defined word gets an underline in the chosen look. Clicking it
   opens that word's Define card, anchored to the clicked occurrence, from the stored meaning.
2. **Define card.** A new footer icon (Lucide `underline`), next to Copy. It is tinted with the
   accent colour while the word is underlined. Clicking it removes the word's underlines everywhere,
   and clicking again puts them back. Its tooltip, which is also its accessible name, gives the count:
   "Remove underline from all 3 "Foucault"" or "Underline every "Foucault"". The card's existing faint
   model label in the header stays.
3. **Top bar.** A new icon (Lucide `book-a`) right of the search box, before Info, with a small
   accent badge for the number of defined words (hidden at 0). It opens a popover titled
   "Defined words N". Each row shows the word, underlined, and "12 on 7 pages" (or "1 on page 3").
   Hovering a row shows ✕ to remove that word. Clicking a row jumps to its next occurrence. The
   footer says "Saved in the PDF on Ctrl+S" or "Shown in PdfLens only", and has a **Remove all**
   pill (one undo step; no confirmation). The empty state reads: "No words underlined yet. Select
   a word and choose Define — it and every other place it appears get underlined."
4. **Preferences ▸ AI**, under "Pronunciation voice":
   - Underline defined words: a switch, on by default. Hint: "Every place a defined word appears".
   - Underline look: five swatches (blue `#1B63E0` default, green, orange, purple, yellow) plus Custom…;
     style Solid / Wavy (no Dashed: a PDF underline can't be dashed, and what is shown must match the
     file; user decision, 2026-12-06); thickness Thin / Medium; a live sample word.
   - Save underlines in the PDF: a switch, on by default. Hint: "Written as Underline annotations on
     Ctrl+S".

## Approaches considered

The user chose behaviour **3**: underlines show on screen at once; they are written into the file
only when the user saves, and only while "Save underlines in the PDF" is on.

How to build that:

- **A. Write the annotations at save time.** Draw underlines on screen only; just before Ctrl+S
  writes the file, add the missing Underline annotations. The document never looks unsaved because
  of Define, but every save path (Save, Save As, close-and-save, automation `doc_save`) needs a
  hook, saving waits for a whole-document scan, and Undo can't take back the added annotations
  separately.
- **B. Add the annotations when the word is defined (chosen).** With saving on, defining a word adds
  Underline annotations for every occurrence as one undoable edit, as the Underline tool does.
  The document shows as unsaved, and Ctrl+S saves them like any other markup. With saving off,
  nothing is added to the document and the underlines are drawn on screen only.
  It reuses the existing edit, undo and save paths with no save hook, and it matches the user's
  "like we do for highlights" exactly. The cost is that Define now marks the document unsaved,
  and Ctrl+Z after a Define removes the underlines.
- **C. Overlay only, plus an explicit "Write underlines into PDF" command.** This is simplest, but
  it is not what the user asked for: they asked for Ctrl+S.

Approach B is the builder's call (the user handed over the how). Flag to the user: Define makes
the document "unsaved" while saving is on.

## Design (approach B)

### Model

- **Defined words of a document**: an ordered list of phrases (one to three words, as Define
  allows), compared after case folding and whitespace normalisation. Where it comes from:
  - **Saving on.** The document's own tagged annotations are the record: every annotation whose
    `/Subj` is `Defined word: <phrase>`. Its `/Contents` holds the word's meaning, written the way
    the Define cache stores it (`Say: *fu*·koh` on the first line when there is a respelling, then
    the meaning), so other readers show the meaning on the underline. This survives reopening the
    file on any machine, because it is in the file. (User decision, 2026-12-06.)
  - **Saving off.** A per-document list in app prefs, keyed by the file path like `last_views`,
    capped at 100 documents, oldest dropped, each word stored with its meaning and respelling. This
    is the builder's call: there is no document fingerprint store, and path keying is the existing
    precedent.
  - The list shown is the union of both, so turning saving on or off never loses words.
- **Occurrence index**: for each defined phrase, per page, the glyph-range quads of its whole-word,
  case-insensitive matches (`PageText::find_opts(needle, false, true)`). It is built by a background
  scan of every page on a worker thread, which extracts page text itself and keeps only the quads,
  not the `PageText`. The scan runs again when the document changes (page edits) or a phrase is
  added. Partial results paint as they arrive, page by page.

### Defining a word

1. Define succeeds and the answer is shown (as today). Only then is the phrase added (if the feature
   is on and the phrase isn't already defined).
2. The scan finds every occurrence.
3. Saving on: one `Edit::Batch` labelled "Underline defined word" adds one Underline annotation per
   page that has occurrences (quads of all that page's matches), with `/Subj (Defined word: <phrase>)`,
   `/Contents` the meaning (see Model), and colour and thickness from prefs. Solid is `Underline`;
   Wavy is `Squiggly`. Saving off: nothing is added; the overlay paints.
4. A lookup that fails or is cancelled underlines nothing.

### Painting

- Saved underlines are ordinary annotations, so the existing annotation renderer draws them.
- The overlay draws only phrases that have no tagged annotations on that page, so nothing is drawn
  twice. It paints on the page layer after content, like `paint_text_marks`, in the chosen look.
- With "Underline defined words" off, the overlay doesn't paint and nothing new is added. Already
  saved annotations stay in the file and still render. They are the user's data; removing them is
  the list's job.

### Clicking an underline

The page router reports a hit on a defined-word occurrence, whether it comes from the overlay or a
tagged annotation, and it wins over plain text selection only on a click without drag. A click opens
the Define card for that phrase from its stored meaning (no AI call), anchored to that
occurrence. A tagged annotation clicked with the annotation tools active behaves as annotations do
today.

### Removing

- Card icon or list ✕: remove the phrase from the list. Saving on: one `Edit::Batch` deletes that
  phrase's tagged annotations, within a page from the highest index down. That is one undo step, and
  the document becomes unsaved.
- **Remove all** removes everything in one edit.
- Clicking the card icon again puts the underlines back, as in "Defining a word" step 3, using the
  cached answer.

### Settings changes

- Changing the colour, style or thickness updates the tagged annotations in every open document as
  one edit per document (they become unsaved). Closed files keep their old look until they are
  reopened and edited. This is the builder's call: rewriting closed files is out of scope.
- Turning saving off: existing tagged annotations stay; the user removes them through the list if
  they want them gone. Turning it on adds annotations for words that only had the overlay.

### Engine change

`NewAnnotation` gains `subject: Option<String>`, used instead of the shape's default `/Subj`. The
`/Contents` already exists. This is the narrowest change that lets us tag and find our annotations.

### Automation (headless)

- `defined_words {doc}` returns `{words: [{text, occurrences, pages}], saving}`.
- `defined_word_add {doc, text}` underlines a phrase without asking the AI (the definition is
  separate).
- `defined_word_remove {doc, text}` / `{doc, all:true}`.
- `ai_define` stays document-free.
- End-to-end tests: add then save then reopen then list; remove; wavy becomes Squiggly; no panic on
  a document without text.

### Parity

A `misc.defined_words` entry, status shipped, citing the tests.

### Settled after the builder check (builder's calls)

- **Occurrences that change after defining.** The scan runs again after any document change. New
  occurrences get the on-screen underline; nothing adds or removes annotations on its own. The
  overlay skips an occurrence only when a tagged annotation of that phrase already covers its quads,
  rather than skipping the whole page.
- **Automation and the save setting.** The tools have no app prefs. `defined_word_add` takes
  `save: bool` (default `true`). Headless, the list is the document's tagged annotations only; an
  on-screen-only list exists only in the app.
- **Undo with saving off.** Remove and Remove all show a notice with an **Undo** action, since the
  document's undo stack does not cover the app's own list. With saving on, Ctrl+Z works as for any
  edit.
- **Documents that can't take annotations** (changes forbidden, read-only). Define falls back to
  on-screen underlines, and the list footer says "Shown in PdfLens only — this file can't be
  changed".
- **Unsaved and renamed files.** Words for a document with no path are kept in memory for the
  session. Save As carries them to the new path.

## Left to the builder

- How the scan is scheduled (one worker per document, cancelled on close), and how to cap memory on
  huge documents (for example at most 50,000 occurrences per phrase, then stop and say so in the
  list).
- The exact hit-test tolerance under the text line.
- The badge's look within the mockup's intent.
- Where the per-document list lives in `persist/`.
- Undo labels.

## Calls made without the user (check these)

1. Approach B: with saving on, Define marks the document unsaved, and Ctrl+Z undoes the underlines.
2. Saved underlines are tagged `/Subj (Defined word: <phrase>)` with the meaning in `/Contents`. Other
   readers' comment lists show them as underline comments with that text, and so does PdfLens's
   Comments panel.
3. "Underline defined words" off hides the overlay and stops new underlines, but leaves saved
   annotations in the file.
4. Wavy is saved as a Squiggly annotation (user chose to drop Dashed).
5. Look changes rewrite underlines only in open documents.
6. Per-document lists (saving off) are keyed by path and capped at 100 documents.
