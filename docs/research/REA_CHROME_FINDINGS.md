# REA findings: official Google Chrome Linux package

**Purpose.** Use REA (`rea-agents` 7.2.0) to inspect the shipped Google Chrome
artifact and turn what REA actually observed into architecture guidance for
Ferrum. REA is a reverse-engineering tool. This report records static evidence
from one package; it is not Chrome source code, and no Chrome binaries or source
are included in Ferrum.

## Inspected artifact

| Item | Observed value |
| --- | --- |
| Package | `google-chrome-stable_current_amd64.deb` |
| Package version | `159.0.8154.112-1` (upstream `159.0.8154.112-1`, amd64) |
| Package description | "The web browser from Google" |
| `.deb` bytes | 151,773,312 |
| `.deb` SHA-256 | `41145cd1d7b45a1e6138cb5dd57af3ceadd500693c011638c9befc8be8cede84` |
| Declared installed size | 469,732 KiB (from control metadata) |
| Source | Google's official download URL, fetched 2026-12-26 |

REA 7.2.0 ran on Node 24.22.1, Linux x64. The `.deb` was never installed and
its binaries were never executed.

## Extraction (without installing)

The full `.deb` exceeds REA's `inspect-deb-package` expansion budget. I extracted
selected members from `data.tar.xz` with `ar` and `tar` instead:

```bash
mkdir -p /tmp/ferrum-rea/extracted
cd /tmp/ferrum-rea/extracted
ar p ../chrome.deb data.tar.xz | tar -xJf - --wildcards \
  './opt/google/chrome/google-chrome' \
  './opt/google/chrome/chrome' \
  './opt/google/chrome/chrome-sandbox' \
  './opt/google/chrome/chrome_crashpad_handler' \
  './opt/google/chrome/product_logo_*.png' \
  && ls -lh opt/google/chrome
```

Extracted artifacts used for the evidence below:

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| `opt/google/chrome/chrome` | 311,631,176 | `7df67a50442c15712d49a3d39bb9425d9c634cd1cb3f507546de3177807e85c7` |
| `opt/google/chrome/chrome-sandbox` | 32,400 | `7d623d855628ce7b83b23cd1e9274ae29ab8033fb02dfeaf5a55e60f101d88e1` |
| `opt/google/chrome/chrome_crashpad_handler` | 2,039,704 | `16af5371b44169a0e72769963687af1276c850a0bc00ca6f5a70dcc9f98383c7` |
| `opt/google/chrome/google-chrome` | 1,034 | `aea09d69ce7f24d5901f6bfb15dd44d0c856e793e0a498f8d8393ec7d2c308ec` |

`google-chrome` is a Bourne-Again shell wrapper (not an ELF image). `chrome`,
`chrome-sandbox`, and `chrome_crashpad_handler` are ELF 64-bit PIE executables,
x86-64. Extracted files live only in `/tmp` and are not part of the repository.

## REA commands that succeeded

Run from the repository root. Each command writes a raw JSON record under
`docs/research/`.

```bash
# Main browser ELF: hardening properties
npx -y rea-agents@latest inspect-binary-hardening \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome \
  --max-file-bytes 350000000 --json \
  > docs/research/rea-chrome-hardening.json

# Main browser ELF: dependencies (default summary delivery)
npx -y rea-agents@latest inspect-elf-dependencies \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome \
  --max-file-bytes 350000000 --json \
  > docs/research/rea-chrome-elf-dependencies.json

# Same dependency analysis, complete record (250,261 bytes)
npx -y rea-agents@latest inspect-elf-dependencies \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome \
  --max-file-bytes 350000000 --detail complete --json \
  > docs/research/rea-chrome-elf-dependencies-full.json

# Sandbox helper hardening
npx -y rea-agents@latest inspect-binary-hardening \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome-sandbox --json \
  > docs/research/rea-chrome-sandbox-hardening.json

# Crash handler hardening
npx -y rea-agents@latest inspect-binary-hardening \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome_crashpad_handler --json \
  > docs/research/rea-crashpad-hardening.json

# Wrapper script strings (the wrapper is not an ELF/PE/Mach-O artifact)
npx -y rea-agents@latest inspect-file-strings \
  /tmp/ferrum-rea/extracted/opt/google/chrome/google-chrome --json \
  > docs/research/rea-launcher-file-strings.json

# Generic artifact inventory on the sandbox helper
npx -y rea-agents@latest inspect-artifact \
  /tmp/ferrum-rea/extracted/opt/google/chrome/chrome-sandbox --json \
  > docs/research/rea-sandbox-inspect-artifact.json
```

REA version check:

```bash
npx -y rea-agents@latest --version --json
# {"name":"rea-agents","version":"7.2.0", ... "platform":"linux","architecture":"x64", ...}
```

## What REA actually observed

### Main `chrome` ELF hardening

From `rea-chrome-hardening.json`, provider `rea-binary-hardening` v1:

| Property | State | REA basis |
| --- | --- | --- |
| PIE | enabled | `e_type` is `ET_DYN` and `DF_1_PIE` is set |
| NX | enabled | `PT_GNU_STACK` flags do not include `PF_X` |
| RELRO | enabled | `PT_GNU_RELRO` is present and `BIND_NOW` is set |
| Stack protector | enabled | Undefined symbol `__stack_chk_fail` is present |
| FORTIFY | enabled | Undefined symbol `__vsnprintf_chk` is present |
| CET IBT/SHSTK | disabled | CET GNU property note is absent |
| AArch64 BTI/PAC | not applicable | x86-64 image |
| RPATH / RUNPATH | disabled | `DT_RPATH` / `DT_RUNPATH` are absent |
| Stripped | enabled | Section headers present, none is `SHT_SYMTAB` |

REA's own limits: this reads headers and symbols only. It does not execute the
image, prove exploitability, or prove that every function uses stack protector
or FORTIFY. "Disabled" for CET is what the GNU property note shows.

### Main `chrome` ELF dependencies

From `rea-chrome-elf-dependencies-full.json`, provider `rea-elf-dependencies`:

- ELF64, little-endian, machine 62 (amd64), type 3 (`shared` / PIE-style),
  interpreter `/lib64/ld-linux-x86-64.so.2`.
- Dynamic flags: `BIND_NOW` (`DT_FLAGS`), `NOW` and `PIE` (`DT_FLAGS_1`).
- **32 `DT_NEEDED` libraries**, all examined:
  `libdl.so.2`, `libpthread.so.0`, `libglib-2.0.so.0`, `libgobject-2.0.so.0`,
  `libnspr4.so`, `libnss3.so`, `libnssutil3.so`, `libsmime3.so`,
  `libgio-2.0.so.0`, `libatk-1.0.so.0`, `libatk-bridge-2.0.so.0`,
  `libdbus-1.so.3`, `libcups.so.2`, `libexpat.so.1`, `libxcb.so.1`,
  `libxkbcommon.so.0`, `libasound.so.2`, `libgbm.so.1`, `libX11.so.6`,
  `libXext.so.6`, `libcairo.so.2`, `libpango-1.0.so.0`, `libudev.so.1`,
  `libm.so.6`, `libXcomposite.so.1`, `libXdamage.so.1`, `libXfixes.so.3`,
  `libXrandr.so.2`, `libatspi.so.0`, `libgcc_s.so.1`, `libc.so.6`,
  `ld-linux-x86-64.so.2`.
- 66 version requirements and **1,410 undefined dynamic-symbol imports** were
  examined; 0 issues. REA lists 53 GNU version requirement names and no
  version definitions.
- Derived maxima include `GLIBC_2.25`, `NSS_3.30`, `NSSUTIL_3.12.3`,
  `LIBDBUS_1_3`, `V_0.5.0`, `ALSA_0.9`, `LIBUDEV_183`, `GCC_4.2.0`.
  REA marks these as derived string maxima, not ABI guarantees.
- No SONAME, RPATH, or RUNPATH. The dependency paths are relative library names;
  REA did not resolve them against this machine and did not run the loader.

The breadth of the list shows the shipped browser depends on system graphics,
windowing, accessibility, audio, font, NSS, D-Bus, and device libraries even
before its renderer or GPU process starts. The library set is Linux-desktop
specific.

### Sandbox helper and crash handler

`chrome-sandbox` (32,400 bytes) and `chrome_crashpad_handler` (2,039,704 bytes)
report the same hardening pattern as the main binary: PIE, NX, RELRO, stack
protector, FORTIFY, and stripped are enabled; CET IBT/SHSTK is not present; no
RPATH/RUNPATH. REA's generic `inspect-artifact` on `chrome-sandbox` completed
and retained an ELF inventory observation, with five suggested next probes
(including ELF dependencies and exports). Those deeper probes were not run here.

### Launcher wrapper

`rea inspect-artifact` rejected the 1,034-byte `google-chrome` file because it
is a shell script (`target_unavailable`, "unsupported binary format").
`inspect-file-strings` succeeded and found 22 UTF-8 strings of at least four
bytes. They show the wrapper creates an XDG applications directory/mimeapps
file, labels the build `stable`, sets crash-dialog environment variables, and
`exec`s the adjacent `chrome` binary with the original arguments. I did not use
REA to inspect the script's logic beyond those strings.

## What failed, and why

1. **`inspect-deb-package` on the full `.deb`** failed at REA's resource budget.
   - With defaults, REA refused because 151,773,312 bytes exceeded
     `max_file_bytes` 67,108,864.
   - Retried with `--max-file-bytes 200000000 --max-data-bytes 200000000`; REA
     refused again because `data.tar.xz` expands past 200,000,000 bytes. The
     documented maximum for `max_data_bytes` is 268,435,456, and the Chrome
     package is larger than that in expanded form.
   - The retained partial record (`rea-chrome-deb-summary.json`) still gives
     useful package control evidence: package/version, 30 dependency groups,
     `installed_size` 469,732 KiB, ar member layout, and 5 control entries.
     Its coverage is `partial`: `ar_members` 3, `control_entries` 5,
     `data_entries` 0, `examined_data_bytes` 0. The data-file inventory and
     md5 cross-check are therefore not established by REA.
2. **`inspect-artifact` on the `google-chrome` wrapper** failed because the
   provider does not recognize a shell script as an artifact format. I replaced
   it with `inspect-file-strings`, which succeeded.

No REA command was used to execute Chrome, decompile its code, or analyze its
IPC or UI behavior.

## Raw evidence files (all under `docs/research/`)

| File | Bytes | Content |
| --- | ---: | --- |
| `rea-chrome-deb-summary.json` | 6,928 | Budget refusal plus partial `.deb` control evidence |
| `rea-chrome-hardening.json` | 4,751 | Hardening rows for main `chrome` |
| `rea-chrome-elf-dependencies.json` | 5,012 | Budgeted dependency summary (REA view) |
| `rea-chrome-elf-dependencies-full.json` | 250,261 | Complete dependency record: 32 needed libs, 1,410 imports |
| `rea-chrome-sandbox-hardening.json` | 4,775 | Hardening rows for `chrome-sandbox` |
| `rea-crashpad-hardening.json` | 4,844 | Hardening rows for `chrome_crashpad_handler` |
| `rea-launcher-file-strings.json` | 5,049 | 22 strings from the wrapper |
| `rea-launcher-inspect-artifact.json` | 880 | Expected `unsupported binary format` refusal |
| `rea-sandbox-inspect-artifact.json` | 8,523 | Generic artifact inventory observation for sandbox |

Stderr was empty for every successful command.

## What this means for Ferrum

### Emulate at the architecture level

- **Separate trust domains.** Chrome ships multiple binaries: browser, sandbox
  helper, crash handler, and separate GPU/renderer/network processes. Ferrum is
  currently one process. The roadmap should split at least renderer and network
  work into isolated processes with a narrow IPC surface before claiming
  Chrome-level security. This is an architectural target from the artifact's
  process layout, not a feature REA directly proved.
- **Treat the renderer as hostile input.** The presence of a setuid-style
  sandbox helper and a crash handler is a reminder that HTML, CSS, and scripts
  are untrusted. Ferrum's parser/renderer must keep memory safety and bounded
  work budgets; crash reporting and sandboxing belong on the release checklist.
- **Ship a deliberate hardening profile.** REA confirms Chrome's main binary is
  PIE, NX, full RELRO, stack-protected, FORTIFY-enabled, stripped, without
  RPATH/RUNPATH. Ferrum should verify its own release binaries for these
  properties and for CET where toolchains support it, instead of assuming Rust
  defaults cover them.
- **Keep platform code behind boundaries.** Chrome links directly to X11/xcb,
  Wayland-adjacent inputs (`libxkbcommon`), ATK/AT-SPI, Cairo/Pango, GBM, ALSA,
  NSS, and D-Bus. Ferrum should keep its core platform-neutral and put windowing,
  accessibility, audio, and sandbox integration behind optional crates.
- **Expect real dependency mass.** A production Linux browser is not a small
  static binary. Ferrum's current dependency set is intentionally much smaller
  (HTTP, HTML parser, Boa, fonts, image codec); expanding capabilities will add
  platform and crypto dependencies that need review.

### Out of scope for this REA pass

- Chrome's actual V8, Blink, Skia, Viz, Mojo IPC, site isolation, GPU command
  buffer, extension system, and Safe Browsing implementation were **not**
  inspected and are not reimplemented from this evidence.
- REA did not reveal UI behavior, page-rendering behavior, or API semantics.
  Ferrum's engine design comes from independently written Rust code and public
  web standards, not from Chrome code.
- The full `.deb` contents, package signature, and md5 cross-check remain
  unverified by REA because of the expansion budget.
- Nothing extracted from Chrome is shipped in Ferrum. Do not copy or vendor
  these binaries, libraries, icons, or wrapper scripts into the repository.

## Unknowns and follow-up probes

- Run `inspect-artifact` on the extracted `chrome` ELF with a summary view to
  see REA's provider-neutral inventory and next-probe list.
- Run `inspect-elf-dependencies` on `chrome-sandbox` and
  `chrome_crashpad_handler` to compare their runtime library sets with the main
  binary.
- If full package inventory is required, inspect member files individually
  (sizes below REA's budgets) rather than raising the whole-archive expansion
  limit.
- Verify Ferrum's own release binary hardening with the same REA command once a
  release build exists.
