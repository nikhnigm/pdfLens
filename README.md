<p align="center">
  <img src="docs/brand/pdflens-lockup.svg" width="360" alt="PdfLens">
</p>

<p align="center">
  <b>A PDF reader that tells you what a word means, right where you read it.</b><br>
  <a href="https://github.com/nikhnigm/pdfLens/releases/latest"><b>Download for Windows and Mac</b></a> ·
  <a href="https://github.com/nikhnigm/pdfLens/issues">Report a problem</a>
</p>

## Install

Downloads are on the [latest release](https://github.com/nikhnigm/pdfLens/releases/latest).
Optionally, check a download against `SHA256SUMS.txt` there.

### Windows

1. Download `pdflens-<version>-windows-x64.msi` (or the `-portable.zip`).
2. Run it. The installer is not code-signed yet: if Windows shows **Windows protected your PC**,
   choose **More info ▸ Run anyway**.

### Mac (Apple silicon and Intel, macOS 11 or later)

1. Download `pdflens-<version>-macos-universal.dmg`, open it and drag **PdfLens** to
   **Applications**.
2. Open PdfLens. It is not signed by an Apple developer account, so the first time macOS says it
   can't check the app. Click **Done** (or **OK**), then open **System Settings ▸ Privacy &
   Security**, scroll down to the note about PdfLens and click **Open Anyway**, then confirm.
   After that it opens normally.
3. If macOS instead says PdfLens **is damaged**, run this once in Terminal, then open it again:
   `xattr -dr com.apple.quarantine /Applications/PdfLens.app`

## What PdfLens adds

<table>
  <tr>
    <td width="50%"><img src="docs/images/features/define.svg" alt="Define and pronounce a word"></td>
    <td width="50%"><img src="docs/images/features/underlines.svg" alt="Defined words underlined"></td>
  </tr>
  <tr>
    <td align="center"><b>Define</b> a word and hear it said</td>
    <td align="center"><b>Defined words</b> underlined everywhere</td>
  </tr>
  <tr>
    <td><img src="docs/images/features/ask.svg" alt="Ask about the document"></td>
    <td><img src="docs/images/features/colour-tray.svg" alt="Your own colour tray"></td>
  </tr>
  <tr>
    <td align="center"><b>Ask</b> about the document</td>
    <td align="center">Your own <b>colour tray</b></td>
  </tr>
</table>

The AI features use a program you already have: pick Claude Code, Codex or a custom command in
**Preferences ▸ AI**. What you ask goes to that program, which may send it to an online model;
PdfLens itself makes no network requests for this.

### Define a word

Select up to three words and press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>
(<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> on a Mac), or click **Define** on the selection bar.
A draggable card gives a one-line meaning that fits the sentence and how to say the word.
**Pronounce** reads it aloud in a voice installed on your computer.

<img src="docs/images/pdflens-define.png" alt="The Define card over a page, with the word underlined where it appears">

### Defined words

Every word you define is underlined wherever it appears. **Defined words** (the book button next
to search) lists them: jump to one, remove one, or undo. Underlines can be saved in the PDF as
annotations; colour and style are in **Preferences ▸ AI**.

### Ask

Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd>)
to chat about the open document. Answers link to the pages they cite. In a long document each
question sends only the pages it needs. Before the first question about a document, PdfLens
says how much text it will send.

<img src="docs/images/pdflens-ask.png" alt="The Ask panel beside a page, answering a question about it">

### Colour tray

Choose the colours every colour button offers, in every document: **Preferences ▸ Colour tray**
adds, edits, reorders and removes them (up to 20), and resets to the defaults. In the colour
picker, **Save to tray** keeps a colour you mixed.

<img src="docs/images/pdflens-colour-tray.png" alt="Preferences, Colour tray card with eight colours">

### Updates

PdfLens checks for a new release when it starts (turn it off in Preferences), or any time with
**Help ▸ Check for updates**. It opens the release page: on Windows run the new `.msi`, on a Mac
drag the new PdfLens from the `.dmg` over the old one. Your settings are kept.

### Runs beside PdfCraft

PdfLens has its own name, executable and settings, so it installs next to an official PdfCraft
without replacing it.

## Origin

PdfLens is a fork of [PdfCraft](https://github.com/storytold/pdfcraft), the open-source PDF
workbench by the ArtCraft team. Every other feature comes from PdfCraft; see its README for the
full list. PdfLens is not made, sponsored or endorsed by the ArtCraft Team and carries none of the
ArtCraft marks.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Copyright (c) 2026 ArtCraft Team and the PdfCraft contributors. Required notices are in
[NOTICE](NOTICE); bundled fonts, icons and other assets are listed with their licences in
[ATTRIBUTION.md](ATTRIBUTION.md).
