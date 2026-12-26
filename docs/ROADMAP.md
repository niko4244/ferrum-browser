# Ferrum roadmap

Ferrum today is a working **prototype**: a small rendering engine, a headless CLI, a native shell, and an agent-review runner. This roadmap is about turning that prototype into a browser people could use every day, in honest stages.

> **Perspective.** Matching Chrome is a multi-year, multi-hundred-engineer effort spanning rendering, JavaScript, networking, security, platforms, accessibility, tooling, and release operations. Ferrum does not claim that scale. The plan below focuses on one thing at a time: first make the small browser reliable and correct, then make it compatible with real sites, then make it safe and fast enough to trust with daily use.

## Guiding principles

1. **Correct over broad.** A smaller subset that renders predictably beats a large subset that silently breaks.
2. **Observable behavior.** Every stage should be testable offline with a fixture, a unit test, or a recorded page.
3. **No hidden scope.** If something is not implemented, the UI, console, or docs should say so instead of faking it.
4. **Security before real browsing.** Do not store real credentials or open untrusted sites at scale until isolation exists.
5. **Rust end to end, with scoped dependencies.** Keep the browser runtime in Rust. Use libraries for parsing, fonts, TLS, and the window, not an embedded browser engine.

## Where the project is now

- **Working:** fetch, DOM parse, partial CSS, a tiny JS bridge, block/inline layout, software paint, PNG export, tabs/history/bookmarks, native `egui` shell, Swarms review runner.
- **Partial:** selector and property coverage, script support, list rendering, error reporting.
- **Missing:** live DOM, event loop, images, forms, cookies/storage, sandboxing, accessibility, DevTools, extensions, tests beyond unit level.

---

## Phase 0 — Stabilize the prototype (weeks)

Goal: a reproducible, testable foundation and a trustworthy demo.

- [ ] **Green CI:** format check, `cargo check --workspace`, unit tests, and a headless smoke render on Linux, macOS, and Windows.
- [ ] **Fixture suite:** local HTML/CSS/JS pages under `fixtures/` with golden PNGs and text snapshots; keep tests offline.
- [ ] **Error surface:** show JS console output and truncation warnings in the GUI; add an `about:ferrum` diagnostics page with engine version and limits.
- [ ] **CLI stability:** document and test every flag; deterministic exit codes for network vs. render failures.
- [ ] **Load cancellation and responsiveness:** move loads off the UI thread, add a cancel token and timeout surfacing, and prevent a hung script from freezing the window.
- [ ] **JS instruction budget:** bound Boa execution (or interrupt on cancel/timeout) so an infinite loop cannot hang a load.
- [ ] **Resource limits:** make page/subresource byte caps configurable; report truncated responses instead of dropping the flag silently.
- [ ] **Parser robustness:** fuzz HTML, CSS, and URL normalization inputs; add property tests for text wrapping and selector matching.
- [ ] **Security posture:** write a SECURITY.md, add `cargo audit`/`cargo deny` to CI, and document that the prototype is unsandboxed.

Exit criteria: a clean clone builds and passes all offline tests with one command; a hung script or dead server cannot make the UI unresponsive; every known unsupported feature has a clear user-visible path.

## Phase 1 — Real DOM and an event loop (1–2 months)

Goal: pages that change after load.

- [ ] **Live DOM:** one arena shared by HTML parsing, JS bindings, style, and layout; stable node handles; attribute, class, and text mutations; `createElement`, `appendChild`, `removeChild`, `innerHTML` (sanitized by parser rules), `querySelector`/`querySelectorAll` for the supported selector subset.
- [ ] **Event system:** capture/bubble, listeners, `DOMContentLoaded`, `load`, `click`, `input`, `change`, `submit`, and keyboard events; remove the synchronous `setTimeout` shim.
- [ ] **Task queue:** timers, microtasks/promises, `requestAnimationFrame`, mutation observers, and a frame scheduler that coalesces re-layout and paint.
- [ ] **`MutationObserver` basics** and dirty-style/layout/paint invalidation.
- [ ] **Window and document APIs:** `window`, `history.pushState` (in-page), `URL`, `URLSearchParams`, `TextEncoder`, `atob`/`btoa`, `structuredClone`, `CustomEvent`.
- [ ] **Script modules and workers:** ES modules with a module graph; a dedicated worker thread with message passing.
- [ ] **Better diagnostics:** script source URLs and line numbers in console output, unhandled rejection reporting.

Exit criteria: a todo app, a small game loop, and a tabbed local fixture work with live DOM updates; a 5,000-node mutation benchmark suite exists; no page script can freeze the UI.

## Phase 2 — CSS and layout coverage for real pages (2–4 months)

Goal: ordinary articles, docs, and marketing pages render close enough to be readable and usable.

- [ ] **Selectors and cascade:** attribute and pseudo-class selectors, child/sibling combinators, `:not`, `:nth-child`, specificity layers, `!important` ordering, inheritance polish, custom properties and `var()`.
- [ ] **Box model:** percentage and viewport units, `min-*`, `box-sizing`, auto margins and centering, margin collapsing, overflow, `position: relative/absolute/fixed/sticky`, `z-index`.
- [ ] **Formatting contexts:** block, inline, inline-block, floats, Flexbox, then Grid; writing modes later.
- [ ] **Tables:** table layout algorithm sufficient for documentation and data pages.
- [ ] **Typography:** web fonts (`@font-face`), fallback stacks, synthetic italic/bold, small caps, line breaking for CJK, bidi/RTL via Unicode algorithms, text-decoration and selection painting.
- [ ] **Generated content:** `::before`/`::after`, list markers, counters, simple `content`.
- [ ] **Transforms and clipping:** 2D transforms, border radius, opacity groups, overflow clipping; GPU compositing behind a feature flag.
- [ ] **Differential tests:** fixture pages compared with a reference engine at a fixed viewport, with documented accepted differences; adopt relevant WPT subtests where feasible.

Exit criteria: a curated set of 50 real public pages renders without overlapping text or missing main content; CSS conformance is tracked as a number and does not regress; Flexbox and positioning fixtures pass golden checks.

## Phase 3 — Images, media, and richer painting (2–3 months)

- [ ] **Image pipeline:** PNG, JPEG, WebP, GIF, AVIF, SVG (subset or dedicated renderer), `srcset`/`sizes`, lazy loading, alt-text fallback.
- [ ] **Painting:** rounded/clipped backgrounds, shadows, gradients, opacity layers, better anti-aliasing (subpixel positioning, gamma-aware blending), partial damage repaint instead of full-page repaint.
- [ ] **Font rasterization:** hinting and shaping via a Rust shaping stack (`rustybuzz`/`harfbuzz_rs`, `fontdb`); system font discovery; emoji fallback.
- [ ] **Canvas 2D:** a basic software or GPU-backed implementation; defer WebGL/WebGPU until compositing is stable.
- [ ] **Media:** start with native HTML audio/video controls through a Rust media stack; no codec work in the browser core.
- [ ] **Scrolling and zoom:** viewport-based rendering so very long pages do not allocate a 12,000 px buffer; device-pixel-ratio scaling.
- [ ] **Downloads and file handling:** safe save flows, MIME sniffing, `Content-Disposition`, progress UI.

Exit criteria: image-heavy articles and photo galleries render correctly; smooth scrolling at 60 fps on a mid-range laptop; memory stays bounded on a 50,000 px page.

## Phase 4 — Networking and site compatibility (2–4 months)

- [ ] **HTTP client depth:** HTTP/2, optional HTTP/3, connection pooling, compression tuning, proxies, custom DNS, timeouts per phase, certificate error UX.
- [ ] **Cookies:** RFC-compliant jar, SameSite, Secure, HttpOnly, partitioning by top-level site, third-party cookie policy.
- [ ] **Storage:** `localStorage`, `sessionStorage`, IndexedDB subset, Cache API; per-origin quotas and clearing UI.
- [ ] **Caching:** HTTP cache semantics, revalidation, back/forward cache for pages.
- [ ] **Fetch/XHR/WebSocket/EventSource:** streaming response bodies, CORS preflight and enforcement, mixed-content blocking, referrer policy.
- [ ] **Content security:** CSP parser and enforcement, `X-Frame-Options`/`frame-ancestors`, HSTS, COOP/COEP basics.
- [ ] **Navigation policies:** popups, new-tab targeting, download vs. render decisions, `beforeunload`, history API integration, fragment scrolling.
- [ ] **Authentication UX:** HTTP auth prompt, client certificates later, password manager integration out of scope for the core.

Exit criteria: login flows on a test site work; cookies and storage survive restart and can be cleared per site; CORS/CSP fixtures pass positive and negative tests.

## Phase 5 — Processes, sandboxing, and security (3–6 months)

Goal: the minimum needed before real daily browsing of untrusted content.

- [ ] **Multi-process architecture:** browser process, renderer per site instance, GPU process, network service; define IPC with versioned messages and fuzz it.
- [ ] **Sandboxing:** OS-specific renderer sandbox (seccomp-bpf/namespaces on Linux, AppContainer/restricted tokens on Windows, seatbelt on macOS); no direct filesystem/network access from a renderer.
- [ ] **Site isolation:** one renderer per site, process swaps on cross-site navigation, origin-keyed agent clusters.
- [ ] **Attack-surface reduction:** no unsafe CSS/JS to native escape hatches; memory-safe parsers where practical; fuzzing for IPC, HTML, CSS, JS bridge, image decoders, and font parsing.
- [ ] **Permission model:** camera, microphone, geolocation, notifications, clipboard, file picker; per-origin prompts and persistence.
- [ ] **Private/incognito mode:** separate storage, cookies, and history that are discarded on close.
- [ ] **Safe Browsing-style warnings:** at minimum a local blocklist hook and clear TLS error pages; no Google service dependency.
- [ ] **Security release process:** private vulnerability reporting, advisories, supported-version policy, reproducible builds.

Exit criteria: a compromised renderer fixture cannot read files or open sockets; cross-site pages never share a renderer process; an external security review finds no critical design gaps in the IPC and sandbox boundaries.

## Phase 6 — Daily-driver UX (3–4 months, overlaps all phases)

- [ ] **Shell features:** tab restore and session recovery, tab search, pinning, drag/reorder, reopen closed tab, find-in-page, zoom, print/PDF export, reader mode as an optional local transform.
- [ ] **Navigation quality:** autocomplete from history/bookmarks, search-engine choice, keyboard-first navigation, focus rings, shortcuts parity where sensible.
- [ ] **Bookmarks and history UI:** import/export, folders or tags, search, clear-range dialog, profile manager with separate profiles.
- [ ] **Downloads UI, settings page, password-free profile encryption option.**
- [ ] **Localization and RTL shell layout.**
- [ ] **Accessibility:** platform accessibility trees for shell and page content, keyboard-only operation, screen-reader labels for chrome, high-contrast and reduced-motion support, automated axe-like checks on fixture pages.
- [ ] **Crash handling:** renderer crash page with reload, browser-process crash recovery, local crash reports with opt-in upload.

Exit criteria: a person can use Ferrum for a week of ordinary reading and internal tools without losing tabs or hitting a dead end; accessibility audit passes for the shell and main fixture flows.

## Phase 7 — Developer tools and extensibility (ongoing)

- [ ] **DevTools protocol:** inspect DOM/CSS, console, network waterfall with request/response details, JS debugger (pause, step, breakpoints), performance timeline. Reuse the Chrome DevTools Protocol shape where it lowers tooling cost.
- [ ] **Browser automation:** a stable local automation API (CDP-compatible subset or WebDriver-like) with explicit opt-in.
- [ ] **Extension platform:** design a capability-based, sandboxed API; MV3-style content scripts, background service workers, declarative permissions, store or sideload policy. Do not copy Chrome's extension APIs wholesale before the security model is ready.
- [ ] **User scripts / custom styling:** a safe subset without privileged access.
- [ ] **Developer docs and contribution guide:** architecture decision records, subsystem ownership, benchmarks dashboard, WPT/CSS conformance dashboard.

Exit criteria: a page can be debugged without attaching an external process; at least two real extensions (for example, a password-free content blocker and a tab manager) run under the capability model.

## Cross-cutting workstreams

- **Testing:** unit, golden-page, integration, fuzzing, differential rendering, performance benchmarks, and real-site smoke tests on a pinned schedule. Never gate core CI on live sites.
- **Performance:** startup time, navigation latency, layout/paint time, memory per tab, and animation smoothness are tracked from Phase 1 so regressions are visible.
- **Dependencies and licensing:** pin and audit third-party crates; keep licenses compatible with MIT; record REA or reference material separately from source.
- **Agent workflow:** parallel agents can own non-overlapping crates and docs, but a human-reviewed integration pass is required for API changes, security-sensitive code, and releases. Swarms and REA accelerate exploration; they do not replace tests.
- **Documentation:** keep README capability claims aligned with the table at the top of ARCHITECTURE.md and update this roadmap when a phase completes.

## Rough sequence

```text
Now ── Phase 0 ── Phase 1 ── Phase 2 ── Phase 3 ── Phase 4 ── Phase 5 ── Phase 6 ── Phase 7
      stable    live DOM  CSS/layout  images     network    sandbox    daily UX   tools/ext
      proto     events    flex/grid   media      cookies    multi-proc shell      devtools
```

These phases overlap in practice. Security design for Phase 5 should start during Phase 1 so live DOM and JS APIs do not assume an in-process trust boundary. The immediate next step after this prototype is **Phase 0 + the start of Phase 1**: fix responsiveness and script limits, add fixture/golden tests, then replace the snapshot JS bridge with a live DOM and a real event loop.
