# Code style and working conventions

These are the conventions the existing code follows. Match them. Where they conflict with a general habit,
the repository wins. For how the code is organised, see [ARCHITECTURE.md](ARCHITECTURE.md).

## Tooling

- Formatting: `cargo fmt --all` with default rustfmt settings (`rustfmt.toml` is empty). CI checks it.
- Lints: every crate root starts with the same header:

  ```rust
  #![warn(clippy::all, clippy::pedantic, clippy::nursery)]
  #![allow(
      // reason for each allow, as a comment
      clippy::module_name_repetitions,
      clippy::too_many_lines,
      clippy::missing_errors_doc,
      clippy::missing_const_for_fn,
      clippy::missing_panics_doc
  )]
  #![deny(warnings)]
  ```

  New crates copy the header from `devices/bus/src/lib.rs`. Do not add crate-wide `allow`s to get a build
  through. Fix the code, or add a narrow `#[allow(...)]` on the item with a reason.
- Commands, from `sirc-vm/`:

  ```
  cargo fmt --all
  cargo clippy --all-targets --all-features -- -D warnings
  cargo nextest run                 # CI uses nightly with cargo-llvm-cov
  cargo test --doc
  ```

  `.githooks/pre-commit` runs format, release build, clippy and nextest. Enable with
  `git config core.hooksPath .githooks`.
- `RUSTFLAGS=--deny warnings` in CI, so a new compiler warning fails the build.
- Run examples with `--no-default-features` (no video window) unless you need the window:
  `make -C examples/faults check`, or `examples/check-all.sh` for all of them.
- `examples/check-lazy-equivalence.sh [example ...]` runs examples with every device polled every clock and again
  normally, and compares the per-clock bus traces. They must match. It is slow, so CI does not run it on pull requests: `.github/workflows/lazy-equivalence.yml` runs it for every example except `erence` when a change to `sirc-vm/` or `examples/` reaches `main`, and by hand on a branch. If one differs it
  prints the first differing clock. Use `--trace-dir` and `--trace-full` on `sirc_vm` to look at a trace yourself.
- `sirc-tiledit` uses meson, clang-tidy and clang-format (see its README). `vscode-sirc` uses npm.

## Rust conventions seen throughout

- **Names:** types `UpperCamel`, functions and modules `snake_case`. Constructors are free functions named
  `new_<thing>()` that return the concrete struct and are `#[must_use]` (`new_ram_device_standard`,
  `new_cpu_peripheral`). Constants are `UPPER_SNAKE` and public when tests or other crates need them.
- **Signals and registers use the manual's names** in comments and field names (BAS, BACK, BERR, BPER, BAT, SR, CSR).
  A field that represents a pin says which pin in its doc comment.
- **Doc comments (`///`) explain the hardware reason**, not the Rust. Say what the real chip does, and cite the
  manual chapter or section when a behaviour comes from it (for example `Spec: chapter 02 Bus Access Type Bits`).
  If the simulator departs from hardware (a host shortcut, a simulator-only signal), say so in the comment.
- **Public functions that can panic** have a `# Panics` section. `# Errors` is not required (allowed in the lint
  header) but welcome on new public API.
- **Errors:** library code returns `Result` with a specific type where there is a caller who can act on it
  (`toolchain` has typed parse and link errors with source spans; `sirc-vm` uses `thiserror`; `CpuConfig` returns
  `Result<_, String>`). Bare `unwrap` and `expect` in non-test code need a reason; the open issues about `unwrap`
  are cleanup, not licence. Panics are used today for programmer errors such as an unmapped label. Direction (epic E13, strategy to be confirmed there): libraries use `thiserror` typed errors, `anyhow` only in binary crates, never in `libsirc`. Do not add `anyhow` to a library crate before E13.1 lands.
- **Logging** uses the `log` macros (`debug!`, `trace!`, `warn!`). No `println!` in library crates.
  Add new crate names to the `stderrlog` module list in `apps/sirc-vm/src/main.rs` or their logs are dropped.
- **Avoid `unsafe`.** Today it appears only in the `libsirc` FFI, and in one CPU test module. New `unsafe` needs a `// SAFETY:` comment and a reason in the PR.
- **Integer casts:** the code does a lot of `u8`, `u16`, `u32` conversion. Use `From`/`try_from` when lossless
  or checkable; where a truncating cast is the intent, use `as` with a narrow
  `#[allow(clippy::cast_possible_truncation)]`.
- **Data layouts** use `modular-bitfield` (`B10`, `B3`) for hardware registers, as in `devices/sircle/device-sircada/src/types.rs`.
- **Dependencies:** prefer what the workspace already uses (`log`, `thiserror`, `clap`, `nom`, `num`, `postcard`,
  `insta`, `quickcheck`). Say why in the PR when adding one. Do not add a dependency to a crate that must build for
  wasm32 without checking it does (`cargo check -p <crate> --target wasm32-unknown-unknown`).

## Tests

- Every behaviour change comes with a test in the same PR. Bug fixes get a test that fails without the fix.
- **CPU instruction behaviour:** property test in `devices/generic/device-cpu/tests/instructions/` with `quickcheck`, using
  helpers from `common.rs`. Name files `<thing>_test.rs`.
- **Exceptions, faults, bus timing:** cycle-exact expectation tests in `devices/generic/device-cpu/tests/exceptions/` using
  `Expectation` and `run_expectations`. Assert the bus on every phase that matters, not only the end state.
- **Timing claims** from a manual (cycle counts, wait states, lines per frame) get a test that quotes the figure.
- **Devices:** test through `BusPeripheral` and the `Device` trait, as hardware would be driven, and test reset.
- **Parsers and printers:** `insta` snapshots. Review the `.snap` diff, never accept blindly.
- **Examples** are integration tests. A new example needs `Makefile` targets `all`, `run`, `debug`, `check`, an
  `expected` file, an entry in the CI matrix in `.github/workflows/sirc-vm.yml`, and a short README when it
  demonstrates a feature.
- Tests must not depend on wall-clock time, the network, a window or a TTY. Use the headless/mock paths
  (`MockWindow`).
- Do not skip, `#[ignore]` or delete a failing test to get green. If the test is wrong, say why in the PR.

## Assembly (`.sasm`)

Follow the assembly programmer's manual and the existing examples: upper-case mnemonics, `;` comments, `.EQU $NAME #value`
for constants, labels for data. Programs that print or exit use the devices documented in the example's README.

## TODO comments become issues

A workflow (`todo.yml`, tdg-github-action) turns TODO comments on `main` into GitHub issues. Write them as:

```rust
// TODO: Short imperative title
// category=Refactoring
// Longer explanation on the following lines.
```

Use a category the repo already has (Refactoring, Hardware, Performance, Test, Feature, Bug, Tooling, Nit). Do
not leave a TODO for something the PR should do. Prefer opening an issue.

## Fixing TODOs as you go

The repository has about 150 open issues generated from TODO comments. Most are small and sit in code that other
work will touch anyway, so they are cleared opportunistically instead of in a dedicated sweep.

- **Look first.** Before changing a file, grep it for `TODO` and search open issues for the module or function name.
- **Fix in the same PR** when the issue is XS or S, is in the code you are already changing, is still valid (check
  the code and the manual, since many were written before the manuals existed) and does not blur the PR's single
  concern. Put `Fixes #n` in the PR description and remove the TODO comment.
- **Separate PR** when it is M or larger, touches code you are not otherwise changing, or would push the PR past
  about 500 lines. Say in the description that you saw it.
- **Stale ones:** if the TODO is already done or the code is gone, say so on the issue and ask for it to be closed.
  Do not close issues yourself without the maintainer's agreement.
- **Do not go looking.** Do not widen a PR to chase TODOs in unrelated files.
- **Epic issues take priority.** If a TODO is already tracked by a roadmap issue (see the issue's comment), fix it
  under that issue instead.

## Commits, branches and PRs

- **Size:** one concern per PR, roughly 200 to 500 changed lines including tests. Mechanical moves or renames go
  in their own PR. If a branch is too big, split it; large legacy branches are references, not PRs.
- **Commit messages:** conventional style as in the history: `feat(scope):`, `fix:`, `test:`, `docs:`, `build:`,
  `refactor:`. Imperative and short on the first line, the reason in the body.
- **PR description:** what changed, why, how it was tested, the issue it closes or advances, and any manual
  chapter it implements. Say plainly what was not done.
- **Do not change behaviour and refactor in one PR** unless the refactor is needed for it.
- **Releases:** release-please versions `sirc-vm` from the commit messages and keeps a release pull request open.
  Merging it publishes a GitHub release and deploys the web page. Do not edit the version or `CHANGELOG.md` by hand.
- **Signed commits** are required on `main`. Never push directly to `main`. Squash or merge as the maintainer
  prefers; the history shows merge commits per PR.
- Pull-request branches for agents are named `claude/<topic>` or `codex/<topic>`.

## Checklist before you open a PR

1. Does it match the manual, or is the divergence recorded (see the policy in the root `CLAUDE.md`)?
2. Tests added or updated, and meaningful?
3. `cargo fmt`, clippy with `-D warnings`, nextest and doc tests pass?
4. Examples still pass (`make check`)?
5. If it touched a hot path, did you run the benchmark (`cargo bench -p sirc_vm`)?
6. Comments say why, and cite the manual where one applies?
7. No new warnings, `unwrap`s, `println!`s or crate-wide `allow`s?
