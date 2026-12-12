# File Labs, the Rust comparison build

A rewrite of File Labs (WPF, .NET 8) in Rust with egui, made on 2026-12-12 to measure what the move would buy.
Not a product: nothing here is released, and it never registers itself in Windows.

    cargo build --profile dist        # target\dist\FileLabsRs.exe, one file
    cargo test --release              # and the same in parts\ferry, find, tools, shell

Its data lives in `%APPDATA%\ProtagonistLabs\File Labs Rust` (or the folder in `FLR_PROFILE`).

- `src/` the app: panes, tabs, lists, menus, dialogs, quick view, chrome
- `parts/ferry` transfers, `parts/find` search, `parts/tools` zip, hashes, duplicates, sizes, `parts/shell` Windows' shell
- `tools/arke` the rig: `flr.ps1 -Mode shot|start|bench|test`, the test scripts, the measured runs (`cmp-*.txt`)

Environment: `FLR_BENCH=<log>` runs the timed steps, `FLR_TEST=<script>` drives the app with made-up keys and clicks
(see `src/selftest.rs`), `FLR_TRACE=<file>` writes the start-up milestones, `FLR_NOACTIVATE` starts without taking the focus.

The comparison with File Labs and what is missing: the vault note `Proiecte/File Labs/Rust - comparatie 2026-12-12.md`.
