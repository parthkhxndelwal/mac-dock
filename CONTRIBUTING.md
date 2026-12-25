# Contributing

Thank you for helping. Small, focused pull requests are the easiest to review. For anything large, please open an issue first so we can agree on the approach.

## Setting up

You need Windows 11 and [Rust](https://rustup.rs) (stable, MSVC toolchain).

```powershell
cargo test                      # fast tests, nothing appears on screen
cargo run --release             # run the dock from your working copy
target\release\mac-dock.exe --quit      # close it and bring the taskbar back
```

Quit an installed dock first: only one can run at a time.

To test the installer locally, install [Inno Setup](https://jrsoftware.org/isinfo.php) 6.3 or newer and run:

```powershell
cargo build --release --locked
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DAppVersion=0.1.0" installer\mac-dock.iss
```

The setup file is written to `dist\mac-dock-setup.exe`.

## Releasing

Bump `version` in `Cargo.toml`, commit it, then push a matching tag `vX.Y.Z`. The Release workflow tests the code, builds the installer and publishes the GitHub release with `mac-dock-setup.exe`, `mac-dock.exe`, the install scripts and `SHA256SUMS.txt`.

## Before you open a pull request

These also run on every pull request, with the Rust version named in [`ci.yml`](.github/workflows/ci.yml). A newer one may show extra lints:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Seeing your changes

Some tests are ignored by default because they draw pictures or need a real desktop. The drawing ones render every page off-screen with made-up data, as raw BGRA files named `name-WIDTHxHEIGHT.raw`:

```powershell
$env:DOCK_OUT = "$env:TEMP\dock"; mkdir $env:DOCK_OUT
cargo test offscreen -- --ignored --nocapture
```

`cargo test memory_by_part -- --ignored --nocapture` shows what each part costs in memory.

## Guidelines

- **Design:** the rules are at the top of [`src/ui/design.rs`](src/ui/design.rs). Use its colours, sizes and shapes rather than new ones, and check both themes.
- **Resources:** the dock runs all day. It should use no processor time at rest, and give back memory that is only needed for a moment.
- **Safety:** the taskbar must always come back, including after a crash. No admin rights, and no code injected into other programs.
- **Privacy:** never log or save passwords, notifications, network names or window titles.
- **Comments** say why, not what.

## Reporting bugs

Please use the bug report form, and include your Windows build (`winver`), display scale, and whether it happens every time. Remove names, network names and messages from screenshots.

By contributing you agree that your work is released under the [MIT License](LICENSE), and to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
