---
status: accepted
---

# Ask keeps a long-running provider session per conversation, with a handoff on provider change

Ask (see `GLOSSARY.md`) talks with the user's chosen AI provider about the open document over many turns. Define runs the provider once per lookup (the prompt on stdin, the answer on stdout) and keeps nothing between calls. Ask does not: each Ask conversation keeps one long-running provider session, the document's text is sent once when that session starts, and later questions go into the same session. The approach follows the open-source T3 Code chat client (`pingdotgg/t3code`), which the owner pointed to.

- **Claude:** the Claude CLI run as a long-running process speaking its stream-json protocol on stdin and stdout (the protocol the Claude Agent SDK uses underneath; the SDK itself is TypeScript). The session id is stored with the Ask conversation and resumed when the document is reopened.
- **Codex:** `codex app-server`, spoken to over JSON-RPC, with its thread id stored and resumed the same way.
- **Custom commands:** they cannot keep a session, so each turn sends the document text and the conversation so far.
- **Model change within a provider:** applied in the running session, so the context stays.
- **Provider change, or a session that cannot be resumed:** a new session starts with the document text and a handoff of earlier messages, quoted word for word under a size cap (the latest question, the latest answer and the first question first, then newer turns first). No AI summary.

## Considered options

- **Run once per turn, resending the document and history every time (as Define does).** Works with every provider and keeps nothing on disk outside PdfLens, but every turn on a long document is slow and uses the document's full size against the user's plan or API credit again. It remains the fallback for Custom commands.
- **Resume a provider session with one-shot runs (`claude -p --resume`, `codex exec resume`).** Sends the document once, but starts a new process every turn, cannot change model live, and gives up streaming control that the long-running protocols have.
- **An AI summary of the conversation on a provider change.** Smaller, but costs a model call, can lose or invent detail, and isn't repeatable. T3 Code chose verbatim quoting for the same reasons.

## Consequences

- The provider keeps its own copy of the document text and the Q&A in its history (for example `~/.claude` or `~/.codex`). The once-per-document notice says so, and Clear in PdfLens doesn't delete those copies.
- Ask needs its own runner beside Define's one-shot `run`: a supervised child process per conversation, with cancel, time limits, bounded output and a clean shutdown when the conversation or the app closes.
- The stream-json and app-server protocols belong to the providers and can change between releases. A protocol PdfLens can't speak falls back to the run-once-per-turn path, with a message telling the user.
