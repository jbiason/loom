# Contributing

How to write code for Loom: what `cargo fmt` and `cargo clippy` can't tell
you. How Loom works, and why, is in [ARCHITECTURE.md](ARCHITECTURE.md).

## Code

- **`main` shows the program's steps,** one after another (e.g., read the
  command line options, load the configuration, get the data, process it,
  save the result). The main work is several of those steps, not one: its
  flow, with any loop, stays in `main`, and only the details of a step move
  to a function. A `main` that ends in a `run()` that does everything hides
  what the program does. With commands, `main` has the `match`, down to the
  subcommands, and each arm calls a function named after its command.
- **Logging macros keep their namespace:** `tracing::info!`, not
  `use tracing::info`. The names are generic, and this shows where they come
  from.
- **Use `tracing` for debugging too,** instead of a temporary `eprintln!`,
  and leave it in if it's useful.
- **Every function has a docstring,** even the private ones and the helpers in
  tests, so that what it does is clear without reading its body. The exceptions
  are the tests themselves, whose names say what they check, and the functions
  of a trait's `impl`, which the trait documents. `cargo clippy` doesn't check
  this.
- **Docstrings have a blank line before them,** so it's clear which item each
  one describes. The exception is the first item in a block, such as the first
  field of a struct, which goes right after the `{`. `cargo fmt` accepts it
  either way, so it won't fix this.

## Changes

- **Keep renames out of other changes.** Suggest them separately.
- **Before a commit,** format, lint and test the whole workspace:

  ```sh
  cargo fmt --all
  cargo clippy --workspace --all-targets
  cargo test --workspace
  ```
