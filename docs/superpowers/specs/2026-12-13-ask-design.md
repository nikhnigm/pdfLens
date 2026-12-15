# Ask — design

Date: 2026-12-13. Owner: nikhnigm. Status: awaiting approval. Target: the `next` branch (the next PdfLens version), not `main`, with no release until the version's other features are done.

Terms follow `GLOSSARY.md` (Ask, Ask panel, Ask conversation). The decision to keep provider sessions is recorded in `docs/adr/0002-ask-provider-sessions.md`.

## Intent

The user wants to talk with the open document: ask what it says, get summaries, have hard passages explained, find where something is mentioned, and compare parts. Today PdfLens can only Define one word at a time. Ask brings the same bring-your-own-model approach (Claude CLI, Codex CLI or a custom command; PdfLens has no model of its own) to whole-document conversation, in a panel on the right.

## Goals

- Every use case above, answered from the document's own text, with page references when the model judges them useful. A reference is a link that jumps to the page.
- The document is sent once per provider session, not on every question.
- Choose provider, model and reasoning level per conversation, in a picker modelled on T3 Code's.
- A conversation comes back when its document is reopened, until the user clears it.
- Honest about cost and privacy: before the first send, show how large the send is and where copies go.

## Non-goals (v1)

- Changing the document (highlighting, comments, edits). Ask is read-only.
- A list of past conversations per document. There is one conversation per document, and Clear deletes it.
- Sending page images. Scanned documents need OCR first.
- Model-written follow-up suggestions. The grey suggestion text is fixed text; model-written suggestions are a later Preferences switch.
- Ctrl+number model shortcuts and a "Full access" control.

## Anti-goals

- Sending document text anywhere without the user knowing the provider and the size, or silently resending after the document changes.
- Shipping provider brand logos, or any icon other than Lucide.
- Saving conversations inside the PDF. Shared files must not carry private Q&A.
- A hang, crash or lost work when a provider misbehaves: a missing CLI, a protocol change, a time-out, huge output, or a killed process.

## Constraints

- House rules in `AGENTS.md`:
  - no panics or `unsafe` outside tests;
  - page modules act only through PagePointer, PageKeys, the router and cursor claims;
  - every feature has an automation tool with an end-to-end test, plus a `parity/acrobat-features.toml` entry;
  - Lucide icons only;
  - no CI changes;
  - no agent attribution in PRs.
- Layering: `crates/ai` (L4) holds the provider protocols and session runner, and never depends on egui. The UI lives in `crates/ui-egui`.
- wasm: the session runner is `cfg(not(target_arch = "wasm32"))`, the same as `run`. The wasm build shows the AI-off state.
- Translations: new UI strings go through the existing i18n path. English is the source, and craft-i18n gets the keys later.
- Branch from `origin/next`, and open the PR into `next`.

## Approaches considered

1. **Run once per turn, as Define does.** Each question resends the document and history. It works everywhere, but it's slow and costly on long documents. It is kept only as the Custom-command path and as the fallback.
2. **One-shot resume** (`claude -p --resume`, `codex exec resume`). The document is sent once, but each turn starts a new process, the model can't change live, and the stream is less controllable.
3. **Long-running provider sessions with a handoff when the provider changes (chosen; ADR 0002).** This matches T3 Code:
   - The Claude CLI runs in stream-json mode, and Codex runs as `codex app-server` over JSON-RPC.
   - A model change within a provider happens live in the session.
   - A provider change, or a session that can't be resumed, starts a new session with the document plus earlier messages quoted word for word under a size cap.

The user chose 3, asking for T3 Code's approach.

## Behaviour

### Opening Ask

- The top-bar icon (Lucide `message-circle-question-mark`) sits right of the Defined words icon. Ctrl+Shift+A toggles the panel, so check that the shortcut doesn't conflict with anything.
- Ask is one more `RightPanel`. It replaces the other right panels while open, can be resized, and works with the existing panel toggle.
- **Ask in chat** is added to the selection's right-click menu, and a new icon on the Define card's footer. Both open the panel with the selection as a quote chip above the input. The chip shows the page and has ✕ to remove it.

### Input

- Grey suggestion text that Tab turns into real text:
  - "Summarise this document" in an empty conversation;
  - "Explain this passage" while a quote is attached;
  - otherwise "Ask a follow-up…" as a plain placeholder, which Tab doesn't fill.
- Enter sends and Shift+Enter adds a new line.
- Starter chips in the empty state: Summarise, Key points, Find…, Explain this page.

### What the model sees

- The document's text on every page, through the engine's text extraction, with page markers so the model can cite "p. N".
- Over a size limit (the builder sets it per provider and model; default about 150k tokens, estimated from characters), Ask sends the pages on screen plus the selection instead. A note in the thread names the pages read.
- A document with no text shows "This document has no text yet" and a Run OCR button.

### Notice before sending

- Before the first send of a document in each app session, an inline card appears above the input:
  - "Send this document to <Provider>?"
  - "About N tokens (~P pages) goes to <Provider> once, for this conversation."
  - For Claude and Codex, it adds that the provider keeps its own copy in its history.
- Buttons: Cancel and Send. Preferences ▸ AI has a switch, "Show a notice before sending a document", on by default.

### Answers

- Markdown is rendered: bold, italic, lists, headings, tables and code. Page references ("p. N", "pages N–M") become links that jump to the page.
- Text streams in as it arrives, and the send button becomes Stop while an answer runs.
- Copy is on every answer, and Retry on the last.
- Answers come back in the language of the question. The prompt says to answer from the document, say when it doesn't contain the answer, and cite pages when that helps.
- Switching tabs doesn't stop an answer. It lands in its own document's conversation.
- Errors show inline in the thread, in the user's terms, with a Retry: CLI not found, not signed in, timed out, or the provider failed (with the end of its message).

### Model picker

- It opens from the model button below the input, which reads "Provider · Model · Reasoning".
- **Left:** Favourites, then Claude, Codex and Custom. Claude and Codex use letter tiles with their names; Custom uses Lucide `terminal`.
- **Middle:** search, the model list with ★ favourites, and "Show more".
- **Right:** Reasoning, for models that support it, with the provider's levels and its default.
- **Footer:** provider hints, such as an update being needed, and a "Preferences ▸ AI" link.
- **Model lists:**
  - Claude comes from `claude_models()`.
  - Codex comes from its models cache, through `codex_models()`.
  - Custom has no list: it is the command set in Preferences.
- Changing model within a provider applies live. Changing provider starts a handoff session and adds a line in the thread: "Switched to <Provider · Model>. It got the document and your earlier messages."
- The picker sets Ask only; Define keeps its own model. The last model and reasoning level are remembered per provider, and favourites are saved in settings.

### Conversations

- One Ask conversation per document is saved in PdfLens app data, beside the AI cache. Each record holds:
  - the messages;
  - the provider, model and reasoning level;
  - the provider's session or thread id;
  - a fingerprint of the text that was sent;
  - the page ranges read.
- **Matching a reopened document:** by the PDF's trailer `/ID` first, then by file path. A document with neither is matched by path only.
- **On reopen:** the saved conversation shows, and the next question resumes the provider session. If resuming fails, a new session starts with the document plus a handoff.
- **Document changed:** when the document's current text no longer matches the fingerprint (an edit, or OCR), a banner reads "Document changed since Ask read it. Refresh context". Refresh starts a handoff session with the new text. Nothing is resent automatically.
- **Clear** (the trash icon in the header) asks first, then deletes the saved conversation. The dialog says the provider's own history copy isn't touched.
- Preferences ▸ AI has "Delete all Ask conversations", with the count. Nothing is deleted automatically.
- **AI off:** the icon still shows, and the panel says "Ask needs an AI provider" with an Open Preferences button.

### Provider sessions (ADR 0002)

- **Claude:**
  - The `claude` CLI runs with `--input-format stream-json --output-format stream-json` and no tools (the same lockdown as Define: no tools, strict MCP config, no slash commands), with the chosen model and effort.
  - Session ids are stored and resumed. A model change is applied in the session if the CLI supports it; otherwise a same-provider restart with resume.
- **Codex:**
  - `codex app-server` over JSON-RPC, in a read-only sandbox.
  - The thread id is stored and resumed. The model and reasoning effort are set per turn.
- **Custom:** run once per turn through the existing `run`, sending the document, the conversation so far and the question.
- **Handoff** quotes earlier messages word for word under a cap of about 16k tokens. Priority: the latest question, the latest answer, the first question, then newer turns first.
- **The runner:**
  - one supervised child process per active conversation, in an empty working folder;
  - bounded reads and a time limit per answer (longer than Define's 60 s, with Stop always available);
  - cancel, and clean shutdown when the conversation is cleared or the app quits.
- A provider protocol PdfLens can't speak falls back to approach 1, with a message in the thread.

### Automation (house rule)

- An `ask` tool in `crates/automation`, which also serves the CLI and MCP, and is open-world like `ai_define`.
- **Input:** the document, the question, and optionally provider, model, effort and pages. **Output:** the answer text plus the pages read.
- It is one-shot (approach 1), so headless runs are deterministic and testable with a stub provider command.
- Parity entry: `misc.ask`.

## The UI (approved mockup)

Approved by the user on 2026-12-13: `.superpowers/brainstorm/1493-1797156382/content/ask-ui.html` (local, gitignored). It covers:

1. The top bar and the panel mid-conversation.
2. The model picker.
3. The empty state, the notice and the too-large note.
4. Ask in chat from the menu and the Define card.
5. The AI-off, no-text and document-changed states.
6. The Clear dialog and the Preferences rows.

The calls I made in it, accepted with the mockup:
- The notice is inline, not a modal.
- A provider change adds a thread line, and a model change adds nothing.
- Page references are small accent "p. N" tags.

## Left to the builder

- The exact size limit and token estimate per provider and model, and the per-answer time limit.
- The stored conversation's file format and path inside app data, and size caps on stored conversations and on each answer.
- The Markdown renderer: an existing egui-compatible crate under an allowlisted licence, or a small in-house subset.
- How page references are recognised in answers. Within the document's page count only.
- The fallback when the Claude CLI version lacks a live model change.
- The test seams: a fake provider process for the session runner, and kittest UI tests for the panel states.
