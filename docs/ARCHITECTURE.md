# Ferrum architecture

This document describes the code that exists today. It is a prototype architecture, not a target architecture for Chrome parity. For the longer plan, see [ROADMAP.md](ROADMAP.md).

## Design in one paragraph

Ferrum separates **browser state** from **rendering**. `ferrum-core` owns both, behind a UI-neutral API. A load is a synchronous pipeline that turns a URL into a self-contained `Page`: metadata, readable text, clickable link regions, and an RGBA pixel buffer. The desktop shell and the headless CLI are thin layers over that API. No browser runtime, system font, or GPU is required to render a page.

## Crate map

| Crate | Responsibility | Depends on |
| --- | --- | --- |
| `ferrum-core` | Fetching, DOM, CSS cascade, JavaScript bridge, layout, rasterization, tabs/history/bookmarks | `reqwest`, `scraper` (html5ever), `boa_engine`, `fontdue`, `image`, `url`, `serde` |
| `ferrum-cli` | Headless `browse` command: render to PNG or dump page text; swarm-independent | `ferrum-core` |
| `ferrum-gui` | Native desktop shell in `egui`/`eframe` 0.31: tabs, toolbar, address bar, bookmarks, clickable rendered page | `ferrum-core`, `eframe` |
| `ferrum-swarm` | Optional multi-agent review workflow using `swarms-rs`; `brief` works offline, `run` needs an LLM provider key | `swarms-rs` |

REA is not a crate and not a runtime dependency. It is a development-time analysis tool used to produce the notes under `docs/research/`.

## Pipeline

```text
input (address bar, CLI argument, clicked link)
  |
  v
normalize_input
  |  empty -> ferrum://newtab
  |  explicit http(s)/file/about/ferrum -> keep
  |  absolute existing path -> file:// URL
  |  host-like token -> http(s)://...
  |  otherwise -> DuckDuckGo HTML search URL
  v
load_url
  |  fetch page bytes (reqwest + rustls, or std::fs for file://)
  |  built-in New Tab / about:blank pages
  |  HTTP >= 400 or network/scheme failure -> built-in error page
  v
build_page
  |  1. Document::parse: html5ever tree copied into an arena DOM
  |  2. base URL from <base href> (links only; never changes the page URL)
  |  3. collect_styles: <style> blocks and stylesheet <link>s, in document order
  |  4. collect_scripts: inline <script> and external src= scripts, in document order
  |  5. JS bridge: execute scripts in one Boa realm
  |       -> console lines, changed title, document.write output, location.href
  |       -> document.write output is injected before </body>, then DOM is re-parsed
  |       -> a location change becomes a guarded page redirect (at most 2 script hops)
  |  6. compute styles per element: user-agent defaults, matched CSS rules by
  |       specificity/source order, then inline style attribute
  |  7. layout_document: block boxes, line boxes, wrapped text runs, link regions
  |  8. paint_tree: software RGBA rasterization to a full-page image
  v
Page { url, title, status, html, text, console, links, width, height, pixels }
```

`Engine::navigate` never returns `Err`: network, scheme, and HTTP-status failures become a rendered error page, so callers always have something to display. Lower-level failures while building that error page fall back to a filled buffer.

### Browser state layer

`Browser` wraps an `Engine` and owns:

- `tabs: Vec<Tab>` and the active index; each tab holds its current `Page`, URL, title, and session back/forward stacks;
- `bookmarks: Vec<Bookmark>` and a capped global `history: Vec<HistoryEntry>`;
- the navigation operations `navigate_active`, `back`, `forward`, `reload`, `new_tab`, `open_in_new_tab`, `close_tab`, `activate`, and `resize`.

Session rules:

- Navigating to a different URL pushes the current URL onto the back stack and clears the forward stack.
- Navigating to the same URL reloads without clearing forward history.
- Back and forward move one entry between stacks and load it again.
- `ferrum://newtab` is not stored in back stacks or global history.
- The back stack is capped at 200 entries; global history at 500.
- Changing the viewport width marks pages stale; the active tab is reloaded and other tabs reload when activated.

## Public API surface (`ferrum-core`)

### `EngineConfig` and `Engine`

`EngineConfig` controls viewport `width`, `min_height`, `max_height`, `user_agent`, `timeout`, `max_bytes`, `enable_js`, and an optional `font_dir`. `Engine::new(config)` builds the HTTP client and loads the fonts. Key methods:

- `Engine::navigate(&self, input: &str) -> Page` — the safe entry point; always returns a page.
- `Engine::render_html(&self, url, html, status) -> Page` — render HTML already in memory; stylesheets and scripts still resolve against `url`.
- `Engine::error_page(&self, url, status, message) -> Page` — built-in offline error page.
- `Engine::normalize_input(&self, input: &str) -> String` — address-bar normalization.
- `Engine::set_viewport_width(&mut self, width: u32)` — clamp width and update the engine.
- `Engine::width(&self) -> u32`, `Engine::config(&self) -> &EngineConfig`.

### `Page`

```rust
pub struct Page {
    pub url: String,          // requested/effective page URL
    pub final_url: String,    // URL after any script navigation
    pub title: String,
    pub status: u16,
    pub html: String,         // serialized DOM after script writes
    pub text: String,         // readable body text, one block per line
    pub console: Vec<String>, // console/alert output and JS errors
    pub links: Vec<LinkArea>, // clickable rectangles in page pixels
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,      // RGBA8, row-major, top-down, straight alpha
}
```

Helpers: `Page::save_png(path)` and `Page::link_at(x, y) -> Option<&str>`.

### `LinkArea`

`LinkArea { x, y, width, height, href }` is emitted for every painted run inside an `<a href>` after the href is resolved against the document base URL. Empty links and `javascript:` links are dropped. `mailto:` and other unsupported schemes are not exposed as navigable links. Hit testing in the GUI maps a click on the rendered image to page coordinates and calls `link_at`.

### `Browser`, `Tab`, `Bookmark`, `HistoryEntry`

`Browser::new(engine)` opens one New Tab tab. `browser.active_tab()` exposes the current tab. `save_profile(path)` and `load_profile(path)` persist bookmarks and history as JSON, separate from the tab contents. Both are plain data types; the GUI decides when to save.

### `Document` and `Stylesheet`

`Document::parse(html, url)` builds an arena: nodes are indexed by `NodeId`, each with parent, children, and a `NodeKind`. It exposes element lookup, attribute lookup, text extraction, title, body text, outer HTML, and body HTML. `Stylesheet::parse(css)` and `Stylesheet::extend(css)` produce ordered rules; `compute_style(doc, node, sheet, parent)` returns the computed `Style`.

### `FontSet`, `layout_document`, `paint_tree`

`FontSet::load_default()` or `load_from(dir)` loads DejaVu Sans, Sans Bold, and Sans Mono and implements `TextMeasurer`. `layout_document(doc, sheet, width, measurer)` produces a `RenderTree` with a root `LayoutBox`, `content_height`, and link regions. `paint_tree(tree, fonts, min_height, max_height)` returns a `PaintOutput` with the RGBA buffer. `FontSet` is cloneable and cheap to share inside one engine; layout and paint borrow it.

### `js::execute`

`js::execute(base_url, initial_title, ids, elements, scripts) -> JsExecution` runs all scripts in one Boa `Context` and returns logs, an optional changed title, an optional changed location, and accumulated write output. `elements` is a snapshot list of page elements (`tag`, `id`, `class`, `lang`, body-child flag) that seeds a small JavaScript bootstrap. The bridge is intentionally small:

- `console.log/info/warn/error/debug` and `alert` append to the console list;
- `document.title` is read back after scripts run;
- `document.write` / `writeln` append raw HTML, injected before `</body>` and re-parsed;
- `document.body.children`, `document.querySelectorAll`/`querySelector` (tag, `#id`, `.class`), `document.createElement`, and `insertAdjacentHTML`/`prepend`/`appendChild` exist as snapshots built from `elements`; `insertAdjacentHTML` appends its HTML to the write buffer, so the insertion point and node position are approximate;
- `navigator.languages` is `['en-US', 'en']`;
- `document.getElementById(id)` returns a plain object with `id`, `textContent`, `innerText`, `innerHTML`, and an empty `style`; it is a snapshot, not a live node;
- `window.document`, `window.location`, `window.console`, global `location`, and `window.onload` exist;
- `setTimeout(fn, delay)` calls `fn` immediately (delay ignored) to keep loads deterministic and bounded.

Everything else in the web platform is absent. Unsupported globals or APIs produce script errors in `page.console`; they do not abort the page.

## Layout and painting

**Style computation.** `compute_style` starts from the parent's inherited properties, resets non-inherited ones, applies small user-agent defaults (body margin, heading sizes/margins, paragraph/list margins, link color/underline, bold/strong, pre/code mono, form control boxes), then applies matched stylesheet rules sorted by `(specificity * 100_000 + source order)`, then inline declarations. Selectors support type, class, id, universal, descendant combinators (including `>` treated as descendant), and grouping. Pseudo-classes other than `:root`, attribute selectors, sibling combinators, and at-rules other than `@media` nesting are ignored. Colors support hex, `rgb()`/`rgba()`, and a table of common names; other CSS functions are ignored. The `font` shorthand sets size, line height, weight, and monospace. `display: inline-block` boxes take their explicit width or a measured shrink-to-fit width; `margin: auto` and a parent's `text-align: center/right` place boxes horizontally. `width` and `max-width` accept px and em; percentages, `vh`/`vw`, and `height` are ignored.

**Layout.** Layout is a single recursive pass, depth-limited to 96. Each element becomes a `LayoutBox` with a border-box rectangle. Width is the available width minus horizontal margins, border, and padding, optionally clamped by `width` and `max-width`. Block children stack vertically; an inline-block child is laid out as its own block line with shrink-to-fit width and horizontal alignment from the parent's `text-align`. Inline-block boxes do not flow side by side. `RenderTree::visible_text()` collects the painted lines and becomes `Page::text`, so `display: none`, script, and style text never appears in it. Inline content is collected into text runs and wrapped greedily by word against the content width. Text alignment offsets wrapped lines. Line height is `font_size * line_height`; baselines sit at 76% of the line box. Each run records a link region when it belongs to an anchor. There is no float, flex, grid, positioning, table layout, margin collapsing, or percentage box width resolution.

**Painting.** The output buffer starts white. A pre-order walk paints backgrounds, borders (special-cased for `hr`), text lines, then children. Glyphs come from `fontdue` rasterization; coverage is alpha-blended per pixel. Bold and monospace select the bundled bold and mono fonts. Underlines are thin filled rectangles under the run. The final image height is `ceil(content_height + 8)` clamped to `min_height..=max_height`. The code is deterministic and single-threaded.

## Threading and concurrency model

- One page load runs synchronously on the calling thread. `ferrum-core` has no async runtime and no background workers.
- The GUI calls the same synchronous API from its UI loop. A slow page therefore pauses the window until the page or timeout completes; moving loads to a worker thread plus message passing is a roadmap item.
- JavaScript runs on the same thread as layout, in one Boa context per page load. There are no JS workers, shared memory, or parallel script execution.
- `reqwest::blocking` internally owns a small async runtime for I/O, but the engine waits for each fetch serially: page first, then styles/scripts in document order.
- `ferrum-swarm` is separate from the browser runtime. It uses an async runtime for its LLM workflow and never runs inside a page.
- The global program state is limited to browser state, the page, and a thread-local JavaScript bridge used only during a load. No browser state is shared across processes because there is only one process.

## Safety and resource limits

These limits keep a prototype load bounded. They are not a security boundary.

| Limit | Current behavior |
| --- | --- |
| Page/subresource bytes | Response bytes are kept up to `max_bytes` (default 4 MiB per fetch); CSS subresources cap at 2 MiB, scripts at 1 MiB. Larger bodies are truncated, not rejected. |
| HTTP timeout | 25 s total, 10 s connect by default (`EngineConfig::timeout` and client builder). |
| HTTP redirects | `reqwest` policy limited to 10 hops. |
| Script redirects | At most 2 navigations triggered by changing `location.href`. |
| DOM/layout recursion | Layout/style/inline traversal stops at depth 96. |
| Viewport width | `Browser::resize` clamps to 320..=3840 CSS px; layout enforces a minimum of 240 px. |
| Rendered height | Default 640..=12,000 px, clamping `content_height + 8`. |
| Session history | 200 entries per tab; 500 total history entries. |
| JavaScript execution | No wall-clock or instruction budget yet. A hostile or accidental infinite loop in a page script can block the load. Treat this as a known gap, not a sandbox. |
| Same-origin policy | No enforcement. Subresources are fetched without a CORS or CSP model; scripts execute with the same bridge on every origin. |

There is no process isolation, sandbox, permission prompt, certificate pinning UI, cookie isolation, download manager, or private browsing mode.

## Extension points

1. **New CSS properties and selectors** — add declaration handling in `css::apply_declarations`, user-agent defaults in `apply_user_agent_defaults`, and selector parsing/matching in `css.rs`. Add focused unit tests next to the existing color/selector/cascade tests.
2. **New layout modes** — extend `LayoutBox` and `layout_block`/`flush_inline` in `layout.rs`; painting already walks arbitrary nested boxes. Prefer adding a new box kind or child list over overloading text lines.
3. **Rasterizer features** — `render.rs` is independent of networking and DOM. Rounded backgrounds, images, borders, gradients, and transforms can be added there and tested from a synthetic `RenderTree`.
4. **DOM and JS bridge** — replace the snapshot objects in `js.rs` with live node handles backed by an `Rc<RefCell<...>>` DOM, then add an event loop and tasks. This is the largest prerequisite for modern sites.
5. **Networking policy** — add a shared cookie jar, per-origin policy checks, caching, and custom headers at `Engine::fetch`/`fetch_subresource`. Keep `Page` independent of the client so GUI and CLI stay unchanged.
6. **GUI shell** — `ferrum-gui` consumes only `Browser`, `Page`, and `LinkArea`. Tabs, keyboard shortcuts, find-in-page, download UI, and zoom can evolve there without changing the engine contract. Use `Browser::resize` when the content width changes.
7. **Swarm workflow** — `ferrum-swarm` is a client of `swarms-rs`; agent roles, tasks, and output handling can change without touching browser code. Keep provider keys in environment variables.
8. **REA** — new Chrome or site analyses belong under `docs/research` with raw evidence and a short interpretation. REA output is evidence for design choices, never a code dependency or a source of copied code.

## Error handling and diagnostics

- Errors are `BrowserError`, a cloneable string wrapper with `From` conversions for `reqwest`, `io`, `url`, and `image` errors.
- The error page is rendered offline at `ferrum://error`, then its `url`/`final_url`, title, and status are rewritten to the failing target.
- JavaScript syntax/runtime errors are collected in `Page::console` as `[js error in script #N] ...`.
- The serialized post-script DOM is available as `Page.html`; readable text as `Page.text`. The CLI exposes these and the PNG; there is no logging framework yet.
- `Engine::navigate` is total, so callers should inspect `page.status`, `page.title`, and `page.console` rather than expecting an error return.

## Testing

Unit tests live inside the modules they cover and use only local data: CSS parsing/matching/cascade, text wrapping and link extraction, a non-white pixel check with the bundled fonts, JS bridge execution and syntax-error capture, address/search normalization, offline HTML rendering, tab history/bookmarks, and browser resize behavior. No test requires network access. The GUI and swarm runner are checked by compilation first; GUI interaction and live LLM review are not covered by unit tests.
