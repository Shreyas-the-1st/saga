# Sága

A lightweight, local-first, keyboard-driven YouTube and media desktop client written in **Rust** and **Tauri (WebKitGTK)**, built specifically for daily driving on **Arch Linux + Hyprland**.

> **Transparency & Engineering Note:** Sága was designed, architected, debugged, and iteratively built in collaboration with **Gemini** (AI pair-programming). Every crate, SQLite schema, IPC handler, CSS grid layout, and Hyprland/Wofi integration was co-developed and tested directly on Arch Linux.

---

## Why Sága Exists

Electron-based desktop YouTube clients routinely consume hundreds of megabytes of RAM just to render a web wrapper. **Sága** keeps the native footprint tiny by pairing a pure-Rust backend (handling scraping, SQLite FTS5 indexing, SponsorBlock, DeArrow, ReturnYouTubeDislike, encrypted sync, and `yt-dlp` subprocesses) with a zero-framework vanilla HTML/CSS/JS UI styled in a minimalist **Espresso & Cortado** palette (`#16110E`, `#231A16`, `#4E3B32`, `#9C7A63`, `#B3927B`, `#E6D8CC`).

---

## Features Built & Verified

### Core Playback & Distraction Control
* **Ad-Free & Algorithm-Free Viewing:** Direct stream extraction via [`rustypipe`](https://crates.io/crates/rustypipe) (with automatic `yt-dlp` fallback) — no Google login, tracking cookies, or algorithmic rabbit holes.
* **Hide Shorts Toggle:** Filters out YouTube Shorts across Home, Subscriptions, and Search results by default.
* **SponsorBlock Integration:** Automatically skips sponsor, self-promo, intro/outro, and interaction segments with non-intrusive toast notifications.
* **DeArrow Title Branding:** Replaces clickbait titles with community-submitted descriptive titles.
* **ReturnYouTubeDislike:** Displays community like/dislike sentiment alongside view counts.
* **Chapters, Comments & Searchable Transcripts:** Parses video chapters into clickable seek chips, loads top comments, enables WebVTT closed captions (`<track>`), and provides a keyword-searchable timestamped transcript drawer.
* **Persistent Bottom Mini-Player & PiP:** Navigating back to Home, Subscriptions, Playlists, or Downloads docks active playback into a bottom bar with rewind/play-pause/forward controls, live timestamps, and Picture-in-Picture (`PiP`) or external `mpv` popout.

### Local-First Library & Offline Media
* **Pre-Seeded & Custom Playlists:** Ships with **Study**, **Music**, and **Watch Queue** out of the box, supports creating custom lists directly from any thumbnail's **Add to playlist** menu, and allows `↑`/`↓` reordering plus sequential **Play All** auto-advance.
* **Automatic Playback Resume:** Saves watch timestamps every 5 seconds in SQLite so reopened videos resume where you left off, with progress bars rendered on thumbnails.
* **Offline Downloads Library:** One-click `yt-dlp` downloads (`MKV` video with SponsorBlock chapter markers or `Opus` audio) saved to `~/Videos/OpenTubeX` and `~/Music/OpenTubeX`, browsable and playable offline inside the **Downloads** tab.
* **SQLite FTS5 Watch History & Subscriptions:** Full-text search over local watch history, RSS-backed subscription feeds (with zero API quota limits), FreeTube `.db` NDJSON import, JSON backup export, and optional end-to-end encrypted vault sync.

### Keyboard Shortcuts & Hyprland Integration
| Shortcut | Action |
| :--- | :--- |
| `/` | Focus search bar (with live autocomplete suggestions) |
| `Space` | Play / Pause |
| `J` / `L` | Seek `-10s` / `+10s` |
| `M` | Mute / Unmute audio |
| `F` | Toggle fullscreen |
| `Ctrl + B` | Collapse / Expand sidebar |
| `?` | Toggle floating shortcut reference popover |

---

## Workspace Architecture

* `apps/otx-tauri/` — Tauri v2 desktop shell, IPC commands & Espresso UI
* `crates/otx-core/` — Shared domain models (`VideoItem`, `PlaylistSummary`, `SubtitleOption`, etc.)
* `crates/otx-db/` — SQLite persistence, FTS5 search, playlists & watch progress
* `crates/otx-extractor/` — RustyPipe scraper, VTT transcript parser, autocomplete & `yt-dlp`
* `crates/otx-integrations/` — SponsorBlock, DeArrow & ReturnYouTubeDislike API clients
* `crates/otx-player/` — External `mpv` IPC controller
* `crates/otx-sync/` — Encrypted snapshot push/pull client

---

## Build & Install (Arch Linux)

### Dependencies
`sudo pacman -S --needed rust cargo webkit2gtk-4.1 gtk3 openssl sqlite yt-dlp mpv`

### Compile & Install
`cargo build --release -p otx-tauri && install -Dm755 target/release/otx-tauri ~/.local/bin/saga`

Launch from terminal (`saga` or `saga "[https://youtu.be/](https://youtu.be/)<id>"`) or via Wofi (`Super + D` -> **Sága**).
