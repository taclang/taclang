# Contributing to Taclang

Thank you for helping. Bug reports, questions about the language, fixes and new checks are all welcome; for a change to
the language itself (a new form, clause or keyword), please open an issue first so the design can be discussed before
the code.

## Building and testing

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Continuous integration runs the same steps on every push and pull request; a change is ready when they pass.

## Rules of the code

- **Behaviour is deterministic.** No float is computed at run time (parameters become fixed point once, at compile
  time), arithmetic is in thousandths with `*` and `/` rounding toward zero in `i128`, sets are iterated in the order the
  host gives them, ties keep the first, and nothing reads a clock, a random source or a hash map's iteration order.
  Use `BTreeMap` and `BTreeSet` where order can reach a result.
- **The language names no game.** Keywords and core vocabulary are neutral (opponent, boundary, effector); a game's
  words belong in its binding. A new core word needs a reason that holds for more than one game.
- **Every keyword has a row.** A word the parser recognises by its spelling needs a row with a one-sentence explanation
  in `src/keywords.rs`; the keyword tests fail otherwise.
- **Tests use their own numbers.** Tests compile toy bindings with their own parameters (the `toy` bindings in
  `src/tests*.rs`, `tests/data/`), never values tuned for a game. A test checks a mechanism, not a strategy's outcome.
- **Diagnostics name the place.** A finding carries its line and, for a numbered check, the check's number; a message
  says what is wrong and, where it can, what to write instead.
- **Documentation follows the code.** A change to the grammar, the checks or what runs updates `docs/REFERENCE.md` or
  `docs/INTERPRETER.md` in the same pull request. Where a document and the parser disagree, the parser is right and the
  document is fixed.

## Pull requests

- Keep a pull request to one change, with a test that fails without it.
- Add a line to `CHANGELOG.md` for a change users will notice, under an "Unreleased" heading above the latest release.
- By submitting a contribution you agree that it is licensed under the terms in [README.md](README.md#licence)
  (MIT OR Apache-2.0), without additional terms or conditions.

## Conduct

This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).
