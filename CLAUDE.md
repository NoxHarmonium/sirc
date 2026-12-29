# SIRC: guide for agents and contributors

This is the entry point. Read it first, then the two documents it links to before writing code.

- [sirc-vm/ARCHITECTURE.md](sirc-vm/ARCHITECTURE.md): how the simulator is put together.
- [sirc-vm/CODE-STYLE.md](sirc-vm/CODE-STYLE.md): conventions, testing, commits and PRs.

## What this repo is

SIRC is a made-up 16-bit CPU (the SIRC-1) and a made-up 1993-era console built around it (SIRCLE), simulated in Rust.

| Name | What it is |
| --- | --- |
| SIRC-1 | The CPU |
| SIRCLE | The console. Chips on it: SIRC-1 (CPU), SIRCADA (video), SIRCAS (audio), SIRCULAR (I/O and glue) |
| SIRCUM FERENCE | Tooling for writing SIRCAS sequences (`sirc-umf` and the ERENCE editor) |

Directories:

| Path | Contents |
| --- | --- |
| `sirc-vm/` | Rust workspace, grouped by role: `apps/`, `frontends/`, `devices/`, `libs/`, `clibs/` (see ARCHITECTURE.md) |
| `sirc-tiledit/` | C++/Qt/meson tile editor. Uses `libsirc` from the Rust workspace |
| `vscode-sirc/` | VS Code extension: syntax highlighting and a debug adapter client |
| `examples/` | Assembly programs with a Makefile each. `make check` runs them and compares the output |
| `docs/` | The manuals as PDFs only |
| `roms/` | Released system ROM and diagnostic cartridge images, copied from their releases |

## The manuals are the source of truth

The manuals are in `docs/` as PDFs. The sources (LaTeX, status files and design notes) are in the
`NoxHarmonium/sirc-manuals` repository. Eight volumes: CPU architecture reference, CPU hardware reference, assembly
programmer's manual, SIRCADA, SIRCAS, SIRCULAR, SIRCLE system manual and SIRCLE service manual.

When the simulator and a manual disagree, **fix the simulator**, with these exceptions:

1. **The manuals have not been validated against real hardware.** They describe a design. If building the simulator
   shows that the spec has a glaring error, meaning something that stops the system being usable (a deadlock, a
   timing that cannot work, two registers at one address, a feature that cannot be programmed), the manual may be
   changed.
2. **Quirks are fine.** A surprising but workable behaviour is part of the character of the machine. Implement it,
   do not "fix" it, and do not change the manual to remove it.
3. **How to change a manual.** Do not edit the simulator to silently diverge. Open an issue with the label
   `spec defect` describing the evidence (the manual chapter, what the simulator showed, why it is unusable) and the
   proposed change, and open a PR against `sirc-manuals`. Link the two. Get the owner's agreement before merging
   either side. If the issue is only an open question, the manual's own `STATUS.md` is where it is tracked.
4. **Where the manual says "not yet specified"**, do not invent a value in the simulator and present it as
   specified. Ask, or record the choice in the issue and in the manual's status file.

Manual text is period hardware documentation. It never mentions the simulator. Do not add simulator talk to a manual
body chapter; put it in the status file or design notes.

## Working rules

- Work in small PRs of roughly 200 to 500 changed lines, one concern each (see CODE-STYLE.md).
- The roadmap is the GitHub Project "SIRCLE simulator roadmap" (epics E0 to E13). Reference the issue in the PR.
- Before pushing from `sirc-vm/`: `cargo fmt --all`, `cargo clippy --all-targets --all-features -- -D warnings`,
  `cargo nextest run`, `cargo test --doc`. CI uses `RUSTFLAGS=--deny warnings`.
- Use `--no-default-features` on `sirc_vm`, `assembler` and `linker` unless you need the video window.
- Do not push to `main`. The repository requires signed commits on `main`.
- Do not commit generated files, `target/` or binaries (the released ROMs in `roms/` are the exception). Examples keep an `expected` file next to their source.
- New devices and timing code are written for lazy synchronisation (epic E3) once it exists. See ARCHITECTURE.md.
- **Fix nearby TODO issues as you go.** Many open issues came from TODO comments. Before starting, search the open issues for the files and functions you are about to change (`gh issue list --search "<name>"`, or grep for `TODO` in the file). If one is small (XS or S), related to your change and clearly still valid, fix it in the same PR and write `Fixes #n`; otherwise leave it and mention it. Larger ones get their own PR. See CODE-STYLE.md.
- Do not add a dependency without saying why in the PR. Renovate groups minor and patch updates.
