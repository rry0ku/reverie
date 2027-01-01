# reverie

Music for the terminal. Fast, local, Vim-inspired, Linux-only.

`90 built-in themes · 60 FPS FFT visualizer · Kitty/iTerm2 cover art · Vim : command bar · Synced lyrics · MPRIS2`

![Home Screen](screenshots/home.png)

Local-first, zero telemetry — stays completely offline unless you explicitly enable online lyrics.

## Features

### 90 Themes & Visuals
- **90 built-in themes** grouped into switchable tabs: **Solid (18)**, **Classics (40)**, **Retro (14)**, and **Aesthetic (18)** — live preview, 4-color swatches, per-slot hue/lightness sliders, and `#RRGGBB` hex editor
- **Chameleon Mode (`M`)** — extracts dominant colors from the playing track's cover art and smoothly tints the TUI to match
- **60 FPS FFT visualizer (`v` / `V`)** — captures directly from PipeWire / PulseAudio (`30` / `45` / `60` FPS), zero CPU when toggled off
- **Crisp cover art** — native Kitty Graphics Protocol and iTerm2 inline images with zero-blink placement, plus half-block (`▀`) fallback for other terminals

### Zen View & Synced Lyrics
- **Zen view (`z`)** — opens an inline **what to show** menu next to the cover art: `lyrics`, `visualizer`, `lyrics + visualizer`, or centered **minimal (cover only)**
- **Synced lyrics (`L`)** — collapsible left-side panel automatically sized to each song's lines (also inline in Zen view), wrapped with dimmed past lines and bold italic active line; reads local `.lrc` sidecar files and embedded tags offline by default
- **Opt-in online lyrics** — toggleable (`o` or `:lyrics online on`) with **Auto** mode racing 6 providers in parallel (**Better Lyrics, Unison, LyricsPlus, KuGou, LRCLIB, YouTube Music**), 40ms line-sync polling, and instant runtime caching

### Vim-Inspired, Mouse-Friendly
- **Floating `:` command bar** — top-center Neovim-style Ex prompt with live ghost completion, scrollable wildmenu (`Tab` / `Shift+Tab`), fuzzy matching (e.g. `:nor` → `theme nord`), and `↑` / `↓` history
- **Command Palette (`Ctrl+P`)** — fuzzy-search every action, theme, EQ preset, and playlist
- **Full single-key shortcuts** — every regular keybinding still works without typing `:`, plus custom overrides in `$XDG_CONFIG_HOME/reverie/config.json`
- **Mouse support** — click, double-click, hover highlights, clickable header bar, drag progress/volume/EQ bars, drag queue items to reorder, and scroll wheel everywhere

### Fast Local Library
- Plays any local audio format supported by `mpv`/FFmpeg (`vo=null`, `audio-display=no`) with gapless playback
- **Instant startup** from an atomic JSON cache with cancellable background scanning and a quiet border spinner
- **Live folder watcher** — newly added, renamed, or deleted files show up automatically without restarting
- **Fuzzy search (`/`)** — multi-token matching across title, artist, album artist, album, filename, and combined `artist + title` with live match counts (`12 / 88`) and highlighted hits
- Columnar track table (`# · title · artist · time`), collapsible queue drawer (`Q`) with remaining duration, 6 views (`1`–`6`), sort modes (`S`), favorites (`f`), folder browser (`o`) with audio counts, inline `lofty` tag editor (`E`), and M3U/M3U8 playlists (`P`)

### Audio & Linux Integration
- **5-band equalizer (`e`)** with 8 presets and mouse-draggable sliders, ReplayGain (`y`), crossfade (`F`), A–B loop (`b`), sleep timer (`T`), mute (`m`), playback rate (`[` / `]`), and audio output switcher (`D`)
- **MPRIS2 D-Bus** (`org.mpris.MediaPlayer2.reverie`) with `MediaPlayer2`, `Player`, `TrackList`, and `Playlists` (degrades gracefully if D-Bus is unavailable)
- Optional desktop notifications (`N` via `notify-send` with cover art)
- **Reboot-clean caches** — covers and fetched lyrics live in `$XDG_RUNTIME_DIR/reverie/` so Linux clears them automatically on reboot
- **Two-step `:reset`** — stops playback and wipes all `reverie` caches, settings, and playlists after asking twice (never touches your music files)
- Panic-safe terminal restoration and low CPU event-driven redraws

## Screenshots

![Library, Visualizer & Now Playing](screenshots/player.png)

![Zen View — Cover Art & Synced Lyrics](screenshots/zen.png)

| 90 Themes & Customizer | Folder Browser |
| --- | --- |
| ![90 Themes & Customizer](screenshots/themes.png) | ![Folder Browser](screenshots/browser.png) |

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
| `j` / `k`, `Up` / `Down` | Move selection / scroll lyrics or help |
| `g` / `G` | Jump to top / bottom |
| `PageUp` / `PageDown` | Scroll by 10 items |
| `Q` / `Tab` | Toggle queue drawer (collapsed by default) |
| `v` / `V` | Toggle FFT visualizer / cycle FPS (`30` / `45` / `60`, default `60`) |
| `z` / `M` | Open Zen view menu / toggle Chameleon cover-art theme |
| `:` | Open floating Vim command bar (`Tab` complete, `↑`/`↓` history) |
| `Ctrl+P` | Open Command Palette (fuzzy-search commands, themes, EQ, playlists) |
| `Enter` | Play selected track / confirm menu item |
| `Space` / `x` | Play-pause / stop playback |
| `h` / `l`, `Left` / `Right` | Seek -5s / +5s |
| `n` / `p`, `>` / `<` | Next / previous track |
| `+` / `-` / `m` | Volume up / down / mute |
| `[` / `]` | Playback rate down / up |
| `s` / `r` / `b` | Toggle shuffle / cycle repeat (`off` → `all` → `one`) / A–B loop |
| `a` / `A` / `d` / `C` | Add to queue / play next / remove / clear queue |
| `J` / `K` | Reorder queue item down / up |
| `1`–`6` | Views: all / artists / albums / genres / favorites / history |
| `Backspace` | Back from artist / album / genre category |
| `S` / `R` / `f` | Cycle sort order / rescan library / toggle favorite (`♥`) |
| `i` / `E` | Track info (with cover art) / edit tags |
| `L` | Toggle collapsible left lyrics panel (inline inside Zen; `:lyrics` or Zen menu for online/provider/refetch) |
| `e` / `D` | 5-band equalizer / audio output switcher |
| `T` / `F` / `y` / `N` | Cycle sleep timer / crossfade / ReplayGain / desktop notifications |
| `/` | Fuzzy search library by artist, title, album, or filename |
| `o` | Open folder browser (`/` to fuzzy search folders) |
| `P` | Open playlists (`Enter` load, `c` new, `w` save, `d` del, `i` import M3U, `e` export M3U8) |
| `t` | Open 90 categorized themes (`←`/`→` category, `Enter` apply, `c` customize/hex) |
| `H` / `?` / `q` | Home screen / grouped help overlay / quit |

## Vim `:` Commands

Press `:` to open the floating top-center command bar. All regular single-key shortcuts continue to work.

- **Playback:** `:play`, `:pause`, `:stop`, `:next` (`:n`), `:prev` (`:p`), `:seek +30` / `:seek 1:45`, `:vol 65`, `:rate 0.85`, `:mute`, `:ab`
- **Queue & Modes:** `:shuffle [on|off]`, `:repeat off|one|all`, `:clear`, `:next-up`
- **Views & Sorting:** `:all`, `:artists`, `:albums`, `:genres`, `:fav`, `:history`, `:sort artist|title|album|time|recent|file`, `:rescan`
- **Audio & Visuals:** `:zen`, `:viz`, `:viz fps 60`, `:chameleon`, `:eq [preset]`, `:rg off|track|album`, `:sleep 30m|eot|off`, `:xfade 4`, `:device`
- **Themes & Playlists:** `:theme [name]`, `:pl load|save|del <name>`, `:pl export`, `:pl import`
- **Lyrics & App:** `:lyrics [online on|off | fetch | viz | auto|better|unison|lyricsplus|kugou|lrclib|ytmusic]`, `:info`, `:tag`, `:browse`, `:reset`, `:home`, `:help` (`:h`), `:q` (`:quit`)

## Mouse Controls

- **Click** a track to select; **double-click** to play
- **Click** header actions: `◈ reverie` (home), `▁▃▅ viz` (visualizer), `≡ queue` (toggle queue), `◈ theme` (themes), or `?` (help)
- **Click** `«`, `▶`/`⏸`, `»`, `⇄` (shuffle), or `↻` (repeat) in the now-playing bar
- **Click or drag** the progress bar to seek, volume bar to adjust, or EQ sliders to tune bands
- **Scroll wheel** over Library, Queue, Help, Lyrics, Zen menu, Themes, or Command Bar
- **Drag** queue items to reorder
- **Hover** highlights rows, Zen menu items, and controls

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
- `src/library/` — recursive scanner, live folder watcher, `lofty` metadata/cover extraction & tag editing, local + online lyrics loader, JSON cache, fuzzy search
- `src/ui/` — `ratatui` layout, native/half-block cover art (`art.rs`), overlays, 90 categorized themes, and panic-safe `TerminalGuard`
- `src/input/` — Vim `:` Ex-command parser, keyboard mode mapping (with custom overrides), and mouse hit-testing/drag state machine
- `src/mpris/` — `mpris-server` D-Bus adapter on a background Tokio thread
- `src/config/` — XDG & runtime paths, `config.json`, favorites, history, playlists (JSON/M3U8), session resume, and `:reset`

## Tests

```bash
cargo test
```

## License

MIT — see [LICENSE](LICENSE).
