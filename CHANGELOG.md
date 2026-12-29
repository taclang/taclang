# Changelog

## 0.1.0 (2026-12-29)

The first public release.

- **The language:** parser, static checker and compiler for Taclang texts, as a Rust library (`src/`), with its documents (`docs/`).
- **A worked example, Beyond All Reason** (`examples/bar/`):
  - the host, which plays the game by Taclang texts, with its binding and the bridge that runs inside the game;
  - a starter AI of about 450 lines, written to be read (`host/v0/`);
  - a full AI, which began as a conversion of BARb, the game's built-in AI, and was improved from there (`ai_barb/`, GPL-2.0-only);
  - `play.py`, which checks the texts, fetches the game version they were made for and plays a match.

The language and the host's interface may change between minor versions before 1.0.
