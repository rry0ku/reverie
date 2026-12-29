# reverie

A minimal, nostalgic, pure-TUI music player for local audio files on Linux. No CLI flags, no clutter, no network.

![Home Screen](screenshots/home.png)

## Features

- Pure TUI with an ANSI block-art *reverie* home screen and folders-only browser (with `/` fuzzy search)
- Play any local audio format supported by `mpv`/FFmpeg (`vo=null`, `audio-display=no`)
- Recursive library scanning with smart song/artist categorization (strips trailing YouTube IDs and splits `Artist - Title` patterns) and an atomic JSON metadata cache
- Columnar track table (`# · title · artist · time`) with a collapsible queue drawer
- Toggleable PipeWire / PulseAudio FFT visualizer (`30` / `45` / `60` FPS, zero CPU when toggled off)
- 24 customizable themes with live preview, per-slot hue/lightness sliders, and `#RRGGBB` hex editor
- Embedded cover art extraction and caching for MPRIS2 clients
- Gapless playback synced to queue changes
- Queue management: add, remove, keyboard reorder, and drag-to-reorder
- Shuffle and repeat modes (`off` / `one` / `all`)
- Fuzzy search across title, artist, album, and filename
- Saved playlists: create, overwrite, load, and delete (synced with MPRIS2)
- Session resume: restores last track, position, volume, rate, shuffle, and repeat
- Full keyboard and mouse support with hover highlights, clickable header bar, and drag bars
- MPRIS2 D-Bus integration (`org.mpris.MediaPlayer2.reverie`) with `MediaPlayer2`, `Player`, `TrackList`, and `Playlists` (gracefully disabled when D-Bus is unavailable)
- Panic-safe terminal restoration and low CPU redraw loop (redraws only on input, resize, events, or playback ticks)
- Offline only — no network requests, no telemetry

## Screenshots

![Library, Visualizer & Now Playing](screenshots/player.png)

| Themes & Customizer | Folder Browser |
| --- | --- |
| ![Themes & Customizer](screenshots/themes.png) | ![Folder Browser](screenshots/browser.png) |

## Installation

### 1. Install `libmpv`

`reverie` links against `libmpv` (v2). Install the development package for your distribution:

- **Arch Linux:** `sudo pacman -S mpv`
- **Debian / Ubuntu:** `sudo apt install libmpv-dev pkg-config`
- **Fedora:** `sudo dnf install mpv-devel pkgconf-pkg-config`
- **openSUSE:** `sudo zypper install mpv-devel pkg-config`

### 2. Build and install

```bash
git clone <repo-url> reverie
cd reverie
cargo install --path .
```

Or build without installing:

```bash
cargo build --release
./target/release/reverie /path/to/music
```

## Usage

```bash
# Open the reverie TUI home screen (resume session, browse folders, playlists)
reverie

# Optionally pass a file or folder directly to start playing right away
reverie ~/Music
```

## Keyboard Controls

| Key | Action |
| --- | --- |
| `j` / `k`, `Up` / `Down` | Move selection |
| `g` / `G` | Jump to top / bottom |
| `PageUp` / `PageDown` | Scroll by 10 items |
| `Q` / `Tab` | Toggle queue drawer (collapsed by default) |
| `v` / `V` | Toggle FFT visualizer / cycle FPS (`30` / `45` / `60`, default `60`) |
| `Enter` | Play selected track |
| `Space` | Play / pause |
| `x` | Stop playback |
| `h` / `l`, `Left` / `Right` | Seek -5s / +5s |
| `n` / `p`, `>` / `<` | Next / previous track |
| `+` / `-` | Volume up / down |
| `[` / `]` | Playback rate down / up |
| `s` / `r` | Toggle shuffle / cycle repeat (`off` → `all` → `one`) |
| `a` / `d` | Add to queue / remove from queue |
| `J` / `K` | Reorder queue item down / up |
| `/` | Fuzzy search library (`Esc` closes, typed keys go to search box) |
| `o` | Open built-in folder browser (`/` to fuzzy search folders) |
| `P` | Open playlists overlay (`Enter` load, `c` new, `w` overwrite, `d` delete) |
| `t` | Open themes menu (24 presets with live preview + `c` customizer/hex editor) |
| `H` | Return to the *reverie* home screen |
| `?` | Toggle help overlay |
| `q` / `Ctrl+C` | Quit |

## Mouse Controls

- **Click** a track to select; **double-click** to play
- **Click** header actions: `◈ reverie` (home), `▁▃▅ viz` (visualizer), `≡ queue` (toggle queue), `◈ theme` (themes), or `?` (help)
- **Click** `«`, `▶`/`⏸`, `»`, `⇄` (shuffle), or `↻` (repeat) in the now-playing bar
- **Click or drag** the progress bar to seek
- **Click or drag** the volume bar to adjust volume
- **Scroll wheel** over Library or Queue to scroll
- **Drag** queue items to reorder
- **Hover** highlights rows and controls

## MPRIS2

Bus name: `org.mpris.MediaPlayer2.reverie` (`CanRaise = false`).

```bash
playerctl -p reverie metadata
playerctl -p reverie play-pause
playerctl -p reverie next
playerctl -p reverie position 30
playerctl -p reverie volume 0.6
playerctl -p reverie shuffle On
playerctl -p reverie loop Playlist
```

If a D-Bus session bus is unavailable, `reverie` continues running normally without MPRIS2.

## Data & Cache Paths

- Theme config: `$XDG_CONFIG_HOME/reverie/theme.json`
- Library index cache: `$XDG_CACHE_HOME/reverie/library_index.json`
- Extracted cover art: `$XDG_CACHE_HOME/reverie/covers/`
- Saved playlists: `$XDG_DATA_HOME/reverie/playlists/*.json`
- Last session state: `$XDG_DATA_HOME/reverie/session.json`

## Architecture

- `src/player/` — `libmpv2` backend, gapless prefetch, queue, shuffle, repeat, and FFT visualizer
- `src/library/` — recursive scanner, `lofty` metadata/cover extraction, title/artist normalization, JSON cache, fuzzy search
- `src/ui/` — `ratatui` layout, overlays, customizable themes, and panic-safe `TerminalGuard`
- `src/input/` — keyboard mode mapping and mouse hit-testing/drag state machine
- `src/mpris/` — `mpris-server` D-Bus adapter on a background Tokio thread
- `src/config/` — XDG paths, playlist persistence, and session resume

## Tests

```bash
cargo test
```
