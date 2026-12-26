#!/bin/bash
# Installed-mode acceptance for the protected Linux bundle. Disposable machines
# only (CI runner or throwaway VM): it creates a test account, installs the
# protected service, drives the real UI and uninstalls again.
#
#   sudo scripts/linux-installed/acceptance.sh BUNDLE.linux-installer.tar EVIDENCE_DIR
#
# Covers: install, administrator enrollment ceremony, launcher assets, launch
# through the broker, Allow once / Deny on a fixture request, broker restart,
# relaunch and a fresh approval, then uninstall keeping authority and refusing
# to reinstall over it.
set -euo pipefail
export LANG=C LC_ALL=C
[[ $EUID -eq 0 ]] || { echo "run as root on a disposable machine" >&2; exit 1; }
[[ ${CI:-} == true || ${APEX_ACCEPTANCE_DISPOSABLE:-} == 1 ]] || {
  echo "refusing: set APEX_ACCEPTANCE_DISPOSABLE=1 on a throwaway VM" >&2; exit 1; }

BUNDLE=$(realpath "$1"); EVIDENCE=$(realpath -m "$2")
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
# The bundle's channel: Nightly unless the build says Stable.
if [[ ${APEX_CHANNEL:-nightly} == stable ]]; then
  SLUG=apex-deck APP_ID=dev.apexdeck.app PRODUCT='Apex Deck'
else
  SLUG=apex-deck-nightly APP_ID=dev.apexdeck.app.nightly PRODUCT='Apex Deck Nightly'
fi
SERVICE=$SLUG-provenance.service
TESTER=${APEX_ACCEPTANCE_USER:-apextest}
DISPLAY_NUM=:99
mkdir -p "$EVIDENCE"
step() { printf '\n=== %s\n' "$*"; }
fail() { echo "ACCEPTANCE FAILED: $*" >&2; exit 1; }

# Answers as github.com on this machine, until mirror_stop.
MIRROR_CA=/usr/local/share/ca-certificates/apex-acceptance.crt
mirror_start() {
  local dir=${2%/*}
  mkdir "$dir"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=github.com -addext subjectAltName=DNS:github.com \
    -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
  cp "$dir/cert.pem" "$MIRROR_CA"
  update-ca-certificates >/dev/null
  python3 -I "$HERE/release-mirror.py" "$dir/cert.pem" "$dir/key.pem" "$1" "$2" >/tmp/apex-acceptance-mirror.log 2>&1 &
  MIRROR_PID=$!
  echo '127.0.0.1 github.com # apex-acceptance' >>/etc/hosts
  for _ in $(seq 50); do
    curl --disable --fail --silent --head --output /dev/null "https://github.com/l1quid8/Apex-Deck/releases/tag/v$1" && return
    sleep 0.2
  done
  fail "the stand-in for the download site did not answer"
}
mirror_stop() {
  [[ -n ${MIRROR_PID:-} ]] || return 0
  kill "$MIRROR_PID" 2>/dev/null || true
  MIRROR_PID=
  sed -i '/# apex-acceptance$/d' /etc/hosts
  rm -f "$MIRROR_CA"
  update-ca-certificates --fresh >/dev/null
}

collect() {
  set +e
  mirror_stop
  journalctl --no-pager -b -u "$SERVICE" -u "$SLUG-daemon@*" >"$EVIDENCE/journal.txt" 2>&1
  [[ -n ${UID_T:-} ]] && journalctl --no-pager -b "_UID=$UID_T" >"$EVIDENCE/user-journal.txt" 2>&1
  journalctl -k -b --no-pager --grep=apparmor >"$EVIDENCE/apparmor.txt" 2>&1
  systemctl --no-pager status "$SERVICE" "$SLUG-daemon@*" >"$EVIDENCE/units.txt" 2>&1
  # shellcheck disable=SC2024 # root writes the evidence file
  [[ -n ${UID_T:-} ]] && sudo -u "$TESTER" DISPLAY=$DISPLAY_NUM xwd -root -silent 2>/dev/null >"$EVIDENCE/screen.xwd"
  local data="$(getent passwd "$TESTER" | cut -d: -f6)/.local/share/$APP_ID"
  stat -c '%U:%G %a %n' "$data" "$data/saved-chats-v1" >"$EVIDENCE/scope-modes.txt" 2>&1
  # The host's project list: tells a project the UI never showed from one it never added.
  find "$data" -maxdepth 3 -name 'lifecycle-v1.json' -exec cp {} "$EVIDENCE/" \; 2>/dev/null
  find "$data" -maxdepth 3 -printf '%M %u %s %p\n' >"$EVIDENCE/data-files.txt" 2>&1
  cp /tmp/apex-acceptance-*.log /tmp/apex-acceptance-*.xwd "$EVIDENCE/" 2>/dev/null
  chmod -R a+rX "$EVIDENCE"
  # The reason a run failed, in the job's own log as well as in the evidence.
  if (( status != 0 )); then
    for file in "$EVIDENCE"/apex-acceptance-launcher.log "$EVIDENCE"/units.txt "$EVIDENCE"/journal.txt "$EVIDENCE"/user-journal.txt "$EVIDENCE"/apparmor.txt; do
      printf '\n--- %s\n' "$(basename "$file")" >&2
      tail -n 60 "$file" >&2
    done
  fi
}
trap 'status=$?; collect' EXIT

step "Prepare a desktop account and its user manager (as a login would)"
id "$TESTER" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$TESTER"
UID_T=$(id -u "$TESTER")
systemctl start "user@$UID_T.service"
export XDG_RUNTIME_DIR=/run/user/$UID_T
as_user() {
  sudo -u "$TESTER" env -i PATH=/usr/bin:/bin HOME="$(getent passwd "$TESTER" | cut -d: -f6)" \
    DISPLAY=$DISPLAY_NUM XDG_SESSION_TYPE=x11 XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus" "$@"
}

# The real host uses a nonempty auth file to show Codex as signed in.
# Only the local fixture is installed for this account.
as_user sh -c 'umask 077; mkdir -p "$HOME/.codex"; echo "{}" >"$HOME/.codex/auth.json"'

step "Unpack the bundle as an administrator would"
WORK=$(mktemp -d /root/apex-bundle.XXXXXX)
tar -xf "$BUNDLE" -C "$WORK"
INSTALL=$(echo "$WORK"/*/apex-deck-install)
[[ -x $INSTALL ]] || fail "bundle has no apex-deck-install"

step "Install, answering the administrator ceremony on a real terminal"
expect -f - "$INSTALL" "$TESTER" "$UID_T" <<'EOF' | tee /tmp/apex-acceptance-install.log
set timeout 240
lassign $argv installer user uid
spawn $installer install --user $user
expect {
  -re {Type exactly: (ENROLL [0-9]+ ACCEPT SAME-ACCOUNT LIMIT (NO|ALLOW) LINGER)\r} {
    set answer $expect_out(1,string)
    if {![string match "ENROLL $uid *" $answer]} { puts "wrong UID in ceremony"; exit 3 }
    send -- "$answer\r"
  }
  timeout { puts "no ceremony prompt"; exit 2 }
  eof { puts "installer ended before ceremony"; exit 2 }
}
expect {
  -re {is installed for} {}
  timeout { exit 4 }
  eof { exit 4 }
}
lassign [wait] pid spawnid os_error value
exit $value
EOF
[[ ${PIPESTATUS[0]} -eq 0 ]] || fail "install did not complete"

step "Check services, launcher assets and refusal to install over authority"
systemctl is-active --quiet "$SERVICE" || fail "broker is not active"
systemctl is-active --quiet "$SLUG-daemon@$UID_T.service" || fail "desktop engine is not active"
test -x /usr/local/bin/$SLUG && test -x /usr/local/sbin/$SLUG-install
desktop-file-validate /usr/local/share/applications/$APP_ID.desktop
ls /usr/local/share/icons/hicolor/*/apps/$APP_ID.png >/dev/null
# The agent jail's own bubblewrap: root-owned, only the enrolled account may run it.
JAIL_DIR=/var/lib/$SLUG-jail
[[ "$(stat -c '%U:%G %a' $JAIL_DIR $JAIL_DIR/bwrap)" == \
   "root:$(id -gn "$TESTER") 750"$'\n'"root:$(id -gn "$TESTER") 750" ]] || fail "jail bubblewrap copy missing or loosely owned"
if "$INSTALL" install --user "$TESTER" </dev/null >/tmp/apex-acceptance-reinstall.log 2>&1; then
  fail "second install did not refuse existing authority"
fi
grep -q 'Existing authority found' /tmp/apex-acceptance-reinstall.log || fail "wrong refusal text"

step "Start a display and accessibility for the desktop account"
as_user Xvfb $DISPLAY_NUM -screen 0 1440x900x24 -nolisten tcp >/tmp/apex-acceptance-xvfb.log 2>&1 &
for _ in $(seq 50); do as_user xdpyinfo >/dev/null 2>&1 && break; sleep 0.2; done
as_user openbox >/tmp/apex-acceptance-openbox.log 2>&1 &
# A graphical login exports the display to D-Bus and its systemd user manager.
as_user dbus-update-activation-environment --systemd HOME XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS DISPLAY XDG_SESSION_TYPE
as_user env GSETTINGS_BACKEND=memory /usr/libexec/at-spi-bus-launcher --launch-immediately >/tmp/apex-acceptance-atspi.log 2>&1 &
as_user gdbus wait --session --timeout 30 org.a11y.Bus
as_user busctl --user set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true
DRIVER=/usr/local/libexec/apex-installed-test/ui-driver.py
install -D -m 0755 "$HERE/ui-driver.py" "$DRIVER"
# Only the driver gets this: the app refuses to start with an APEX_ variable set.
drive() { as_user APEX_UI_WINDOW="$PRODUCT" "$DRIVER" "$@"; }

broker_pid() { systemctl show -p MainPID --value "$SERVICE"; }
launch_ui() {
  echo "launching the UI"
  as_user timeout 120 /usr/local/bin/$SLUG >>/tmp/apex-acceptance-launcher.log 2>&1 || true
  drive wait-window --timeout 120 || fail "UI window did not appear"
  # The window must belong to the broker's supervised launch, not the launcher.
  local window pid parent
  window=$(as_user xdotool search --onlyvisible --name "^$PRODUCT\$" | head -1)
  pid=$(as_user xdotool getwindowpid "$window")
  parent=$(ps -o ppid= -p "$pid" | tr -d ' ')
  [[ $parent == "$(broker_pid)" ]] || fail "UI pid $pid has parent $parent, not the broker $(broker_pid)"
  [[ "$(stat -c %U /proc/$pid)" == "$TESTER" ]] || fail "UI is not running as $TESTER"
}

MARKERS=$(as_user sh -c 'mktemp -d "$HOME/apex-markers.XXXXXX"')

step "Launch through the broker; Allow once runs the request, Deny does not"
launch_ui
drive approve --marker "$MARKERS/allowed-1"
drive deny --marker "$MARKERS/denied-1"
[[ -f $MARKERS/allowed-1 ]] || fail "Allow once did not run the request"
[[ ! -e $MARKERS/denied-1 ]] || fail "Deny still ran the request"

step "Restart the broker: the supervised UI and engine are replaced, authority kept"
KEY_BEFORE=$(sha256sum /var/lib/$SLUG-provenance/public-key)
OLD_UI=$(pgrep -u "$TESTER" -f "/opt/$SLUG/.*/apex-deck" | head -1 || true)
echo "restarting the broker (old UI pid ${OLD_UI:-none})"
timeout 240 systemctl restart "$SERVICE" || fail "broker restart did not finish in 4 minutes"
echo "starting the engine"
timeout 240 systemctl start "$SLUG-daemon@$UID_T.service" || fail "engine start did not finish in 4 minutes"
for _ in $(seq 100); do [[ -z $OLD_UI ]] || ! kill -0 "$OLD_UI" 2>/dev/null && break; sleep 0.2; done
[[ -z $OLD_UI ]] || ! kill -0 "$OLD_UI" 2>/dev/null || fail "old UI survived broker restart"
[[ "$(sha256sum /var/lib/$SLUG-provenance/public-key)" == "$KEY_BEFORE" ]] || fail "authority key changed"
launch_ui
drive approve --marker "$MARKERS/allowed-2"
[[ -f $MARKERS/allowed-2 ]] || fail "approval after restart did not run"
[[ ! -e $MARKERS/denied-1 ]] || fail "denied request ran after restart"

if [[ -n ${3:-} ]]; then
  step "Update, reject an ordinary downgrade, explicitly roll back, then reapply the exact newer build"
  mkdir "$WORK/update"
  tar -xf "$3" -C "$WORK/update"
  ADMIN="/usr/local/sbin/$SLUG-install"
  FIRST=$(dirname "$INSTALL")
  NEXT=$(dirname "$WORK"/update/*/apex-deck-install)
  selected_release() {
    python3 -I -c 'import json,sys; s=json.load(open(sys.argv[1])); assert s["phase"]=="ready"; print(s["active"]["manifestSha256"])' "/var/lib/$SLUG-provenance/installation.json"
  }
  # Every approval and denial the broker recorded, one a line.
  approvals() {
    python3 -I - "/var/lib/$SLUG-provenance" <<'PY' | sort
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
journal = json.loads((root / "journal.json").read_bytes())
entries = journal["entries"]
log = root / "journal.log"
for line in log.read_bytes().splitlines() if log.exists() else []:
    change = json.loads(line)
    if change["g"] == journal["logGeneration"]:
        entries.update(change.get("e", {}))
for key, entry in entries.items():
    if entry["claimed"]:
        print(json.dumps([key, entry["receipt"]], sort_keys=True))
PY
  }
  approvals >"$WORK/approvals"
  [[ $(wc -l <"$WORK/approvals") -ge 3 ]] || fail "the approvals given before the update were not recorded"
  kept_approvals() {
    [[ -z "$(comm -23 "$WORK/approvals" <(approvals))" ]] || fail "$1 lost earlier approvals"
  }
  # Two builds, not one app under two numbers.
  app_hash() { tar -xOf "$1/release/payload.tar" resources/app.asar | sha256sum | cut -d' ' -f1; }
  daemon_hash() { tar -xOf "$1/release/payload.tar" resources/bin/apex-daemon | sha256sum | cut -d' ' -f1; }
  [[ "$(app_hash "$FIRST")" != "$(app_hash "$NEXT")" && "$(daemon_hash "$FIRST")" != "$(daemon_hash "$NEXT")" ]] || fail "the update is the same build"
  first_id=$(sha256sum "$FIRST/release/manifest.json" | cut -d' ' -f1)
  next_id=$(sha256sum "$NEXT/release/manifest.json" | cut -d' ' -f1)
  [[ $first_id != "$next_id" && $(selected_release) == "$first_id" ]] || fail "unexpected initial release"
  # As an older installer left it, without the key that signed the first build.
  # The update has to note it, since the next build may not list that key.
  first_signer=/var/lib/$SLUG-provenance/releases/$first_id/publisher.key
  [[ $(stat -c %s "$first_signer") == 32 ]] || fail "the install did not keep the key that signed it"
  cp "$first_signer" "$WORK/first-signer"
  rm "$first_signer"
  if [[ $SLUG == apex-deck ]]; then
    # The plain command, with nothing but the download site replaced: it asks
    # github.com for the latest release and downloads its installer from there.
    NEXT_VERSION=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$NEXT/release/manifest.json")
    mirror_start "$NEXT_VERSION" "$WORK/mirror/$(basename "$3")"
    if "$ADMIN" update >/tmp/apex-acceptance-no-bundle.log 2>&1; then fail "Stable updated from a release without an installer"; fi
    grep -qF "could not download the Linux installer of Apex Deck $NEXT_VERSION. Nothing was changed." /tmp/apex-acceptance-no-bundle.log ||
      fail "wrong refusal of a release without an installer"
    [[ $(selected_release) == "$first_id" ]] || fail "refused update changed the selected release"
    cp "$3" "$WORK/mirror/"
    "$ADMIN" update
    mirror_stop
  else
    "$ADMIN" update "$NEXT"
  fi
  [[ $(selected_release) == "$next_id" ]] || fail "new build was not selected"
  cmp "$first_signer" "$WORK/first-signer" || fail "the update did not note which key signed the first build"
  kept_approvals "the update"
  if "$ADMIN" update "$FIRST" > /tmp/apex-acceptance-downgrade.log 2>&1; then
    fail "update accepted an older build"
  fi
  # Stable's update changed the signing key and no longer lists the old one.
  refusal='highest accepted release'
  [[ $SLUG != apex-deck ]] || refusal='Invalid release signature'
  grep -q "$refusal" /tmp/apex-acceptance-downgrade.log || fail "wrong downgrade refusal"
  [[ $(selected_release) == "$next_id" ]] || fail "downgrade refusal changed the selected release"
  "$ADMIN" rollback
  [[ $(selected_release) == "$first_id" ]] || fail "rollback did not restore the first release"
  kept_approvals "the rollback"
  launch_ui
  drive approve --marker "$MARKERS/after-rollback"
  [[ -f $MARKERS/after-rollback ]] || fail "rollback interrupted approvals"
  "$ADMIN" update "$NEXT"
  [[ $(selected_release) == "$next_id" ]] || fail "reapply did not restore the newer release"
  kept_approvals "the second update"

  step "Repair after a write that was cut short, then roll back from a repair that failed"
  AUTHORITY=/var/lib/$SLUG-provenance
  (umask 077 && printf '{"schema":1,"ep' >"$AUTHORITY/installation.unfinished")
  "$ADMIN" repair
  [[ $(selected_release) == "$next_id" && ! -e $AUTHORITY/installation.unfinished ]] || fail "repair did not recover from an unfinished write"
  kept_approvals "the repair"
  # What a repair of the current release leaves when it never becomes healthy.
  python3 -I - "$AUTHORITY/release-history.json" <<'PY'
import json, sys
with open(sys.argv[1], "r+") as file:
    history = json.load(file)
    history["pending"] = history["current"]
    file.seek(0)
    file.truncate()
    json.dump(history, file)
PY
  (umask 077 && echo pending >"$AUTHORITY/service.pending")
  "$ADMIN" rollback
  [[ $(selected_release) == "$first_id" ]] || fail "rollback after a failed repair did not restore the first release"
  kept_approvals "the rollback after a failed repair"
  launch_ui
  drive approve --marker "$MARKERS/after-failed-repair"
  [[ -f $MARKERS/after-failed-repair ]] || fail "rollback after a failed repair interrupted approvals"
  [[ "$(sha256sum /var/lib/$SLUG-provenance/public-key)" == "$KEY_BEFORE" ]] || fail "update replaced authority"
fi

step "Uninstall keeps authority and the launcher is gone"
pkill -u "$TESTER" -f "/opt/$SLUG/" || true
/usr/local/sbin/$SLUG-install uninstall </dev/null
! systemctl is-active --quiet "$SERVICE" || fail "broker still active after uninstall"
[[ ! -e /usr/local/bin/$SLUG && ! -e /opt/$SLUG && ! -e $JAIL_DIR ]] || fail "uninstall left the tree, launcher or jail bubblewrap"
[[ -f /var/lib/$SLUG-provenance/public-key ]] || fail "uninstall removed authority without --purge"
if "$INSTALL" install --user "$TESTER" </dev/null >/tmp/apex-acceptance-reinstall-2.log 2>&1; then
  fail "install over kept authority was not refused"
fi

step "Installed-mode acceptance passed"
