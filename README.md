# Ferrum

**A browser shell and rendering engine written from scratch in Rust, inspired by Chrome's feature set.**

Ferrum is an early-stage research project. It fetches pages, builds a DOM, applies CSS, runs simple scripts, lays out text and boxes, paints pixels, and shows the result in a native desktop window. It is not a drop-in Chrome replacement and it is not affiliated with Google.

> **Status: prototype, not a daily driver.** Ferrum implements a small, honest slice of a browser. See [What is not here yet](#what-is-not-here-yet) and [docs/ROADMAP.md](docs/ROADMAP.md) before you compare it with Chrome.

## What it is

- **One Rust workspace, four crates.** The engine, headless CLI, desktop shell, and review swarm all live in this repository.
- **A real rendering pipeline.** Fetch with `reqwest` + rustls, parse HTML with html5ever via `scraper`, cascade a custom CSS engine, lay out block and inline flow, and rasterize glyphs with `fontdue` into an RGBA image.
- **Scripts through Boa.** Inline and external scripts run in a Boa JavaScript realm with a deliberately small browser bridge.
- **A usable desktop shell.** Tabs, back/forward/reload, an address bar, bookmarks, and clickable links in an `egui` window.
- **Built with an agent swarm, checked with REA.** Parallel coding agents built the shell, engine, docs, and swarm runner. REA (Reverse Engineer Anything) inspected the official Chrome package for architecture context. REA is a research method here, not a runtime dependency.

## Features

| Area | Status | Notes |
| --- | --- | --- |
| HTTP / HTTPS / `file://` navigation | Working | rustls TLS, gzip/brotli/deflate, redirects, address-bar search fallback, built-in error pages |
| New Tab and session history | Working | `ferrum://newtab`, back/forward stacks, reload, multiple tabs |
| HTML parsing | Working | html5ever's error-tolerant parser through `scraper` |
| DOM | Partial | Read-only tree. No live DOM mutation or layout updates from scripts |
| CSS | Partial | Custom parser and cascade: type/class/id/descendant selectors, grouping, `@media` nesting, inline styles, common colors, box, border, text, `font` shorthand, `display:none`, `display:inline-block`, `max-width` in px/em, `margin: auto` |
| JavaScript | Partial | Boa realm: `console.*`, `document.title`, `document.write`, `document.getElementById(...).textContent`, `document.body.children`, `insertAdjacentHTML`/`prepend`, `querySelectorAll`, `navigator.languages`, `location.href`, `alert`, synchronous `setTimeout`; no event loop, modules, `fetch`, or XHR |
| Layout | Partial | Block and inline flow, inline-block boxes with shrink-to-fit width, margins, padding, borders, `width`/`max-width` in px/em, auto-margin centering, text wrapping and alignment, lists as block flow with bullets |
| Painting | Working | Software RGBA rasterizer, DejaVu fonts bundled in `assets/fonts`, PNG export |
| Images / media | Not yet | No image decoding, video, audio, canvas, or WebGL |
| Forms and input | Not yet | Inputs are placeholders; no submission or validation |
| Cookies, storage, sessions | Not yet | No cookie jar, `localStorage`, or `IndexedDB` |
| Security model | Not yet | No sandbox, site isolation, CSP enforcement, or process-per-tab |
| DevTools / extensions | Not yet | No inspector, debugger, or extension APIs |
| Accessibility | Not yet | No accessibility tree or screen-reader integration |

## Architecture at a glance

```text
 address / click
       |
       v
 +-----------------+      +---------------------------+
 | Browser state   | ---> | Engine::navigate          |
 | tabs / history  |      | normalize -> fetch -> DOM |
 | bookmarks       |      | -> CSS -> JS -> layout    |
 +-----------------+      | -> paint -> Page          |
          ^               +-------------+-------------+
          |                             |
          |                             v
 +--------+--------+          +---------------------+
 | ferrum-gui      |  <------ | Page: HTML, text,   |
 | egui / eframe   |  texture | links, RGBA pixels  |
 +-----------------+          +---------------------+
          ^                             ^
          |                             |
 +--------+--------+          +---------+-----------+
 | ferrum-cli      |          | ferrum-core         |
 | headless browse |          | network, DOM, CSS,  |
 | screenshots     |          | JS, layout, paint   |
 +-----------------+          +---------------------+
          |
 +--------+--------+
 | ferrum-swarm    |  swarms-rs multi-agent review, optional LLM key
 +-----------------+
```

Read the full pipeline, public types, limits, and extension points in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Quickstart

Requirements: a recent stable Rust toolchain, a C compiler/linker, and (for the desktop window) a Linux X11 or Wayland session with OpenGL. The core engine and CLI need no browser runtime and no system fonts.

```bash
# Make cargo available in this shell (after rustup install)
source "$HOME/.cargo/env"

# Build the headless browser and the desktop shell
cargo build --release -p ferrum-cli -p ferrum-gui

# Fetch, render, and save a full-page PNG
cargo run -p ferrum-cli -- browse https://example.com --out screenshots/example.png

# Print the readable page text instead of an image
cargo run -p ferrum-cli -- browse https://example.com --dump-text

# Open the native desktop browser
cargo run -p ferrum-gui --release
```

The CLI accepts full URLs, bare host names such as `example.com`, local paths (relative or absolute) or `file://` URLs, and search queries. The GUI uses `ferrum://newtab` as its start page.

### Desktop profile

The GUI stores bookmarks and history in `~/.ferrum/profile.json`. Delete that file to reset the profile. The file is plain JSON and is written when the GUI saves its profile.

### Fonts

DejaVu Sans, DejaVu Sans Bold, and DejaVu Sans Mono are bundled under `assets/fonts` so the engine works on machines with no system fonts. Set `FERRUM_FONT_DIR` to override the directory, or pass `font_dir` in `EngineConfig`.

### Agent swarm runner

`ferrum-swarm` wraps a `swarms-rs` review swarm around the project. `brief` prints the shared task brief without an API key. `run` executes the swarm and needs an OpenRouter key (or another provider configured for the runner).

```bash
# Show the swarm brief; no credentials needed
cargo run -p ferrum-swarm -- brief

# Run a multi-agent review with OpenRouter
FERRUM_SWARM_MODEL=openrouter/auto OPENROUTER_API_KEY=... \
  cargo run -p ferrum-swarm -- run --task "Review the navigation state machine for history bugs"
```

Keys belong in environment variables or project secrets, never in source files.

## REA analysis

REA (`rea-agents`, v7.2.0) was used during development to inspect the official Google Chrome Debian package and record evidence about its package layout and native entry points. The reviewed package is Chrome 159-era (`159.0.8154.112-1`). Raw summaries and evidence bundles are kept under [docs/research](docs/research). REA findings describe Chrome; they are not a source dependency and do not imply Chrome code is reused. Ferrum is an independent implementation.

## How this was built

Development used a small agent swarm with non-overlapping file ownership:

1. **Engine owner** built `ferrum-core` and the headless CLI.
2. **Shell owner** built `ferrum-gui` against the `ferrum-core` API.
3. **Swarm owner** built `ferrum-swarm` and the review pipeline.
4. **Research/docs owner** ran REA, wrote this README, the architecture and roadmap, and the Colab lab notebook.
5. **REA owner** inspected the Chrome artifact and recorded the evidence under `docs/research`.

The lab notebook at [notebook/Ferrum_Browser_Lab.ipynb](notebook/Ferrum_Browser_Lab.ipynb) can be opened in Google Colab to build the CLI, run tests, render pages, and inspect screenshots from a browser tab.

## What is not here yet

Ferrum does not have:

- full HTML5 or CSS specification coverage, real DOM mutation, or a browser event loop;
- inline-block boxes flow side by side: each one is laid out as its own centered or left-aligned line;
- text shaping or fallback fonts: bundled DejaVu covers Latin and Cyrillic, Arabic is unshaped, and CJK glyphs are missing;
- JavaScript modules, `fetch`, XHR, `postMessage`, or the Web APIs a modern site expects;
- image decoding, video, audio, canvas, WebGL, or iframe rendering;
- forms, input handling, cookies, storage, sessions, or authentication flows;
- a sandbox, process-per-tab isolation, site isolation, CSP enforcement, or a permission model;
- accessibility support, DevTools, extensions, or automated updates;
- tab crash isolation or a multi-process architecture.

Many real sites will render partially or show an error page. That is expected at this stage. [docs/ROADMAP.md](docs/ROADMAP.md) lists the work needed to move from prototype toward a daily driver.

## Ferrum compared with Chrome

| Capability | Chrome | Ferrum today |
| --- | --- | --- |
| Rendering engine | Blink, 20+ years of standards work | Small from-scratch block/inline engine |
| JavaScript | V8 with full web platform APIs | Boa with a tiny bridge; no event loop or network APIs |
| Process model | Multi-process, sandboxed, site-isolated | Single process, no sandbox |
| CSS / HTML coverage | Very broad, continuously tested against WPT | Deliberately partial subset |
| Media / graphics | Images, video, audio, canvas, WebGL, GPU compositing | Text and boxes only; CPU rasterizer |
| Networking | Cookie jar, cache, HTTP/2+, QUIC, proxies | Basic HTTP(S) GET, redirects, same-origin subresources |
| Extensions / DevTools | Mature ecosystems | None |
| Accessibility | Full platform accessibility trees | None |
| Security updates | Dedicated launch process | Research prototype; no security response process |

Chrome is the product of a large, long-running engineering organization. Ferrum is a clean-room learning and research project with a small working core.

## Repository map

```text
ferrum-browser/
├── assets/fonts/            # bundled DejaVu fonts
├── crates/
│   ├── ferrum-core/         # engine: fetch, DOM, CSS, JS, layout, paint, browser state
│   ├── ferrum-cli/          # headless browser command
│   ├── ferrum-gui/          # egui/eframe desktop shell
│   └── ferrum-swarm/        # swarms-rs review swarm runner
├── docs/
│   ├── ARCHITECTURE.md
│   ├── ROADMAP.md
│   └── research/            # REA evidence and notes
├── fixtures/                # local demo pages
├── notebook/                # Colab lab notebook
├── Cargo.toml               # workspace
└── README.md
```

## License

MIT. See [LICENSE](LICENSE).
