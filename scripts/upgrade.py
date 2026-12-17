# The authority-preserving upgrade transaction. One copy, two callers:
#
# - Installer, from the .pkg scripts/package-mac-upgrade.mjs builds:
#   `preflight` (preinstall) and `install` (postinstall). The build identity is
#   rendered into MANIFEST_JSON when the package is made.
# - The update job, as `auto <request.json>`: the provenance broker starts it as
#   a one-shot root job for the trusted UI (crates/apex-provenance/src/update.rs)
#   and it runs from the protected app's own Contents/Resources/updater. The
#   downloaded package's scripts never run; only its app is taken, and its build
#   identity is read from that app once its signature has been checked against
#   the team that signed the installed protected copy.
import hashlib,json,os,platform,plistlib,pwd,re,shutil,stat,subprocess,sys,time
from pathlib import Path
CHANNEL = 'stable'
CHANNEL_CONFIG_JSON = ''
MANIFEST_JSON = ''
M = json.loads(MANIFEST_JSON) if MANIFEST_JSON else None
_DEFAULT_CHANNEL = {
    'APP_ID': 'dev.apexdeck.app',
    'PRODUCT': 'Apex Deck',
    'CLI_ID': 'dev.apexdeck.cli',
    'MAC_ROOT': '/Library/Application Support/Apex Deck Provenance',
    'MAC_SOCKET': '/var/run/dev.apexdeck.provenance.sock',
    'MAC_SERVICE': 'dev.apexdeck.provenance',
    'MAC_AGENT': 'dev.apexdeck.daemon',
    'MAC_UPDATE': 'dev.apexdeck.update',
    'MAC_UPGRADES': '/Library/Application Support/Apex Deck Upgrade',
    'RESULT_FILE': '/Library/Application Support/Apex Deck Updates/last-update.json',
}
_CH = json.loads(CHANNEL_CONFIG_JSON) if CHANNEL_CONFIG_JSON else _DEFAULT_CHANNEL
APP_ID = _CH['APP_ID']
PRODUCT = _CH['PRODUCT']
CLI_ID = _CH['CLI_ID']
AGENT_LABEL = _CH['MAC_AGENT']
BROKER_LABEL = _CH['MAC_SERVICE']
BROKER_SOCKET = Path(_CH['MAC_SOCKET'])
ROOT = Path(_CH['MAC_ROOT'])
UPGRADES = Path(_CH['MAC_UPGRADES'])
STAGED = UPGRADES / M['id'] / (PRODUCT + '.app') if M else None
TRUSTED = ROOT / 'TrustedUI' / (PRODUCT + '.app')
DAEMON = TRUSTED / 'Contents/Resources/bin/apex-daemon'
APPLICATION = Path('/Applications') / (PRODUCT + '.app')
# ApexDriver Preview (opt-in, local only). A package that carries it also places
# /Applications/ApexDriver.app; ordinary updates never set DRIVER in the manifest.
DRIVER_STAGED = UPGRADES / M['id'] / 'ApexDriver.app' if M and 'driver' in M else None
DRIVER_APPLICATION = Path('/Applications') / 'ApexDriver.app'
DRIVER_BUNDLE_ID = 'dev.apexdeck.driver'
BROKER_PLIST = Path('/Library/LaunchDaemons') / (BROKER_LABEL + '.plist')
AUTHORITY = ('private-key','public-key','journal.json')
JOURNAL_LOG = 'journal.log'  # Optional on older installations; absence is part of the snapshot.

def authority_digest(name):
    try: return digest(ROOT/name)
    except FileNotFoundError:
        if name == JOURNAL_LOG: return None
        raise

def new_backup():
    # Never reuse evidence from an earlier attempt, even for the same package.
    attempt=1
    while True:
        suffix='' if attempt==1 else '-retry-'+str(attempt)
        backup=UPGRADES/('backup-'+M['id']+suffix)
        try: backup.mkdir(mode=0o700); return backup
        except FileExistsError: attempt+=1

def run(*args, required=True):
    result = subprocess.run([str(arg) for arg in args], capture_output=True, text=True, env={'PATH':'/usr/bin:/bin:/usr/sbin:/sbin'})
    if required and result.returncode: raise RuntimeError('Command failed: '+str(args[0])+' '+result.stderr.strip())
    return result

def protected(path):
    path = Path(path)
    for node in (path,*path.parents):
        st = node.lstat()
        if stat.S_ISLNK(st.st_mode) or st.st_uid != 0 or st.st_mode & 0o022:
            raise RuntimeError('Unprotected or linked path: '+str(node))

def regular(path):
    st = Path(path).lstat()
    if not stat.S_ISREG(st.st_mode): raise RuntimeError('Expected a regular file: '+str(path))

def digest(path):
    regular(path)
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def bundle_links(app):
    app = Path(app)
    if app.is_symlink(): raise RuntimeError('Linked app bundle')
    root = app.resolve(strict=True)
    for base,dirs,files in os.walk(root,followlinks=False):
        for name in dirs+files:
            item = Path(base)/name
            if item.is_symlink() and not item.resolve(strict=True).is_relative_to(root):
                raise RuntimeError('Bundle symlink escapes its root')

DEVELOPER_ID='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
# Any Developer ID for an administrator-run package; the update job narrows it to one team.
REQUIREMENT=DEVELOPER_ID
VERIFIER=Path(__file__).parent/'verify-protected-bundle.sh'

def validate_bundle(app):
    bundle_links(app)
    for image in (Path(app),Path(app)/'Contents/Resources/bin/apex-daemon',Path(app)/'Contents/Resources/bin/apex-provenance'):
        run('/usr/bin/codesign','--verify','--strict','-R='+REQUIREMENT,image)
    channel_args=('--channel',CHANNEL) if CHANNEL=='nightly' else ()
    run('/bin/bash',VERIFIER,*channel_args,app,M['ui'],M['daemon'],Path(app)/'Contents/Resources/bin/apex-provenance',M['broker'],*([M['cli']] if 'cli' in M else []))

def validate_driver(app):
    """ApexDriver Preview only: a signed Developer ID app with the preview marker
    in its Info.plist and the exact CDHash the package was built with. The broker
    and the helper check the same identifier and marker on every connection."""
    app = Path(app)
    bundle_links(app)
    run('/usr/bin/codesign','--verify','--strict','-R='+REQUIREMENT,app)
    info = bundle_info(app)
    if info.get('CFBundleIdentifier') != DRIVER_BUNDLE_ID or str(info.get('ApexDriverPreview','')) != '1':
        raise RuntimeError('ApexDriver bundle lacks the preview identity')
    details = codesign_details(app,4)
    if '(runtime)' not in details: raise RuntimeError('ApexDriver hardened runtime is absent')
    if cdhash(app) != M['driver']: raise RuntimeError('ApexDriver CDHash differs from the selected candidate')

def update_config(config_path,ui,daemon,cli=None):
    regular(config_path)
    original = json.loads(Path(config_path).read_bytes())
    if not isinstance(original,dict) or not isinstance(original.get('uiCdhash'),str) or not isinstance(original.get('daemonCdhash'),str):
        raise RuntimeError('Invalid existing authority config')
    updated = dict(original,uiCdhash=ui,daemonCdhash=daemon)
    updated.pop('cliCdhash',None)
    if cli is not None:
        if not isinstance(cli,str) or not re.fullmatch(r'[a-f0-9]{40}',cli): raise RuntimeError('Invalid CLI CDHash')
        updated['cliCdhash']=cli
    temporary = Path(str(config_path)+'.upgrade-new')
    with temporary.open('xb') as f:
        f.write((json.dumps(updated)+'\n').encode()); f.flush(); os.fsync(f.fileno())
    os.chmod(temporary,0o600)
    os.replace(temporary,config_path)

def app_running(uid=None):
    # Any signed-in person's copy, or with `uid` only that person's: with Fast User Switching each has their own.
    who=('-U',str(uid)) if uid is not None else ()
    return run('/usr/bin/pgrep',*who,'-x',PRODUCT,required=False).returncode == 0

def daemon_targets():
    return {
        str(TRUSTED / 'Contents/Resources/bin/apex-daemon'),
        str(APPLICATION / 'Contents/Resources/bin/apex-daemon'),
    }

def channel_daemon_running():
    # Match only this channel's daemon executables so Stable and Nightly can
    # update independently while the other channel remains live.
    targets = daemon_targets()
    processes = run('/bin/ps', '-axo', 'pid=,comm=', required=False)
    if processes.returncode:
        return True
    for line in processes.stdout.splitlines():
        _, _, command = line.strip().partition(' ')
        if command.strip() in targets:
            return True
    return False

def require_helper_stopped():
    # The helper caches its parent daemon's signing hash at launch. Replacing
    # that daemon under a live helper leaves it unable to authorize new turns.
    # Match the protected executable exactly, across every signed-in account;
    # never stop a helper that may still own another person's active turn.
    helper=TRUSTED/'Contents/Resources/Unified Computer Use.app/Contents/MacOS/SpikeApp'
    processes=run('/bin/ps','-axo','comm=',required=False)
    if processes.returncode:
        raise RuntimeError('Could not check whether Unified Computer Use is still running, so nothing was installed. Try the update again.')
    if str(helper) in (line.strip() for line in processes.stdout.splitlines()):
        raise RuntimeError('Unified Computer Use is still running from the installed '+PRODUCT+', so nothing was installed. Finish any active computer-use work, then sign out of the macOS account running it and sign back in before retrying the update. Other signed-in accounts may also need to sign out.')

def preflight(payload=False):
    if os.geteuid()!=0: raise RuntimeError('macOS Installer administrator authorization is required')
    if app_running(): raise RuntimeError('Quit '+PRODUCT+' before installing this upgrade, then retry in Installer.')
    require_helper_stopped()
    protected(ROOT); protected(ROOT/'TrustedUI'); protected(TRUSTED); protected(ROOT/'apex-provenance'); protected(BROKER_PLIST)
    for name in (*AUTHORITY,'config.json'):
        regular(ROOT/name); protected(ROOT/name)
    if (ROOT/JOURNAL_LOG).exists() or (ROOT/JOURNAL_LOG).is_symlink():
        regular(ROOT/JOURNAL_LOG); protected(ROOT/JOURNAL_LOG)
    regular(BROKER_PLIST)
    config = json.loads((ROOT/'config.json').read_bytes())
    if not isinstance(config,dict) or not all(isinstance(config.get(k),str) for k in ('uiCdhash','daemonCdhash')): raise RuntimeError('Invalid authority config')
    with BROKER_PLIST.open('rb') as f: broker = plistlib.load(f)
    if broker.get('Label')!=BROKER_LABEL or broker.get('ProgramArguments')!=[str(ROOT/'apex-provenance')]: raise RuntimeError('Unexpected broker service configuration')
    if APPLICATION.is_symlink() or not APPLICATION.is_dir(): raise RuntimeError('Expected an existing regular '+str(APPLICATION))
    # /Applications itself may be admin-writable; only this fixed bundle is replaced.
    for parent in (Path('/Library'),Path('/Library/Application Support')): protected(parent)
    if UPGRADES.exists(): protected(UPGRADES)
    else: UPGRADES.mkdir(mode=0o700)
    st = os.stat('/dev/console')
    if st.st_uid < 500: raise RuntimeError('An ordinary user must be signed in to install this upgrade')
    user = pwd.getpwuid(st.st_uid)
    agent = Path(user.pw_dir)/'Library/LaunchAgents'/(AGENT_LABEL+'.plist')
    regular(agent)
    if agent.is_symlink() or agent.stat().st_uid!=user.pw_uid: raise RuntimeError('Unsafe user service plist')
    with agent.open('rb') as f: config_agent=plistlib.load(f)
    if config_agent.get('Label')!=AGENT_LABEL or config_agent.get('ProgramArguments',[None])[0]!=str(TRUSTED/'Contents/Resources/bin/apex-daemon'): raise RuntimeError('The existing user service does not target the protected daemon; stop and inspect.')
    if payload:
        protected(STAGED); validate_bundle(STAGED)
        if DRIVER_STAGED is not None:
            protected(DRIVER_STAGED); validate_driver(DRIVER_STAGED)
    return user,agent

def repair_broker_plist():
    """The broker must run as an Interactive job: people wait on its approvals,
    and a Background job's throttled CPU and disk I/O stretched each serial
    transaction to many seconds under build load. Returns True when rewritten."""
    with BROKER_PLIST.open('rb') as f: service = plistlib.load(f)
    if service.get('ProcessType') == 'Interactive': return False
    service['ProcessType'] = 'Interactive'
    staged = BROKER_PLIST.with_name(BROKER_PLIST.name + '.next')
    with staged.open('wb') as f: plistlib.dump(service, f)
    os.chmod(staged, 0o644); os.replace(staged, BROKER_PLIST)
    return True

def service_pid(state):
    match=re.search(r'^\s*pid = ([0-9]+)\s*$',state,re.MULTILINE)
    return int(match.group(1)) if match else None

def broker_socket_identity():
    try:
        info=BROKER_SOCKET.lstat()
        if stat.S_ISSOCK(info.st_mode): return (info.st_dev,info.st_ino,info.st_ctime_ns)
    except FileNotFoundError: pass
    return None

def wait_for_broker(previous_pid,previous_socket):
    for _ in range(20):
        result=run('/bin/launchctl','print','system/'+BROKER_LABEL,required=False)
        pid=service_pid(result.stdout)
        socket=broker_socket_identity()
        running=re.search(r'^\s*state = running\s*$',result.stdout,re.MULTILINE)
        if result.returncode==0 and running and pid and pid!=previous_pid and socket is not None and socket!=previous_socket:
            try: os.kill(pid,0)
            except (ProcessLookupError,PermissionError): pass
            else: return pid
        time.sleep(1)
    raise RuntimeError('Protected broker did not become ready within 20 seconds (new live PID, running service, and fresh socket required)')

def other_services(uid):
    # With Fast User Switching every signed-in account runs its own background service, all from
    # the one protected daemon being replaced. Their Deck is closed (checked first), so nobody there
    # will start it again: the install stops each one and starts it again from the same plist.
    # Directory (network or mobile) accounts can be missing from getpwall, so a running daemon's owner is looked up too.
    people={person.pw_uid:person for person in pwd.getpwall()}
    targets=daemon_targets()
    for line in run('/bin/ps','-axo','uid=,comm=',required=False).stdout.splitlines():
        owner,_,command=line.strip().partition(' ')
        command=command.strip()
        same_channel = command in targets or (CHANNEL == 'stable' and Path(command).name == 'apex-daemon' and 'Nightly' not in command)
        if not same_channel or not owner.isdigit() or int(owner) in people: continue
        try: people[int(owner)]=pwd.getpwuid(int(owner))
        except KeyError: raise RuntimeError(PRODUCT+'\'s background service is running in an account this Mac can\'t look up, so nothing was installed. Sign out of that account, then try the update again.')
    found={}
    for person in people.values():
        if person.pw_uid<500 or person.pw_uid==uid: continue
        if run('/bin/launchctl','print','gui/'+str(person.pw_uid)+'/'+AGENT_LABEL,required=False).returncode: continue
        plist=Path(person.pw_dir)/'Library/LaunchAgents'/(AGENT_LABEL+'.plist')
        try: st=os.lstat(plist)
        except FileNotFoundError: st=None
        if st is None or not stat.S_ISREG(st.st_mode) or st.st_uid!=person.pw_uid:
            raise RuntimeError(PRODUCT+'\'s background service in another account on this Mac isn\'t set up the usual way, so nothing was installed. Sign out of that account, then try the update again.')
        found[person.pw_uid]=(person.pw_gecos or person.pw_name,plist)
    return found

def start_service(uid,plist):
    # Why the account's background service didn't start, or None once it has.
    try: result=run('/bin/launchctl','bootstrap','gui/'+str(uid),plist,required=False)
    except BaseException as error: return str(error) or error.__class__.__name__
    return (result.stderr.strip() or 'launchctl exited '+str(result.returncode)) if result.returncode else None

def install(notes=None):
    # `notes` collects what Deck should still be told when the install itself succeeded or rolled back cleanly.
    notes=[] if notes is None else notes
    user,agent = preflight(payload=True)
    others=other_services(user.pw_uid)
    domain='gui/'+str(user.pw_uid)
    agent_loaded=run('/bin/launchctl','print',domain+'/'+AGENT_LABEL,required=False).returncode==0
    broker_state=run('/bin/launchctl','print','system/'+BROKER_LABEL,required=False)
    broker_loaded=broker_state.returncode==0
    previous_broker_pid=service_pid(broker_state.stdout)
    steps=[]; stopped=False; config_changed=False; complete=False; records={}; broker_stopped=False; broker_started=False; recovery_ok=False; others_stopped=[]
    lock=UPGRADES/'install.lock'; lock.mkdir(mode=0o700)
    try:
        backup=new_backup()
        agent_hash=digest(agent)
    except BaseException:
        lock.rmdir()
        raise
    try:
        if agent_loaded: run('/bin/launchctl','bootout',domain+'/'+AGENT_LABEL)
        stopped=True
        for uid,(name,plist) in others.items():
            target='gui/'+str(uid)+'/'+AGENT_LABEL
            if run('/bin/launchctl','bootout',target,required=False).returncode==0: others_stopped.append((uid,name,plist))
            # One gone since it was found, such as that account signing out, has nothing to stop or start again.
            elif run('/bin/launchctl','print',target,required=False).returncode==0:
                raise RuntimeError(PRODUCT+'\'s background service in the account "'+name+'" couldn\'t be stopped, so nothing was installed. Sign out of that account, then try the update again.')
        for _ in range(30):
            if not channel_daemon_running(): break
            time.sleep(1)
        # Still running: a daemon for this channel that no account's service stopped.
        if channel_daemon_running(): raise RuntimeError('An '+PRODUCT+' background service that the update couldn\'t stop is still running on this Mac, so nothing was installed. Quit it, then try the update again.')
        if app_running(user.pw_uid): raise RuntimeError(PRODUCT+' was opened again while the update was starting, so nothing was installed. Quit it, then try the update again.')
        if app_running(): raise RuntimeError(PRODUCT+' was opened in another account on this Mac while the update was starting, so nothing was installed. Quit it there, then try the update again.')
        require_helper_stopped()
        if broker_loaded:
            run('/bin/launchctl','bootout','system/'+BROKER_LABEL); broker_stopped=True
        # Snapshot only after both writers have stopped. No user-store files are touched.
        records={name:authority_digest(name) for name in (*AUTHORITY,JOURNAL_LOG)}
        authority_backup=backup/'authority'; authority_backup.mkdir(mode=0o700)
        for name in (*records,'config.json'):
            if name in records and records[name] is None: continue
            run('/usr/bin/ditto',ROOT/name,authority_backup/name)
            if digest(ROOT/name)!=digest(authority_backup/name): raise RuntimeError('Authority backup verification failed')
        run('/usr/bin/ditto',agent,backup/(AGENT_LABEL+'.plist'))
        (backup/'manifest.json').write_text(json.dumps(dict(M,records=records,agentSha256=agent_hash),indent=2)+'\n')
        candidate=backup/'candidate.app'
        run('/usr/bin/ditto',STAGED,candidate)
        run('/usr/sbin/chown','-R','root:wheel',candidate)
        run('/bin/chmod','-RN',candidate)
        run('/bin/chmod','-R','go-w',candidate)
        protected(candidate); validate_bundle(candidate)
        broker_candidate=backup/'candidate-broker'
        run('/usr/bin/install','-o','root','-g','wheel','-m','755',candidate/'Contents/Resources/bin/apex-provenance',broker_candidate)
        applications_candidate=Path('/Applications')/(PRODUCT+'.app.upgrade-'+backup.name.removeprefix('backup-'))
        if applications_candidate.exists() or applications_candidate.is_symlink(): raise RuntimeError('Application staging path already exists')
        run('/usr/bin/ditto',candidate,applications_candidate)
        validate_bundle(applications_candidate)
        driver_candidate=None
        if DRIVER_STAGED is not None:
            driver_candidate=backup/'candidate-driver.app'
            run('/usr/bin/ditto',DRIVER_STAGED,driver_candidate)
            run('/usr/sbin/chown','-R','root:wheel',driver_candidate)
            run('/bin/chmod','-RN',driver_candidate)
            run('/bin/chmod','-R','go-w',driver_candidate)
            protected(driver_candidate); validate_driver(driver_candidate)
            if DRIVER_APPLICATION.is_symlink() or (DRIVER_APPLICATION.exists() and not DRIVER_APPLICATION.is_dir()):
                raise RuntimeError('Unexpected /Applications/ApexDriver.app; remove it or inspect it first')
        require_helper_stopped()
        if digest(agent)!=agent_hash or app_running(): raise RuntimeError('Service settings or active app changed during staging')
        def swap(active,replacement,saved):
            # Save each original before replacing; recovery never removes an original.
            if saved.exists() or saved.is_symlink(): raise RuntimeError('Backup destination already exists')
            os.rename(active,saved); steps.append((active,saved))
            os.rename(replacement,active)
        swap(TRUSTED,candidate,backup/'previous-trusted.app')
        swap(ROOT/'apex-provenance',broker_candidate,backup/'previous-broker')
        swap(APPLICATION,applications_candidate,backup/'previous-applications.app')
        if driver_candidate is not None:
            # First install may have no previous ApexDriver.app; remember its absence
            # so a rollback removes what this install added.
            if DRIVER_APPLICATION.exists() or DRIVER_APPLICATION.is_symlink():
                swap(DRIVER_APPLICATION,driver_candidate,backup/'previous-driver.app')
            else:
                os.rename(driver_candidate,DRIVER_APPLICATION); steps.append((DRIVER_APPLICATION,None))
        update_config(ROOT/'config.json',M['ui'],M['daemon'],M.get('cli')); config_changed=True
        for name,want in records.items():
            if authority_digest(name)!=want: raise RuntimeError('Authority changed during installation')
        validate_bundle(TRUSTED); validate_bundle(APPLICATION)
        if driver_candidate is not None: validate_driver(DRIVER_APPLICATION)
        previous_socket=broker_socket_identity()
        repair_broker_plist()
        run('/bin/launchctl','bootstrap','system',BROKER_PLIST); broker_started=True
        wait_for_broker(previous_broker_pid,previous_socket)
        # Startup validates and replays the signed journal, then folds journal.log
        # into journal.json before publishing its socket. Those bytes may change;
        # only the signing identity must remain byte-identical after it is live.
        for name in ('private-key','public-key'):
            if digest(ROOT/name)!=records[name]: raise RuntimeError('Authority changed before the app was reopened')
        if digest(agent)!=agent_hash: raise RuntimeError('User service plist changed during installation')
        install_update_service()
        # The same plist is retained byte for byte, including its protected daemon path.
        # App launch is left to the operator after Installer reports success.
        (backup/'installation-verified.json').write_text(json.dumps(dict(M,authorityPreserved=True,agentPreserved=True))+'\n')
        complete=True
        print(PRODUCT+' upgrade verified. Original apps and authority backup retained at '+str(backup),flush=True)
    except BaseException:
        recovery=[]
        try:
            if broker_started: run('/bin/launchctl','bootout','system/'+BROKER_LABEL)
        except BaseException as error: recovery.append(str(error))
        if recovery:
            # A live replacement broker may still write the journal. Retain the
            # complete new installation and recovery lock rather than mixing it
            # with restored files underneath that process.
            print('ROLLBACK NEEDS ATTENTION: '+repr(recovery)+'; retained evidence '+str(backup),file=sys.stderr)
            raise
        for active,saved in reversed(steps):
            try:
                if saved is None:
                    # This install added it; there was no original to restore.
                    if active.exists() or active.is_symlink(): os.rename(active,backup/('failed-'+active.name))
                    continue
                if active.exists() or active.is_symlink(): os.rename(active,backup/('failed-'+saved.name))
                os.rename(saved,active)
            except BaseException as error: recovery.append(str(error))
        if config_changed:
            try:
                temporary=ROOT/'config.json.upgrade-rollback'
                run('/usr/bin/ditto',backup/'authority/config.json',temporary)
                os.replace(temporary,ROOT/'config.json')
            except BaseException as error: recovery.append(str(error))
        for name,want in records.items():
            try:
                if authority_digest(name)!=want:
                    if (ROOT/name).exists() or (ROOT/name).is_symlink():
                        os.rename(ROOT/name,backup/('failed-'+name))
                    if want is not None: run('/usr/bin/ditto',backup/'authority'/name,ROOT/name)
                if authority_digest(name)!=want: raise RuntimeError('Authority recovery verification failed: '+name)
            except BaseException as error: recovery.append(str(error))
        if broker_loaded and broker_stopped and not recovery:
            try: run('/bin/launchctl','bootstrap','system',BROKER_PLIST)
            except BaseException as error: recovery.append(str(error))
        recovery_ok=not recovery
        if recovery: print('ROLLBACK NEEDS ATTENTION: '+repr(recovery)+'; retained evidence '+str(backup),file=sys.stderr)
        raise
    finally:
        if complete or recovery_ok: lock.rmdir()
        else: (lock/'recovery-needed.txt').write_text('Inspect retained rollback evidence at '+str(backup)+' before any further upgrade.\n')
        # Each service is started on its own, so one that can't start never keeps another stopped.
        # A successful install leaves the user host stopped for explicit native verification.
        # A failed attempt restarts only the previously loaded, unchanged LaunchAgent; Deck reopening starts it otherwise.
        if not complete and stopped and agent_loaded and recovery_ok:
            try: unchanged=digest(agent)==agent_hash
            except BaseException: unchanged=False
            problem=start_service(user.pw_uid,agent) if unchanged else 'its service file changed or is gone'
            if problem: print('Previous user service could not be restarted: '+problem,file=sys.stderr)
        # Other accounts' services come back either way, on whichever copy is now in place. Nobody
        # there is about to open Deck, so one that won't start is reported along with what brings it back.
        if complete or recovery_ok:
            for uid,name,plist in others_stopped:
                problem=start_service(uid,plist)
                if not problem: continue
                print('The background service for account '+str(uid)+' could not be restarted: '+problem,file=sys.stderr)
                notes.append(PRODUCT+'\'s background service in the account "'+name+'" didn\'t start again, so agents and phone connections there stay off until '+PRODUCT+' is opened in that account.')
        else:
            # Not started on a copy that needs checking; say whose service is off and stays off.
            for uid,name,plist in others_stopped:
                notes.append(PRODUCT+'\'s background service in the account "'+name+'" was stopped for the update and stays off until this is sorted out.')

# ---------------------------------------------------------------- update job
# "Restart to update": the broker, which runs nothing itself, only drops a
# request into QUEUE; launchd starts this job whenever QUEUE is not empty. Deck
# quits as soon as the broker accepts, so the package is copied, unpacked and
# checked while Deck closes, the transaction above runs once it has, and Deck is
# reopened whichever way it went. The request stays queued until the job is
# done: that is what the broker reads as "an update is already installing".

JOB_LABEL=_CH['MAC_UPDATE']
UPDATE_PLIST=Path('/Library/LaunchDaemons')/(JOB_LABEL+'.plist')
QUEUE=UPGRADES/'queue'
JOBS=UPGRADES/'jobs'
RUNNING_AS_JOB=False
# Root-owned but readable by the signed-in user, so Deck can say how it went.
RESULTS=Path(_CH['RESULT_FILE']).parent
RESULT_NAME=Path(_CH['RESULT_FILE']).name
UPDATE_LOG='/var/log/apex-deck-nightly-update.log' if CHANNEL=='nightly' else '/var/log/apex-deck-update.log'
UUID=re.compile(r'^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$')
VERSION=re.compile(r'^\d+(?:\.\d+){1,3}$')
BUILD_NUMBER=re.compile(r'^[1-9][0-9]*$')
MAX_BUILD_NUMBER=9007199254740991
PACKAGE_LIMIT=4*1024**3
EXIT_WAIT=120
# Verified backups this job made; each holds two whole apps.
KEEP_BACKUPS=2
KEEP_JOBS=5

def version_key(value):
    if not isinstance(value,str) or not VERSION.match(value): raise RuntimeError('Invalid version: '+repr(value))
    parts=[int(part) for part in value.split('.')]
    return tuple(parts+[0]*(4-len(parts)))

def parse_build_number(value):
    if type(value) is int and 1<=value<=MAX_BUILD_NUMBER: return value
    if isinstance(value,str) and BUILD_NUMBER.match(value):
        parsed=int(value)
        if 1<=parsed<=MAX_BUILD_NUMBER: return parsed
    raise RuntimeError('Invalid build number: '+repr(value))

def validate_manifest(value):
    # The same shape scripts/package-mac-upgrade.mjs renders into a package.
    for key in ('ui','daemon','broker',*(('cli',) if 'cli' in value else ())):
        if not isinstance(value.get(key),str) or not re.match(r'^[a-f0-9]{40}$',value[key]): raise RuntimeError('Invalid '+key+' CDHash')
    if not isinstance(value.get('id'),str) or not UUID.match(value['id']): raise RuntimeError('Invalid upgrade id')
    version_key(value.get('version'))
    result={key:value[key] for key in ('id','version','ui','daemon','broker',*(('cli',) if 'cli' in value else ()))}
    if 'channel' in value:
        if value['channel']!=CHANNEL: raise RuntimeError('Upgrade channel mismatch')
        result['channel']=value['channel']
    if 'buildNumber' in value:
        result['buildNumber']=parse_build_number(value['buildNumber'])
    return result

def read_request(path):
    path=Path(path); protected(path); regular(path)
    value=json.loads(path.read_bytes())
    expected={'id','version','package','sha256','size','uid'}
    if CHANNEL=='nightly': expected.add('buildNumber')
    if not isinstance(value,dict) or set(value)!=expected: raise RuntimeError('Malformed update request')
    if not isinstance(value['id'],str) or not UUID.match(value['id']): raise RuntimeError('Invalid update id')
    version_key(value['version'])
    if CHANNEL=='nightly':
        if type(value['buildNumber']) is not int or not 1<=value['buildNumber']<=MAX_BUILD_NUMBER: raise RuntimeError('Invalid update build number')
    package=value['package']
    if not isinstance(package,str) or not package.startswith('/') or not package.endswith('.pkg') or '\0' in package or '/../' in package: raise RuntimeError('Invalid update package path')
    if not isinstance(value['sha256'],str) or not re.match(r'^[a-f0-9]{64}$',value['sha256']): raise RuntimeError('Invalid update checksum')
    if type(value['size']) is not int or not 0<value['size']<=PACKAGE_LIMIT: raise RuntimeError('Invalid update size')
    if type(value['uid']) is not int or value['uid']<500: raise RuntimeError('Invalid requesting user')
    return value

def copy_package(source,target,size,sha256,uid):
    # One descriptor, read once: what is hashed is exactly what is unpacked.
    fd=os.open(source,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    try:
        st=os.fstat(fd)
        if not stat.S_ISREG(st.st_mode) or st.st_uid!=uid or st.st_size!=size: raise RuntimeError('The downloaded update is not the file Deck checked')
        sha=hashlib.sha256(); copied=0
        with open(os.open(target,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600),'wb') as out:
            while True:
                chunk=os.read(fd,1<<20)
                if not chunk: break
                copied+=len(chunk)
                if copied>size: raise RuntimeError('The downloaded update changed while it was copied')
                sha.update(chunk); out.write(chunk)
            out.flush(); os.fsync(out.fileno())
    finally: os.close(fd)
    if copied!=size or sha.hexdigest()!=sha256: raise RuntimeError('The downloaded update does not match its checksum')

def codesign_details(image,verbose):
    result=run('/usr/bin/codesign','-d','--verbose='+str(verbose),image)
    return result.stdout+result.stderr

def team_of(image):
    match=re.search(r'^TeamIdentifier=([A-Z0-9]{10})$',codesign_details(image,2),re.MULTILINE)
    if not match: raise RuntimeError('The installed '+PRODUCT+' has no Developer ID team, so it cannot pin who may update it')
    return match.group(1)

def cdhash(image):
    match=re.search(r'^CDHash=([a-fA-F0-9]{40})$',codesign_details(image,4),re.MULTILINE)
    if not match: raise RuntimeError('Signed image has no CDHash: '+str(image))
    return match.group(1).lower()

def bundle_info(app):
    path=Path(app)/'Contents/Info.plist'; regular(path)
    with path.open('rb') as f: return plistlib.load(f)

def macos_version():
    return run('/usr/bin/sw_vers','-productVersion').stdout.strip()

def stage(job,request):
    package=job/'update.pkg'
    copy_package(request['package'],package,request['size'],request['sha256'],request['uid'])
    expanded=job/'expanded'
    # Unpacking runs none of the package's scripts.
    run('/usr/sbin/pkgutil','--expand-full',package,expanded)
    payload=expanded/'Payload'/(PRODUCT+'.app')
    if payload.is_symlink() or not payload.is_dir(): raise RuntimeError('The update package holds no '+PRODUCT+'.app')
    bundle_links(payload)
    holder=UPGRADES/request['id']
    holder.mkdir(mode=0o700)
    staged=holder/(PRODUCT+'.app')
    run('/usr/bin/ditto',payload,staged)
    run('/usr/sbin/chown','-R','root:wheel',staged)
    run('/bin/chmod','-RN',staged)
    run('/bin/chmod','-R','go-w',staged)
    shutil.rmtree(expanded); package.unlink()
    protected(staged)
    return staged

def identify(app,request):
    # Only the team that signed the installed protected copy may replace it.
    global REQUIREMENT
    app=Path(app)
    REQUIREMENT=DEVELOPER_ID+' and certificate leaf[subject.OU] = "'+team_of(TRUSTED)+'"'
    run('/usr/bin/codesign','--verify','--deep','--strict','-R=identifier "'+APP_ID+'" and '+REQUIREMENT,app)
    for image in (app/'Contents/Resources/bin/apex-daemon',app/'Contents/Resources/bin/apex-provenance'):
        run('/usr/bin/codesign','--verify','--strict','-R='+REQUIREMENT,image)
    cli=app/'Contents/Resources/bin/apex'
    cli_identity={}
    if cli.exists() or cli.is_symlink():
        if cli.is_symlink() or not cli.is_file(): raise RuntimeError('Invalid CLI executable')
        run('/usr/bin/codesign','--verify','--strict','-R=identifier "'+CLI_ID+'" and '+REQUIREMENT,cli)
        cli_identity={'cli':cdhash(cli)}
    info=bundle_info(app)
    version=info.get('CFBundleShortVersionString')
    if info.get('CFBundleIdentifier')!=APP_ID: raise RuntimeError('The update is not '+PRODUCT)
    if version!=request['version']: raise RuntimeError('The downloaded app is version '+str(version)+', not '+request['version'])
    trusted_info=bundle_info(TRUSTED)
    installed=trusted_info.get('CFBundleShortVersionString')
    nightly_fields={}
    if CHANNEL=='nightly':
        new_build=parse_build_number(info.get('CFBundleVersion'))
        installed_build=parse_build_number(trusted_info.get('CFBundleVersion'))
        if new_build!=request['buildNumber']: raise RuntimeError('The downloaded app is build '+str(new_build)+', not '+str(request['buildNumber']))
        if new_build<=installed_build: raise RuntimeError('Build '+str(new_build)+' is not newer than the installed build '+str(installed_build))
        if version_key(version)<version_key(installed): raise RuntimeError('Version '+version+' is older than the installed '+str(installed))
        nightly_fields={'channel':'nightly','buildNumber':new_build}
    else:
        if version_key(version)<=version_key(installed): raise RuntimeError('Version '+version+' is not newer than the installed '+str(installed))
    minimum=info.get('LSMinimumSystemVersion')
    if minimum and version_key(minimum)>version_key(macos_version()): raise RuntimeError('Version '+version+' needs macOS '+minimum+' or later')
    if platform.machine() not in run('/usr/bin/lipo','-archs',app/'Contents/MacOS'/PRODUCT).stdout.split(): raise RuntimeError('The update is not built for this Mac ('+platform.machine()+')')
    return validate_manifest({**cli_identity,**nightly_fields,'id':request['id'],'version':version,'ui':cdhash(app),'daemon':cdhash(app/'Contents/Resources/bin/apex-daemon'),'broker':cdhash(app/'Contents/Resources/bin/apex-provenance')})

def use_manifest(manifest,staged):
    global M,STAGED
    M=manifest; STAGED=Path(staged)

def closed_within(seconds,uid=None):
    for _ in range(seconds):
        if not app_running(uid): return True
        time.sleep(1)
    return not app_running(uid)

def wait_for_exit(uid,seconds=EXIT_WAIT):
    # The requester's copy is quitting for this update, so give it time. Another signed-in
    # person's copy isn't, but it runs from the bundle being replaced: stop now and say so.
    if not closed_within(seconds,uid): raise RuntimeError(PRODUCT+' did not close within '+str(seconds)+' seconds, so nothing was installed')
    if app_running(): raise RuntimeError(PRODUCT+' is still open in another account on this Mac. Quit it there, then try the update again.')

def write_result(result):
    if RESULTS.is_symlink(): raise RuntimeError('Linked update results folder')
    if not RESULTS.exists(): RESULTS.mkdir(mode=0o755)
    os.chmod(RESULTS,0o755); protected(RESULTS)
    temporary=RESULTS/(RESULT_NAME+'.new')
    if temporary.exists() or temporary.is_symlink(): temporary.unlink()
    with open(os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o644),'wb') as f:
        f.write((json.dumps(result)+'\n').encode()); f.flush(); os.fsync(f.fileno())
    os.chmod(temporary,0o644)
    os.replace(temporary,RESULTS/RESULT_NAME)

def reopen(uid):
    # As the person, in their session; never as root. Nobody signed in, or someone else: leave it closed.
    # A refusal can come back while Deck is still quitting, and opening it then only brings
    # the closing copy forward. Wait until theirs is gone; one that never closed needs no reopening.
    # Another signed-in person's copy is theirs to keep open, and doesn't hold this one shut.
    if not closed_within(EXIT_WAIT,uid): return
    if not TRUSTED.is_dir() or os.stat('/dev/console').st_uid!=uid: return
    user=pwd.getpwuid(uid)
    run('/bin/launchctl','asuser',str(uid),'/usr/bin/sudo','-n','-u',user.pw_name,'--','/usr/bin/open',TRUSTED,required=False)

def prune():
    # Only what this job made: backups of administrator-run installs stay for the administrator.
    def mine(prefix=''):
        found=[p for p in UPGRADES.glob(prefix+'*') if not p.is_symlink() and (JOBS/p.name[len(prefix):]).is_dir()]
        return sorted(found,key=lambda p:p.stat().st_mtime)
    for backup in [b for b in mine('backup-') if (b/'installation-verified.json').is_file()][:-KEEP_BACKUPS]: shutil.rmtree(backup)
    jobs=sorted((p for p in JOBS.iterdir() if p.is_dir() and not p.is_symlink()),key=lambda p:p.stat().st_mtime)
    for job in jobs[:-KEEP_JOBS]:
        if not (UPGRADES/('backup-'+job.name)).exists(): shutil.rmtree(job)

def auto(request_path):
    global VERIFIER
    request=read_request(request_path)
    job=Path(request_path).parent
    if job.parent!=JOBS or job.name!=request['id']: raise RuntimeError('Update request is outside its job folder')
    result={'id':request['id'],'version':request['version'],'from':None,'startedAt':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())}
    if CHANNEL=='nightly': result['buildNumber']=request['buildNumber']
    notes=[]
    try:
        if os.stat('/dev/console').st_uid!=request['uid']: raise RuntimeError('The person who asked for this update is not the one signed in')
        trusted_info=bundle_info(TRUSTED)
        result['from']=trusted_info.get('CFBundleShortVersionString')
        if CHANNEL=='nightly': result['fromBuild']=trusted_info.get('CFBundleVersion')
        # The protected app this checker came from is replaced mid-install; keep a private copy.
        verifier=job/'verify-protected-bundle.sh'
        shutil.copyfile(VERIFIER,verifier); os.chmod(verifier,0o700); VERIFIER=verifier
        staged=stage(job,request)
        use_manifest(identify(staged,request),staged)
        wait_for_exit(request['uid'])
        install(notes)
        result['outcome']='installed'
    except BaseException as error:
        attention=(UPGRADES/'install.lock'/'recovery-needed.txt').exists()
        result['outcome']='needs-attention' if attention else 'failed'
        result['message']=str(error) or error.__class__.__name__
        print(PRODUCT+' update stopped: '+' '.join([result['message'],*notes]),file=sys.stderr,flush=True)
    # Kept apart from `message`, which Deck may shorten: every account's note, and what brings it back, is shown whole.
    if notes: result['notes']=notes
    result['finishedAt']=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
    def clear():
        # The staged copy and the download are copies; the backup keeps what was replaced.
        shutil.rmtree(UPGRADES/request['id'],ignore_errors=True)
        shutil.rmtree(job/'expanded',ignore_errors=True)
        (job/'update.pkg').unlink(missing_ok=True)
    for step in (clear,lambda:write_result(result),lambda:reopen(request['uid']),prune):
        try: step()
        except BaseException as error: print(PRODUCT+' update cleanup: '+str(error),file=sys.stderr,flush=True)
    print(PRODUCT+' update '+result['outcome']+': '+json.dumps(result),flush=True)
    return 0 if result['outcome']=='installed' else 1

def update_service_plist():
    return plistlib.dumps({
        'Label':JOB_LABEL,
        'ProgramArguments':['/usr/bin/python3','-I',str(TRUSTED/'Contents/Resources/updater/upgrade.py'),'queue'],
        'QueueDirectories':[str(QUEUE)],
        # Deck is reopened through LaunchServices; nothing it starts belongs to this job.
        'AbandonProcessGroup':True,
        'EnvironmentVariables':{'PATH':'/usr/bin:/bin:/usr/sbin:/sbin'},
        'StandardOutPath':UPDATE_LOG,
        'StandardErrorPath':UPDATE_LOG,
    })

def install_update_service():
    # Part of every install, so the first administrator-run package sets up
    # automatic updates and each later one keeps them pointed at the protected copy.
    for folder in (UPGRADES,QUEUE):
        if not folder.exists(): folder.mkdir(mode=0o700)
        protected(folder)
    if UPDATE_PLIST.is_symlink(): raise RuntimeError('Linked update service plist')
    wanted=update_service_plist()
    current=UPDATE_PLIST.read_bytes() if UPDATE_PLIST.exists() else None
    if current!=wanted:
        temporary=UPDATE_PLIST.with_name(UPDATE_PLIST.name+'.new')
        if temporary.exists() or temporary.is_symlink(): temporary.unlink()
        with open(os.open(temporary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o644),'wb') as f:
            f.write(wanted); f.flush(); os.fsync(f.fileno())
        os.chmod(temporary,0o644)
        os.replace(temporary,UPDATE_PLIST)
    loaded=run('/bin/launchctl','print','system/'+JOB_LABEL,required=False).returncode==0
    # The running job never unloads itself; a changed definition applies when it is next loaded.
    if loaded and current!=wanted and not RUNNING_AS_JOB:
        run('/bin/launchctl','bootout','system/'+JOB_LABEL,required=False); loaded=False
    if not loaded: run('/bin/launchctl','bootstrap','system',UPDATE_PLIST)

def queued():
    # Only the broker writes here; anything not shaped like its requests is removed.
    protected(QUEUE)
    for entry in sorted(QUEUE.iterdir(),key=lambda p:p.lstat().st_mtime):
        name=entry.name
        if name.endswith('.json') and UUID.match(name[:-5]) and stat.S_ISREG(entry.lstat().st_mode): return entry
        if entry.is_dir() and not entry.is_symlink(): shutil.rmtree(entry)
        else: entry.unlink()
    return None

def stopped(rid,message,attention=False):
    # Whatever went wrong, say so where Deck looks, and never leave Deck closed.
    result={'id':rid,'outcome':'needs-attention' if attention else 'failed','message':message,'finishedAt':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())}
    uid=None
    try:
        request=read_request(JOBS/rid/'request.json'); result['version']=request['version']; uid=request['uid']
        if CHANNEL=='nightly': result['buildNumber']=request['buildNumber']
    except BaseException:
        console=os.stat('/dev/console').st_uid
        if console>=500: uid=console
    for step in (lambda:write_result(result),lambda:uid is not None and reopen(uid)):
        try: step()
        except BaseException as error: print(PRODUCT+' update cleanup: '+str(error),file=sys.stderr,flush=True)
    print(PRODUCT+' update '+result['outcome']+': '+json.dumps(result),flush=True)
    return 1

def interrupted(entry):
    # A queued request whose job folder exists: an earlier run was cut short.
    attention=(UPGRADES/'install.lock').exists()
    return stopped(entry.name[:-5],'The update was interrupted before it finished'+(', and the last install left a lock to inspect' if attention else ''),attention)

def serve_queue():
    entry=queued()
    if entry is None: return 0
    try:
        job=JOBS/entry.name[:-5]
        if not JOBS.exists(): JOBS.mkdir(mode=0o700)
        protected(JOBS)
        if job.exists() or job.is_symlink(): return interrupted(entry)
        job.mkdir(mode=0o700)
        shutil.copyfile(entry,job/'request.json'); os.chmod(job/'request.json',0o600)
        return auto(job/'request.json')
    except BaseException as error:
        return stopped(entry.name[:-5],'The update could not start: '+(str(error) or error.__class__.__name__))
    finally:
        # Last: until now the broker refuses another request.
        entry.unlink(missing_ok=True)

if __name__=='__main__':
    code=0
    try:
        if len(sys.argv)==2 and sys.argv[1]=='queue':
            if os.geteuid()!=0: raise RuntimeError('The update job must run as root')
            RUNNING_AS_JOB=True
            code=serve_queue()
        elif sys.argv[1:]==['service']:
            # A first protected install (scripts/install-provenance.sh) sets up updates the same way.
            if os.geteuid()!=0: raise RuntimeError('Setting up automatic updates needs root')
            install_update_service()
        else:
            if len(sys.argv)!=2 or sys.argv[1] not in ('preflight','install'): raise RuntimeError('Invalid installer mode')
            if M is None: raise RuntimeError('This copy of the upgrade carries no build identity')
            if sys.argv[1]=='preflight': preflight()
            else: install()
    except BaseException as error:
        print(PRODUCT+' upgrade stopped: '+str(error),file=sys.stderr)
        code=1
    sys.exit(code)
