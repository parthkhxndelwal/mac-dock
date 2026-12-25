# Architecture

mac-dock is one executable that draws with Direct2D into layered windows and talks to Windows through the [`windows`](https://crates.io/crates/windows) crate. There is no UI framework.

## Processes

| Command | Purpose |
| --- | --- |
| `mac-dock` | The **guard**. Starts the dock as a child and restarts it after a crash. Whatever happens, it brings the taskbar back. |
| `mac-dock --dock` | The **dock** itself, with the panels and background threads. |
| `mac-dock --catalog` | A **helper** that lists installed apps and their icons, then exits. Windows' shell keeps tens of megabytes after such work, so it is done where the memory goes away. |

## Source layout

```text
src/
├── main.rs        command line
├── guard.rs       restarts the dock, returns the taskbar
├── settings.rs    the settings file and its defaults
├── dock/          the dock window
│   ├── mod.rs       state, refresh and the main loop
│   ├── layout.rs    geometry, free of Windows calls
│   ├── draw.rs      drawing
│   ├── actions.rs   clicks and right-click menus
│   ├── notes.rs     notifications, calls and alarms
│   └── still.rs     holds the dock in place while desktops slide
├── start/         Start menu: catalogue, search, input, drawing
├── quick/         Quick Settings: pages, keys, input, drawing
├── lid/           lid animation (Direct3D 11 and HLSL)
├── system/        one file per Windows feature: Wi-Fi, Bluetooth, media, ...
└── ui/            design rules, theme, canvas, icons, menus
```

## Threads

The dock runs on the main thread. Start and Quick Settings each have a thread that waits for a message, builds the panel, runs it and drops it again. Slow sources (media, weather, notifications, Wi-Fi, Bluetooth) have worker threads that publish their latest result and post a message to the window that shows it.

Window procedures only record events. The loops act on them, so nested message loops, such as those of menus, cannot re-enter a panel's state.

## How the less obvious parts work

- **Taskbar** (`system/taskbar.rs`): hidden and set to auto-hide so it reserves no space. The user's own setting is written to a file first, so it survives a crash.
- **Notifications** (`system/notify.rs`): read through `UserNotificationListener` when Windows opens its pop-up, which is moved off the screen. Buttons of calls and alarms are pressed in the real pop-up through UI Automation.
- **System tray** (`system/tray.rs`): the registry says which icons exist and UI Automation what they are called, which works while the taskbar is hidden. Clicks are the messages Explorer would send. Their numbers are found by reading Explorer's memory, checked field by field, with UI Automation as the fallback.
- **Switching desktops** (`dock/still.rs`): Windows slides pictures of whole desktops. The dock steps aside and a stand-in lies on top until they stop.
- **Lid** (`lid/`): a black window covers the screen when the lid shuts. The graphics load behind it and are released after the animation.

## Tests

Geometry, search, parsing and state are tested without a desktop. Tests marked `#[ignore]` draw pictures or need real hardware; see [CONTRIBUTING.md](../CONTRIBUTING.md).
