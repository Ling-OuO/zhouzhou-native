# Full workspace build report

- Run date: 2026-12-29 UTC
- Command: cargo check --workspace --all-targets
- Result: failed
- Exit code: 101
- Elapsed time: 34.768 s
- Scope: workspace crates and all targets
- Baseline: the working tree already contained unrelated and uncommitted changes before this validation

## Diagnostics

### Error

    error[E0603]: struct StoredEvent is private
      --> crates\desktop-ui\src\backend.rs:12:66
       |
    12 |     ActionResponse, CoreRuntime, LibraryResponse, SessionExport, StoredEvent, SystemRandom,
       |                                                                  ^^^^^^^^^^^ private struct
       |
    note: the struct StoredEvent is defined here
      --> crates\application\src\lib.rs:11:50
       |
    11 |     SongLibrary, State, Statistics, StatsWindow, StoredEvent,
       |                                                  ^^^^^^^^^^^

### Warning

    warning: unused import: SystemRandom
      --> crates\desktop-ui\src\backend.rs:12:79
       |
    12 |     ActionResponse, CoreRuntime, LibraryResponse, SessionExport, StoredEvent, SystemRandom,
       |                                                                            ^^^^^^^^^^^^
       |
       = note: #[warn(unused)] (part of #[warn(unused)]) on by default

Cargo summarized the failure as follows:

    warning: zhouzhou-desktop-ui (lib) generated 1 warning
    error: could not compile zhouzhou-desktop-ui (lib) due to 1 previous error; 1 warning emitted
    error: could not compile zhouzhou-desktop-ui (lib test) due to 1 previous error

No other compiler errors or warnings were emitted by the completed run.

## Attribution

The failure is caused by the current working-tree changes.

- HEAD imports only ActionResponse, CoreRuntime, and LibraryResponse in crates/desktop-ui/src/backend.rs.
- The current working tree adds SessionExport, StoredEvent, and SystemRandom to that import.
- StoredEvent is imported privately inside crates/application/src/lib.rs and is not publicly re-exported, so the new desktop-ui import violates its visibility.
- SystemRandom is not used by backend.rs, which produces the unused-import warning.
- The error is therefore introduced by the current uncommitted change in crates/desktop-ui/src/backend.rs, rather than by the pre-existing HEAD code.

This validation report does not modify or repair the source error.
