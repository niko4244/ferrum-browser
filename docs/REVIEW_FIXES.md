# Ferrum review fixes — prioritized

Source: the `ferrum-swarm` run of 2026-12-26 (cell 14 of the lab notebook, model
`prime-intellect/intellect-4:free`, 4/4 roles: Architect, Engine Scout, UI Scout,
Test Critic). The Engine Scout and Test Critic texts were cut by the provider
mid-sentence.

The roles saw only the task text, with no source tree or architecture document,
so their findings are generic. Every item below was checked against the code on
`main`. Files and functions are real; test names are the tests to write.

Priorities:

- **P0** — a web page can hang or crash the browser, or read local files.
- **P1** — wrong state, lost data, large memory use, or missing tests for
  behavior that is already correct.
- **P2** — hardening and coverage that can wait.
- **Not applicable** — review items that do not match Ferrum today, so nobody
  spends time on them.

---

## P0 — fix first

### P0-1. Give JavaScript a loop and recursion budget

- **Reviews:** Engine Scout RES-6; Architect 19b; UI Scout C1.
- **Now:** `js::execute` (`crates/ferrum-core/src/js.rs`) runs scripts on a Boa
  `Context` with no limits. `while (true) {}` hangs the GUI (the load runs on
  the UI thread) and the CLI forever. The 25 s network timeout does not apply.
- **Fix:** on the context, set `runtime_limits_mut().set_loop_iteration_limit(..)`
  (for example 10 000 000), `set_recursion_limit(400)` and
  `set_stack_size_limit(..)`; Boa 0.22 has these setters. A trip then becomes a
  normal logged error in `page.console`, like other script errors.
- **File:** `crates/ferrum-core/src/js.rs` (`execute`).
- **Test:** `js.rs` `infinite_loop_is_stopped` — run `while (true) {}`; assert
  `execute` returns and `logs` holds a `[js error in script #1]` line.

### P0-2. Block `file:` links and subresources that come from web pages

- **Reviews:** Architect 10, 25; Test Critic release gate.
- **Now:** `resolve_href` (`crates/ferrum-core/src/layout.rs`) accepts the
  `file` scheme for links on any page, and `Engine::fetch_subresource`
  (`crates/ferrum-core/src/engine.rs`) accepts `file` for stylesheets and
  scripts. A page at `https://...` can use `<script src="file:///...">` to run
  a local file in the page, and a link to `file:///etc/passwd` renders the
  local file when clicked.
- **Fix:** allow the `file` scheme only when the current document is itself a
  `file:` URL, or when the user typed the URL in the address bar. In
  `resolve_href`, keep `file` only when the base URL scheme is `file`. In
  `fetch_subresource`, reject `file` when the base page URL is not `file`.
- **Files:** `crates/ferrum-core/src/layout.rs` (`resolve_href`),
  `crates/ferrum-core/src/engine.rs` (`fetch_subresource`).
- **Tests:**
  - `layout.rs` `resolve_href_blocks_file_from_web_pages` — from
    `https://example.test/`, `file:///etc/passwd` gives `None`; from
    `file:///tmp/a.html`, `b.html` still resolves.
  - `engine.rs` `web_page_cannot_load_local_script` — write a temp file with
    `console.log('LOCAL')`; render a page at `https://example.test/` with a
    `<script src="file://...">`; assert `page.console` has no `LOCAL`.

### P0-3. Stop reading a response body at the cap

- **Reviews:** Architect 19c, 21; Engine Scout RES-1.
- **Now:** `Engine::fetch` (`crates/ferrum-core/src/engine.rs`) calls
  `response.bytes()` and cuts to `max_bytes` (4 MB by default) after the whole
  body is in memory. The `file:` path reads the whole file with
  `std::fs::read` and cuts the same way. A cut body is also silent.
- **Fix:** read in chunks up to `max_bytes` (for example with `Read::take`),
  stop at the cap, set `truncated: bool` on the page, and add one console line
  such as `[ferrum] response cut at 4194304 bytes`. Use the same reader for
  `file:`.
- **Files:** `crates/ferrum-core/src/engine.rs` (`fetch`, `Fetched`,
  `Page`, `build_page`).
- **Test:** `engine.rs` `read_capped_stops_at_limit` — a helper over a
  `Cursor` with 10 000 bytes and a cap of 4096 keeps 4096 bytes, sets
  `truncated`, and reads at most 4097 bytes from the reader.

---

## P1 — next

### P1-1. Stop blocking the UI thread during a load

- **Reviews:** UI Scout C1, R1, T2; Architect 19a.
- **Now:** `FerrumApp::update` calls `apply_actions`, which calls
  `Browser::navigate_active`, which calls the blocking `Engine::navigate`
  (`crates/ferrum-gui/src/main.rs`). The window does not repaint for up to the
  network timeout, and there is no loading state.
- **Fix:** run the load on a worker thread and poll the result in `update`;
  show a "Loading…" status in `status_bar`; add a cancel flag so Back, Close
  and Reload can stop a slow load.
- **Files:** `crates/ferrum-gui/src/main.rs` (`update`, `apply_actions`,
  `status_bar`), `crates/ferrum-core/src/browser.rs`.
- **Test:** manual — load a local URL that sleeps 5 s; the address bar must
  still accept typing and the status bar must show "Loading…" before the page
  arrives.

### P1-2. Save the profile atomically, privately, and without secrets

- **Reviews:** Architect 8, 9, 11; Test Critic H5.
- **Now:** `Browser::save_profile` (`crates/ferrum-core/src/browser.rs`) calls
  `std::fs::write` on `~/.ferrum/profile.json` — a crash mid-write truncates
  bookmarks and history — and the file gets default permissions. URLs and
  titles are saved as-is, so `user:pass@` and `?token=` reach disk.
  `load_profile` already fails soft on a bad file (good) but says nothing.
- **Fix:** write `profile.json.tmp` in the same folder, `sync_all`, then
  `rename`; set `0o600` on the file and `0o700` on the folder on Unix; strip
  `user:pass@` from saved URLs; report a bad profile in the status bar.
- **Files:** `crates/ferrum-core/src/browser.rs` (`save_profile`,
  `load_profile`), `crates/ferrum-gui/src/main.rs` (`FerrumApp::new`).
- **Tests:** `browser.rs` `profile_save_is_atomic_and_private` (no `.tmp` file
  left; on Unix the file mode is `0o600`), `profile_scrubs_credentials`
  (saved file has no `user:pass@`), `corrupt_profile_keeps_state` (load a file
  with `{`; no panic, existing bookmarks stay).

### P1-3. Re-render tabs from stored HTML; drop hidden-tab pixels

- **Reviews:** UI Scout B4, C3; Architect 20; Engine Scout RES-5.
- **Now:** `Browser::activate` and `Browser::resize`
  (`crates/ferrum-core/src/browser.rs`) go through `load_tab` →
  `engine.navigate`, which fetches the URL again. After a resize, every tab
  switch re-downloads the tab. Every `Tab.page` also keeps its RGBA buffer: the
  GUI limit of 3840×14 000×4 is about 215 MB for one tab.
- **Fix:** on activate and resize, re-render from `tab.page.html` with
  `engine.render_html(&tab.url, &html, status)` (no network; error pages stay
  error pages). Keep `pixels` only for the active tab and rebuild it on
  activate.
- **Files:** `crates/ferrum-core/src/browser.rs` (`activate`, `resize`,
  `load_tab`), `crates/ferrum-gui/src/main.rs`.
- **Tests:** `browser.rs`, offline: `activate_after_resize_uses_stored_html` —
  load a temp file, delete it, resize at a new width, activate the tab; the
  page text is still there and the page is not an error page.
  `hidden_tab_pixels_are_released` — after a switch, the other tab has no
  pixels; switching back restores them.

### P1-4. Keep scroll position per tab and per history entry

- **Reviews:** Architect 5; UI Scout A3.
- **Now:** `page_viewport` (`crates/ferrum-gui/src/main.rs`) uses one
  `ScrollArea` id, `"ferrum_page_scroll"`, for all tabs. Switching tabs lands
  at the other tab's offset, and Back/Forward does not restore the entry's
  offset.
- **Fix:** store the offset in `Tab`, copy it into a history entry when an
  entry is pushed, restore it on Back/Forward, and salt the scroll area with
  the tab id.
- **Files:** `crates/ferrum-gui/src/main.rs` (`page_viewport`),
  `crates/ferrum-core/src/browser.rs` (`Tab`, `back`, `forward`).
- **Tests:** `browser.rs` `scroll_offset_round_trips_through_history` (set,
  navigate, back, offset restored); manual GUI check for the scroll bar.

### P1-5. Add tests for history rules that already hold

- **Reviews:** Test Critic H1–H4; Engine Scout HIST-1–HIST-3; UI Scout T1.
- **Now:** the code is correct but untested here: `back`/`forward` pop the
  optional stacks (no index panic); `navigate_active` clears the forward
  stack; `reload` passes `record_history = false`; a redirect records only the
  final URL. One small gap: `forward()` pushes to `back_stack` without the
  `MAX_SESSION_HISTORY` check.
- **Files:** `crates/ferrum-core/src/browser.rs`.
- **Tests:** `browser.rs` `back_and_forward_on_fresh_tab_return_false`,
  `new_navigation_after_back_clears_forward_stack`,
  `reload_keeps_history_length`, `back_stack_stays_capped_after_forward`.

### P1-6. Error pages: no silent retry on Forward, and add a Retry link

- **Reviews:** UI Scout A2, T3, R6.
- **Now:** an error page is stored as an ordinary entry with the failed URL.
  Forward to that entry runs `load_tab` again, which retries the network. The
  error page HTML (`Engine::error_page`, `crates/ferrum-core/src/engine.rs`)
  has no link, so there is no Retry control.
- **Fix:** add `error: bool` to `Page` and `HistoryEntry`; a traversal to an
  error entry shows the error page again without a network request; add a
  "Retry" link to the failed URL on the error page.
- **Files:** `crates/ferrum-core/src/engine.rs` (`error_page`),
  `crates/ferrum-core/src/browser.rs`.
- **Tests:** `engine.rs` `error_page_offers_a_retry_link` (`page.links` holds
  the failed URL); `browser.rs` `error_entry_is_marked_and_forward_does_not_refetch`
  (load `http://127.0.0.1:1/` on loopback, go to `about:blank`, go back, go
  forward; the entry keeps the error flag and the load counter does not move).

---

## P2 — hardening

### P2-1. Guard the recursive DOM walk in `dom.rs`

- **Reviews:** Architect 19d; Engine Scout RES-2.
- **Now:** `layout.rs` stops at `MAX_DEPTH = 96`, but `Document::copy_node`,
  `collect_text`, `collect_body_text` and `outer_html` in
  `crates/ferrum-core/src/dom.rs` recurse with no depth limit. Very deep input
  can overflow the stack before layout runs.
- **Fix:** make `copy_node` iterative, or cap depth (for example 512) and skip
  deeper children; add the same cap to the other walks.
- **File:** `crates/ferrum-core/src/dom.rs`.
- **Test:** `dom.rs` `deep_nesting_parse_does_not_overflow` — parse 20 000
  nested `<div>` elements on a thread with a 2 MB stack; assert `parse`
  returns and the node count is capped.

### P2-2. Cap DOM node count

- **Reviews:** Engine Scout RES-1; Architect 19a.
- **Now:** `max_bytes` caps input size (4 MB), but not node count. A small
  file of tiny tags still makes a large arena.
- **Fix:** stop adding nodes at a cap (start at 200 000) in `copy_node` and
  add one console line when the cap is hit.
- **File:** `crates/ferrum-core/src/dom.rs`.
- **Test:** `dom.rs` `node_cap_is_enforced`.

### P2-3. Keyboard shortcuts for the chrome

- **Reviews:** UI Scout T7 and cross-cutting notes.
- **Now:** `FerrumApp::update` (`crates/ferrum-gui/src/main.rs`) handles only
  Ctrl+L and Ctrl+R. Missing: Ctrl+T, Ctrl+W, Ctrl+Tab / Ctrl+Shift+Tab,
  Alt+Left / Alt+Right, and Esc in the address bar (back to the current URL).
- **Fix:** add `consume_key` checks next to the existing ones in `update`.
- **File:** `crates/ferrum-gui/src/main.rs`.
- **Test:** manual keyboard-only pass. `egui_kittest` is not a dependency, so
  no automated GUI test now.

### P2-4. Give selector matching a cost budget

- **Reviews:** Engine Scout RES-3.
- **Now:** `compute_style` (`crates/ferrum-core/src/css.rs`) checks every
  selector against every element with no work cap. Deep descendant selectors
  on a large DOM do quadratic work.
- **Fix:** measure first; if a 10 000-element document with 1 000 descendant
  selectors is slow, add a rule/selector cap and a warning line.
- **File:** `crates/ferrum-core/src/css.rs`.
- **Test:** `css.rs` or `layout.rs` `pathological_selectors_stay_under_budget`
  with a generous time bound in a release build.

### P2-5. Give the swarm the source index in its prompt

- **Reviews:** all four roles wrote that they had no source tree or
  architecture document.
- **Now:** cell 14 and `run_live` (`crates/ferrum-swarm/src/main.rs`) send only
  the task text, so roles return generic risks and guessed paths.
- **Fix:** add a `--context <file>` flag to `ferrum-swarm` (or append a short
  source index, for example crate and file names with key functions, to the
  task); use `docs/ARCHITECTURE.md` in cell 14.
- **Files:** `crates/ferrum-swarm/src/main.rs` (`parse_task`, `run_live`),
  `notebook/Ferrum_Browser_Lab.ipynb` cell `swarm-code`.
- **Tests:** `ferrum-swarm` `context_is_appended_to_task` (pure function,
  offline); manual re-run of cell 14 to see whether roles cite real files.

---

## Not applicable or already safe today

Checked against `main`; do not schedule work on these unless the feature lands.

- **History index panic and wrapped indexes** (Test Critic H1, Engine Scout
  HIST-1): `back` and `forward` use `Vec::pop` on the active tab's stacks and
  return `false` when empty. There is no `history.go(n)` and no
  `history.pushState` in the JS bridge (`js.rs`), so out-of-range indexes,
  `history.state` origin leaks, same-document entries, bfcache and scroll
  restore after script navigation have no code path.
- **Dangling in-flight loads after tab close** (Architect 13, Engine Scout
  TAB-1, TAB-4): `Engine::navigate` is synchronous. There are no worker
  threads, callbacks, or timers that fire later. Tab ids come from a monotonic
  `next_tab_id` and are not persisted.
- **Saved tab sessions, bfcache, iframes, workers, popups, cookies,
  `localStorage`, background timers** (Architect 6, 12, 17, 20, 22, 23;
  Engine Scout TAB-2, TAB-6): Ferrum has none of these. `setTimeout` runs its
  callback once, synchronously (`js::js_set_timeout`). The profile holds only
  bookmarks and a flat URL history.
- **Untrusted HTML in the chrome** (Architect 27): titles and URLs go to egui
  labels and buttons as plain text, not HTML, so a title with `<img onerror>`
  is inert. The error page escapes its title, message and URL with
  `escape_html`.
- **`Content-Length` integer wrap** (Architect 21): no `Content-Length` parse
  exists; the body length is a `usize`. The real problem is P0-3.
- **Redirect storms**: `reqwest` uses `Policy::limited(10)` and script
  redirects stop after 2 hops (`js_redirects_left`). History records only the
  final URL (matches Architect 4).
- **Layout recursion and framebuffer size**: `layout.rs` caps depth at
  `MAX_DEPTH = 96`; width is clamped to 320..3840 and page height is capped.
  The remaining memory cost is the buffer kept per tab (P1-3).
