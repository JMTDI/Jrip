# Jrip build progress

Resume from the first unchecked item. Decisions made along the way are recorded below.

## Plan

1. Core: disc access (libcdio + mock drive), rip engine with verification, encode, tag, metadata, library, settings.
2. Audiobooks: projects, chapter editor logic, M4B/MP3 export, leveling.
3. App: Tauri shell and React UI (main flow, library, re-tag, audiobooks, settings, themes, shortcuts).
4. Release: minimal FFmpeg/libcdio build script, GitHub Actions, install scripts, docs.

## Status

- [x] Environment check, research (CUETools DB, Discogs, MusicBrainz terms; library APIs)
- [x] Stage 1: core ripping and tagging (tested)
  - [x] disc (libcdio FFI, mock drive), rip engine, CTDB verification, encode, tag, job, settings, library
  - [x] metadata (MusicBrainz, Cover Art Archive, Discogs, CTDB client)
  - [x] minimal FFmpeg + jripcdio build (`scripts/build-deps.sh`), tests pass against them
- [x] Stage 2: audiobooks (tested): projects, disc checks, resume, chapters, cross-disc joining, leveling,
      M4B/MP3 export, preview; re-tag engine. 57 core tests pass, clippy clean.
- [x] Stage 3: app and remaining features (tested): Tauri shell, React UI, re-tag, library, audiobooks, settings.
      57 Rust + 6 UI tests; five end-to-end scenarios pass against the real `.deb` in Docker.
      Linux baseline: deb 5.7 MiB, ~0.9 s to first screen, ~200 MiB PSS with WebKit (software rendering).
- [x] Stage 4: releases, install scripts, docs
  - [x] install.sh (tested against a local mirror on Ubuntu with WebKitGTK, without it, and on a bare image),
        install.ps1 (tested by the "Verify install" jobs on Windows), README, GitHub Actions workflows (linted)
  - [x] CI green on all five platforms (run 53151210906): tests, installers, install check and measurements.
  - [x] v0.1.0 and v0.1.1 released; all "Verify install" jobs passed (including the 0.1.0 to 0.1.1 update),
        measured numbers in README
- [x] v0.2.0 released (tested): desktop and ntfy notifications; track lists from photos (local AI, Gemini, Puter);
      faster builds (`npm run build:quick`, releases publish the installers built on push). Published 45 s after the
      tag, and all "Verify install" jobs passed (including the 0.1.1 to 0.2.0 update). Photo import checked with a
      real local model (Qwen2.5-VL 3B, llama.cpp): 8/8 titles, about 7 minutes on 4 CPU cores.
- [x] v0.3.0 released (tested): discs are looked up on Rejoice Music first; choose tracks to rip. All eight end-to-end
      scenarios passed on Linux, and all "Verify install" jobs passed (including the 0.2.0 to 0.3.0 update). The
      Rejoice matching has not been tried with a real disc.
- [x] v0.3.1 released (tested): audiobooks are saved as one MP3 per track by default. The audiobook end-to-end
      scenario passed on Linux, and all "Verify install" jobs passed (including the 0.3.0 to 0.3.1 update).

## Layout

```
crates/jrip-core/   disc, rip, encode, tag, metadata, audiobook, library, settings (no UI code)
src-tauri/          thin Tauri shell: commands, events, state
src/                React + TypeScript UI
scripts/            build-deps.sh (minimal FFmpeg + libcdio), licenses.mjs, bench.mjs (size/startup/memory/check),
                    report.mjs (release notes table)
.github/workflows/  ci.yml (push: lint, core tests), installers.yml (push: build.yml), release.yml (v* tags),
                    build.yml (platform matrix), verify.yml (one-line installs)
install.sh, install.ps1
```

## Decisions

- License: GPL-3.0-or-later, required because libcdio and libcdio-paranoia are GPL-3.0-or-later.
- `scripts/licenses.mjs` generates the component list and `THIRD_PARTY_NOTICES.txt` (copyright notices and license
  texts) for the five shipped targets; the app shows both under About, loading the notices only on demand. Verbatim
  texts for native components are in `licenses/`. v0.1.0 shipped without the texts.
- libcdio is loaded at runtime (libloading). Release builds bundle one `jripcdio` library; dev builds use the system libraries.
- libcdio needs iconv to decode CD-TEXT. Linux and macOS have it built in; Windows builds libiconv (LGPL) from source
  into `jripcdio`, so releases ship its source. libcdio's no-iconv Windows fallback mangles non-ASCII text.
- `cdda_read` returns at most 8–25 sectors per call (drive and system dependent), so the reader loops until a
  request is complete. The BIN/CUE test covers this; found by the first macOS CI run.
- FFmpeg is a minimal static LGPL build, shipped as `jrip-ffmpeg` so it never clashes with a system `ffmpeg`.
- Verification uses CUETools DB (read-only lookups, never submits). Its database is stated to be public domain and no
  third-party usage restriction is published; the question about usage terms (db.cue.tools issue #32) is unanswered.
  It can be turned off in Settings, which leaves the double read.
- AccurateRip is not used or implemented until permission is confirmed. Verification sits behind a trait so it can be added.
- Discogs is optional (needs the user's token), cached in memory only, attributed next to its data.
- Tags: lofty for every format except WMA, which has a small built-in ASF tag writer.
- Silence detection and EBU R128 loudness are implemented in Rust so FFmpeg needs no analysis filters.
- Builds are unsigned (no signing certificates available); macOS builds are ad-hoc signed.
- Installs are per user, so no administrator rights are needed (macOS falls back to `~/Applications`).
  On Linux without WebKitGTK 4.1, `install.sh` uses the AppImage and lists any other missing system libraries.
- Notifications: desktop ones only while the window is unfocused; phone ones through ntfy (off until a topic is set).
- Photo import uses the OpenAI-compatible chat API for all three services, with photos scaled to at most 2000 px.
  Nothing changes until the user confirms the review; a photo of another album also drops the matched release ids,
  year, genre, barcode, disc numbers and cover art.
- Releases keep fat LTO for a small download (without LTO the binary is about 47% larger). Faster instead: the
  Installers workflow builds on every push, and a tag publishes those files.
- The Rejoice Music catalog (rejoicemusic.org) is the first source for disc details, added at the project owner's
  request; the owner confirmed Rejoice Music's permission (2027-01-01), which their published terms otherwise require
  for automated access. Only disc details are read, never audio. One gzip catalog download per day, kept in memory,
  matched locally by track lengths (all within 4 s, one outlier allowed on 10+ tracks; at least 4 known lengths).
  MusicBrainz matches stay available, and the same disc's MusicBrainz entry supplies the cover. Filters for
  instrumental and drum tracks only untick tracks; nothing is skipped silently.
- Audiobooks are saved as one MP3 per CD track by default, as the project owner asked. M4B is optional and turns on
  joining chapters across discs; books already created keep their setting.

## Unfinished or untested

- Not tested on a physical drive (no drive available; only the mock drive and BIN/CUE images): real reads, paranoia
  behaviour on scratched discs, eject, insert detection and auto-rip, multiple drives, CD-Text and read offsets.
- CUETools DB matching has not been checked against a real disc, and the usage-terms question is unanswered.
- AccurateRip is not implemented; it needs permission.
- Discogs has only been tested against a fake server, never with a real token.
- Rejoice Music matching has not been tried with a real disc: it was checked against the real catalog with track
  lengths jittered by up to a second. Albums with fewer than 4 tracks are never matched.
- Gemini and Puter photo import have only been tested against a fake server, never with real keys.
- The camera and notifications are untested on real hardware, and on macOS and Windows (CI only checks that the app
  starts). The Linux AppImage may not be able to use a camera.
- Builds are not signed or notarized, so macOS and Windows warn about manually downloaded installers.

## Environment notes (development machine)

- No optical drive: everything is tested with the mock drive and BIN/CUE images; real hardware is untested.
- A network content filter here blocks musicbrainz.org and db.cuetools.net, so live checks run only in CI.
- Tests run with `JRIP_FFMPEG=… JRIP_CDIO_LIB=… JRIP_REQUIRE_CDIO=1 cargo test` (paths from `build-deps.sh`).
- App env overrides for testing: `JRIP_MOCK_DRIVE` (default|audiobook|faults|multi|empty), `JRIP_DATA_DIR`,
  `JRIP_BENCH_FILE`, `JRIP_{REJOICE,MB,CAA,DISCOGS,CTDB}_BASE`, `JRIP_FFMPEG`, `JRIP_CDIO_LIB`.
