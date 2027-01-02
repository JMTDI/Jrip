# Jrip

A small, simple audio CD ripper for music and audiobooks, on Windows, macOS and Linux.

## Install

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/JMTDI/Jrip/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/JMTDI/Jrip/main/install.ps1 | iex
```

**Run the same command again to update.** The script picks the build for your system and processor, downloads the
latest release, checks it against the release's `SHA256SUMS`, installs it and adds a shortcut.

No administrator rights are needed, because Jrip is installed for your user account only:

| System | Installed to | Shortcut | Notes |
|---|---|---|---|
| Linux (x86_64, ARM64) | `~/.local/share/jrip`, command `~/.local/bin/jrip` | App menu | Needs glibc 2.35+ (Ubuntu 22.04, Debian 12, Fedora 36 or newer). Uses your system's WebKitGTK 4.1; without it, the script installs the larger, self-contained AppImage. |
| macOS 11+ (Apple Silicon, Intel) | `/Applications`, or `~/Applications` if you can't write there | Launchpad, Spotlight | |
| Windows 10/11 (x64; ARM64 runs it emulated) | `%LOCALAPPDATA%\Jrip` | Start menu and desktop | Installs Microsoft's WebView2 if it is missing. |

The releases also contain `.deb`, `.rpm`, `.AppImage`, `.dmg` and Windows setup files if you prefer to install by hand.
The builds are not signed with a paid certificate: macOS needs right-click > Open the first time you open a downloaded
copy, and Windows SmartScreen may need "More info > Run anyway". The scripts avoid both.

### Uninstall

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/JMTDI/Jrip/main/install.sh | sh -s -- --uninstall
```

Windows: **Settings > Apps > Jrip > Uninstall**, or

```powershell
$env:JRIP_UNINSTALL = 1; irm https://raw.githubusercontent.com/JMTDI/Jrip/main/install.ps1 | iex
```

Your music is never touched. Settings and the library stay too; to remove them, delete the `com.jmtditech.jrip` folder
in `~/.local/share` (Linux), `~/Library/Application Support` (macOS) or `%APPDATA%` (Windows).

## Using Jrip

1. Insert a CD. Jrip looks it up and shows the album, tracks and cover art.
2. Change anything that is wrong, or press **Choose another match** if there are several pressings.
3. Click **Rip** (or press Enter). Jrip reads, encodes and tags at the same time, files the tracks in your
   `Music/Jrip` folder as `Artist/Year - Album/01 - Title`, and ejects the disc.

To leave some tracks out, choose **Choose tracks to rip** in the menu and untick them.

Nothing needs setting up first. FLAC is the default; everything else is in the menu (top right) and **Settings**.

### Ripping

- Formats: FLAC, ALAC, WAV, AIFF, WavPack, MP3, AAC, Opus, Ogg Vorbis, WMA and M4B.
- **Auto** (default) reads quickly and checks each track against the CUETools Database. Without a match it reads the
  disc a second time and compares. Tracks that fail or differ are re-read in secure mode (libcdio paranoia).
  Settings also offers **Always fast** and **Always secure**.
- Each track is labelled **Verified** (matches the database), **Consistent** (two reads agree) or **Check this**.
  Discs with problem tracks are listed in the Library, where you can retry them.
- Several drives can rip at once.

### Tags

Artist, album, track, year, genre, disc number and cover art are filled in from Rejoice Music or MusicBrainz
(optionally Discogs), with support for Various Artists and featured artists. Edit one disc or many at once, clean up
capitalization, "feat." credits and duplicate artist spellings, or drop existing audio files on the window to re-tag
them. Folder and file names follow templates you can change.

### Rejoice Music

Discs are looked up in the [Rejoice Music](https://app.rejoicemusic.org) catalog first, with its permission. Only disc
details are read: Jrip never downloads their audio.

- The catalog has no disc IDs, so discs are matched by their track lengths. Matching needs at least 4 tracks with known
  lengths, all within a few seconds.
- Other matches (MusicBrainz, Discogs) are still offered under **Choose another match**.
- It has no artwork; Jrip takes the cover from MusicBrainz's entry for the same disc, if there is one.
- **Settings > Online lookups** can leave out tracks with instruments or with drums, or rip only tracks with
  instruments. Left-out tracks are unticked on the main screen, and you can tick them again.
- Turn the lookup off there to use MusicBrainz only.

### Track lists from photos

For discs the databases don't know, press **Ctrl+P** (or **Import tracks from a photo…** in the menu). Take a picture of
the back of the case with your camera, choose picture files, or paste or drop them, then check the result before using
it. Pick the AI under **Settings > Track lists from photos**:

| Service | Setup |
|---|---|
| Local AI (default) | [Ollama](https://ollama.com) (`ollama pull qwen2.5vl`), LM Studio or llama.cpp's server, with a model that reads images. The default address is `http://localhost:11434/v1`; enter another computer's address if the model runs there. |
| Google Gemini | Paste an [API key](https://aistudio.google.com/apikey). |
| Puter | Paste the auth token from your [Puter account](https://puter.com/dashboard#account). |

Leave **Model** on Automatic, or press **Check connection** to pick one. Without a graphics card a local model takes
minutes per disc: Qwen2.5-VL 3B needed about 7 minutes on 4 CPU cores, and read all 8 titles of a test cover right.

### Notifications

Jrip can tell you when a disc is done, fails or has tracks to check, and when an audiobook export finishes:

- **On this computer:** a desktop notification while Jrip is in the background (on by default).
- **On your phone:** in **Settings > Notifications**, press **Generate** to make an [ntfy](https://ntfy.sh) topic,
  subscribe to it in the ntfy app, and press **Send a test**. Anyone who knows the topic can read the messages, so
  keep it hard to guess. Your own ntfy server and an access token work too.

### Audiobooks

Choose **Rip as an audiobook** and enter the title, author, narrator and series once. Jrip asks for each next disc,
remembers where you stopped and warns about a wrong or repeated disc. Books are saved as separate MP3 files, one per
track. Under **Save as** you can choose one M4B file with chapters instead, which also joins chapters that continue on
the next disc. Before exporting you can edit the chapters (merge, split, rename, find pauses, listen at the breaks) and
level the volume; each chapter becomes one file or one M4B chapter.

### Library

Duplicate disc detection, a problem-disc list with retry, statistics, a shelf view of your covers, dark and light
themes, and optional auto-rip when a disc is inserted.

### Keyboard shortcuts

| Keys (⌘ instead of Ctrl on macOS) | Action |
|---|---|
| Enter | Rip the disc |
| Esc | Back, close, or cancel ripping |
| Ctrl+E / Ctrl+R / Ctrl+M | Eject / read the disc again / choose another match |
| Ctrl+P | Import tracks from a photo |
| Ctrl+L / Ctrl+B / Ctrl+T | Library / Audiobooks / Re-tag files |
| Ctrl+O / Ctrl+, | Open audio files / Settings |
| Ctrl+1–9 | Switch drive |

## Size, memory and startup

| System | Download | Installed | Memory | Startup |
|---|---|---|---|---|
| Linux x86_64 | 5.7 MiB tar.gz, 5.9 MiB deb, 82 MiB AppImage | 13.5 MiB | 187 MiB | 0.8 s |
| Linux ARM64 | 5.5 MiB tar.gz, 5.7 MiB deb, 80 MiB AppImage | 12.5 MiB | 185 MiB | 0.8 s |
| macOS Apple Silicon | 5.0 MiB dmg | 11.2 MiB | 150 MiB | 1.9 s |
| macOS Intel | 5.4 MiB dmg | 12.1 MiB | 111 MiB | 1.1 s |
| Windows x64 | 4.8 MiB setup.exe | 15.7 MiB | 67 MiB | 0.6 s |

These are the v0.3.0 figures, measured on GitHub's build machines (Linux without a GPU). Startup is the median of five
launches; on these shared machines it varies between releases (Apple Silicon: 0.5 to 2.3 s). Memory counts Jrip and its
web view processes. Each [release](https://github.com/JMTDI/Jrip/releases/latest) lists the figures for that version.

## Online services

- [Rejoice Music](https://app.rejoicemusic.org) (on by default, used with its permission): track listings. Jrip
  downloads the public catalog (about 450 KB) at most once a day, keeps it only in memory, and matches discs on your
  computer. It never downloads audio.
- [MusicBrainz](https://musicbrainz.org) and the [Cover Art Archive](https://coverartarchive.org): disc details and
  covers. Jrip identifies itself and sends at most one MusicBrainz request per second.
- [CUETools Database](http://db.cuetools.net): read-only checksum lookups to verify rips; nothing is uploaded. Turn it
  off in Settings to rely on the double read only.
- [Discogs](https://www.discogs.com) (optional, with your own token): extra matches. This application uses Discogs’ API
  but is not affiliated with, sponsored or endorsed by Discogs. “Discogs” is a trademark of Zink Media, LLC.
- [ntfy](https://ntfy.sh) (optional): only if you set a topic; it receives the notification text, e.g. album and artist.
- Google Gemini or Puter (optional): receive your photos when you import them with that service chosen.
- AccurateRip is not used, because it requires permission.

Without a network, Jrip still rips: it uses CD-Text if the disc has it, and you can type the details.

## Drive access

- Linux: your user needs read access to the drive (usually automatic; otherwise
  `sudo usermod -aG cdrom $USER`, then log in again).
- If your drive's read offset is known, set it in Settings to match other rips exactly.

## Building from source

You need [Rust](https://rustup.rs) (stable), [Node.js](https://nodejs.org) 24, and:

- **Linux (Debian/Ubuntu 22.04+):**
  `sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev libssl-dev build-essential curl file nasm pkg-config patchelf xdg-utils libfuse2`
- **macOS:** Xcode command line tools (`xcode-select --install`) and `brew install nasm pkgconf`
- **Windows:** Visual Studio Build Tools (C++), and [MSYS2](https://www.msys2.org) with
  `pacman -S mingw-w64-x86_64-gcc mingw-w64-x86_64-pkgconf mingw-w64-x86_64-nasm make diffutils tar xz bzip2 curl`

Then, in the repository:

```sh
npm ci
scripts/build-deps.sh      # Windows: run in the MSYS2 MINGW64 shell
```

`build-deps.sh` downloads pinned sources and builds the minimal FFmpeg and the libcdio library into `src-tauri/`.

**Build installers** (output in `target/release/bundle/`):

```sh
# Linux
npx tauri build --config src-tauri/tauri.release.conf.json --bundles deb,rpm,appimage
# macOS
npx tauri build --config src-tauri/tauri.release.conf.json --bundles app,dmg
# Windows (PowerShell)
npx tauri build --config src-tauri/tauri.release.conf.json --bundles nsis
```

**Try a change quickly:** `npm run build:quick` builds just the app, into `target/quick/`, without link-time
optimization. After the first build, a rebuild takes about 30 seconds on 4 cores, instead of about 2.5 minutes for a
release build. The binary is about 50% larger, so releases don't use it.

**Release:** push to `main`, which builds all installers (the *Installers* workflow), then push a `v*` tag that matches
the app version. The release publishes the installers already built for that commit; it builds them itself only if
there are none.

**Run from source** with the tools you built:

```sh
# Linux (macOS: libjripcdio.dylib and the *-apple-darwin FFmpeg)
JRIP_CDIO_LIB=$PWD/src-tauri/libs/libjripcdio.so \
JRIP_FFMPEG=$PWD/src-tauri/binaries/jrip-ffmpeg-x86_64-unknown-linux-gnu npm run tauri dev
```

```powershell
# Windows
$env:JRIP_CDIO_LIB = "$PWD\src-tauri\libs\jripcdio.dll"
$env:JRIP_FFMPEG = "$PWD\src-tauri\binaries\jrip-ffmpeg-x86_64-pc-windows-msvc.exe"
npm run tauri dev
```

On Linux and macOS you can skip `build-deps.sh` for development if FFmpeg and libcdio are installed
(`apt install ffmpeg libcdio-paranoia-dev`, or `brew install ffmpeg libcdio-paranoia`).
Set `JRIP_MOCK_DRIVE=default` to try the app without a disc drive (also `audiobook`, `faults`, `multi`, `empty`).

**Tests:**

```sh
npm test
cargo test -p jrip-core                                          # uses a mock drive and disc images
cargo test -p jrip-core --test live -- --ignored --nocapture     # real MusicBrainz, cover art and CTDB requests
```

## License

Jrip is free software under the [GNU General Public License v3 or later](LICENSE). It uses libcdio and
libcdio-paranoia (GPL-3.0-or-later) and FFmpeg (LGPL). All components are listed in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), with their copyright notices and license texts in
[THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt), also shown in the app under About. Each release includes the
sources of the bundled libraries. Both files are generated by `node scripts/licenses.mjs`.
