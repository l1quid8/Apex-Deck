"""User-side channel selection. All privileged mutations go through trusted-dev."""
import importlib.util
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('trusted_dev', HERE / 'trusted-dev.py')
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)
support = Path.home() / 'Library/Application Support'
primary = support / 'dev.apexdeck.app'
nightly_test = support / 'dev.apexdeck.app.nightly'
dev_test = support / 'Apex Deck Test Data/Dev'
nightly_app = guard.ROOT.parent / 'Apex Deck Nightly Provenance/TrustedUI/Apex Deck Nightly.app'
dev_test_app = guard.DEV_TEST_ROOT / 'TrustedUI/Apex Deck.app'
primary_apps = {'stable':guard.PRODUCTION, 'dev':guard.DEV_APP, 'nightly':guard.NIGHTLY_PRIMARY_APP}


def executable(app):
    import plistlib
    with (app / 'Contents/Info.plist').open('rb') as stream:
        name = plistlib.load(stream)['CFBundleExecutable']
    return app / 'Contents/MacOS' / name


def owner():
    pid = guard.read_json(primary/'daemon.json')['pid']
    for found, _, uid, command in guard.processes():
        if found == pid and uid == os.getuid():
            for name, app in primary_apps.items():
                if command == str(app/'Contents/Resources/bin/apex-daemon'):
                    return name
    raise RuntimeError('Cannot confirm the primary daemon owner')


def app_action(pid, action):
    # Cocoa delivers the ordinary activation or quit request to this exact PID.
    expression = 'terminate()' if action == 'quit' else 'activateWithOptions:2'
    script = ['-e','use framework "AppKit"', '-e',f"set targetApp to current application's NSRunningApplication's runningApplicationWithProcessIdentifier:{pid}",
              '-e',f"targetApp's {expression}"]
    subprocess.run(['/usr/bin/osascript',*script],check=True,stdout=subprocess.DEVNULL)


def quit_primary_ui(name, closed_ui=None):
    if closed_ui is None:
        closed_ui = set()
    current_binary = str(executable(primary_apps[name]))
    paths = set()
    for app in primary_apps.values():
        if app.exists():
            paths.update((str(executable(app)), str(app/'Contents/Resources/Unified Computer Use.app/Contents/MacOS/SpikeApp')))
    requested = set()
    quiet_since = None
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        live = {pid:path for pid,_,uid,path in guard.processes() if uid == os.getuid() and path in paths}
        if live:
            quiet_since = None
            for pid in live.keys() - requested:
                try:
                    app_action(pid,'quit')
                except subprocess.CalledProcessError:
                    if any(row[0] == pid for row in guard.processes()): raise
                requested.add(pid)
                if live[pid] == current_binary:
                    closed_ui.add(pid)
        elif quiet_since is None:
            quiet_since = time.monotonic()
        elif time.monotonic() - quiet_since >= 1:
            return
        time.sleep(.15)
    raise RuntimeError('Primary UI or its helper is still open. Finish any save dialog before switching.')


def switch(channel, snapshot=None):
    if owner() == channel and snapshot is None:
        return
    # Keep the current workspace open while Terminal requests authorization.
    subprocess.run(['/usr/bin/sudo', '-v'], check=True)
    current = owner()
    if current == channel and snapshot is None: return
    system = guard.MacSystem(os.getuid())
    pid = guard.read_json(primary/'daemon.json')['pid']
    guard.check_idle_service(primary,pid,os.getuid(),lambda:guard.read_json(primary/'daemon.json')['pid'],system.query)
    closed = set()
    try:
        quit_primary_ui(current, closed)
        system.preflight('production' if current == 'stable' else 'dev')
        source = snapshot if snapshot is not None else primary_apps[channel]
        args = ['stop'] if channel == 'stable' else ['start', str(source)]
        subprocess.run(['/usr/bin/sudo','/usr/bin/python3','-I',str(HERE/'trusted-dev.py'),*args],check=True)
        if owner() != channel: raise RuntimeError('Primary channel verification failed')
    except (OSError, RuntimeError, subprocess.CalledProcessError):
        if closed:
            try:
                actual = owner()
                show(primary_apps[actual], None if actual == 'stable' else primary)
            except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as recovery:
                print('Could not reopen the current Primary workspace:', recovery, file=sys.stderr)
        raise


def login_ssh_agent():
    try:
        value = subprocess.check_output(
            ['/bin/launchctl', 'getenv', 'SSH_AUTH_SOCK'],
            text=True, stderr=subprocess.DEVNULL, timeout=2,
        ).strip()
        socket = Path(value)
        if socket.is_absolute():
            info = socket.stat()
            if info.st_uid == os.getuid() and stat.S_ISSOCK(info.st_mode):
                return str(socket)
    except (OSError, subprocess.SubprocessError):
        pass
    return None


def show(app, data=None):
    binary = executable(app)
    for pid,_,uid,command in guard.processes():
        if uid == os.getuid() and command == str(binary):
            app_action(pid,'activate')
            return
    env = {'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(Path.home())}
    if app in primary_apps.values():
        # Primary's saved SSH hosts use the signed-in Mac user's agent.
        agent = login_ssh_agent()
        if agent:
            env['SSH_AUTH_SOCK'] = agent
    if data is not None: env['APEX_DECK_DATA_DIR'] = str(data)
    subprocess.Popen([binary],env=env,stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,start_new_session=True)


def launch(channel, data, snapshot=None):
    if data == 'primary':
        switch(channel, snapshot)
        # Stable normally uses the stock desktop settings profile.
        show(primary_apps[channel], None if channel == 'stable' else primary)
    elif channel == 'dev' and data == 'test':
        dev_test.mkdir(parents=True,exist_ok=True,mode=0o700)
        show(dev_test_app,dev_test)
    elif channel == 'nightly' and data == 'test':
        show(nightly_app)
    else:
        raise ValueError('Unknown profile')


if __name__ == '__main__':
    if sys.argv[1:3] == ['dev', 'activate-ready'] and len(sys.argv) == 4:
        candidate = Path(sys.argv[3]).resolve(strict=True)
        staging = HERE.parent / 'staging/trusted-dev'
        if candidate.name != 'Apex Deck.app' or staging not in candidate.parents:
            sys.exit('Expected a signed Dev snapshot from this checkout.')
        try:
            launch('dev', 'primary', candidate)
        except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
            sys.exit(str(error))
    elif len(sys.argv) != 3 or sys.argv[1] not in primary_apps:
        sys.exit('Expected a channel and a data selection')
    elif sys.argv[2] == 'owner':
        print(owner())
    else:
        launch(sys.argv[1],sys.argv[2])
