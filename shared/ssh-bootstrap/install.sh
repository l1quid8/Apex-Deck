set -eu
target=$apex_bin
verify_file() {
  file=$1
  [ -f "$file" ] && [ ! -L "$file" ] || return 1
  if [ "$apex_os" = Darwin ]; then
    got=$(shasum -a 256 "$file" | cut -d' ' -f1)
  else
    got=$(sha256sum "$file" | cut -d' ' -f1)
  fi
  [ "$got" = "$apex_hash" ] || { echo 'Download checksum did not match.' >&2; return 3; }
  [ -z "$apex_size" ] || [ "$(wc -c <"$file" | tr -d '[:space:]')" = "$apex_size" ] || {
    echo 'Download size did not match.' >&2
    return 3
  }
  if [ "$apex_os" = Darwin ]; then
    /usr/bin/codesign --verify --strict -R='identifier "apex-daemon" and anchor apple generic and certificate leaf[subject.OU] = "75N5HW62JH"' "$file" || return 3
  fi
}
reuse_verified() {
  if [ ! -x "$target" ] || ! verify_file "$target"; then
    echo 'Another Deck daemon already exists at the install path. Check the connection again.' >&2
    exit 3
  fi
}
if [ -e "$target" ] || [ -L "$target" ]; then
  reuse_verified
  exit 0
fi
mkdir -p "$(dirname "$target")"
fresh=$(mktemp "$target.setup-XXXXXX")
trap 'rm -f "$fresh"' EXIT HUP INT TERM
if command -v curl >/dev/null 2>&1; then
  curl -fsSL --proto '=https' --proto-redir '=https' --max-time 600 -o "$fresh" "$apex_url"
else
  wget --https-only -qO "$fresh" --timeout=600 "$apex_url"
fi
verify_file "$fresh"
chmod 0755 "$fresh"
"$fresh" --version >/dev/null
# Link atomically without replacing a daemon installed by a concurrent setup.
if [ "$apex_os" = Linux ]; then
  ln -T "$fresh" "$target" 2>/dev/null || reuse_verified
else
  if [ -d "$target" ]; then reuse_verified; fi
  ln -h "$fresh" "$target" 2>/dev/null || reuse_verified
  reuse_verified
fi
