# Slate

A native desktop client for [TIDAL](https://tidal.com), written entirely in Rust with a
[Slint](https://slint.dev) UI. No webview, no Node.

> **Slate is a fork and port of [SONE](https://github.com/lullabyX/sone) by lullabyX.**
> The backend (TIDAL client, audio engine, scrobbling, proxy handling, MCP server)
> comes from SONE; the Tauri + React frontend was replaced by a Slint UI and the logic
> that lived in the frontend (queue, shuffle/repeat, lyrics timing, themes) was ported to Rust.
> All credit for the original design and backend goes to lullabyX and SONE's contributors.
> Licensed under **GPL-3.0-only**, same as the original. Slate is **not affiliated with
> TIDAL**.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

**What's new:** [CHANGELOG.md](CHANGELOG.md) · **For AI agents:** [docs-assets/MCP.md](docs-assets/MCP.md) ·
**Downloads:** Linux AppImage and Windows installer on the
[releases page](https://github.com/legendarylolo318-cloud/slate/releases).

![Album page](docs-assets/album.png)

*Album page. Personal playlist names are hidden in this screenshot.*

## Features

- Sign in with a device code + QR code; session kept in an encrypted config (AES-256-GCM,
  key in the OS keyring).
- Home, Explore (genres, moods, new releases), Search (tracks, artists, albums, playlists,
  videos), Library (Loved Tracks and Loved Videos, albums, artists, mixes, playlists and
  folders, each sortable), Album / Artist / Mix / Playlist pages.
- Lazy, virtualised track lists (thousands of tracks stay smooth) and a bounded
  thumbnail cache.
- Queue panel, shuffle (order restored when turned off), repeat, history, autoplay radio,
  queue persisted across restarts. Drag tracks onto sidebar playlists, reorder your own
  playlists and the queue by dragging, and drag playlists into folders.
- Playlist tools: remove duplicates, compare two playlists and merge them, smart playlists
  (rules on loved tracks, artist, quality, year, date added…, kept on your computer),
  suggested tracks under your own playlists, "Other versions…" (remaster, live, explicit /
  clean, Dolby Atmos) with replace in place, export to CSV / M3U.
- Ctrl+F filter and quality chips (Lossless / Hi-Res / Atmos) on playlist, album, Loved
  Tracks and mix pages; Go to album / artist from any track.
- Synced lyrics (click a line to seek), full-screen lyrics (`F11`) over a blurred cover, full-screen player, adaptive mini-player window,
  music-video playback (can shrink into the player bar).
- Audio: GStreamer engine, gapless playback, optional crossfade (off by default),
  ReplayGain normalisation, maximum-quality cap with automatic
  fallback, exclusive and bit-perfect output (ALSA with DAC detection on Linux, WASAPI exclusive
  on Windows), Signal Path
  panel with a PRISTINE / MODIFIED verdict, a parametric equalizer and headphone crossfeed
  (`bs2b`; Light / Medium / Strong, off by default), and optionally the volume and equalizer
  remembered per output device.
- Scrobbling to Last.fm, Libre.fm and ListenBrainz; TIDAL play reporting (toggleable);
  Discord Rich Presence with your own text templates and per-playlist hiding.
- Multi-select in track lists (Ctrl / Shift click, Ctrl+A), smarter shuffle (no same artist or album
  back to back, optional), a per-track lyrics timing nudge, "Like current track" from a global
  shortcut or the tray, and an optional LLM "DJ mixer" (see below).
- Private session (Settings → Scrobbling): until you quit, nothing is scrobbled or reported.
- Keeps the computer awake while music plays, and the screen on only in full screen or for videos.
- HTTP / HTTPS / SOCKS5 proxy with fail-closed behaviour.
- MCP server (`127.0.0.1:5577`), off by default, with queue, search, playlist and context tools, an optional access token,
  read-only mode, in-app approval of destructive calls and an activity log with undo for AI
  agents: see [docs-assets/MCP.md](docs-assets/MCP.md).
- 16 theme presets (one of them High Contrast) plus your own themes (editor with contrast warnings, palette from the
  album cover, `.slatetheme` import / export), `theme.json` with live reload, interface scale.
- MPRIS and tray on Linux; media controls (SMTC), tray and sleep prevention on Windows (the
  Windows parts are built and tested in CI but have not been used on a real Windows desktop yet).
  Optional global shortcuts (Ctrl+Alt+Space / → / ←). Every shortcut can be rebound in
  Settings → Shortcuts; defaults: `Space` play/pause, `←/→` seek, `Ctrl+←/→` previous/next,
  `M` mute, `S` shuffle, `R` repeat, `Q` queue, `L` lyrics, `F` full screen, `/` search,
  `Ctrl+F` filter, `F11` full-screen lyrics, `Ctrl+Z` / `Ctrl+Shift+Z` queue undo / redo, `?` shortcut sheet.
- Personal tags (right-click → Tags…, a Tags page in the sidebar), queue undo / redo (`Ctrl+Z` /
  `Ctrl+Shift+Z`), and "Copy link" on any track.
- Resume points for long tracks: leave a track of 20 minutes or more part-way (a DJ mix, a live
  set, an audiobook chapter) and starting it again offers "Resume at mm:ss". Nothing seeks by
  itself; points are kept for 500 tracks and forgotten at sign-out.
- Queue "⋯" → Fill queue to… 15 / 30 / 45 / 60 / 90 minutes or a custom length: adds tracks from
  what is playing (or its track radio) after everything queued, as one undo step.
- Settings → General → Personal data: export your lyrics timing offsets and tags to one file and
  import it on another computer (import adds, never removes).
- Compact now-playing strip (right-click the mini-player button): a thin window with title,
  progress, play / pause and next, kept on top on X11 and Windows (a normal window on Wayland,
  where apps cannot keep a window on top).
- Queue "⋯" → Stop after this track, and optional desktop notifications on track change
  (Settings → General; Linux).
- Settings search, keyboard focus rings and Tab navigation, tooltips and screen-reader names on
  icon buttons, Reduce motion (Settings → Appearance; can follow GNOME's setting).
- Single instance with `tidal://` and `slate://` links, profile editing, a daily update check
  against this repository's releases (can be turned off).

## DJ mixer

Settings → Playback → DJ mixer (off by default). When your queue runs out, instead of dropping
straight to the radio, a chat model you configure picks the next genre, Slate searches TIDAL for
matching tracks and queues a block of them.

- **Bring your own model.** Any OpenAI-compatible `chat/completions` endpoint: OpenAI, OpenRouter,
  Ollama or something local. The titles and artists of the last 20 tracks are sent to it; nothing is
  sent while the DJ is off. Requests go through Slate's proxy settings.
- **Steer it.** The direction box takes plain words ("deeper into house"); "DJ up a block" asks for
  one now; "Test" checks the endpoint and says why it fails.
- **Fails soft.** Any error falls back to the usual radio, so the music does not stop.

Security, performance and feature-parity review results are in [REVIEW.md](REVIEW.md).

`slate --self-test --network` checks that GStreamer finds the plugins it needs and can
stream over HTTPS, then exits (useful for packaged builds).

## Build

Requirements: a recent stable Rust toolchain and GStreamer 1.20+ (1.24+ for gapless).
Headphone crossfeed needs GStreamer's `bs2b` plugin (part of gst-plugins-bad, built with
libbs2b); without it the setting hides itself.

### Arch Linux

```bash
sudo pacman -S --needed base-devel clang pkgconf rust gstreamer gst-plugins-base \
  gst-plugins-good gst-plugins-bad gst-libav alsa-lib dbus openssl fontconfig \
  libxkbcommon wayland libx11 vulkan-icd-loader
```

### Debian / Ubuntu

```bash
sudo apt install build-essential clang pkg-config libgstreamer1.0-dev \
  libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
  gstreamer1.0-libav libasound2-dev libdbus-1-dev libssl-dev libfontconfig1-dev \
  libxkbcommon-dev libwayland-dev libx11-dev libvulkan-dev
```

### Fedora

```bash
sudo dnf install gcc gcc-c++ clang pkgconf-pkg-config gstreamer1-devel \
  gstreamer1-plugins-base-devel gstreamer1-plugins-good gstreamer1-plugins-bad-free \
  gstreamer1-libav alsa-lib-devel dbus-devel openssl-devel fontconfig-devel \
  libxkbcommon-devel wayland-devel libX11-devel vulkan-loader-devel
```

### Windows

1. Install Rust with the **MSVC** toolchain (`rustup default stable-x86_64-pc-windows-msvc`)
   and the Visual Studio Build Tools (C++ workload).
2. Install the official GStreamer **MSVC 64-bit runtime and development** packages from
   <https://gstreamer.freedesktop.org/download/>, then set `GSTREAMER_1_0_ROOT_MSVC_X86_64`
   and add `%GSTREAMER_1_0_ROOT_MSVC_X86_64%\bin` to `PATH` and
   `%GSTREAMER_1_0_ROOT_MSVC_X86_64%\lib\pkgconfig` to `PKG_CONFIG_PATH` (pkg-config is required).
3. `cargo build --release`.

Release builds for Windows come from CI (`.github/workflows/release.yml`) as an installer
that also registers the `tidal://` and `slate://` links. ALSA-only options are hidden on
Windows; exclusive output uses WASAPI.

## Run

```bash
cargo run --release -p slate        # or ./target/release/slate
```

Settings and cache live in `~/.config/slate` (`%APPDATA%\slate` on Windows). Log level is
controlled with `SLATE_LOG` (default `info`), e.g. `SLATE_LOG=slate=debug,info`.

### Renderer

Slate tries Skia (Vulkan), then Skia (OpenGL), then FemtoVG, then the software renderer,
relaunching itself with the next one if a renderer fails to start, and logs the one in use.
Force one with Slint's variable, e.g. `SLINT_BACKEND=winit-femtovg` or
`SLINT_BACKEND=winit-software`. Cargo features: `renderer-skia-vulkan`, `renderer-femtovg`,
`renderer-software` (all on by default).

## Development

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Layout: `crates/slate-core` (all non-UI logic, no Slint) and `crates/slate-app` (Slint UI and
platform glue).
