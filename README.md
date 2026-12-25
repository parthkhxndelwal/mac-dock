<div align="center">

# mac-dock

**A macOS-style dock for Windows 11, in place of the taskbar.**
One small Rust program: dock, widgets, Start menu, Quick Settings and notifications in one design.

[![CI](https://github.com/parthkhxndelwal/mac-dock/actions/workflows/ci.yml/badge.svg)](https://github.com/parthkhxndelwal/mac-dock/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)
![Rust](https://img.shields.io/badge/Rust-stable-DEA584)

<img src="assets/hero.webp" alt="The dock with the Start menu open" width="100%">

</div>

## Install

mac-dock runs on 64-bit Windows 11. No admin rights and no developer tools are needed.

**Use the installer:** [Download `mac-dock-setup.exe`](https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/mac-dock-setup.exe), run it, and click through. It installs mac-dock for your user, adds it to the Start Menu, starts it with Windows, and lists it in **Settings → Apps** so you can uninstall it there.

**Or install with one command.** Open PowerShell (right-click Start → Terminal) and run:

```powershell
irm https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/install.ps1 | iex
```

This downloads the same installer, verifies its SHA-256 checksum, installs it and starts the dock. Run the command again to update; your settings are kept.

> [!NOTE]
> The installer is not code-signed yet, so Windows SmartScreen may show "Windows protected your PC". Choose **More info → Run anyway**.

**To remove it** and get the taskbar back, open **Settings → Apps → Installed apps → mac-dock → Uninstall**, or run:

```powershell
irm https://github.com/parthkhxndelwal/mac-dock/releases/latest/download/uninstall.ps1 | iex
```

Uninstalling keeps your settings and pins in `%APPDATA%\mac-dock`. Each [release](https://github.com/parthkhxndelwal/mac-dock/releases) also includes the standalone `mac-dock.exe` and `SHA256SUMS.txt`.

> [!TIP]
> No dock and no taskbar? Run `%LOCALAPPDATA%\Programs\mac-dock\mac-dock.exe --restore` from Run (<kbd>Win</kbd>+<kbd>R</kbd>).

## Features

- **Dock** with running and pinned apps, jump lists on right click, clock, battery, weather and music controls. It slides away when a window covers it, and stays put while you swipe between desktops.
- **Start menu** with pinned and recent apps, search across apps and settings, and power options. Opens on the Windows key.
- **Quick Settings** for Wi-Fi, Bluetooth, brightness and sound. Join a network, type or copy its password, or pair a device without opening Windows Settings. The `^` button lists the apps in the system tray, with their own menus. Opens on <kbd>Win</kbd>+<kbd>A</kbd>.
- **Notifications** in the dock instead of Windows' pop-ups. Calls and alarms ring there too, with working buttons.
- **Lid animation**: the desktop unfolds when you open your laptop.
- **Light and dark**, following Windows.
- **Small**: about 21 MB of private memory at rest, and close to no processor time.
- **Safe to try**: no admin rights, no changes to Windows' files, nothing injected into other programs. If the dock ever crashes, the taskbar comes back by itself.

<p align="center"><img src="assets/call.webp" alt="An incoming call in the dock" width="760"></p>
<p align="center"><img src="assets/notifications.webp" alt="A message and a finished timer in the dock" width="760"></p>

| Quick Settings | Start menu |
| :---: | :---: |
| <img src="assets/quick-settings.webp" alt="Quick Settings pages"> | <img src="assets/start-menu.webp" alt="Start menu and search"> |

<details>
<summary>Light theme</summary>
<img src="assets/light.webp" alt="The dock and Start menu in the light theme">
</details>

## Build from source

You need Windows 11 and [Rust](https://rustup.rs) 1.96 or newer with the Visual Studio C++ build tools, which rustup offers to install.

```powershell
git clone https://github.com/parthkhxndelwal/mac-dock.git
cd mac-dock
cargo build --release --locked
target\release\mac-dock.exe
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for tests and the rendering tools. The installer is built from [`installer/mac-dock.iss`](installer/mac-dock.iss) with [Inno Setup](https://jrsoftware.org/isinfo.php).

## Settings

Right-click the clock and choose **Dock settings**. Changes apply when you save the file, `%APPDATA%\mac-dock\settings.txt`.

| Name | Default | What it does |
| --- | --- | --- |
| `icon-size` | `44` | Icon size, 24 to 96 |
| `magnify` | `101` | Size of the icon under the pointer in percent, 100 to 250 |
| `hide` | `1` | Slide away when a window covers the dock |
| `city` | *(empty)* | City for the weather. Empty shows none |
| `quick` | `1` | Use this Quick Settings panel rather than Windows' |
| `start` | `1` | Use this Start menu rather than Windows' |
| `desktop-name` | `0` | Show Windows' chip with the desktop's name after switching |
| `notifications` | `1` | Show notifications in the dock |
| `lid` | `800` | Length of the lid animation in milliseconds, 0 for none |
| `intro` | `1` | Play the opening animation when the dock starts |

## Privacy

mac-dock has no accounts, telemetry or update checks. The only thing it sends is the city you enter, to [Open-Meteo](https://open-meteo.com/) for the weather. Notifications are read on your computer and never stored. Wi-Fi passwords go straight to Windows and are never written to a file or log.

To open on the Windows key, <kbd>Win</kbd>+<kbd>A</kbd> and <kbd>Win</kbd>+<kbd>E</kbd>, it listens to the keyboard. It keeps and records nothing of what you type. The code is in [`src/system/winkey.rs`](src/system/winkey.rs) and [`src/quick/keys.rs`](src/quick/keys.rs).

To click tray icons, it looks up in Explorer's memory how each app wants to be told. It only reads, and only for this. The code is in [`src/system/tray.rs`](src/system/tray.rs).

## Known limits

- Developed and tested on one Windows 11 laptop (build 26300) with a single screen. Several screens are not supported yet: the dock stays on the main one.
- Hiding Windows' notification pop-ups works on English Windows only. In other languages both appear.
- Tray icons keep the picture Windows first saved, so they may not show an app's current status. Most apps open their menu at the mouse pointer.
- It relies on some undocumented Windows behaviour, so a Windows update may break a feature until it is fixed here.

## Contributing

Bug reports, ideas and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md); [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the parts fit together.

## License

[MIT](LICENSE). Credits are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

The pictures are drawn by mac-dock itself, with made-up people, networks and messages. App icons and the wallpaper belong to their owners.

This project is not affiliated with or endorsed by Apple or Microsoft. macOS is a trademark of Apple Inc. Windows is a trademark of Microsoft Corporation.
