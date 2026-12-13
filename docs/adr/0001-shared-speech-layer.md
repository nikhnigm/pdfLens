---
status: accepted
---

# Pronounce speaks through the shared local speech layer, not the `tts` crate

Pronounce (see `GLOSSARY.md`) speaks the defined word with a voice already installed on the user's computer; PdfCraft ships no voices. It speaks through `pdfcraft_platform::speech`, a local speech layer ported unchanged from the Read aloud work in upstream PdfCraft (pull request 1476 there, by robertobulltech), rather than one written from scratch: WinRT `SpeechSynthesizer` through the `windows` crate the workspace already uses on Windows, and the system `say` (macOS) or `espeak-ng` (Linux) commands with WAV playback elsewhere. That layer has no `unsafe`, adds no build-time system dependency, and takes an injected backend, which is how Pronounce is tested without sound.

## Considered options

- **The `tts` crate (0.26).** Licences are fine and it lists and selects voices everywhere, but on Linux it always builds `speech-dispatcher-sys`, which needs `libspeechd` headers and libclang at build time. Linux, FreeBSD and Nix CI don't install them, and CI changes belong in `storytold/craft-common-actions`, not in a feature change. It would also add a second, older `windows` crate and the old `objc`/`objc_exception` stack (which compiles C) beside the `objc2` stack we already use.
- **Writing the same layer from scratch.** The design we would have chosen anyway, with more work and less testing behind it.
- **A bundled neural voice (for example Piper).** One sound everywhere and offline, but every voice model is an asset with its own licence to clear under `AGENTS.md` §1, it adds tens of MB, and it would need its own asset repository like craft-fonts.
- **Audio from the AI provider.** The supported providers are command-line tools that return text only.

## Consequences

- The speech layer is ours to maintain from the port on; keeping its file layout as upstream wrote it makes later upstream fixes easy to bring over.
- Its Linux playback (`rodio` through ALSA) needs the ALSA development headers to build. PdfLens releases Windows and macOS only, so this affects local Linux builds, not releases.
- Which accents a user can pick depends on the voices installed on their system (for example British or Indian English need that language's speech pack on Windows). The app links to the system's speech settings rather than shipping voices.
