set -eu
os=$(uname -s)
arch=$(uname -m)
export PATH="$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin:$PATH"
bin=
if [ "$apex_command" = "$apex_default" ]; then
  case "$os" in
    Darwin)
      root="/Library/Application Support/$apex_product Provenance"
      for candidate in "$root/TrustedUI/$apex_product.app/Contents/Resources/bin/apex-daemon" "$root/Standalone/apex-daemon"; do
        if [ -x "$candidate" ]; then bin=$candidate; break; fi
      done
      if [ -d "$root" ] && [ -z "$bin" ]; then
        echo 'Repair the installed Deck authority on this Mac, then check the connection again.' >&2
        exit 1
      fi
      if [ -z "$bin" ]; then
        for candidate in "/Applications/$apex_product.app/Contents/Resources/bin/apex-daemon" "$HOME/Applications/$apex_product.app/Contents/Resources/bin/apex-daemon"; do
          if [ -x "$candidate" ]; then bin=$candidate; break; fi
        done
      fi
      ;;
    Linux)
      if [ -x "/usr/local/bin/$apex_default" ]; then
        bin="/usr/local/bin/$apex_default"
      else
        template="$apex_default@.service"
        unit="$apex_default@$(id -un).service"
        state=$(systemctl show -p LoadState --value "$unit" 2>/dev/null || true)
        if { [ -n "${apex_authority:-}" ] && [ -d "$apex_authority" ]; } ||
            { [ -n "$state" ] && [ "$state" != not-found ]; } ||
            [ -e "/etc/systemd/system/$template" ] || [ -e "/lib/systemd/system/$template" ] ||
            [ -e "/usr/lib/systemd/system/$template" ]; then
          echo 'Repair the administrator-managed Deck installation on this Linux host, then check the connection again.' >&2
          exit 1
        fi
      fi
      ;;
  esac
fi
if [ -z "$bin" ]; then
  case "$apex_command" in
    '~/'*) apex_command="$HOME/${apex_command#??}" ;;
  esac
  bin=$(command -v -- "$apex_command" 2>/dev/null || true)
fi
if [ -z "$bin" ] && [ "$os" = Linux ] && [ -n "${apex_authority:-}" ] && [ -d "$apex_authority" ]; then
  echo 'This Linux host has an administrator-managed Deck installation. Open Deck there and pair from its invitation.' >&2
  exit 1
fi
printf 'os=%s\narch=%s\nhome=%s\nbin=%s\n' "$os" "$arch" "$HOME" "$bin"
