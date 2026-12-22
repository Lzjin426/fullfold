<h1 align="center">Fullfold</h1>

<p align="center">
  <b>Fast, local-first web clipper and visual library that lives on your computer.</b><br>
  Built natively with Rust + GPUI: three-pane reading with highlights, an isolated visual gallery, anti-hotlink browser capture, and one-click export to Quiet.
</p>

<p align="center">
  <a href="https://fullfold.xyz"><b>Website &amp; Live Demo</b></a> ·
  <a href="https://github.com/Lzjin426/fullfold/releases/latest"><b>Download Latest</b></a> ·
  English · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="macOS, Windows and Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Built with Rust and GPUI">
  <img src="https://img.shields.io/badge/extension-Chrome%20%7C%20Edge%20%7C%20Arc%20MV3-2f6feb" alt="Chrome, Edge and Arc MV3 Extension">
  <a href="https://github.com/Lzjin426/fullfold/releases/latest"><img src="https://img.shields.io/github/v/release/Lzjin426/fullfold?sort=semver" alt="Latest release"></a>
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
- **Clipboard image prompt**: Copy an image and switch back to Fullfold; a compact top-right prompt offers to add it to Inbox. Detection is more reliable, and a failed add can be retried. Toggle it in **Settings → General → Clipboard**.
- **Zero-friction workflow**: Install in one click from the Chrome Web Store or Edge Add-ons in **Settings → Browser Extension** (`Cmd+,` on macOS / `Ctrl+,` on Windows), or pair once via a 6-digit code, then clip via popup, context menu, or `Alt+Shift+S`, with an automatic offline retry queue when the desktop app is closed.

### Read

- **Three-pane resizable workspace**: Sunken Liquid Glass sidebar (and native Windows 11 22H2+ Acrylic), compact full-bleed cover-card feed, and persistent Markdown reader with draggable splitters that remember your widths.
- **Clean Reading & embedded Web Snapshot**: Toggle seamlessly between distraction-free Markdown (with built-in KaTeX inline/block math typesetting) and a native embedded offline web snapshot (`WKWebView` on macOS, `WebView2` on Windows) that lazy-loads on demand and reclaims memory automatically when idle.
- **Zero-jump floating highlights & annotations**: Select text anywhere in an article to pop up a compact two-tier floating pill (8 highlight colors, note editor, copy) without shifting a single pixel of text. Underline-only highlights never cover text and support undo, and the floating right-hand panel jumps back to the source without shifting the reader toolbar; search covers highlight quotes and notes.
- **Video notes & enlarged annotations**: Save timestamped notes while watching, or annotate directly in the enlarged video view: playback pauses while editing and resumes when you finish.
- **Focused typography**: Tune font size (`Cmd/Ctrl +` / `-` / `0`), line height, and column width in the reader or **Settings → Reader**, jump back to the original URL (`O`), or copy dual-format Markdown + HTML.
- **Stable long-form scrolling**: Inline images reserve their exact place from the dimensions recorded at capture, so decoding never shifts blocks or your scroll position.

### Collect

<p align="center">
  <img src="docs/images/readme-gallery.webp" width="100%" alt="Fullfold Visual Gallery waterfall view with native macOS Liquid Glass sidebar, floating glass toolbar, and color/EXIF inspector.">
</p>

- **Isolated visual space**: Dedicated folders and tags separate from Web Clips, with waterfall, justified rows, and list views plus smooth thumbnail density scaling.
- **External libraries & iCloud Photos**: Browse local folders, Quiet, Obsidian, and Eagle vaults read-only, and browse iCloud Photos on Mac (All Photos and Favorites). Click **Live** in a photo’s large preview to play a Live Photo right in place; the system photo library stays read-only.
- **Rich visual organization**: 8-color dominant palette filter, format filter, EXIF & color inspector, Spacebar lightbox preview with zoom/pan, and drag-and-drop filing from Finder or within the app.

### Connect

- **One-click export to Quiet.md**: Detects your local `quiet` CLI, lets you search or create target folders across Quiet libraries, optionally prepends your highlights & notes, normalizes inline/linked/spaced image paths automatically, and imports native Quiet rich documents (`.xml` + `.assets/`).
- **Bundled `fullfold-cli` & AI Skill**: Ships a standalone CLI inside the app bundle for headless search, read, import, tagging, and Quiet export — ready for AI agents without opening the GUI.
- **Feedback with trackable replies**: In **Settings → Feedback**, submit bug reports or suggestions with up to three images by dragging or picking files. App and OS versions are attached automatically (no library content, clip text, local paths, or logs), and submissions stay on this device so you can follow their status and official replies, with times shown in local time.
- **Streamlined Settings (`Cmd+,` / `Ctrl+,`) & Verified Updates**: Manage browser extension pairing and one-click Chrome / Edge store install, translucent glass, Light / Dark / System appearance, reader typography with live preview, Agent/CLI access, external connections, and SHA-256 verified in-app updates from one cleaner dialog. Check storage usage and safely clear temporary files, or send an optional crash summary (version, OS, and error location only) after reopening following a crash.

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

Download the latest packages from the [Fullfold website](https://fullfold.xyz/#downloads) or [GitHub Releases](https://github.com/Lzjin426/fullfold/releases/latest):

1. **Desktop App**:
   - **Windows (x64)**: Run `Fullfold-v*-windows-x64-setup.exe` for a per-user one-click install (no admin prompt; creates Start Menu & Desktop shortcuts; uninstall never touches your local library). A portable `Fullfold-v*-windows-x64.zip` is also available.
     > Alpha builds are not code-signed on Windows yet, so SmartScreen may warn about an unknown publisher on first launch: choose **More info → Run anyway**.
   - **macOS (Apple Silicon / Intel)**: Open `Fullfold-v*.dmg` and drag **Fullfold** into `/Applications`.
     > Because early alpha builds are ad-hoc signed (not yet Apple-notarized), run this once if macOS blocks the first launch:
     > ```bash
     > xattr -cr /Applications/Fullfold.app
     > ```
2. **Browser Extension (Chrome / Edge and other Chromium browsers)**:
   - **Recommended one-click install**: add Fullfold from the [Chrome Web Store](https://chromewebstore.google.com/detail/cpkegbpikkfggldgplgdkjglnjbeemae) or [Edge Add-ons](https://microsoftedge.microsoft.com/addons/detail/fullfold%E6%8D%95%E8%8E%B7/gjgimgfdddeiegflfclcmkbiobaclaie); the store handles updates automatically.
   - If you loaded an older extension manually before, remove it on the browser's extensions page first, then install the store version to avoid two icons.
   - **Can't access the store? Manual install**: unzip `fullfold-extension-chromium-v*.zip` (no Node.js required), open `chrome://extensions` (or `edge://extensions`), enable **Developer mode**, click **Load unpacked**, and select the unzipped `fullfold-extension` folder. Manual installs do not auto-update.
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

- **0.1.8** (Dec 22, 2026)
  - **Disk Space & Crash Reporting.** See storage usage and safely clear temporary files in Settings, or send an optional report after an unexpected crash.
  - **Cleaner Reader Annotations.** Underline-only highlights never cover text and support undo, while the floating sidebar no longer shifts the toolbar.
  - **Streamlined iCloud Details.** The detail bar is down to 6 actions and supports drag-out comparison windows, with “From Clip” up front.
  - **No More Grid Flicker or Video Interruptions.** Switching from Clips to Gallery no longer flickers, Live Photos preview sharper, and opening video menus keeps playback running.
  - **Fixed macOS Update Hang & Input Issues.** Fixed update hangs and typing/IME candidate window misplacement after viewing snapshots.
  - **Other.** Improved extension clipping and in-app store links, plus fixes for QuickLook button overlap and other small issues.

All past updates are on [Releases](https://github.com/Lzjin426/fullfold/releases).

## License

Fullfold is licensed under the [GNU General Public License v3.0](LICENSE).
