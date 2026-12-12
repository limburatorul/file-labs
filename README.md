# File Labs

A free, dual-pane file manager for Windows 11, with a copy engine that shows what it is doing.

**File Labs 2.0 is written in Rust.** The same app, rewritten from the first line: one 9 MB program instead of 223 MB of
.NET runtime, a window in a third of the time, and a folder of 100,000 files on screen eight times sooner. The source is
in [`rust/`](rust/); the .NET 1.0 source stays at the top of the repo, and the Linux version is still 1.0.81.

## 2.0 against 1.0, measured

Same PC (Windows 11, NVMe), a folder of 100,000 files, five runs of each build in turn, the middle one kept. 1.0.81 is
the last public 1.0; "1.0 tuned" is 1.0 with its two last speed commits (b2deed2, 3508cbf), never released, to compare
against the best .NET could do.

| | 1.0.81 | 1.0 tuned | **2.0 (Rust)** |
|---|---:|---:|---:|
| Window appears | 704 ms | 698 ms | **324 ms** |
| Files on screen at start | 1,275 ms | 1,031 ms | **331 ms** |
| Settled after start (nothing changes any more) | 4,866 ms | 1,372 ms | **489 ms** |
| Open a folder of 100,000 files, first time | 875 ms | 634 ms | **103 ms** |
| The same folder again | 714 ms | 524 ms | **116 ms** |
| Longest freeze while it opens | 662 ms | 260 ms | **20 ms** |
| Open a folder of 20 files | 71 ms | 77 ms | **32 ms** |
| Sort 100,000 by name | 357 ms | 136 ms | **32 ms** |
| Sort 100,000 by size | 131 ms | 217 ms | **49 ms** |
| Scrolling: frames drawn of 180 | 144 | 130 | **179** |
| Scrolling: cost of a frame | 6.1 ms | 5.8 ms | **2.8 ms** |
| CPU time from start to settled | 6,984 ms | 4,734 ms | **2,828 ms** |
| Memory in use (working set) | 279 MB | 277 MB | **160 MB** |
| Private memory | 220 MB | 226 MB | 290 MB |
| Installer | 57.7 MB | — | **5.3 MB** |
| On disk after install | 223 MB, 606 files | — | **8.6 MB, 3 files** |

Private memory is the one figure where 2.0 is higher: it keeps the whole listing, icons and textures for the GPU in its
own memory, where 1.0 shared more with Windows. The scripts that measured all this are in `rust/tools/arke/`.

## What changed in 2.0

Kept: two panes with tabs, the sidebar with Quick access, Favorites, Drives and the Folders tree, copy and move through
the Ferry engine (Transfers, Undo, the Drop bin, verification), search and filters, archives, Quick View, Find
duplicates (also `--duplicates` from the command line, for Cron Labs), multi-rename, checksums, the Recycle Bin, every
theme and every page of Settings, the default file manager and Win+E, and the update from GitHub. Settings, Quick access,
folder sizes and the default-file-manager keys of 1.0 carry over on update.

Not back yet:

- The editor (F4) is File Labs' own: tabs, 34 languages, find and replace, go to line, Markdown preview, compare,
  encodings and line endings. 1.0 used Monaco and had multiple cursors, Format Document, the command palette,
  IntelliSense for web languages, word-level diff and Save as administrator.
- A list wider than its pane doesn't scroll sideways.
- Explorer windows opened by other apps are no longer moved into File Labs, and Ctrl+G in Open and Save dialogs is gone
  (1.0's separate agent did both; in 2.0 the app itself catches Win+E, from the tray).
- Columns can't be reordered by dragging; Pin to Lume is gone; no `--selftest`.
- Linux stays on 1.0.81 (`linux/`).

## Linux (1.0.81)

`linux/` is 1.0 in .NET 10 and Avalonia, with the Windows look. From the
[1.0.81 release](https://github.com/limburatorul/file-labs/releases/tag/v1.0.81): `filelabs_1.0.81_amd64.deb` for Debian,
Ubuntu and Mint, `filelabs-1.0.81-1.x86_64.rpm` for Fedora, `filelabs-bin-1.0.81-1-x86_64.pkg.tar.zst` for Arch
(`pacman -U`), or `filelabs-1.0.81-x86_64.AppImage` for any distribution (`chmod +x` it and run it). Tested on CachyOS
(KDE Plasma, Wayland), Fedora (GNOME, Wayland) and Linux Mint (Cinnamon, X11). `linux/build.sh` builds it with the .NET 10
SDK, and `linux/package.sh` makes the packages.

## Keys

| Key | Action |
|---|---|
| `Ctrl+F5` / `F6` | copy / move to the other pane |
| `F5`, `Ctrl+R` | refresh |
| `F7` | new folder |
| `F2` | rename |
| `F8`, `Del` | delete (to the Recycle Bin) |
| `Space` | Quick View |
| `Ctrl+T` / `Ctrl+W` / `Ctrl+Tab` | new / close / next tab |
| `Ctrl+L` | edit the path |
| `Ctrl+F` | filter the list |
| `Ctrl+D` | pin to Quick access |
| `Ctrl+H` | show hidden files |
| `Ctrl+Shift+C` | copy the selected paths |
| `` Ctrl+` `` | terminal here |
| `Alt+Enter` | Properties |
| `Ctrl+P` | one pane or two |
| `F1` | every key and feature |

## Building

2.0 needs Rust (stable, MSVC) and, for the installer, [Inno Setup 6](https://jrsoftware.org/isinfo.php):

```powershell
rust\build.ps1             # rust\dist\FileLabs-<version>-setup.exe
cargo test                 # in rust\ and in each rust\parts\* crate
```

The version lives only in `rust/Cargo.toml`. The 1.0 build (`.\build.ps1`, .NET 8 SDK) still works from the top of the
repo.

## Licence

MIT. Made by [Protagonist Labs](https://protagonistlabs.app/filelabs/).

## More from Protagonist Labs

- [Backup Labs](https://protagonistlabs.app/backuplabs/?utm_source=github&utm_medium=readme&utm_campaign=filelabs): scheduled, versioned folder backups, free.
- [SpaceScan](https://protagonistlabs.app/spacescan/?utm_source=github&utm_medium=readme&utm_campaign=filelabs): shows what takes the space on a drive, free.
- [All apps](https://protagonistlabs.app/?utm_source=github&utm_medium=readme&utm_campaign=filelabs): Windows apps that each do one job properly.
