# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Windows installer (`mac-dock-setup.exe`) with Start Menu and optional startup shortcuts, plus an uninstaller in Settings > Apps
- One-command PowerShell install, update and uninstall scripts with SHA-256 checksum verification
- Release workflow that builds and publishes prebuilt Windows binaries when a version tag is pushed
- Dock with pinned and running apps, jump lists, clock, weather, battery and music
- Start menu with search
- Quick Settings with Wi-Fi, Bluetooth, brightness, sound and the system tray
- Notifications, calls and alarms in the dock
- The sender's photo on messages and calls, with the app's icon in its corner
- Animation when the laptop's lid opens
- Light and dark themes, switching with Windows while the dock, Start menu and Quick Settings are open

### Fixed

- The theme now follows changes to Windows' light/dark setting while the dock is running
- Notifications from apps without a Start menu id now show the app's icon and open the app when clicked

[Unreleased]: https://github.com/parthkhxndelwal/mac-dock/commits/main
