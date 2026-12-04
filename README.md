<h1 align="center">Fullfold</h1>

<p align="center">
  <b>Fast, local-first web clipper and visual library that lives on your computer.</b><br>
  Built natively with Rust + GPUI: three-pane reading with highlights, an isolated visual gallery, anti-hotlink browser capture, and one-click export to Quiet.
</p>

<p align="center">
  English · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="macOS, Windows and Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Built with Rust and GPUI">
  <img src="https://img.shields.io/badge/extension-Chrome%20%7C%20Edge%20%7C%20Arc%20MV3-2f6feb" alt="Chrome, Edge and Arc MV3 Extension">
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Alpha">
</p>

<p align="center">
  <a href="#why-fullfold"><b>Why Fullfold</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#inspirations--credits">Inspirations</a> ·
  <a href="#quick-start"><b>Quick Start</b></a> ·
  <a href="#roadmap">Roadmap</a>
</p>

<!-- Hero screenshot slot: run `python3 scripts/frame_showcase.py <clips-window.png> docs/images/readme-clips.webp` and uncomment -->
<!--
<p align="center">
  <img src="docs/images/readme-clips.webp" width="100%" alt="Fullfold three-pane web clipper with Liquid Glass sidebar, cover-card feed, and Markdown reader with floating highlights.">
</p>
-->

> [!NOTE]
> Fullfold is under active early development. All data is stored locally as plain, readable folders (`item.json`, Markdown, offline HTML snapshots, and original images) — no account, no cloud lock-in, no subscription.

## Why Fullfold

**📁 Your clips and images are just local files.** No account, no cloud sync fees, no Docker containers. Every clipped article lives in a clean dated directory (`files/content.md`, `files/snapshot.html`, `files/inline/*`, and `item.json`) backed by a local SQLite FTS5 full-text index. Sync your library folder with iCloud, Git, or Syncthing — if you ever stop using Fullfold, every article and image stays intact on disk.

**⚡ Native Rust + GPUI with macOS Liquid Glass.** The entire desktop interface is GPU-rendered by Rust and [GPUI](https://www.gpui.rs/) — zero Electron, zero WebView overhead. On macOS, a translucent Liquid Glass sunken sidebar lets your desktop wallpaper breathe softly behind navigation while the reading and gallery canvases stay crisp and distraction-free.

**✨ Two focused spaces, one local library.** Web articles and visual references belong in different mental modes. Fullfold gives **Web Clips** and **Visual Gallery** completely isolated folders and tags, plus a companion browser extension that captures authenticated, anti-hotlink images directly in your browser tab and sends everything straight to your local library — or onward to [Quiet](https://github.com/s1dashu/quiet-md) in one click.

## Features

### Clip

<!--
<p align="center">
  <img src="docs/images/readme-extension.webp" width="100%" alt="Fullfold Capture MV3 extension clipping an article with live-DOM Defuddle extraction and pairing via Settings.">
</p>
-->

- **Live-DOM extraction**: The companion Chrome / Edge / Arc MV3 extension runs [Defuddle](https://github.com/kepano/defuddle) directly against the live page DOM (matching Obsidian Web Clipper's architecture), preserving real computed visibility, mobile layout heuristics, math, code blocks, and X / Twitter threads while preventing broken flexbox line wraps.
- **Anti-hotlink image localization**: Images are fetched inside your browser session with automatic Referer handling (WeChat, X / Twitter, Zhihu, Xiaohongshu) and AVIF / HEIC / SVG transcoding to PNG, stored locally so clipped articles never rot.
- **Zero-friction workflow**: Pair once via a 6-digit code in **Settings → Browser Extension** (`⌘,`), then clip via popup, context menu, or `Alt+Shift+S`, with an automatic offline retry queue when the desktop app is closed.

### Read

- **Three-pane resizable workspace**: Sunken Liquid Glass sidebar, compact full-bleed cover-card feed, and persistent Markdown reader with draggable splitters that remember your widths.
- **Zero-jump floating highlights & annotations**: Select text anywhere in an article to pop up a compact two-tier floating pill (5 highlight colors, note editor, copy) without shifting a single pixel of text. Review and jump to annotations from the right-hand drawer, or search across highlight quotes and notes.
- **Focused typography**: Tune font size (`⌘+` / `⌘-` / `⌘0`), line height, and column width in the reader or **Settings → Reader**, jump back to the original URL (`O`), inspect offline `snapshot.html`, or copy dual-format Markdown + HTML.

### Collect

<!--
<p align="center">
  <img src="docs/images/readme-gallery.webp" width="100%" alt="Fullfold Visual Gallery waterfall view with color filters, floating glass toolbar, and EXIF inspector.">
</p>
-->

- **Isolated visual space**: Dedicated folders and tags separate from Web Clips, with waterfall, justified rows, and list views plus smooth thumbnail density scaling.
- **Rich visual organization**: 12-color dominant palette filter, format filter, EXIF & color inspector, Spacebar lightbox preview with zoom/pan, and drag-and-drop filing from Finder or within the app.

### Connect

- **One-click export to Quiet.md**: Detects your local `quiet` CLI, lets you search or create target folders across Quiet libraries, optionally prepends your highlights & notes, normalizes inline/linked/spaced image paths automatically, and imports native Quiet rich documents (`.xml` + `.assets/`).
- **Unified Settings (`⌘,`)**: Manage browser extension pairing, Light / Dark / System appearance, reader typography with live preview, Quiet CLI defaults, and local library switching from one clean dialog.

## Inspirations & Credits

Fullfold stands on the shoulders of great desktop tools and open-source projects:

- **[Resurf](https://resurf.so/)** — inspired Fullfold's visual calm, full-bleed canvas, floating capsule toolbars, and local-first visual collection feel.
- **[Cubox](https://cubox.pro/)** — inspired the inbox-first web clipping workflow, three-pane reading layout, compact cover cards, and floating highlight & annotation experience.
- **[Momento](https://github.com/Seaony/Momento)** *(built with MyGo, MIT)* — inspired the local visual library structure, interaction polish, and restrained motion language.
- **[Quiet](https://github.com/s1dashu/quiet-md)** — fellow Rust + GPUI local-first app that inspired our Liquid Glass sunken sidebar, README clarity, and serves as a first-class rich-document export destination.
- **[Defuddle](https://github.com/kepano/defuddle)** *(MIT)* — powers our live-DOM article extraction in the browser extension.

## Quick Start

### 1. Build & Run the Desktop App

```bash
# Development run
cargo run -p fullfold-app

# Release build
cargo build --release -p fullfold-app
```

### 2. Build & Load the Browser Extension

```bash
cd extension
npm install
npm run build
```

1. Open `chrome://extensions` in Chrome / Edge / Arc and enable **Developer mode**.
2. Click **Load unpacked** and select `extension/dist`.
3. In Fullfold, press **`⌘,`** (or click **⚙** at the bottom-left of the sidebar) → **Browser Extension**, copy the 6-digit pairing code, and paste it into the extension popup.

### 3. Run Tests

```bash
cargo test --workspace
cd extension && npm test
```

## Architecture

```text
crates/
  core/       # fullfold-core: plain-file storage, SQLite FTS5 index, thumbnails, Quiet export
  bridge/     # fullfold-bridge: 127.0.0.1 local HTTP bridge with 6-digit pairing & token auth
  app/        # fullfold-app: native Rust + GPUI desktop UI (binary: fullfold)
extension/    # Chrome / Edge / Arc MV3 extension (live-DOM defuddle/full + anti-hotlink fetch)
scripts/      # Promotional screenshot framing tool (frame_showcase.py)
```

## Roadmap

- [x] Three-pane Web Clips reader with floating 5-color highlights & annotations
- [x] Isolated Visual Gallery (waterfall / rows / list, 12-color & EXIF filters, lightbox)
- [x] Live-DOM `defuddle/full` MV3 extension with anti-hotlink image localization
- [x] Native Quiet.md CLI rich-document export (`.xml` + `.assets/`)
- [x] Unified Settings (`⌘,`) with built-in extension pairing & macOS Liquid Glass sidebar
- [ ] Prebuilt signed macOS `.dmg` & Windows installer releases
- [ ] Full-page visual archive mode (optional self-contained styled snapshot)
- [ ] Smart saved filters & nested hierarchical tags
