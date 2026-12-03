<div align="center">

<img src="data/icons/hicolor/scalable/apps/io.github.balthier82.Portablr.svg" width="128" height="128" alt="Portablr icon">

# Portablr

**Browse, download and manage AppImages — the GNOME way.**

[![Release](https://github.com/balthier82/portablr/actions/workflows/release.yml/badge.svg)](https://github.com/balthier82/portablr/actions/workflows/release.yml)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

Portablr is a native GNOME app for the [AppImageHub](https://www.appimagehub.com)
catalog. Discover thousands of portable Linux apps, download the AppImage that
fits your machine and keep your collection tidy — without leaving your desktop.

It is written in Rust with GTK 4 and libadwaita, follows the GNOME Human
Interface Guidelines and adapts to any window size, from a phone-sized panel to
a large monitor.

![Explore](docs/screenshots/explore.png)

## Features

- **Explore** the whole AppImageHub catalog: a home page with featured apps and
  daily-changing picks per category, a category sidebar, and a fast grid or list
  view for thousands of apps.
- **Search** everywhere with <kbd>Ctrl</kbd>+<kbd>F</kbd> (or just start typing).
- **App details** with screenshots, description, license, developers and links.
- **Smart downloads**: Portablr reads the releases of the project on GitHub,
  Codeberg or GitLab, lists the AppImage files of each version and preselects
  the one built for your CPU architecture. Downloads run in the background with
  progress, cancel and retry, and end with a desktop notification.
- **Library** of the AppImages in your download folder (kept in sync
  automatically): run them, add them to the app menu with their own icon,
  remove them from the menu, or delete them.
- **Updates**: Portablr checks your library for newer versions at startup (or
  on demand) and updates one app or all of them with a click, keeping their app
  menu entry and portable folders. AppImages that embed update information get
  **delta updates** through zsync: only the changed parts are downloaded and the
  result is verified against its SHA-1 checksum. Apps downloaded with Portablr
  are also tracked by release, so they can be updated even without embedded
  update information.
- **Portable mode**: optionally run each AppImage with its own `.home` and/or
  `.config` folder next to the file.
- **Works offline**: the catalog and images are cached; when the network is
  down the last saved catalog is shown.
- **Light and dark style**, following the system or forced from Preferences.
- **50 languages**, including all major European languages, Simplified and
  Traditional Chinese, Japanese, Korean, Arabic, Hebrew and Persian (with
  right-to-left layout). The language follows the system and can be changed in
  Preferences.

| Category | App details | Download |
| :---: | :---: | :---: |
| ![Category](docs/screenshots/category.png) | ![App details](docs/screenshots/details.png) | ![Download](docs/screenshots/download.png) |

## Installation

Download the AppImage for your architecture from the
[latest release](https://github.com/balthier82/portablr/releases/latest):

| Architecture | File |
| --- | --- |
| x86_64 (Intel / AMD) | `Portablr-<version>-x86_64.AppImage` |
| aarch64 (ARM 64-bit) | `Portablr-<version>-aarch64.AppImage` |

```sh
chmod +x Portablr-*-x86_64.AppImage
./Portablr-*-x86_64.AppImage
```

The AppImage uses the GTK 4 and libadwaita of your system when they are
available, so Portablr follows your desktop's style, accent colour and fonts
like any other GNOME app. On systems without them it falls back to the copies
bundled in the AppImage, together with its own C library, so it also runs on
older distributions such as Ubuntu 22.04. Set `PORTABLR_BUNDLED_LIBS=1` to
force the bundled libraries and `PORTABLR_DEBUG=1` to see which ones are used.

Release builds embed a copy of the catalog, so even the very first start
without a network connection shows apps.

## Building from source

Requirements: Rust 1.85 or newer, GTK ≥ 4.14 and libadwaita ≥ 1.5 development
files.

```sh
# Fedora
sudo dnf install gtk4-devel libadwaita-devel
# Debian / Ubuntu
sudo apt install libgtk-4-dev libadwaita-1-dev

cargo run --release
cargo test
```

For development, `portablr-cmd.py run` builds and starts the debug build with
backtraces enabled:

```sh
./portablr-cmd.py run                   # debug build
./portablr-cmd.py run --inspector       # with the GTK Inspector
./portablr-cmd.py run --lang ja         # force an interface language
./portablr-cmd.py run --sandbox         # throw-away settings, cache and folders
./portablr-cmd.py run --verbose         # GLib/GTK debug messages
```

To build the AppImage for the current machine (the result goes to `dist/`):

```sh
packaging/build-appimage.sh
```

## Where Portablr keeps its files

| What | Default location |
| --- | --- |
| Downloaded AppImages | `~/Applications` |
| App menu entries | `~/.local/share/applications/portablr-*.desktop` |
| App icons | `~/.local/share/icons/hicolor/*/apps/portablr-*` |
| Preferences | `~/.config/portablr/settings.json` |
| Integration registry | `~/.local/share/portablr/integrations.json` |
| Catalog and image cache | `~/.cache/portablr` |

All folders except the last three can be changed in Preferences.

## Architecture

The code is split into a toolkit-independent core and a thin UI layer:

```
src/
├── core/                 business logic, no GTK (unit tested)
│   ├── catalog.rs        AppImageHub feed model + caching proxy
│   ├── categories.rs     freedesktop categories → app sections
│   ├── releases.rs       GitHub / Codeberg / GitLab release sources
│   ├── download.rs       streaming downloads, download state
│   ├── updates.rs        finding and installing newer versions
│   ├── update_info.rs    update information embedded in AppImages
│   ├── zsync.rs          delta updates with zsync control files
│   ├── origins.rs        which release each download came from
│   ├── integration.rs    app menu integration, icon lookup chain
│   ├── desktop_entry.rs  .desktop rewriting
│   ├── launcher.rs       starting AppImages
│   ├── library.rs        scanning the download folder
│   ├── i18n.rs           embedded translations
│   └── …
└── ui/                   libadwaita interface
    ├── window.rs         main window, actions, adaptive layout
    ├── explore.rs        catalog browsing
    ├── details.rs        app page
    ├── release_dialog.rs release and file picker
    ├── downloads.rs      download manager and page
    ├── library.rs        installed AppImages
    └── preferences.rs
```

Design patterns are used where they make the code simpler, not for their own
sake:

| Pattern | Where | Why |
| --- | --- | --- |
| Singleton | `core::runtime` | one async runtime and one HTTP client for the whole process |
| Proxy | `CachedCatalog`, `core::cache` | transparent disk cache and offline fallback |
| Factory Method | `releases::source_for` | picks the release source for a project link |
| Strategy | `launcher::LaunchStrategy` | direct launch or `flatpak-spawn --host` |
| Command | `downloads::Job` | queued downloads and updates share one queue, progress and retry |
| Chain of Responsibility | `integration::IconHandler` | icon lookup: icon theme → AppDir root → `.DirIcon` |
| Builder | `DesktopEntryBuilder` | step-by-step rewriting of desktop files |
| Observer | `DownloadManager` | page, badge, notifications and library react to downloads |
| Flyweight | `ui::textures::TextureCache` | one shared texture per icon |
| State | `DownloadState` | each download state carries only its own data |
| Mediator | `ui::context::Context` | pages communicate through shared events, never directly |

## Translations

Translations live in `i18n/<language>.json`: each file maps the English text to
the translated text and is embedded in the binary at build time, so the
AppImage needs no locale files. To add or fix a language, edit or create the
file and run `cargo test` (it checks that every placeholder such as `{name}` is
preserved).

## Releasing

`portablr-cmd.py` handles versions and releases:

```sh
./portablr-cmd.py                     # interactive menu
./portablr-cmd.py bump patch --push   # bump, commit, tag vX.Y.Z and push
./portablr-cmd.py status              # follow the release workflow
./portablr-cmd.py release --draft     # make sure the draft release exists
./portablr-cmd.py publish             # publish the draft
```

Pushing a `v*` tag starts the **Release** GitHub Actions workflow: it runs the
checks, builds the x86_64 and aarch64 AppImages on native runners, starts each
of them on Ubuntu 22.04 without network (the main window must appear within
30 seconds) and attaches them, with their `.zsync` files and a `SHA256SUMS`
file, to a draft release.

## Credits

Portablr was developed with the help of [Claude](https://www.anthropic.com/claude),
Anthropic's AI assistant.

The app catalog, icons and screenshots come from
[AppImageHub](https://www.appimagehub.com) and the respective projects.

## License

Portablr is free software, released under the
[GNU General Public License v3.0 or later](LICENSE).
