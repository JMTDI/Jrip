#!/bin/sh
# Installs or updates Jrip on macOS and Linux. No administrator rights are needed.
#
#   Install or update:  curl -fsSL https://raw.githubusercontent.com/JMTDI/Jrip/main/install.sh | sh
#   Uninstall:          curl -fsSL https://raw.githubusercontent.com/JMTDI/Jrip/main/install.sh | sh -s -- --uninstall
#
# JRIP_FORCE=1 reinstalls the same version. JRIP_BASE_URL downloads from a mirror.
set -eu

REPO=JMTDI/Jrip

say() { printf '%s\n' "$*"; }
die() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

download() { # url file
  curl -fL --retry 3 --progress-bar -o "$2" "$1" || die "could not download $1"
}

latest_release() {
  if [ -n "${JRIP_BASE_URL:-}" ]; then
    BASE=$JRIP_BASE_URL
    VERSION=$(curl -fsSL --retry 3 "$BASE/VERSION") || die "could not reach $BASE"
  else
    VERSION=$(curl -fsSL --retry 3 "https://github.com/$REPO/releases/latest/download/VERSION") ||
      die "could not find the latest release. Check your internet connection."
    # Pin the release so a newer one cannot appear between downloads.
    BASE=https://github.com/$REPO/releases/download/v$VERSION
  fi
  case $VERSION in
    '' | *[!0-9A-Za-z.+-]*) die "unexpected version: $VERSION" ;;
  esac
}

fetch_verified() { # asset; saved as $TMP/<asset>
  say "Downloading $1..."
  download "$BASE/$1" "$TMP/$1"
  [ -f "$TMP/SHA256SUMS" ] || download "$BASE/SHA256SUMS" "$TMP/SHA256SUMS"
  expected=$(awk -v name="$1" '$2 == name || $2 == "*" name { print $1 }' "$TMP/SHA256SUMS")
  [ -n "$expected" ] || die "no checksum is listed for $1"
  if have sha256sum; then actual=$(sha256sum "$TMP/$1"); else actual=$(shasum -a 256 "$TMP/$1"); fi
  [ "${actual%% *}" = "$expected" ] || die "checksum mismatch for $1; nothing was installed"
  say "Checksum OK."
}

replace_dir() { # new target; the old one is only removed once the new one is in place
  rm -rf "$2.new"
  mv "$1" "$2.new"
  rm -rf "$2"
  mv "$2.new" "$2"
}

note_if_running() {
  if have pgrep && pgrep -x jrip >/dev/null 2>&1; then
    say "Jrip is running. Restart it to use the new version."
  fi
}

linux_paths() {
  DATA=${XDG_DATA_HOME:-$HOME/.local/share}
  APP_DIR=$DATA/jrip
  BIN=$HOME/.local/bin/jrip
  DESKTOP=$DATA/applications/com.jmtditech.jrip.desktop
}

glibc_ok() {
  v=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{ print $2 }')
  [ -n "$v" ] || return 1
  major=${v%%.*}
  minor=${v#*.}
  minor=${minor%%.*}
  [ "$major" -gt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -ge 35 ]; }
}

install_linux() {
  glibc_ok || die "Jrip needs glibc 2.35 or newer (for example Ubuntu 22.04, Debian 12 or Fedora 36)."
  linux_paths
  if [ -e "$APP_DIR" ] && [ ! -f "$APP_DIR/VERSION" ]; then
    die "$APP_DIR exists but is not a Jrip installation. Move it away and run this again."
  fi
  if [ ! -e "$APP_DIR" ] && [ -e "$BIN" ]; then
    die "$BIN already exists and was not installed by this script."
  fi
  if [ "$(cat "$APP_DIR/VERSION" 2>/dev/null || true)" = "$VERSION" ] && [ -x "$BIN" ] && [ -z "${JRIP_FORCE:-}" ]; then
    say "Jrip $VERSION is already installed and up to date."
    return
  fi

  name=jrip-linux-$ARCH
  fetch_verified "$name.tar.gz"
  mkdir "$TMP/app"
  tar -xzf "$TMP/$name.tar.gz" -C "$TMP/app"
  missing=
  # The small build uses the system's WebKitGTK; the AppImage brings its own.
  if ldd "$TMP/app/bin/jrip" 2>&1 | grep -q 'not found'; then
    say "WebKitGTK 4.1 is not installed, so the self-contained AppImage is used instead (about 90 MB)."
    say "For the small build, install webkit2gtk 4.1 with your package manager and run this again."
    rm -rf "$TMP/app"
    fetch_verified "$name.AppImage"
    mkdir "$TMP/app"
    chmod +x "$TMP/$name.AppImage"
    # Unpacking it means FUSE is not needed to run it.
    (cd "$TMP/app" && "$TMP/$name.AppImage" --appimage-extract >/dev/null) || die "could not unpack the AppImage"
    launcher=squashfs-root/AppRun
    icons=squashfs-root/usr/share/icons
    # AppImages expect basic desktop libraries, which minimal systems may lack.
    missing=$(LD_LIBRARY_PATH="$TMP/app/squashfs-root/usr/lib" ldd "$TMP/app/squashfs-root/usr/bin/jrip" 2>/dev/null |
      awk '/not found/ { print $1 }' | sort -u | tr '\n' ' ')
  else
    launcher=bin/jrip
    icons=share/icons
  fi
  printf '%s\n' "$VERSION" >"$TMP/app/VERSION"

  mkdir -p "$DATA/applications" "$HOME/.local/bin"
  replace_dir "$TMP/app" "$APP_DIR"
  rm -f "$BIN"
  if [ "$launcher" = bin/jrip ]; then
    ln -s "$APP_DIR/$launcher" "$BIN"
  else
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$APP_DIR/$launcher" >"$BIN"
    chmod +x "$BIN"
  fi

  for size in 32x32 128x128 256x256@2; do
    icon=$APP_DIR/$icons/hicolor/$size/apps/jrip.png
    if [ -f "$icon" ]; then
      mkdir -p "$DATA/icons/hicolor/$size/apps"
      cp "$icon" "$DATA/icons/hicolor/$size/apps/jrip.png"
    fi
  done
  cat >"$DESKTOP" <<EOF
[Desktop Entry]
Type=Application
Name=Jrip
Comment=Rip audio CDs and audiobooks
Exec="$BIN"
Icon=jrip
Categories=AudioVideo;Audio;Music;
StartupWMClass=jrip
Terminal=false
EOF
  if have update-desktop-database; then update-desktop-database "$DATA/applications" >/dev/null 2>&1 || true; fi

  say "Jrip $VERSION is installed. Open it from your app menu, or run: $BIN"
  if [ -n "$missing" ]; then
    say "Before starting it, install these system libraries with your package manager: $missing"
  fi
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) say "Tip: add ~/.local/bin to your PATH to start it by typing 'jrip'." ;;
  esac
  note_if_running
}

install_macos() {
  dest=/Applications
  if [ -d "$HOME/Applications/Jrip.app" ] && [ ! -d /Applications/Jrip.app ]; then
    dest=$HOME/Applications
  elif [ ! -w /Applications ]; then
    # Only administrators can write to /Applications; no need to ask for a password.
    dest=$HOME/Applications
  fi
  app=$dest/Jrip.app
  current=$(defaults read "$app/Contents/Info" CFBundleShortVersionString 2>/dev/null || true)
  if [ "$current" = "$VERSION" ] && [ -z "${JRIP_FORCE:-}" ]; then
    say "Jrip $VERSION is already installed and up to date."
    return
  fi

  name=jrip-macos-$ARCH.app.tar.gz
  fetch_verified "$name"
  tar -xzf "$TMP/$name" -C "$TMP"
  mkdir -p "$dest"
  replace_dir "$TMP/Jrip.app" "$app"
  xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
  say "Jrip $VERSION is installed in $dest. Open it from Launchpad or Spotlight."
  note_if_running
}

uninstall() {
  case $OS in
    Linux)
      linux_paths
      [ -f "$APP_DIR/VERSION" ] || die "Jrip is not installed in $APP_DIR."
      rm -rf "$APP_DIR"
      rm -f "$BIN" "$DESKTOP" "$DATA"/icons/hicolor/*/apps/jrip.png
      data="$DATA/com.jmtditech.jrip ${XDG_CACHE_HOME:-$HOME/.cache}/com.jmtditech.jrip"
      ;;
    Darwin)
      [ -d /Applications/Jrip.app ] || [ -d "$HOME/Applications/Jrip.app" ] || die "Jrip is not installed."
      rm -rf /Applications/Jrip.app "$HOME/Applications/Jrip.app"
      data="\"$HOME/Library/Application Support/com.jmtditech.jrip\" $HOME/Library/Caches/com.jmtditech.jrip"
      ;;
  esac
  say "Removed Jrip. Your music, settings and library were kept."
  say "To delete settings and library too: rm -rf $data"
}

main() {
  OS=$(uname -s)
  case $(uname -m) in
    x86_64 | amd64) ARCH=x86_64 ;;
    aarch64 | arm64) ARCH=aarch64 ;;
    *) die "unsupported processor: $(uname -m)" ;;
  esac
  case $OS in
    Linux) ;;
    Darwin)
      # A shell running under Rosetta reports x86_64 on Apple Silicon.
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then ARCH=aarch64; fi
      ;;
    *) die "unsupported system: $OS. On Windows, use install.ps1." ;;
  esac
  if [ "$(id -u)" = 0 ] && [ -n "${SUDO_USER:-}" ]; then
    die "run this without sudo: Jrip installs into your own home folder."
  fi

  case ${1:-} in
    --uninstall) uninstall ;;
    '')
      have curl || die "curl is required."
      TMP=$(mktemp -d)
      trap 'rm -rf "$TMP"' EXIT
      trap 'exit 1' INT TERM
      latest_release
      if [ "$OS" = Linux ]; then install_linux; else install_macos; fi
      ;;
    *) die "unknown option: $1 (use --uninstall)" ;;
  esac
}

# Everything runs from here, so a partly downloaded script does nothing.
main "$@"
