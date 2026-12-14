# Blazon

**English** | [Español](README.md)

Customise the whole Windows 11 desktop with a single light, native app: its own bar, a notch, a launcher, panels, widgets, icon groups and windows that stick together. No accounts, no browser inside and no patched Windows files.

> The app's interface is in Spanish only for now.

![Blazon's settings, with the Vice theme](docs/screenshots/ajustes.png)

| Dark | Light |
| --- | --- |
| ![Open notch with a note](docs/screenshots/notch-oscuro.png) | ![Open notch with a note](docs/screenshots/notch-claro.png) |
| ![Launcher](docs/screenshots/buscador-oscuro.png) | ![Launcher](docs/screenshots/buscador-claro.png) |
| ![Calendar and system usage](docs/screenshots/calendario-oscuro.png) | ![Calendar and system usage](docs/screenshots/calendario-claro.png) |

## Features

- **Bar** instead of the Windows taskbar. Six layouts (floating, island, dock, frame, minimal and classic), on any edge of every monitor, or define your own module by module. Pointing at an app shows live previews of its windows.
- **Notch**: clock, what is playing and pending notifications per app, even with Windows in Do Not Disturb. Open it for media controls, a shelf to keep files at hand and a quick note.
- **Claude in the notch** (optional). See [Claude](#claude).
- **Launcher**: apps, calculator and custom commands. Opens with `Alt+Shift+Space` and, if you want, the Windows key. Also over a full-screen game, together with the bar and the notch.
- **Panels** for per-app volume, media, calendar, Wi-Fi and Bluetooth, resources and tray.
- **Themes**: Blazzito, Holograma, Vice, Synthwave, Minimal and Elegante, with an editor and live preview. Colours can come from your wallpaper. Import and export them as a file that can only change the look.
- **Widgets** for clock, media, calendar, system and notes, behind your windows.
- **Desktop icon groups**, with search. Your files stay in their folder.
- **Virtual desktops** with previews. Drag a window to a desktop's dot to send it there.
- **Windows that stick**: near another window's edge, they line up with it when dropped. With **Shift**, over one side of another window, they share its space; dragging the common edge then resizes both.

## Install

1. Download `Blazon_<version>_x64-setup.exe` from the [latest release](https://github.com/blazzito/blazon/releases/latest).
2. Run it. SmartScreen may say it does not recognise the app, because the installer has no paid certificate: **More info > Run anyway**.

It needs no administrator rights. It installs to `%LOCALAPPDATA%\Programs\Blazon` and uninstalls from Windows Settings; your themes and settings stay in `%APPDATA%\Blazon`.

Requires 64-bit Windows 11.

**To get the Windows taskbar back:** right-click the bar > **Salir de Blazon**. If Blazon ever dies suddenly, a second process restores it on its own. As a last resort, `blazon --restore`.

### Shift and FancyZones

FancyZones (PowerToys) also uses Shift while dragging, and keeps the key to itself. To share space between windows with Blazon, turn FancyZones off or change that option. Edge sticking works with both.

## Settings

Almost everything is under right-click on the bar > **Ajustes**. The rest is in `%APPDATA%\Blazon\config.toml`, which is commented and applies on save.

## Claude

Needs [Claude Code](https://claude.com/claude-code) installed and signed in. Blazon has no account or key of its own: it uses yours.

- **Quick questions** go to Anthropic through your Claude Code and count towards your plan. They cannot read your files or run anything, only search the web. The conversation is not saved.
- **Permissions**: turn on «Avisos de Claude Code aquí» in the notch menu and Claude Code's requests show up there too. The first answer counts, wherever you give it. This adds Blazon to `~/.claude/settings.json`, keeping a copy next to it; turning it off removes it again.

## Privacy

- No accounts, ads or analytics. Blazon sends no data to any server of its own.
- When it opens it asks GitHub whether there is a new version; you can turn this off in Ajustes > Sistema. It never installs anything unless you ask, and only if it carries Blazon's signature.
- To count notifications it reads Windows' notification database on this computer: only which app sent one and when, not its content.
- With the Windows key option on, it watches the keyboard to know when that key is pressed alone. It stores and sends nothing, but some games' anti-cheat may object. It is off by default.

## Resource use

It is built to go unnoticed: no polling, it sleeps until Windows reports a change, and it does not redraw under a full-screen game. On the development machine, with two 3440×1440 monitors and widgets, it takes about 45–65 MB of private memory.

## Build from source

You need stable [Rust](https://rustup.rs/) with the MSVC toolchain and the Visual Studio Build Tools (C++, with the Windows SDK).

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1   # builds and installs it
```

Checks:

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit            # cargo install cargo-audit
cargo deny check       # cargo install cargo-deny
```

Releasing is described in the [Spanish README](README.md#publicar-una-versión-mantenedor).

## Credits

[Norbanner](https://github.com/NobodyNot543/Norbanner) was the inspiration. Blazon is written from scratch and contains none of its code.

## License

MIT.
