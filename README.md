# reverie

Music for the terminal. Fast, local, Vim-inspired, Linux-only.

![Home Screen](screenshots/home.png)

## Features

- Pure TUI with an ANSI block-art *reverie* home screen and folders-only browser (with `/` fuzzy search)
- Play any local audio format supported by `mpv`/FFmpeg (`vo=null`, `audio-display=no`)
- Recursive library scanning with smart song/artist categorization (strips trailing YouTube IDs and splits `Artist - Title` patterns) and an atomic JSON metadata cache
- Columnar track table (`# · title · artist · time`) with a collapsible queue drawer
- Library views: All (`1`), Artists (`2`), Albums (`3`), Genres (`4`), Favorites (`5`), and Play History (`6`)
- Sort by artist, title, album, duration, date added, or filename (`S`), plus live rescan (`R`)
- Favorites (`f` with subtle `♥` indicator), inline tag editor (`E` via `lofty`), and track info popup (`i`) with terminal half-block (`▀`) album art
- Offline synced `.lrc` / embedded lyrics viewer (`L`) with opt-in online lookup (**Auto** + Better Lyrics, Unison, LyricsPlus, KuGou, LRCLIB, YouTube Music) cached only in runtime memory and cleared on reboot
- Audio controls: mute (`m`), Play Next (`A`), clear queue (`C`), A–B loop (`b`), sleep timer (`T`), crossfade (`F`), ReplayGain (`y`), 5-band equalizer (`e`), and audio output device switcher (`D`)
- Adaptive Cover-Art Theming ("Chameleon Mode", `M`) — smoothly tints the TUI to match the playing track's album art
- Focus / Zen "Now Playing" View (`z`) — big crisp native cover art, synced lyrics, and soft visualizer
- Vim `:` floating top-center command bar (`noice.nvim` style) — Ex commands with live ghost-completion, dropdown wildmenu, `Tab` completion, and `↑`/`↓` history (all existing keys preserved)
- Command Palette (`Ctrl+P`) — fuzzy-search every action, theme, EQ preset, and playlist
- Zero-Latency Startup + Background Scanning — opens instantly from cache with a quiet border spinner
- Toggleable PipeWire / PulseAudio FFT visualizer (`30` / `45` / `60` FPS, zero CPU when toggled off)
- 24 customizable themes with live preview, per-slot hue/lightness sliders, and `#RRGGBB` hex editor
- Saved playlists with M3U / M3U8 import (`i`) & export (`e`), synced with MPRIS2
- Optional desktop notifications (`N` via `notify-send` with cover art)
- Custom normal-mode keybindings in `$XDG_CONFIG_HOME/reverie/config.json`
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
git clone https://github.com/rry0ku/reverie.git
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
| `z` / `M` | Toggle Zen view / Chameleon cover-art theme |
| `:` | Open floating Vim command bar (`Tab` complete, `↑`/`↓` history) |
| `Ctrl+P` | Open Command Palette (fuzzy-search commands, themes, EQ, playlists) |
| `Enter` | Play selected track |
| `Space` | Play / pause |
| `x` | Stop playback |
| `h` / `l`, `Left` / `Right` | Seek -5s / +5s |
| `n` / `p`, `>` / `<` | Next / previous track |
| `+` / `-` | Volume up / down |
| `[` / `]` | Playback rate down / up |
| `s` / `r` | Toggle shuffle / cycle repeat (`off` → `all` → `one`) |
| `a` / `A` / `d` / `C` | Add to queue / play next / remove / clear queue |
| `J` / `K` | Reorder queue item down / up |
| `1`–`6` | Views: all / artists / albums / genres / favorites / history |
| `Backspace` | Back from artist / album / genre category |
| `S` / `R` | Cycle sort order / rescan library |
| `f` | Toggle favorite (`♥`) |
| `i` / `E` | Track info (with cover art) / edit tags |
| `L` | Toggle synced `.lrc` / embedded lyrics |
| `m` / `b` | Toggle mute / cycle A–B loop |
| `e` / `D` | 5-band equalizer / audio output switcher |
| `T` / `F` / `y` | Cycle sleep timer / crossfade / ReplayGain |
| `N` | Toggle desktop notifications |
| `/` | Fuzzy search library (`Esc` closes, typed keys go to search box) |
| `o` | Open built-in folder browser (`/` to fuzzy search folders) |
| `P` | Open playlists overlay (`Enter` load, `c` new, `w` save, `d` del, `i` import M3U, `e` export M3U8) |
| `t` | Open themes menu (24 presets with live preview + `c` customizer/hex editor) |
| `H` | Return to the *reverie* home screen |
| `?` | Toggle help overlay |
| `q` / `Ctrl+C` | Quit |

## Vim `:` Commands

Press `:` to open the floating top-center Vim command bar (all regular single-key shortcuts continue to work). Supports live ghost-completion, Neovim-style wildmenu (`Tab` / `Shift+Tab`), fuzzy partial matching (e.g. `:nor` → `theme nord`), and command history (`↑` / `↓`):

- **Playback:** `:play`, `:pause`, `:stop`, `:next` (`:n`), `:prev` (`:p`), `:seek +30` / `:seek 1:45`, `:vol 65`, `:rate 0.85`, `:mute`, `:ab`
- **Queue & Modes:** `:shuffle [on|off]`, `:repeat off|one|all`, `:clear`, `:next-up`
- **Views & Sorting:** `:all`, `:artists`, `:albums`, `:genres`, `:fav`, `:history`, `:sort artist|title|album|time|recent|file`, `:rescan`
- **Audio & Visuals:** `:zen`, `:viz`, `:viz fps 60`, `:chameleon`, `:eq [preset]`, `:rg off|track|album`, `:sleep 30m|eot|off`, `:xfade 4`, `:device`
- **Themes & Playlists:** `:theme [name]`, `:pl load|save|del <name>`, `:pl export`, `:pl import`
- **App:** `:lyrics [online on|off | fetch | auto|better|unison|lyricsplus|kugou|lrclib|ytmusic]`, `:info`, `:tag`, `:browse`, `:reset`, `:home`, `:help` (`:h`), `:q` (`:quit`)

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

- Config & keybindings: `$XDG_CONFIG_HOME/reverie/config.json`
- Theme config: `$XDG_CONFIG_HOME/reverie/theme.json`
- Library index cache: `$XDG_CACHE_HOME/reverie/library_index.json`
- Ephemeral cover art & lyrics cache (auto-cleared on reboot): `$XDG_RUNTIME_DIR/reverie/{covers,lyrics}/` (fallback: `/tmp/reverie-runtime/`)
- Saved playlists & M3U8 exports: `$XDG_DATA_HOME/reverie/playlists/`
- Favorites: `$XDG_DATA_HOME/reverie/favorites.json`
- Play history: `$XDG_DATA_HOME/reverie/history.json`
- Last session state: `$XDG_DATA_HOME/reverie/session.json`

## Architecture

- `src/player/` — `libmpv2` backend, EQ, ReplayGain, audio devices, A–B loop, gapless queue, and FFT visualizer
- `src/library/` — recursive scanner, `lofty` metadata/cover extraction & tag editing, title/artist normalization, `.lrc` lyrics loader, JSON cache, fuzzy search
- `src/ui/` — `ratatui` layout, half-block cover art (`art.rs`), overlays, customizable themes, and panic-safe `TerminalGuard`
- `src/input/` — keyboard mode mapping (with custom overrides) and mouse hit-testing/drag state machine
- `src/mpris/` — `mpris-server` D-Bus adapter on a background Tokio thread
- `src/config/` — XDG paths, `config.json`, favorites, history, playlists (JSON/M3U8), and session resume

## Tests

```bash
cargo test
```
