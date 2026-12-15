# Ask: send the pages each question needs

## Why

When a document is too large to send whole, Ask sends only the pages around the one on screen,
and only once, with the first question. Follow-ups send just the question. So:

- moving to page 275 and asking about something there gets "the document doesn't mention it";
- a quoted passage goes without its page, so the model sees the word but not where it stands;
- a question about something far from the screen ("who is Anil?" asked on page 3) can't be
  answered, because no page that mentions it was ever sent.

## Goal

Every question, the first and each follow-up, carries the pages it most likely needs that the
provider doesn't already have. This works the same for Claude, Codex and a custom command, runs
on the user's machine, and needs no download.

Non-goals: understanding meaning (embeddings, an AI search model); the model fetching pages
itself through tools (approach C, a later project); documents small enough to send whole, which
keep working exactly as today.

## Approaches

- A. Send the pages on screen and around the quote with each question. Fixes the screenshots;
  misses anything far from the screen.
- **B (chosen). A, plus a word search of the document for each question.** Finds the pages that
  mention what the question asks about, wherever they are.
- C. Read-only tools ("search", "read pages") the model calls itself. Most capable, but slower
  per question, and Ask runs providers with tools and MCP off on purpose. Later, if B misses too
  often.

## What each question sends (document too large to send whole)

Pages are picked in this order, skipping pages the provider already has, until the question's
page budget is used:

1. **Pages the question names**: "page 275", "p. 40", "pp. 40–45" (the same page references Ask
   already finds in answers).
2. **The quote's page**, ± 3 pages.
3. **The page on screen**, ± 3 pages.
4. **Search hits**: pages matching the words of the quote and the question, best first.

The first question also gets the instructions and the note, as today. A follow-up gets the new
pages, each still marked `<page n="…">`, then the question.

### A word on 100 pages

Search ranks pages; it doesn't send every hit.

- **Rarer words count more.** A word on 100 of 300 pages says little about which page matters; a
  word on 2 pages says a lot. Words on most pages ("the", "is", "who") count for almost nothing,
  in any language, without a stop-word list.
- **Pages where several of the words meet rank first.** "Anil" with "brother" beats "Anil" alone.
  Words from the quote count more than words from the question.
- **The first page a name appears on is always among the hits**, since that is where a book
  usually introduces it.
- **Only the best few go**, up to the question's page budget (about 12,000 tokens, roughly 10–20
  pages, and never past the provider's total limit for the conversation).
- **The model is told where else the word appears**: a line like
  `Anil appears on 100 pages: 3, 12, 40, 41, …` (every page number; numbers are cheap). The model
  can then say "also mentioned on pp. 212–214", and the user can ask "what does p. 212 say?",
  which sends that page by rule 1.

### Totals and notes

- Pages sent in a conversation add up, up to the provider's limit (150,000 tokens for Claude, 60%
  of the model's window for Codex). Past it, a question sends only its own named pages and quote
  page, and the note says older pages should be refreshed.
- The thread note changes from "Ask read pages 124–130" to the pages actually sent, e.g.
  "Ask read pages 124–130, 275–278 and 12 pages that mention your question's words."
- The notice card's size counts what the first question will send.

## Headless `ask` tool

Same picking, without a screen: pages the question names, then search hits, then the first pages
in order, up to the limit. `pages_read` lists what went, as today; `pages` still restricts the
document.

## Left to the builder

The exact budget numbers within the bounds above, the ranking formula (TF-IDF-style weighting
with a co-occurrence bonus fits), how words are split (letters and digits, lower-cased), and where
the picking code lives (pure functions in `pdfcraft-ai`, used by the app and the tool).
