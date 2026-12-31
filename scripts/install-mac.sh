#!/bin/sh
# Installs Akapit on macOS from the latest GitHub release. Run it again to update:
#
#   curl -fsSL https://github.com/peelar/akapit/releases/latest/download/install-mac.sh | sh
#
# It puts Akapit.app in ~/Applications and the `akapit` command in ~/.local/bin. Set
# AKAPIT_APP_DIR or AKAPIT_BIN_DIR to put them elsewhere. The app is ad-hoc signed (no Apple
# Developer ID), which macOS opens because curl does not quarantine what it downloads.
#
#   sh install-mac.sh --uninstall     removes both; ~/.config/akapit stays
#   sh install-mac.sh --app <path>    installs a local build instead (package.sh uses this)
set -eu

repo="${AKAPIT_REPO:-peelar/akapit}"
app_dir="${AKAPIT_APP_DIR:-$HOME/Applications}"
bin_dir="${AKAPIT_BIN_DIR:-$HOME/.local/bin}"
app="$app_dir/Akapit.app"
command="$bin_dir/akapit"
zip="akapit-macos-arm64.zip"

fail() { echo "akapit: $*" >&2; exit 1; }

# The whole script is read before any of it runs, so a download cut short does nothing.
main() {
  [ "$(uname -s)" = Darwin ] || fail "this installer is for macOS."

  # Only ever replace or remove a command this script made.
  if [ -L "$command" ]; then
    case "$(readlink "$command")" in
      */Akapit.app/Contents/MacOS/akapit) ;;
      *) fail "$command belongs to something else." ;;
    esac
  elif [ -e "$command" ]; then
    fail "$command belongs to something else."
  fi

  # An open app is never quit from here.
  if pgrep -f "$app/Contents/MacOS/akapit" >/dev/null; then
    fail "Akapit is open. Quit it and run this again."
  fi

  local_app=""
  case "${1:-}" in
    "") ;;
    --app) [ $# -eq 2 ] || fail "--app needs a path."; local_app="$2" ;;
    --uninstall)
      rm -rf "$app" "$command"
      echo "Removed Akapit. Your settings are still in ~/.config/akapit."
      return ;;
    *) fail "unknown option: $1" ;;
  esac

  mkdir -p "$app_dir" "$bin_dir"
  # Beside its destination, so the finished app moves into place in one step.
  work="$(mktemp -d "$app_dir/.akapit-install.XXXXXX")"
  trap 'rm -rf "$work"' EXIT

  if [ -n "$local_app" ]; then
    ditto "$local_app" "$work/Akapit.app"
  else
    # A shell running under Rosetta reports x86_64 on Apple silicon.
    [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ] || fail "the download is for Apple silicon. On an Intel Mac, build from source: https://github.com/$repo#build-from-source"
    base="${AKAPIT_DOWNLOAD_URL:-https://github.com/$repo/releases/latest/download}"
    echo "Downloading Akapit…"
    curl -fsSL -o "$work/$zip" "$base/$zip" || fail "could not download $base/$zip"
    curl -fsSL -o "$work/$zip.sha256" "$base/$zip.sha256" || fail "could not download $base/$zip.sha256"
    (cd "$work" && shasum -a 256 -c "$zip.sha256" >/dev/null) || fail "the download is damaged. Run this again."
    ditto -x -k "$work/$zip" "$work"
  fi
  codesign --verify --deep --strict "$work/Akapit.app"

  rm -rf "$app"
  mv "$work/Akapit.app" "$app"
  ln -sfn "$app/Contents/MacOS/akapit" "$command"

  echo "Installed $("$command" --version) in $app"
  case ":$PATH:" in
    *":$bin_dir:"*) echo "Start writing: akapit post.md" ;;
    *) echo "To use the akapit command, add this to your shell profile: export PATH=\"$bin_dir:\$PATH\"" ;;
  esac
}

main "$@"
