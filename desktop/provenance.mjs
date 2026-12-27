import { channel, packaged } from './channel.mjs';
// Exact UI commands go to a separate root service. Full-access shells retain
// their ordinary daemon tools but cannot make a submission count as human.
import fs from 'node:fs';
import { execFile, execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import net from 'node:net';
import path from 'node:path';
import { createPublicKey, verify, randomUUID, randomBytes } from 'node:crypto';
import { isDeepStrictEqual } from 'node:util';
export function authorityPaths(platform=process.platform){
  if (platform === 'win32') return {root:path.win32.join(process.env.ProgramData ?? 'C:\\ProgramData', channel.WINDOWS_ROOT),socket:channel.WINDOWS_PIPE};
  return platform === 'linux' ? {root:channel.LINUX_ROOT,socket:channel.LINUX_SOCKET} : {root:channel.MAC_ROOT,socket:channel.MAC_SOCKET};
}
export const {root:ROOT,socket:SOCKET}=authorityPaths();
const LIMIT=1024*1024;
const triageCommands = new Set(['project_triage_feedback','project_triage_queue','project_triage_diff','project_triage_review',
  'project_triage_reviewers','project_triage_dispatch_review','project_triage_merge','project_triage_ready']);
export const protectedCommands=new Set(['agent_profile_save','provider_setup_begin','backend_stop','computer_set_enabled','computer_set_app_prompts','computer_set_action_labels','computer_setup','assistant_message','assistant_task_action','personal_send','personal_send_checked','personal_admin_trust_set','personal_admin_execute','personal_admin_undo','personal_ship','personal_decide_always','personal_decide','room_post','room_post_to','room_turn','room_decide','room_answer','personal_create','personal_configure','personal_workspace_configure','personal_handoff_select','personal_handoff_control','personal_project_delegate','personal_project_delegate_ui','personal_project_propose_ui','personal_avatar_generate','personal_avatar_cancel','personal_permission_set','personal_rule_add','personal_rule_remove','personal_machine_link','personal_sendblue_configure','personal_sendblue_test','personal_sendblue_disconnect','personal_machine_unlink','personal_machine_claim','personal_machine_allow','personal_pause','personal_cancel','personal_task_lifecycle','project_task_lifecycle','personal_todo','personal_archive','personal_reply_cancel','personal_schedule_cancel','personal_remote_projects_set','personal_machine_disallow','personal_watch_set','personal_proposal_decide','personal_browser_session','room_set_trashed','room_create','room_import','room_fork','sub_thread_create','linked_thread_query','chat_promote','room_update_participant','room_add_participant','room_remove_participant','room_set_options','room_forget_allowed','room_set_plan',...triageCommands,'room_thread_git_action','room_runner_start','room_runner_action','room_mount','personal_memory_add','personal_memory_correct','personal_memory_forget','project_memory_save','project_memory_forget','project_memory_stage','project_memory_promote','legacy_import_apply','devices_add','pair_approve','search_open','refresh_tool_servers']);

export const printGrantMutations = new Set(['print_grant_create', 'print_grant_revoke']);
for (const name of printGrantMutations) protectedCommands.add(name);

// Open on the Mac. On Linux the engine refuses them from the local socket
// (they can raise access), so the broker-launched window proves them with a
// receipt. Keep in step with apex-host `attested_on_linux`.
export const linuxAttestedCommands=new Set(['session_save','settings_save','folder_accept','settings_code_mode_set','monitor_watch_save','skill_save','skill_delete','settings_skills_set']);

export const ALFRED_NEEDS_PAIRING =
  'Pair this machine to use Alfred on it. This connection cannot prove the Apex Deck app is asking.';
export const ALFRED_NEEDS_FULL_ACCESS =
  'Pair this machine with Full access to use Alfred on it.';
export const REMOTE_PROTECTED_REFUSAL =
  'This action can only be run from the Apex Deck app on that machine itself.';

// Explicit allowlist of protected commands this desktop forwards to a saved
// paired host whose local record has tier 'full'. Any command not listed here
// stays refused on every remote host so new commands fail closed by default.
// The receiving daemon no longer stores a Full/Chat tier for a device: this
// tier check is Deck's own rule on this desktop, while the receiving host
// independently checks that the device is paired and not revoked.
export const pairedFullRemoteCommands = new Set([
  'personal_send',
  'personal_decide_always',
  'personal_decide',
  'personal_create',
  'personal_configure',
  'personal_workspace_configure',
  'personal_handoff_select',
  'personal_handoff_control',
  'personal_project_delegate',
  'personal_project_delegate_ui',
  'personal_project_propose_ui',
  'personal_avatar_generate',
  'personal_avatar_cancel',
  'personal_permission_set',
  'personal_rule_add',
  'personal_rule_remove',
  'personal_machine_link',
  'personal_machine_unlink',
  'personal_machine_claim',
  'personal_pause',
  'personal_cancel',
  'personal_task_lifecycle',
  'personal_todo',
  'personal_archive',
  'personal_reply_cancel',
  'personal_schedule_cancel',
  'personal_memory_add',
  'personal_memory_correct',
  'personal_memory_forget',
  'project_memory_save',
  'project_memory_forget',
  'project_memory_stage',
  'project_memory_promote',
]);

const isRemoteUnattested = (cmd) =>
  cmd.startsWith('room_')
  || ['devices_add', 'pair_approve', 'personal_browser_session', 'search_open','refresh_tool_servers','sub_thread_create','linked_thread_query'].includes(cmd)
  || triageCommands.has(cmd);

const isAllowlistedPairedFullCommand = (cmd) =>
  typeof cmd === 'string'
  && protectedCommands.has(cmd)
  && !isRemoteUnattested(cmd)
  && pairedFullRemoteCommands.has(cmd);

const isPairedHost = (host) =>
  Boolean(host && typeof host === 'object' && Object.hasOwn(host, 'transport') && host.transport === 'paired');

// Deck's own desktop-side rule over its saved host record (the receiving daemon
// no longer stores a per-device Full/Chat tier).
const isSavedPairedFullHost = (host) =>
  isPairedHost(host) && Object.hasOwn(host, 'tier') && host.tier === 'full';

// A remote host enforces its own grant boundary. Linux accepts its existing
// local/SSH administration; a remote Mac still rejects unsigned grant changes.
// Broker failure on this Mac never changes whether attestation is required.
// Allowlisted protected Alfred/project-memory commands go to a remote host only
// when this desktop's saved host record has transport 'paired' and tier 'full'.
export function needsAttestation(cmd, remote = false, host = null) {
  if (typeof cmd !== 'string') return false;
  // search_open: this Mac's receipt means nothing to another machine, which
  // checks the connection itself (a paired device, or it asks to be paired).
  if (remote && isRemoteUnattested(cmd)) return false;
  if (remote && isAllowlistedPairedFullCommand(cmd) && isSavedPairedFullHost(host)) return false;
  return protectedCommands.has(cmd);
}

/** Error returned when a protected command cannot be forwarded to `host`. */
export function remoteProtectedError(cmd, host = null) {
  if (isAllowlistedPairedFullCommand(cmd)) {
    return isPairedHost(host) ? ALFRED_NEEDS_FULL_ACCESS : ALFRED_NEEDS_PAIRING;
  }
  return REMOTE_PROTECTED_REFUSAL;
}

export function assertTrustedStartup(packaged,argv,env,platform=process.platform){
  if (!packaged) return;
  // Windows reads variable names in any case, so apex_daemon_bin is APEX_DAEMON_BIN.
  const named=(k)=>platform==='win32'?k.toUpperCase():k;
  const badEnv=Object.keys(env).some(k=>{
    const n=named(k);
    // Linux packages obtain their channel only from the bundled stamp.
    const allowedApexEnv=n==='APEX_DECK_DATA_DIR' || (platform==='linux' && n==='APEX_CHANNEL');
    // Wayland desktops (Hyprland, Omarchy, Sway) export the Ozone display hint
    // for every Electron app. It only picks the display backend. x11 stays
    // refused: forcing X11 on a Wayland host would let other same-user clients
    // read or inject input into the trusted UI.
    const allowedElectronEnv=platform==='linux' && n==='ELECTRON_OZONE_PLATFORM_HINT' && ['auto','wayland'].includes(env[k]);
    return ((n.startsWith('APEX_') && !allowedApexEnv) || (n.startsWith('ELECTRON_') && !allowedElectronEnv) || n==='NODE_OPTIONS' || n.startsWith('DYLD_')) && env[k];
  });
  // Packaged trusted UI has no developer-command or URL escape hatch. Only
  // ordinary file/open event arguments and approved OS launch flags are allowed.
  if(env.APEX_DECK_DATA_DIR && !path.isAbsolute(env.APEX_DECK_DATA_DIR)) throw new Error('Apex data directory must be absolute.');
  // Chromium on Windows also reads switches written as -name and /name.
  // NSIS passes this inert marker when it reopens the app after an update.
  const allowedArg=a=>a==='--allow-file-access-from-files' || (platform==='win32' && a==='--updated');
  const badArg=argv.slice(1).some(a=>(platform==='win32'?/^[-/]/.test(a):a.startsWith('--')) && !allowedArg(a));
  if(badEnv || badArg) throw new Error('Trusted Apex UI refuses development overrides and runtime switches. Use a development build for diagnostics.');
}

export function protectedPublicKey({platform=process.platform,files=fs}={}){
  const paths=platform==='win32'?path.win32:path.posix;
  const file=paths.join(authorityPaths(platform).root,'public-key');
  for(let p=file;;p=paths.dirname(p)){
    const st=files.lstatSync(p);
    if(st.isSymbolicLink() || st.uid!==0 || (st.mode&0o022)) throw new Error('Provenance key must be protected by root ownership.');
    if(p===file?!st.isFile():!st.isDirectory())throw new Error('Provenance key must be a protected regular file under directories.');
    if(p===paths.dirname(p))break;
  }
  const bytes=files.readFileSync(file);
  if(bytes.length!==32)throw new Error('Invalid protected provenance public key.');
  return bytes;
}
function verifyEnvelope(signed, key) {
  if(typeof signed?.payload!=='string' || Buffer.byteLength(signed.payload)>LIMIT || typeof signed.signature!=='string')throw new Error('Invalid provenance response.');
  const spki=Buffer.concat([Buffer.from('302a300506032b6570032100','hex'),key]);
  if(!verify(null,Buffer.from(signed.payload),createPublicKey({key:spki,type:'spki',format:'der'}),Buffer.from(signed.signature,'base64')))throw new Error('Invalid provenance signature.');
  return JSON.parse(signed.payload);
}
export function issue(request,{publicKey:key,platform=process.platform,endpoint=authorityPaths(platform).socket}={}) {
  return new Promise((resolve,reject)=>{
    let client, bytes=Buffer.alloc(0), done=false, timer;
    const nonce=randomUUID(); let authenticated=platform!=='win32';
    const deadline=Date.now()+30000;
    const finish=(error,value)=>{if(done)return;done=true;clearTimeout(timer);client?.destroy();error?reject(error):resolve(value);};
    const write=value=>{const line=JSON.stringify(value)+'\n';if(Buffer.byteLength(line)>LIMIT)return finish(new Error('Submission exceeds provenance limit.'));client.write(line);};
    const connect=()=>{
      if(done)return;
      client=net.createConnection(endpoint);
      client.setTimeout(Math.max(1,deadline-Date.now()),()=>finish(new Error('Protected provenance service timed out.')));
      client.on('error',error=>{
        if(platform==='win32' && error.code==='EBUSY' && Date.now()<deadline){client.removeAllListeners();client.destroy();timer=setTimeout(connect,10);return;}
        finish(new Error('Protected provenance service unavailable. Submission was not sent.'));
      });
      client.on('close',()=>{if(!done)finish(new Error('Protected provenance service closed without a receipt.'));});
      client.on('connect',()=>write(authenticated?request:{op:'hello',nonce}));
      client.on('data',chunk=>{
        bytes=Buffer.concat([bytes,chunk]);if(bytes.length>LIMIT)return finish(new Error('Oversized provenance response.'));
        if(!bytes.includes(10))return;
        try{
          const end=bytes.indexOf(10);const result=JSON.parse(bytes.subarray(0,end));bytes=bytes.subarray(end+1);
          if(result.error)throw new Error(result.error);
          if(!authenticated){
            const hello=verifyEnvelope(result,key);
            if(!isDeepStrictEqual(hello,{domain:channel.DOMAIN,kind:'hello',nonce}))throw new Error('Windows authority authentication challenge mismatch.');
            authenticated=true;write(request);
          }else finish(null,result);
        }catch(error){finish(error);}
      });
    };
    connect();
  });
}
const windowsHelper = () => packaged ? path.join(process.resourcesPath, 'bin', channel.WINDOWS_HELPER)
  : fileURLToPath(new URL('../target/debug/apex-provenance.exe', import.meta.url));

/** Discovery is signed and challenged; it grants no role to an ordinary caller. */
export async function linuxIdentity({uid=process.getuid?.(),publicKey=protectedPublicKey({platform:'linux'}),send=issue,dataDir}={}) {
  const nonce=randomBytes(16).toString('hex');
  const signed=await send({op:'scope',nonce},{publicKey,platform:'linux'});
  const value=verifyEnvelope(signed,publicKey);
  const canonical=text=>typeof text==='string' && path.posix.isAbsolute(text) && path.posix.normalize(text)===text && !/[\x00-\x1f\x7f]/.test(text);
  const treeName = typeof value.tree === 'string' ? path.posix.basename(value.tree) : '';
  const validTree = /^[a-zA-Z0-9][a-zA-Z0-9.-]{0,199}$/.test(treeName) && value.tree === path.posix.join(channel.LINUX_TREE, treeName);
  const release = value.release;
  const validRelease = channel.nightly
    ? release?.channel === channel.name && typeof release.version === 'string' && /^[a-zA-Z0-9.-]{1,64}$/.test(release.version)
      && typeof release.commit === 'string' && /^[a-f0-9]{40}$/.test(release.commit)
      && Number.isSafeInteger(release.buildNumber) && release.buildNumber > 0
      && (!packaged || value.role !== 'app' || (release.commit === channel.commit && release.buildNumber === channel.buildNumber))
    : release === undefined;
  if(value.domain!==channel.DOMAIN || value.kind!=='linux-scope' || value.nonce!==nonce || value.uid!==uid || !Number.isSafeInteger(uid) || uid<=0
    || !Number.isSafeInteger(value.epoch) || value.epoch<=0 || value.protocol!==1 || !/^[a-f0-9]{64}$/.test(value.manifestSha256??'')
    || !validTree || !validRelease || !/^[a-f0-9]{32}$/.test(value.brokerInstance??'')
    || !canonical(value.dataDir) || value.daemonEndpoint!==path.posix.join(value.dataDir,'daemon.sock')
    || ![null,'app'].includes(value.role) || (value.daemonPid!==null && (!Number.isSafeInteger(value.daemonPid) || value.daemonPid<=0))
    || (dataDir!==undefined && dataDir!==value.dataDir)) throw new Error('Authenticated Linux scope does not match this account, release or data folder.');
  return value;
}

// Retry only the read-only scope challenge. The caller submits its command once.
export async function probeLinuxIdentity(options, {
  identity = linuxIdentity,
  attempts = 3,
  wait = ms => new Promise(resolve => setTimeout(resolve, ms)),
} = {}) {
  for (let attempt = 1; ; attempt++) {
    try {
      return await identity(options);
    } catch (error) {
      const transient = ['Installed daemon readiness probe failed', 'Installed daemon readiness probe timed out'].includes(error.message);
      if (!transient || attempt >= attempts) throw error;
      await wait(500);
    }
  }
}

// Close this process to other programs, its own user's included, before it can
// approve anything. The service refuses a client that isn't closed.
export function protectWindowsProcess(run=execFileSync){
  try { run(windowsHelper(),['protect-process',String(process.pid)],{windowsHide:true,timeout:30000,env:{SystemRoot:process.env.SystemRoot}}); }
  catch(error){ console.warn(`Windows process protection unavailable: ${error.message}`); }
}

// A repair can't bring a lost journal back, so pass on what the service advises.
export function windowsIdentityError(stderr=''){
  const refusal=/^apex-provenance: (The protected journal[^\r\n]* is missing; restore [^\r\n]+)$/m.exec(stderr)?.[1];
  return new Error(refusal ?? 'Protected Windows authority unavailable. Repair the Apex Deck installation.');
}

// The installed helper verifies SYSTEM ownership and ACLs before reading the
// per-SID public key. It cannot issue receipts on behalf of its parent.
export function windowsIdentity(dataDir) {
  const helper=windowsHelper();
  return new Promise((resolve,reject)=>execFile(helper,['identity',dataDir],{windowsHide:true,timeout:30000,maxBuffer:16384,env:{SystemRoot:process.env.SystemRoot}},(error,stdout,stderr)=>{
    if(error)return reject(windowsIdentityError(stderr));
    try { const value=JSON.parse(stdout); if(value.uid!==0 || typeof value.dataDir!=='string' || typeof value.publicKey!=='string' || Buffer.from(value.publicKey,'base64').length!==32)throw new Error('Invalid Windows authority identity.');resolve(value); }catch(error){reject(error);}
  }));
}
export async function attestFrame(frame,{dataDir,uid=process.getuid?.(),publicKey:rawKey,issue:send=issue,platform=process.platform,identity=windowsIdentity}={}){
  if(!protectedCommands.has(frame.cmd) && !(platform==='linux' && linuxAttestedCommands.has(frame.cmd)))return frame;
  let linuxScope;
  if(platform==='linux') {
    rawKey??=protectedPublicKey({platform});
    linuxScope=await probeLinuxIdentity({uid,publicKey:rawKey,send,dataDir});
    if(linuxScope.role!=='app')throw new Error('Protected Linux submissions require the broker-launched installed UI.');
    dataDir=linuxScope.dataDir;
  }
  if(platform==='win32' && (typeof uid!=='number' || !rawKey)){const native=await identity(dataDir);uid=native.uid;dataDir=native.dataDir;rawKey=Buffer.from(native.publicKey,'base64');}
  if(typeof uid!=='number')throw new Error('Protected provenance service unavailable. Submission was not sent.');
  const command={cmd:frame.cmd,args:frame.args??{}};
  if(frame.cmd==='assistant_task_action') command.provenanceRequestId=command.args.action==='revise_startup'?'task-action:revise_startup:content-v1':`task-action:${command.args.action}`;
  else if(!['assistant_message','personal_send','personal_send_checked','personal_decide_always','personal_decide','personal_handoff_select','personal_handoff_control'].includes(frame.cmd)) command.provenanceRequestId=randomUUID();
  const key=rawKey??protectedPublicKey({platform});
  const signed=await send({op:'issue',dataDir,command},{publicKey:key,platform});
  const payload=verifyEnvelope(signed,key),receipt=payload.receipt;
  if(payload.domain!==channel.DOMAIN || payload.kind!=='submission' || receipt?.uid!==uid || receipt.dataDir!==dataDir || !isDeepStrictEqual(receipt.command,command) || (linuxScope && receipt.installationEpoch!==linuxScope.epoch))throw new Error('Receipt does not match the submitted command.');
  return {id:frame.id,cmd:'provenance_execute',args:{receipt:signed}};
}

// "Restart to update": the broker queues the request for the root update job,
// which checks the package again itself (scripts/upgrade.py). Resolves the
// job's id once the broker has signed for it.
export async function requestUpdate(update,{uid=process.getuid(),publicKey:rawKey,issue:send=issue}={}){
  const request={op:'update_install',version:update.version,package:update.package,sha256:update.sha256,size:update.size};
  if(channel.nightly){
    if(!Number.isSafeInteger(update.buildNumber) || update.buildNumber<=0)throw new Error('Invalid Nightly build number.');
    request.buildNumber=update.buildNumber;
  }
  const key=rawKey??protectedPublicKey();
  const signed=await send(request);
  if(typeof signed?.payload!=='string' || Buffer.byteLength(signed.payload)>LIMIT || typeof signed.signature!=='string')throw new Error('Invalid response from the protected service.');
  const spki=Buffer.concat([Buffer.from('302a300506032b6570032100','hex'),key]);
  if(!verify(null,Buffer.from(signed.payload),createPublicKey({key:spki,type:'spki',format:'der'}),Buffer.from(signed.signature,'base64')))throw new Error('Invalid provenance signature.');
  const payload=JSON.parse(signed.payload);
  if(payload.domain!==channel.DOMAIN || payload.kind!=='update' || payload.uid!==uid || payload.version!==update.version || !/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(payload.id ?? ''))throw new Error('The protected service did not accept this update.');
  return payload.id;
}
