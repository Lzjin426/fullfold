<h1 align="center">Fullfold</h1>

<p align="center">
  <b>Fast, local-first web clipper and visual library that lives on your computer.</b><br>
  Built natively with Rust + GPUI: three-pane reading with highlights, an isolated visual gallery, anti-hotlink browser capture, and one-click export to Quiet.
</p>

<p align="center">
  <a href="https://fullfold.xyz"><b>Website &amp; Live Demo</b></a> ·
  English · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="macOS, Windows and Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Built with Rust and GPUI">
  <img src="https://img.shields.io/badge/extension-Chrome%20%7C%20Edge%20%7C%20Arc%20MV3-2f6feb" alt="Chrome, Edge and Arc MV3 Extension">
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Alpha">
  <img src="https://img.shields.io/badge/license-GPLv3-blue" alt="License: GPLv3">
</p>

<p align="center">
  <a href="#why-fullfold"><b>Why Fullfold</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#performance"><b>Performance</b></a> ·
  <a href="#inspirations--credits">Inspirations</a> ·
  <a href="#quick-start"><b>Quick Start</b></a>
</p>

<p align="center">
  <img src="docs/images/readme-clips.webp" width="100%" alt="Fullfold three-pane web clipper with native macOS Liquid Glass sidebar, cover-card feed, and Markdown reader with highlights.">
</p>

> [!NOTE]
> Fullfold is under active early development. All data is stored locally as plain, readable folders (`item.json`, Markdown, offline HTML snapshots, and original images) — no account, no cloud lock-in, no subscription.

## Why Fullfold

**📁 Your clips and images are just local files.** No account, no cloud sync fees, no Docker containers. Every clipped article lives in a clean dated directory (`files/content.md`, `files/snapshot.html`, `files/inline/*`, and `item.json`) backed by a local SQLite FTS5 full-text index. Sync your library folder with iCloud, Git, or Syncthing — if you ever stop using Fullfold, every article and image stays intact on disk.

**⚡ Native Rust + GPUI with macOS Liquid Glass.** The entire desktop interface is GPU-rendered by Rust and [GPUI](https://www.gpui.rs/) — zero Electron, zero WebView overhead. On macOS, a translucent Liquid Glass sunken sidebar lets your desktop wallpaper breathe softly behind navigation while the reading and gallery canvases stay crisp and distraction-free.

**✨ Two focused spaces, one local library.** Web articles and visual references belong in different mental modes. Fullfold gives **Web Clips** and **Visual Gallery** completely isolated folders and tags, plus a companion browser extension that captures authenticated, anti-hotlink images directly in your browser tab and sends everything straight to your local library — or onward to [Quiet](https://github.com/s1dashu/quiet-md) in one click.

## Features

### Clip

- **Live-DOM extraction**: The companion Chrome / Edge / Arc MV3 extension runs [Defuddle](https://github.com/kepano/defuddle) directly against the live page DOM (matching Obsidian Web Clipper's architecture), preserving real computed visibility, mobile layout heuristics, math, code blocks, and X / Twitter threads while preventing broken flexbox line wraps.
- **Anti-hotlink image localization**: Images are fetched inside your browser session with automatic Referer handling (WeChat, X / Twitter, Zhihu, Xiaohongshu, Weibo, Pinterest) and AVIF / HEIC / SVG transcoding to PNG, stored locally so clipped articles never rot.
- **Dedicated site adapters**: Zhihu questions / answers / columns, Weibo posts, Pinterest pins & boards, Sspai, Juejin and CSDN articles, and Feishu docs each get a tailored extractor that brings back full text, original-resolution images, and complete offline snapshots.
- **Site icons & broader formats**: Every clip records the site icon for cards and the inspector; inline SVG is rasterized on capture, and SVG / TIFF / BMP / ICO originals are stored with PNG derivatives.
- **Zero-friction workflow**: Pair once via a 6-digit code in **Settings → Browser Extension** (`Cmd+,` on macOS / `Ctrl+,` on Windows), then clip via popup, context menu, or `Alt+Shift+S`, with an automatic offline retry queue when the desktop app is closed.

### Read

- **Three-pane resizable workspace**: Sunken Liquid Glass sidebar (and native Windows 11 22H2+ Acrylic), compact full-bleed cover-card feed, and persistent Markdown reader with draggable splitters that remember your widths.
- **Clean Reading & embedded Web Snapshot**: Toggle seamlessly between distraction-free Markdown (with built-in KaTeX inline/block math typesetting) and a native embedded offline web snapshot (`WKWebView` on macOS, `WebView2` on Windows) that lazy-loads on demand and reclaims memory automatically when idle.
- **Zero-jump floating highlights & annotations**: Select text anywhere in an article to pop up a compact two-tier floating pill (5 highlight colors, note editor, copy) without shifting a single pixel of text. Review and jump to annotations from the right-hand drawer, or search across highlight quotes and notes.
- **Focused typography**: Tune font size (`Cmd/Ctrl +` / `-` / `0`), line height, and column width in the reader or **Settings → Reader**, jump back to the original URL (`O`), or copy dual-format Markdown + HTML.
- **Stable long-form scrolling**: Inline images reserve their exact place from the dimensions recorded at capture, so decoding never shifts blocks or your scroll position.

### Collect

<p align="center">
  <img src="docs/images/readme-gallery.webp" width="100%" alt="Fullfold Visual Gallery waterfall view with native macOS Liquid Glass sidebar, floating glass toolbar, and color/EXIF inspector.">
</p>

- **Isolated visual space**: Dedicated folders and tags separate from Web Clips, with waterfall, justified rows, and list views plus smooth thumbnail density scaling.
- **Rich visual organization**: 12-color dominant palette filter, format filter, EXIF & color inspector, Spacebar lightbox preview with zoom/pan, and drag-and-drop filing from Finder or within the app.

### Connect

- **One-click export to Quiet.md**: Detects your local `quiet` CLI, lets you search or create target folders across Quiet libraries, optionally prepends your highlights & notes, normalizes inline/linked/spaced image paths automatically, and imports native Quiet rich documents (`.xml` + `.assets/`).
- **Bundled `fullfold-cli` & AI Skill**: Ships a standalone CLI inside the app bundle for headless search, read, import, tagging, and Quiet export — ready for AI agents without opening the GUI.
- **Unified Settings (`Cmd+,` / `Ctrl+,`) & Verified Updates**: Manage browser extension pairing, translucent glass toggle, Light / Dark / System appearance, reader typography with live preview, CLI toggle, and SHA-256 verified in-app updates from one clean dialog.

## Performance

Measured on a reproducible **10,000-item mixed library** (5,000 real JPEGs + 5,000 clipped articles with highlights, including a 200 KB long article) with live foreground scrolling:

| Operation (10,000-item library) | macOS (Apple M5, 120 Hz) | Windows 11 (i5-14600KF, 144 Hz) |
|---|---:|---:|
| ⚡ Warm launch to interactive (`READY`) | **232 ms** (first frame 156 ms) | **602 ms** (first frame 166 ms) |
| 🔍 Filter / Tag / Folder query (P50) | **1.6 – 5.2 ms** | **3.5 – 8.2 ms** |
| 📄 Deep pagination (92% offset, P50) | **6.0 ms** (gallery **2.9 ms**) | **10.6 ms** (gallery **5.6 ms**) |
| 🔎 Full-text search (FTS5, P50) | **15.7 ms** (5,426 hits) | **27.1 ms** (5,426 hits) |
| 📖 200 KB article scrolling (P50 / P95) | **8.33 ms / 8.56 ms** | **7.06 ms / 14.04 ms** |
| 🖼️ 4,884-image waterfall scroll (P50 / peak RAM) | **8.33 ms / 221 MB** | **7.00 ms / 449 MB** |
| 📥 Ingest 1 MB Markdown article + index | **48 ms** | **38 ms** |

| | |
|---|---|
| macOS download (`.dmg`, ULMO) | ~16 MB (Apple Silicon `15.9 MB` / Intel `18.3 MB`) |
| Windows installer (`.exe`) / portable (`.zip`) | `17.3 MB` / `22.4 MB` |
| Runtime | Native Rust + GPUI; zero Electron; snapshot WebView lazy-loaded & auto-reclaimed |

<sub>macOS: Apple M5 / 24 GiB, macOS 27.3, 120 Hz Liquid Retina XDR (`ri_phys_footprint`). Windows: i5-14600KF / 34.2 GB / RTX 4060, 144 Hz (`PrivateUsage`). Full methodology, raw metrics, and one-command script (`python3 tools/perf/run.py --mode full`): [docs/PERFORMANCE-BENCH.md](docs/PERFORMANCE-BENCH.md).</sub>

## Inspirations & Credits

Fullfold stands on the shoulders of great desktop tools and open-source projects:

- **[Resurf](https://resurf.so/)** — inspired Fullfold's visual calm, full-bleed canvas, floating capsule toolbars, and local-first visual collection feel.
- **[Cubox](https://cubox.pro/)** — inspired the inbox-first web clipping workflow, three-pane reading layout, compact cover cards, and floating highlight & annotation experience.
- **[Momento](https://github.com/Seaony/Momento)** *(built with MyGo, MIT)* — inspired the local visual library structure, interaction polish, and restrained motion language.
- **[Quiet](https://github.com/s1dashu/quiet-md)** — fellow Rust + GPUI local-first app we learned a lot from, and a first-class rich-document export destination for Fullfold.
- **[Defuddle](https://github.com/kepano/defuddle)** *(MIT)* — powers our live-DOM article extraction in the browser extension.

## Quick Start

### Option A: Install from GitHub Releases (Recommended)

Download the latest packages from the [Fullfold website](https://fullfold.xyz) or [GitHub Releases](https://github.com/Lzjin426/fullfold/releases):

1. **Desktop App**:
   - **Windows (x64)**: Run `Fullfold-v*-windows-x64-setup.exe` for a per-user one-click install (no admin prompt; creates Start Menu & Desktop shortcuts; uninstall never touches your local library). A portable `Fullfold-v*-windows-x64.zip` is also available.
     > Alpha builds are not code-signed on Windows yet, so SmartScreen may warn about an unknown publisher on first launch: choose **More info → Run anyway**.
   - **macOS (Apple Silicon / Intel)**: Open `Fullfold-v*.dmg` and drag **Fullfold** into `/Applications`.
     > Because early alpha builds are ad-hoc signed (not yet Apple-notarized), run this once if macOS blocks the first launch:
     > ```bash
     > xattr -cr /Applications/Fullfold.app
     > ```
2. **Browser Extension (Chrome / Arc / Edge / Brave / Dia / Vivaldi)**:
   - Unzip `fullfold-extension-chromium-v*.zip` (no Node.js required).
   - Open `chrome://extensions` (or `edge://extensions` / `brave://extensions`) and enable **Developer mode**.
   - Click **Load unpacked** and select the unzipped `fullfold-extension` folder.
3. **Pair**: In Fullfold, press **`Cmd+,`** on macOS or **`Ctrl+,`** on Windows (or click **⚙** at the bottom-left of the sidebar) → **Browser Extension**, copy the 6-digit pairing code, and paste it into the extension popup.

### Option B: Build from Source

```bash
# Desktop app
cargo run --locked -p fullfold-app
# or release build (app + bundled CLI)
cargo build --release --locked -p fullfold-app -p fullfold-cli

# Browser extension (produces extension/dist)
cd extension && npm ci && npm run build
```

### Run Tests

```bash
cargo test --workspace --locked
cd extension && npm ci && npm test
```

## Architecture

```text
crates/
  core/       # fullfold-core: plain-file storage, SQLite FTS5 index, thumbnails, Quiet export
  bridge/     # fullfold-bridge: 127.0.0.1 local HTTP bridge with 6-digit pairing & token auth
  app/        # fullfold-app: native Rust + GPUI desktop UI (binary: fullfold)
  cli/        # fullfold-cli: bundled command-line tool for scripts and AI agents
  web/        # fullfold-web: wasm32 browser demo sharing the fullfold-app UI
extension/    # Chrome / Edge / Arc MV3 extension (live-DOM defuddle/full + anti-hotlink fetch)
website/      # Landing page and hosted wasm demo assets
release/      # Release version-asset registry (version-assets.json)
tools/perf/   # Reproducible 10k-library benchmark suite (macOS & Windows)
scripts/      # Self-check gates, real-window smoke, dual-platform packaging (see CONTRIBUTING.md)
```

## Privacy & anonymous usage statistics

Fullfold is local-first: your clips, images, notes, highlights, history, and vault paths never leave your computer, and there is no account or cloud sync. To understand whether the app is actually useful and where to spend effort, release builds send a tiny anonymous daily summary:

- **What is sent**: a random UUID v4 generated locally (not tied to your hardware, account, email, or license), the UTC date (`YYYY-MM-DD`), app version, operating system, CPU architecture, UI language, and a fixed whitelist of daily counts for basic actions: app open, clip saved, image saved, export to Quiet, export to Obsidian, external vault opened, and global search opened.
- **What is never sent**: page content, titles, notes, highlights, file paths, URLs, search queries, image data, IP addresses (the server does not read or store them), device IDs, usernames, or anything that identifies you. Update checks use `api.fullfold.xyz/v1/latest.json` (an edge cache of GitHub Releases) with only version / OS / arch headers; it never includes your random ID.
- **Dev / test builds never report**: debug builds, Fullfold Dev, unit tests, the wasm web demo, CI, and devtools/isolated test environments are hard-blocked before any local ID is generated or any request is made.
- **How to turn it off**: open **Settings → Advanced → Anonymous usage statistics** and switch it off. Turning it off immediately deletes `telemetry.json` (the local random ID and any unsent counts) and cancels pending sends. You can also set `DO_NOT_TRACK=1` or `FULLFOLD_NO_TELEMETRY=1` before launching the app. Turned off means zero telemetry requests, permanently.

The server code, schema, and tests are open source in [`services/telemetry-worker/`](services/telemetry-worker/) — inspect exactly what is accepted and stored.

## Recent updates

- **0.1.3** (Dec 16, 2026): independent image compare window, upgraded browser extension 0.2.8 (solid version), refinements to clipping annotations, Apple / iCloud Photos on Mac, customizable shortcuts and global paste, video download and playback improvements, faster external gallery loading, and fixes for blurry large images, quick-look jitter, list jumping, toolbar overlap, and extension screenshot offset / mis-capture.
  - **Independent image compare window**: drag a single image out of the main library, an external vault, or image details and release to open a pinned compare window; it also opens from the context menu or the details toolbar. On Mac, hold Option (⌥) before starting a drag to copy the original file to another app. The window supports zoom, pan, fit-to-window, actual size, and unpinning, and reuses the existing window when you open the same image again.
  - **Browser extension upgrade (0.2.8)**: the popup opens straight to clipping the current page, region capture, or picking page images, with the drag-to-save switch alongside and folders, tags, and site rules in the top-right settings. Turn on drag-to-save to drop an image onto the top-right light-blue-outlined “Save to Fullfold” target — it turns solid blue with “Release to save” when hot — or pick between high-resolution and all images (up to 50 per batch, with select-all / invert). Free-form region capture can copy to the clipboard or save directly to Fullfold; clear prompts distinguish saved, already in library, and unconfirmed results, guide retries for permission, clipboard, or update failures, and keep only failed or unconfirmed offline items retryable, including manual retry after automatic retries stop.
  - **Clipping annotation system refinements**: highlights, underlines, and wavy lines in eight colors, with margin notes aligned to the corresponding source text; Clean Reading and Web Snapshot show the same annotations and save an in-progress note before switching modes or articles. Resize body images from the four outer corner handles between 25% and 100% of the column width, double-click a corner to reset, open snapshot external links in the system browser with a way back, and browse export targets in an expandable tree with search that reveals parent folders.
  - **Apple / iCloud Photos on Mac**: view photos and videos you have granted access to, switch between All Photos and Favorites, and load cloud items on demand without modifying the system library.
  - **Customizable shortcuts and global paste**: shortcuts display platform-specific symbols, record new combinations by clicking, and warn on conflicts; global quick paste can save images or links copied in other apps, with shortcuts for search and showing/hiding the window where supported by the OS. F6 / Shift+F6 move focus between regions, Tab / Shift+Tab switch search scope while keeping the cursor in the field, and sidebar folders show their name and count in the top bar with a direct plus button for new folders.
  - **Video download and playback improvements**: download progress appears below the cover with a status dot and retry; articles, enlarged view, and gallery videos use native playback controls and resume from the same position when returning from enlarged view. External vaults show gallery video covers and durations, switching videos or closing previews stops the previous one, offscreen videos defer loading, and quitting waits for download tasks to stop and cleans temporary files.
  - **External gallery loading and performance**: Quiet, Obsidian, and local folders reuse recent browse results and scroll positions, with the sidebar showing the last count before refreshing in the background; Apple Photos browsing no longer queries original filenames per item, and rescans of other external vaults reuse already-read dimensions for unchanged images.
  - **Fixes for blurry large images and quick-look jitter**: high-resolution images retain the original being viewed in details and quick look while loading, static frames avoid repeated decoding and redraws, and closing or switching releases the previous large image's memory; image, video-cover, and album-preview caches are bounded and shrink when the app is in the background.
  - **Fixes for list jumping and toolbar overlap**: clicking blank space around a card no longer squeezes the column and keyboard navigation keeps a visible focus ring; narrow-window crowding among titles, counts, and buttons and dialog position jumps are reduced; long-article scrolling no longer hits a possible crash, multiple annotations in the same paragraph all display, collapsing margin notes clears their ticks, and quick library switching discards late results from the previous source.
  - **Fixes for extension screenshot offset and mis-capture**: region screenshots crop according to page zoom, discard a capture if the tab changes mid-capture, and ask you to reselect when scrolling or zooming invalidates the selection; result states separate saved, already-in-library, and unconfirmed, a second drag while saving warns that it is processing, and uncertain sources are not captured. macOS single-image drags share one preview to fix clipping and ghosting when dragging quickly back and out.
- **0.1.2** (Dec 15, 2026): bilingual Chinese and English UI, read-only viewing for external vaults, one-click export to Obsidian, redesigned global search and settings, a refreshed extension with auto-pairing, smoother image viewing and trackpad controls, macOS window and video fixes, and more reliable updates with transparent anonymous statistics.
  - **Highlights**: bilingual desktop and extension UI; color-based read-only browsing for Quiet, Obsidian, and local folders; unified Quiet and Obsidian export with inline subfolder creation; rebuilt minimalist global search and settings with a dedicated Shortcuts page; auto-pairing extension popup; smoother quick look and viewer zoom / drag / image reset.
  - **Fixes and platform**: fixed macOS transparent empty frames, Dock restore, and in-article video clicks, plus overlapping hover tooltips; update checks now use an official relay with automatic fallback, anonymous usage statistics can be turned off in Settings, and the web demo was refreshed with 63 showcase images.
- **0.1.1** (Dec 14, 2026): redesigned filter & color picker popup, lighter UI controls across settings and the inspector, plus Windows GUI & layout polish.
- **0.1.0** (Dec 14, 2026): in-flow video clipping & playback, global search, Quiet external-vault gallery, major reader and settings upgrades, plus the new website and live browser demo.
  - Added in-flow multi-video clipping with one-click download and auto-play, `Cmd/Ctrl+K` global search, in-reader find (`Cmd/Ctrl+F`), and read-only Quiet external-vault browsing with one-way export.
  - Hardened X and multi-site clipping, unified direct-original trackpad zoom, rebuilt five-tab settings with proxy & video engine setup, shipped extension 0.2.6 with offline queue, and launched [fullfold.xyz](https://fullfold.xyz).
- **0.0.5** (Dec 12, 2026): seven-site deep clipping, site icons, broader image formats, and a clipping-quality pass for marketing pages.
  - Added Zhihu, Weibo, Pinterest, Sspai, Juejin, CSDN and Feishu clipping with site icons, SVG / TIFF / BMP / ICO support, and up to 500 images per article.
  - Reserved image layout up front to prevent scroll jumps, restored hero images on marketing pages, and unified the app typography scale.
- **0.0.4** (Dec 11, 2026): auto-update with a sidebar capsule, an in-reader outline rail, card drag ghosts, redesigned Quiet export and extension popups, plus gallery box-selection.
  - The update entry becomes a sidebar capsule: downloads verify, install silently and restart, and failures persist; a Notion-style outline rail tracks your place in long articles.
  - Drag a box to multi-select gallery cards, Unsplash pages store camera metadata, and the extension popup gets a calmer neutral-gray redesign alongside the new Quiet export dialog.
- **0.0.3** (Dec 11, 2026): multi-platform clipping, four-colour Quiet highlights, a quick-look and detail gallery, and a clean split between the release and dev editions, plus a polish pass.
  - X / Xiaohongshu / Bilibili / WeChat clip full text, original images and offline snapshots; Space opens a quick look, double-click the detail view.
  - Four-colour Quiet highlights and annotations land on the right blocks; the sidebar is simplified and a per-user Windows installer joins the portable zip.
- **0.0.2** (Dec 8, 2026): web snapshots in the reader, a translucent Windows sidebar, math typesetting, a bundled CLI with an AI skill, plus a broad polish pass across the UI and update experience.
- **0.0.1** (Dec 4, 2026): the first public release: native three-pane web clipping and a visual gallery, a browser capture extension, Quiet export, and macOS / Windows / Linux builds.

Full notes for each version are on [Releases](https://github.com/Lzjin426/fullfold/releases).

## License

Fullfold is licensed under the [GNU General Public License v3.0](LICENSE).
