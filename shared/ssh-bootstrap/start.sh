set -eu
bin=$apex_bin
case "$bin" in
  '~/'*) bin="$HOME/${bin#??}" ;;
esac
bin=$(command -v -- "$bin")
endpoint=$("$bin" endpoint)
listens() { [ -S "$endpoint" ] && "$bin" doctor | awk '/^endpoint: / { found=/\(answers\)$/; exit } END { exit !found }'; }
folder=$("$bin" data-dir)
case "$folder" in
  /*)
    if [ "$(printf '%s' "$folder" | tr -d '[:cntrl:]')" != "$folder" ]; then
      echo 'Deck reported an invalid host data folder.' >&2
      exit 1
    fi
    ;;
  *) echo 'Deck reported an invalid host data folder.' >&2; exit 1 ;;
esac
if [ -n "${apex_expected_id:-}" ]; then
  id=$(cat -- "$folder/host-id" 2>/dev/null || true)
  if [ "$id" != "$apex_expected_id" ]; then
    echo 'The remote data folder does not match the saved Deck host identity.' >&2
    exit 1
  fi
fi
if listens; then exit 0; fi
check_systemd_service() {
  existing=$(systemctl -p ExecStart --value "$@")
  case "$existing" in
    "{ path=$bin ; argv[]=$bin serve ;"*|"{ path=$bin ; argv[]=$bin serve --data-dir $folder ;"*)
      if [ "$(printf '%s\n' "$existing" | awk -F 'argv\\[\\]=' '{print NF-1}')" = 1 ]; then return 0; fi
      ;;
  esac
  echo 'The installed Deck service uses a different daemon command or data folder. Start the intended host there and retry.' >&2
  exit 1
}
if [ "$apex_os" = Linux ]; then
  if [ -n "${apex_authority:-}" ] && [ -d "$apex_authority" ]; then
    echo 'This Linux host has an administrator-managed Deck installation. Open Deck there and pair from its invitation.' >&2
    exit 1
  fi
  : "${XDG_RUNTIME_DIR:=/run/user/$(id -u)}"
  export XDG_RUNTIME_DIR
  system_unit="${apex_service%.service}@$(id -un).service"
  system_state=$(systemctl show -p LoadState --value "$system_unit" 2>/dev/null || true)
  template="${apex_service%.service}@.service"
  if { [ -n "$system_state" ] && [ "$system_state" != not-found ]; } ||
      [ -e "/etc/systemd/system/$template" ] || [ -e "/lib/systemd/system/$template" ] ||
      [ -e "/usr/lib/systemd/system/$template" ]; then
    if [ "$system_state" != loaded ]; then
      printf 'The configured Deck service %s is unavailable. Ask the host administrator to check it.\n' "$system_unit" >&2
      exit 1
    fi
    check_systemd_service show "$system_unit"
    case "$(systemctl show -p User --value "$system_unit")" in
      "$(id -un)"|"$(id -u)") ;;
      *) echo 'The installed Deck service uses a different account. Ask the host administrator to check it.' >&2; exit 1 ;;
    esac
    if ! systemctl --no-ask-password start "$system_unit"; then
      printf 'Ask the host administrator to run: sudo systemctl start %s\n' "$system_unit" >&2
      exit 1
    fi
  elif systemctl --user show-environment >/dev/null 2>&1; then
    account=$(id -un)
    linger() { loginctl show-user "$account" -p Linger --value 2>/dev/null; }
    if [ "$(linger)" != yes ]; then
      loginctl --no-ask-password enable-linger "$account" >/dev/null 2>&1 || true
      if [ "$(linger)" != yes ]; then
        printf 'The Deck user service needs lingering to survive SSH logout. Ask the host administrator to run: sudo loginctl enable-linger %s\n' "$account" >&2
        exit 1
      fi
    fi
    units="$HOME/.config/systemd/user"
    mkdir -p "$units"
    if [ ! -f "$units/$apex_service" ] && ! systemctl --user cat "$apex_service" >/dev/null 2>&1; then
      unit_arg() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/%/%%/g; s/\$/$$/g'; }
      (set -C; printf '[Unit]\nDescription=Apex Deck daemon\n[Service]\nExecStart="%s" serve --data-dir "%s"\nRestart=on-failure\n[Install]\nWantedBy=default.target\n' "$(unit_arg "$bin")" "$(unit_arg "$folder")" > "$units/$apex_service") ||
        [ -f "$units/$apex_service" ]
    fi
    systemctl --user daemon-reload
    check_systemd_service --user show "$apex_service"
    systemctl --user enable --now "$apex_service" >/dev/null
  else
    logs="$HOME/.local/state/apex-deck"
    mkdir -p "$logs"
    if command -v setsid >/dev/null 2>&1; then
      setsid nohup "$bin" serve --data-dir "$folder" </dev/null >>"$logs/daemon.log" 2>&1 &
    else
      nohup "$bin" serve --data-dir "$folder" </dev/null >>"$logs/daemon.log" 2>&1 &
    fi
  fi
else
  domain="gui/$(id -u)"
  job="$domain/$apex_mac_agent"
  plist="$HOME/Library/LaunchAgents/$apex_mac_agent.plist"
  if [ ! -f "$plist" ]; then plist="/Library/LaunchAgents/$apex_mac_agent.plist"; fi
  if [ -f "$plist" ]; then
    installed_bin=$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:0' "$plist")
    installed_action=$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:1' "$plist")
    if [ "$installed_bin" != "$bin" ] || [ "$installed_action" != serve ] ||
        /usr/libexec/PlistBuddy -c 'Print :Program' "$plist" >/dev/null 2>&1 ||
        /usr/libexec/PlistBuddy -c 'Print :ProgramArguments:4' "$plist" >/dev/null 2>&1; then
      echo 'The installed Deck LaunchAgent uses a different daemon command. Start the intended host there and retry.' >&2
      exit 1
    fi
    data_flag=$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:2' "$plist" 2>/dev/null || true)
    if [ -n "$data_flag" ]; then
      installed_folder=$(/usr/libexec/PlistBuddy -c 'Print :ProgramArguments:3' "$plist")
      if [ "$data_flag" != --data-dir ] || [ "$installed_folder" != "$folder" ]; then
        echo 'The installed Deck LaunchAgent uses a different data folder. Start the intended host there and retry.' >&2
        exit 1
      fi
    fi
  fi
  if launchctl print "$job" >/dev/null 2>&1; then
    if [ ! -f "$plist" ]; then
      echo 'The loaded Deck LaunchAgent configuration could not be verified. Open Deck under this SSH account.' >&2
      exit 1
    fi
    launchctl kickstart "$job"
  elif [ -f "$plist" ]; then
    if ! launchctl bootstrap "$domain" "$plist" && ! launchctl print "$job" >/dev/null 2>&1; then
      echo 'Open Deck on the Mac under this SSH account so its existing LaunchAgent can start.' >&2
      exit 1
    fi
    launchctl kickstart "$job"
  else
    # A bare Mac has no login agent. The detached host survives SSH disconnect,
    # and a later saved connection restarts it after a reboot.
    logs="$HOME/Library/Logs/$apex_product"
    mkdir -p "$logs"
    nohup "$bin" serve --data-dir "$folder" </dev/null >>"$logs/apex-daemon.log" 2>&1 &
  fi
fi
n=0
while [ "$n" -lt 50 ]; do
  listens && exit 0
  n=$((n+1)); sleep 0.2
done
echo 'The Deck host service did not start. Check its service log.' >&2
exit 1
