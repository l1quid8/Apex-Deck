// Full-access debug-only ApexDriver Dev-HMR watcher and launcher.
//
// Builds and Developer ID signs the isolated trio:
//   * ApexDriver Full Dev Host.app  (dev.apexdeck.driver.fulldev.host, ApexDriverFullDev=1)
//   * ApexDriver Full Dev.app       (dev.apexdeck.driver.fulldev, ApexDriverFullDev=1)
//   * Unified Computer Use Full Dev.app (dev.apexdeck.unified-computer-use.fulldev, ApexDriverFullDev=1)
//
// On any save under apex-driver/, computer-helper/spike/, or crates/, immediately
// stops all running Dev processes (input & media halt before compilation),
// rebuilds and re-signs affected components, stamps the visible Dev revision,
// and relaunches idle. Fails closed on any build or codesign error.
//
// Usage:
//   node scripts/driver-full-dev.mjs                  # build, launch, and watch
//   node scripts/driver-full-dev.mjs --build-only     # build and sign only
//   node scripts/driver-full-dev.mjs --check-isolation

import { spawn, spawnSync } from 'node:child_process'
import { EventEmitter, once } from 'node:events'
import { createInterface } from 'node:readline/promises'
import {
  watch, mkdirSync, mkdtempSync, copyFileSync, writeFileSync, readFileSync, openSync, closeSync, rmSync, existsSync, chmodSync, lstatSync,
} from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const scratch = join(root, 'target/driver-full-dev')
const TEAM_ID = '75N5HW62JH'
const HOST_ID = 'dev.apexdeck.driver.fulldev.host'
const HOST_APP_PATH = join(scratch, 'ApexDriver Full Dev Host.app')
const HOST_BIN_PATH = join(HOST_APP_PATH, 'Contents/MacOS/apexdriver-fulldev')
const ISLAND_ID = 'dev.apexdeck.driver.fulldev'
const HELPER_ID = 'dev.apexdeck.unified-computer-use.fulldev'
const HELPER_INSTALL_DIR = join(homedir(), 'Library/Application Support/Apex Driver Full Dev Helper')
const HELPER_APP_PATH = join(HELPER_INSTALL_DIR, 'Unified Computer Use Full Dev.app')
const FULL_DEV_DATA_DIR = join(homedir(), 'Library/Application Support/dev.apexdeck.driver.fulldev')

const swift = {
  island: ['apex-driver', 'ApexDriverApp'],
  helper: ['computer-helper/spike', 'SpikeApp'],
}
const components = ['host', 'helper', 'island']

export function affected(file) {
  for (const [name, [dir]] of Object.entries(swift)) {
    if (file.startsWith(dir + '/Sources/') || file === dir + '/Package.swift' || file === dir + '/Package.resolved') {
      return name
    }
  }
  if (/^(Cargo\.(toml|lock)|crates\/[^/]+\/(src\/.+|native\/.+|Cargo\.toml|build\.rs))$/.test(file)) {
    return 'host'
  }
  return undefined
}

// Stop-first reloader: closes active Island/Host/Helper on the first save before
// compilation starts. If shutdown fails, fails closed: never builds or launches
// until a subsequent retry cleanly retires the running processes.
// Failed components stay dirty until they build cleanly.
export function reloader(build, launch, report, retire, debounce = 250) {
  const dirty = new Set()
  let timer, running, stopped = false
  let retiring = Promise.resolve()
  let retireError = null
  function invalidate() {
    const next = retiring
      .catch(() => {})
      .then(async () => {
        await retire()
        retireError = null
      })
      .catch(error => {
        retireError = error
        report(error)
        throw error
      })
    // Prevent unhandled rejection when no update() is awaiting right now.
    next.catch(() => {})
    retiring = next
  }
  function change(name) {
    if (stopped || !name) return
    if (!dirty.size || retireError) invalidate()
    dirty.add(name)
    if (running) return
    clearTimeout(timer)
    timer = setTimeout(() => { running = update() }, debounce)
  }
  async function update() {
    const batch = Array.from(dirty)
    dirty.clear()
    try {
      await retiring
      if (retireError) throw retireError
      if (stopped) return
      await build(batch)
      if (!stopped && !dirty.size) await launch(() => !stopped && !dirty.size)
    } catch (error) {
      const retry = dirty.size > 0
      batch.forEach(name => dirty.add(name))
      report(error)
      if (!retry) return
    } finally {
      running = undefined
    }
    if (dirty.size) change(dirty.values().next().value)
  }
  return {
    change,
    get dirty() { return Array.from(dirty) },
    async close() {
      stopped = true
      clearTimeout(timer)
      invalidate()
      try { await retiring } catch {}
      await running
    },
  }
}

export function findDeveloperIDIdentity(output) {
  for (const line of String(output).split(/\r?\n/)) {
    const match = line.match(/\b([0-9A-F]{40})\s+"(Developer ID Application: [^"]*\(75N5HW62JH\))"/)
    if (match) return { sha1: match[1], label: match[2] }
  }
  return undefined
}

export function resolveSigningIdentity() {
  const res = spawnSync('/usr/bin/security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' })
  if (res.status !== 0) throw new Error('Unable to query codesigning identities.')
  const id = findDeveloperIDIdentity(res.stdout)
  if (!id) {
    throw new Error(`No valid Developer ID Application identity found for team ${TEAM_ID}. Refusing ad-hoc signing.`)
  }
  return id.sha1
}

export function revisionLabel(cwd = root) {
  const sha = spawnSync('git', ['rev-parse', '--short=7', 'HEAD'], { cwd, encoding: 'utf8' })
  const base = sha.status === 0 ? sha.stdout.trim() : 'unknown'
  const status = spawnSync('git', ['status', '--porcelain'], { cwd, encoding: 'utf8' })
  const dirty = status.status === 0 && status.stdout.trim().length > 0
  return dirty ? `${base}-dirty` : base
}

function environment() {
  return Object.fromEntries(
    ['PATH', 'HOME', 'TMPDIR', 'USER', 'LOGNAME', 'LANG', 'DEVELOPER_DIR']
      .filter(key => process.env[key])
      .map(key => [key, process.env[key]]),
  )
}

async function run(file, args, options = {}) {
  const child = spawn(file, args, { cwd: root, env: environment(), stdio: 'inherit', ...options })
  const [code] = await once(child, 'exit')
  if (code !== 0) throw new Error(`${file} ${args.join(' ')} failed (${code}). Save again to retry.`)
}

function writeInfoPlist(path, entries) {
  const body = Object.entries(entries)
    .map(([k, v]) => typeof v === 'boolean'
      ? `  <key>${k}</key>${v ? '<true/>' : '<false/>'}`
      : `  <key>${k}</key><string>${String(v).replaceAll('&', '&amp;').replaceAll('<', '&lt;')}</string>`)
    .join('\n')
  writeFileSync(path, `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
${body}
</dict>
</plist>
`)
}

async function buildHost(identity, revision) {
  await run('cargo', [
    'build', '--offline', '--locked',
    '-p', 'apex-host',
    '--features', 'driver-full-dev',
    '--bin', 'apexdriver-fulldev',
    '--target-dir', join(root, 'target'),
  ])
  const rawBin = join(root, 'target/debug/apexdriver-fulldev')
  const staging = mkdtempSync(join(scratch, 'host-bundle-'))
  try {
    const app = join(staging, 'ApexDriver Full Dev Host.app')
    mkdirSync(join(app, 'Contents/MacOS'), { recursive: true })
    copyFileSync(rawBin, join(app, 'Contents/MacOS/apexdriver-fulldev'))
    chmodSync(join(app, 'Contents/MacOS/apexdriver-fulldev'), 0o755)
    writeInfoPlist(join(app, 'Contents/Info.plist'), {
      ApexDriverFullDev: '1',
      ApexDriverDevRevision: revision,
      CFBundleIdentifier: HOST_ID,
      CFBundleName: 'ApexDriver Full Dev Host',
      CFBundleExecutable: 'apexdriver-fulldev',
      CFBundlePackageType: 'APPL',
      CFBundleVersion: '1',
      LSUIElement: true,
    })
    await run('/usr/bin/plutil', ['-lint', join(app, 'Contents/Info.plist')])
    await run('/usr/bin/codesign', [
      '--force', '--options', 'runtime', '--timestamp=none',
      '--sign', identity, app,
    ])
    const req = `anchor apple generic and identifier "${HOST_ID}" and certificate leaf[subject.OU] = "${TEAM_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"`
    await run('/usr/bin/codesign', ['--verify', '--strict', `-R=${req}`, app])
    rmSync(HOST_APP_PATH, { recursive: true, force: true })
    await run('/bin/cp', ['-R', app, HOST_APP_PATH])
  } finally {
    rmSync(staging, { recursive: true, force: true })
  }
  return HOST_BIN_PATH
}

async function buildHelper(identity, revision) {
  const [dir, product] = swift.helper
  await run('swift', [
    'build', '--package-path', dir,
    '--scratch-path', join(scratch, 'helper'),
    '--product', product,
    '-Xswiftc', '-DAPEXDRIVER_PREVIEW',
    '-Xswiftc', '-DAPEX_DRIVER_FULL_DEV',
  ])
  await run('swift', [
    'build', '--package-path', dir,
    '--scratch-path', join(scratch, 'helper'),
    '--product', 'SpikeMCP',
    '-Xswiftc', '-DAPEXDRIVER_PREVIEW',
    '-Xswiftc', '-DAPEX_DRIVER_FULL_DEV',
  ])
  const mcpSrc = join(scratch, 'helper/debug/SpikeMCP')
  if (!existsSync(mcpSrc)) {
    throw new Error('SpikeMCP relay binary missing after build; refusing incomplete helper bundle.')
  }
  mkdirSync(HELPER_INSTALL_DIR, { recursive: true, mode: 0o700 })
  chmodSync(HELPER_INSTALL_DIR, 0o700)
  const staging = mkdtempSync(join(scratch, 'helper-bundle-'))
  try {
    const app = join(staging, 'Unified Computer Use Full Dev.app')
    mkdirSync(join(app, 'Contents/MacOS'), { recursive: true })
    mkdirSync(join(app, 'Contents/Helpers'), { recursive: true })
    copyFileSync(join(scratch, 'helper/debug/SpikeApp'), join(app, 'Contents/MacOS/SpikeApp'))
    chmodSync(join(app, 'Contents/MacOS/SpikeApp'), 0o755)
    const mcpDst = join(app, 'Contents/Helpers/SpikeMCP')
    copyFileSync(mcpSrc, mcpDst)
    chmodSync(mcpDst, 0o755)
    writeInfoPlist(join(app, 'Contents/Info.plist'), {
      ApexDriverFullDev: '1',
      ApexDriverDevRevision: revision,
      CFBundleIdentifier: HELPER_ID,
      CFBundleName: 'Unified Computer Use Full Dev',
      CFBundleExecutable: 'SpikeApp',
      CFBundlePackageType: 'APPL',
      CFBundleVersion: '1',
      LSUIElement: true,
      NSHighResolutionCapable: true,
    })
    await run('/usr/bin/plutil', ['-lint', join(app, 'Contents/Info.plist')])
    await run('/usr/bin/codesign', [
      '--force', '--options', 'runtime', '--timestamp=none',
      '--sign', identity, mcpDst,
    ])
    await run('/usr/bin/codesign', [
      '--force', '--options', 'runtime', '--timestamp=none',
      '--sign', identity, app,
    ])
    const req = `anchor apple generic and identifier "${HELPER_ID}" and certificate leaf[subject.OU] = "${TEAM_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"`
    await run('/usr/bin/codesign', ['--verify', '--strict', '--deep', `-R=${req}`, app])
    rmSync(HELPER_APP_PATH, { recursive: true, force: true })
    await run('/bin/cp', ['-R', app, HELPER_APP_PATH])
  } finally {
    rmSync(staging, { recursive: true, force: true })
  }
  return join(HELPER_APP_PATH, 'Contents/MacOS/SpikeApp')
}

async function buildIsland(identity, revision) {
  const [dir, product] = swift.island
  await run('swift', [
    'build', '--package-path', dir,
    '--scratch-path', join(scratch, 'island'),
    '--product', product,
    '-Xswiftc', '-DAPEXDRIVER_PREVIEW',
    '-Xswiftc', '-DAPEX_DRIVER_FULL_DEV',
  ])
  const app = join(scratch, 'ApexDriver Full Dev.app')
  rmSync(app, { recursive: true, force: true })
  mkdirSync(join(app, 'Contents/MacOS'), { recursive: true })
  mkdirSync(join(app, 'Contents/Resources'), { recursive: true })
  copyFileSync(join(scratch, 'island/debug/ApexDriverApp'), join(app, 'Contents/MacOS/ApexDriverApp'))
  for (const [src, dst] of [
    ['branding/apexdriver/macOS/ApexDriver.icns', 'ApexDriver.icns'],
    ['branding/apexdriver/menu/ApexDriverTemplate.png', 'ApexDriverTemplate.png'],
    ['branding/apexdriver/menu/ApexDriverTemplate@2x.png', 'ApexDriverTemplate@2x.png'],
  ]) {
    const from = join(root, src)
    if (existsSync(from)) copyFileSync(from, join(app, 'Contents/Resources', dst))
  }
  writeInfoPlist(join(app, 'Contents/Info.plist'), {
    ApexDriverFullDev: '1',
    ApexDriverDevRevision: revision,
    CFBundleIdentifier: ISLAND_ID,
    CFBundleName: 'ApexDriver Full Dev',
    CFBundleDisplayName: 'ApexDriver Full Dev',
    CFBundleExecutable: 'ApexDriverApp',
    CFBundleIconFile: 'ApexDriver',
    CFBundlePackageType: 'APPL',
    CFBundleShortVersionString: '0.1.0-dev',
    CFBundleVersion: '1',
    LSMinimumSystemVersion: '14.0',
    NSMicrophoneUsageDescription: 'ApexDriver Full Dev listens only while a session is running and you have turned the mic on.',
    NSSpeechRecognitionUsageDescription: 'ApexDriver Full Dev turns your speech into text on this Mac.',
    NSHighResolutionCapable: true,
  })
  await run('/usr/bin/plutil', ['-lint', join(app, 'Contents/Info.plist')])
  await run('/usr/bin/codesign', [
    '--force', '--options', 'runtime',
    '--entitlements', join(root, 'apex-driver/Resources/ApexDriver.entitlements'),
    '--timestamp=none',
    '--sign', identity, app,
  ])
  const req = `anchor apple generic and identifier "${ISLAND_ID}" and certificate leaf[subject.OU] = "${TEAM_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"`
  await run('/usr/bin/codesign', ['--verify', '--strict', `-R=${req}`, app])
  return join(app, 'Contents/MacOS/ApexDriverApp')
}

async function buildBatch(batch, identity) {
  const revision = revisionLabel()
  console.log(`[Full Dev] Building ${batch.join(', ')} (rev ${revision})`)
  for (const name of batch) {
    if (name === 'host') await buildHost(identity, revision)
    else if (name === 'helper') await buildHelper(identity, revision)
    else if (name === 'island') await buildIsland(identity, revision)
  }
  return revision
}

function isPidAlive(pid) {
  try {
    process.kill(pid, 0)
    return true
  } catch (err) {
    return err?.code === 'EPERM'
  }
}

const terminating = new WeakMap()

export function parsePsParentAndCommand(stdout) {
  const line = String(stdout).trim()
  if (!line) return null
  const match = line.match(/^(\d+)\s+(.+)$/)
  if (!match) return null
  const ppid = Number.parseInt(match[1], 10)
  const comm = match[2].trim()
  if (!Number.isInteger(ppid) || ppid < 0 || !comm) return null
  return { ppid, comm }
}

export function readProcessInfo(pid) {
  const res = spawnSync('/bin/ps', ['-ww', '-p', String(pid), '-o', 'ppid=,comm='], { encoding: 'utf8' })
  if (res.status !== 0) return null
  return parsePsParentAndCommand(res.stdout)
}

export function isSocketOwnedByExpectedApp(pid, expectedExecutable, { getInfo = readProcessInfo } = {}) {
  const info = getInfo(pid)
  if (!info) return { ok: false, reason: `could not inspect process ${pid}` }
  if (info.comm !== expectedExecutable) {
    return { ok: false, reason: `unexpected executable ${info.comm} for PID ${pid}` }
  }
  if (info.ppid !== 1) {
    return { ok: false, reason: `PID ${pid} has parent ${info.ppid} instead of launchd (1)` }
  }
  return { ok: true }
}

export function parseLaunchdAppPids(stdout, expectedExecutable) {
  const pids = new Set()
  for (const raw of String(stdout).split(/\r?\n/)) {
    const match = raw.match(/^\s*(\d+)\s+(\d+)\s+(.+)$/)
    if (!match) continue
    const pid = Number.parseInt(match[1], 10)
    const ppid = Number.parseInt(match[2], 10)
    const comm = match[3].trim()
    if (Number.isInteger(pid) && pid > 0 && ppid === 1 && comm === expectedExecutable) {
      pids.add(pid)
    }
  }
  return [...pids].sort((a, b) => a - b)
}

export function listExpectedAppPids(expectedExecutable) {
  const res = spawnSync('/bin/ps', ['-ww', '-axo', 'pid=,ppid=,comm='], { encoding: 'utf8' })
  if (res.status !== 0) return null
  return parseLaunchdAppPids(res.stdout, expectedExecutable)
}

// Launch the signed Helper app through LaunchServices (`open -n -g`) so macOS
// attributes TCC permissions (Screen Recording, Accessibility, Input Monitoring)
// to Unified Computer Use Full Dev.app instead of the parent Terminal window.
export function launchHelperViaOpen(appPath, socketPath, {
  expectedExecutable = join(appPath, 'Contents/MacOS/SpikeApp'),
  openCmd = () => spawn('/usr/bin/open', ['-n', '-g', appPath], { cwd: root, stdio: ['ignore', 'ignore', 'pipe'] }),
  isSocket = isSocketFile,
  getOwners = socketOwnerPids,
  getInfo = readProcessInfo,
  listPids = listExpectedAppPids,
  alive = isPidAlive,
  killPid = (pid, sig) => process.kill(pid, sig),
  timeoutMs = 10000,
  pollMs = 50,
  exitPollMs = 100,
} = {}) {
  const handle = new EventEmitter()
  handle.pid = undefined
  handle.exitCode = null
  handle.signalCode = null
  let finished = false
  let spawned = false
  let stopRequested = false
  let pendingSignal = null
  let sentSignal = false
  let exitTimer = null

  function emitExit(code, signal) {
    if (finished) return
    finished = true
    if (exitTimer) {
      clearInterval(exitTimer)
      exitTimer = null
    }
    handle.exitCode = code
    handle.signalCode = signal
    handle.emit('exit', code, signal)
  }

  function emitSpawn() {
    if (spawned) return
    spawned = true
    handle.emit('spawn')
  }

  function emitError(err) {
    if (handle.listenerCount('error') > 0) handle.emit('error', err)
  }

  function startExitWatch(pid) {
    if (finished || exitTimer) return
    exitTimer = setInterval(() => {
      if (!alive(pid)) emitExit(pendingSignal ? null : 0, pendingSignal)
    }, exitPollMs)
    exitTimer.unref?.()
  }

  function sendSignal(pid, sig) {
    if (sentSignal && sig === pendingSignal) return
    pendingSignal = sig
    sentSignal = true
    try {
      killPid(pid, sig)
    } catch (err) {
      if (err?.code === 'ESRCH') {
        emitExit(null, sig)
        return
      }
      sentSignal = false
      throw err
    }
  }

  handle.kill = (sig = 'SIGTERM') => {
    stopRequested = true
    if (handle.pid && !finished) {
      sendSignal(handle.pid, sig)
      return true
    }
    return false
  }

  const startup = (async () => {
    const preExisting = listPids(expectedExecutable)
    if (!Array.isArray(preExisting)) {
      throw new Error(
        `Unable to inspect running Helper processes before launching ${appPath}; refusing LaunchServices launch.`,
      )
    }
    const preExistingPids = new Set(preExisting)
    const findNewLaunchedPids = () => {
      const current = listPids(expectedExecutable)
      return Array.isArray(current) ? current.filter(pid => !preExistingPids.has(pid)) : null
    }
    let discoveredPid = null
    let ambiguousNewPids = false
    const ambiguousPids = new Set()
    const noteNewPids = newPids => {
      if (Array.isArray(newPids) && newPids.length > 1) {
        ambiguousNewPids = true
        for (const pid of newPids) ambiguousPids.add(pid)
      }
    }
    const formatAmbiguousList = newPids => {
      const ids = new Set(ambiguousPids)
      if (Array.isArray(newPids)) {
        for (const pid of newPids) ids.add(pid)
      }
      if (discoveredPid !== null) ids.add(discoveredPid)
      return [...ids].sort((a, b) => a - b).join(' ')
    }

    const opener = openCmd()
    let openStderr = ''
    opener.stderr?.on('data', chunk => {
      openStderr += String(chunk)
      if (openStderr.length > 4096) openStderr = openStderr.slice(-4096)
    })
    const openExit = await new Promise((resolve, reject) => {
      opener.once('error', reject)
      opener.once('exit', (code, signal) => resolve({ code, signal }))
    })
    if (openExit.code !== 0) {
      const detail = openStderr.trim()
      throw new Error(
        `Failed to launch Helper via LaunchServices (code=${openExit.code}, signal=${openExit.signal})${detail ? `: ${detail}` : ''}.`,
      )
    }

    const deadline = Date.now() + timeoutMs
    while (Date.now() < deadline) {
      if (isSocket(socketPath)) {
        const owners = getOwners(socketPath)
        if (owners.length > 1) {
          const list = owners.join(' ')
          throw new Error(
            `Helper socket at ${socketPath} is owned by multiple PIDs (${list}). Stop them first (kill ${list}), then relaunch.`,
          )
        }
        if (owners.length === 1) {
          const pid = owners[0]
          const check = isSocketOwnedByExpectedApp(pid, expectedExecutable, { getInfo })
          if (!check.ok) {
            throw new Error(
              `Refusing Helper socket owner ${pid}: ${check.reason}. Stop it first (kill ${pid}), then relaunch.`,
            )
          }
          if (preExistingPids.has(pid)) {
            throw new Error(
              `Refusing pre-existing Helper socket owner ${pid} at ${socketPath}. Stop it first (kill ${pid}), then relaunch.`,
            )
          }
          const newPids = findNewLaunchedPids()
          noteNewPids(newPids)
          if (newPids === null) {
            throw new Error(
              `Refusing Helper socket owner ${pid}: could not inspect running Helper processes to verify unique ownership. Stop it first (kill ${pid}), then relaunch.`,
            )
          }
          if (ambiguousNewPids) {
            const list = formatAmbiguousList(newPids)
            throw new Error(
              `Refusing Helper socket owner ${pid}: multiple new Helper PIDs (${list}) appeared, so launcher ownership is ambiguous. Stop any stray process first (kill ${list}), then relaunch.`,
            )
          }
          if (newPids.length === 0) {
            throw new Error(
              `Refusing Helper socket owner ${pid}: process check found no matching newly launched Helper PID. Stop it first (kill ${pid}), then relaunch.`,
            )
          }
          if (newPids[0] !== pid) {
            throw new Error(
              `Refusing Helper socket owner ${pid}: expected newly launched Helper PID ${newPids[0]}. Stop them first (kill ${pid} ${newPids[0]}), then relaunch.`,
            )
          }
          if (discoveredPid !== null && pid !== discoveredPid) {
            throw new Error(
              `Refusing Helper socket owner ${pid}: expected newly launched Helper PID ${discoveredPid}. Stop them first (kill ${pid} ${discoveredPid}), then relaunch.`,
            )
          }
          handle.pid = pid
          if (stopRequested) {
            sendSignal(pid, pendingSignal || 'SIGTERM')
            startExitWatch(pid)
            emitSpawn()
            return
          }
          if (!alive(pid)) {
            emitExit(0, null)
            emitError(new Error(`Helper (pid=${pid}) exited before becoming ready.`))
            return
          }
          startExitWatch(pid)
          emitSpawn()
          return
        }
      }

      if (stopRequested) {
        const newPids = findNewLaunchedPids()
        noteNewPids(newPids)
        if (ambiguousNewPids) {
          const list = formatAmbiguousList(newPids)
          throw new Error(
            `Shutdown requested before Helper socket at ${socketPath} bound; multiple new Helper PIDs (${list}) appeared, so refusing to terminate them automatically. Stop any stray process first (kill ${list}), then relaunch.`,
          )
        }
        if (newPids === null) {
          throw new Error(
            `Shutdown requested before Helper socket at ${socketPath} bound; could not inspect running Helper processes to verify unique ownership.`,
          )
        }
        if (newPids.length === 1 && discoveredPid !== null && newPids[0] !== discoveredPid) {
          const list = formatAmbiguousList(newPids)
          throw new Error(
            `Shutdown requested before Helper socket at ${socketPath} bound; Helper PID changed from ${discoveredPid} to ${newPids[0]}, so refusing to terminate it automatically. Stop any stray process first (kill ${list}), then relaunch.`,
          )
        }
        if (newPids.length === 0 && discoveredPid !== null) {
          throw new Error(
            `Shutdown requested before Helper socket at ${socketPath} bound; Helper PID ${discoveredPid} is no longer present in the latest process check, so refusing to claim or terminate it automatically.`,
          )
        }
        const targetPid = newPids.length === 1 ? newPids[0] : null
        if (targetPid !== null) {
          handle.pid = targetPid
          sendSignal(targetPid, pendingSignal || 'SIGTERM')
          startExitWatch(targetPid)
          emitSpawn()
          return
        }
      } else if (discoveredPid !== null) {
        if (!alive(discoveredPid)) {
          handle.pid = discoveredPid
          emitExit(0, null)
          emitError(new Error(`Helper (pid=${discoveredPid}) exited before binding ${socketPath}.`))
          return
        }
        const newPids = findNewLaunchedPids()
        noteNewPids(newPids)
        if (Array.isArray(newPids) && newPids.length === 1 && newPids[0] !== discoveredPid) {
          ambiguousNewPids = true
          ambiguousPids.add(discoveredPid)
          ambiguousPids.add(newPids[0])
        }
        if (ambiguousNewPids) {
          const list = formatAmbiguousList(newPids)
          throw new Error(
            `Multiple new Helper PIDs (${list}) appeared before ${socketPath} bound; refusing to claim or terminate them automatically. Stop any stray process first (kill ${list}), then relaunch.`,
          )
        }
      } else {
        const newPids = findNewLaunchedPids()
        noteNewPids(newPids)
        if (ambiguousNewPids) {
          const list = formatAmbiguousList(newPids)
          throw new Error(
            `Multiple new Helper PIDs (${list}) appeared before ${socketPath} bound; refusing to claim or terminate them automatically. Stop any stray process first (kill ${list}), then relaunch.`,
          )
        }
        if (Array.isArray(newPids) && newPids.length === 1) {
          discoveredPid = newPids[0]
          if (!alive(discoveredPid)) {
            handle.pid = discoveredPid
            emitExit(0, null)
            emitError(new Error(`Helper (pid=${discoveredPid}) exited before binding ${socketPath}.`))
            return
          }
        }
      }

      await new Promise(resolve => setTimeout(resolve, pollMs))
    }

    const sig = pendingSignal || 'SIGTERM'
    const newPids = findNewLaunchedPids()
    noteNewPids(newPids)
    if (ambiguousNewPids) {
      const list = formatAmbiguousList(newPids)
      throw new Error(
        `Timed out waiting for LaunchServices Helper socket at ${socketPath}; multiple new Helper PIDs (${list}) appeared, so refusing to terminate them automatically. Stop any stray process first (kill ${list}), then relaunch.`,
      )
    }
    if (newPids === null) {
      throw new Error(
        `Timed out waiting for LaunchServices Helper socket at ${socketPath}; could not inspect running Helper processes to verify unique ownership.`,
      )
    }
    if (newPids.length === 1 && discoveredPid !== null && newPids[0] !== discoveredPid) {
      const list = formatAmbiguousList(newPids)
      throw new Error(
        `Timed out waiting for LaunchServices Helper socket at ${socketPath}; Helper PID changed from ${discoveredPid} to ${newPids[0]}, so refusing to terminate it automatically. Stop any stray process first (kill ${list}), then relaunch.`,
      )
    }
    if (newPids.length === 0 && discoveredPid !== null) {
      throw new Error(
        `Timed out waiting for LaunchServices Helper socket at ${socketPath}; Helper PID ${discoveredPid} is no longer present in the latest process check, so refusing to claim or terminate it automatically.`,
      )
    }
    const targetPid = newPids.length === 1 ? newPids[0] : null
    if (targetPid !== null) {
      handle.pid = targetPid
      if (!alive(targetPid)) {
        emitExit(0, null)
        emitError(new Error(`Helper (pid=${targetPid}) exited before binding ${socketPath}.`))
        return
      }
      sendSignal(targetPid, sig)
      startExitWatch(targetPid)
      throw new Error(
        `Timed out waiting for LaunchServices Helper socket at ${socketPath}; sent ${sig} to Helper (pid=${targetPid}).`,
      )
    }
    throw new Error(`Timed out waiting for LaunchServices Helper socket at ${socketPath}.`)
  })()

  startup.catch(err => {
    if (!handle.pid) {
      emitExit(1, null)
    }
    if (!spawned) {
      emitError(err)
    }
  })

  handle.stopBeforeReady = async ({ timeoutMs: stopTimeoutMs = 4000 } = {}) => {
    stopRequested = true
    await startup.catch(() => {})
    if (handle.pid && !finished) {
      await terminateProcess(handle, 'Helper', { timeoutMs: stopTimeoutMs })
    }
  }

  return handle
}

export async function terminateProcess(child, label, { timeoutMs = 4000, allowForceKill = false } = {}) {
  if (typeof child?.stopBeforeReady === 'function' && !child.pid && child.exitCode === null && !child.signalCode) {
    await child.stopBeforeReady({ timeoutMs })
    return
  }
  if (!child?.pid || child.exitCode !== null || child.signalCode) return
  if (terminating.has(child)) return terminating.get(child)
  const runStop = (async () => {
    const done = once(child, 'exit')
    child.kill('SIGTERM')
    let forceTimer
    let timeoutTimer
    try {
      if (allowForceKill) {
        forceTimer = setTimeout(() => {
          try { child.kill('SIGKILL') } catch {}
        }, Math.max(0, Math.floor(timeoutMs / 2)))
        forceTimer.unref?.()
      }
      await Promise.race([
        done,
        new Promise((_, reject) => {
          timeoutTimer = setTimeout(() => {
            reject(new Error(
              allowForceKill
                ? `Timed out stopping ${label} (pid=${child.pid})`
                : `Timed out stopping ${label} (pid=${child.pid}) gracefully; refusing force-kill while input release may be pending.`,
            ))
          }, timeoutMs)
          timeoutTimer.unref?.()
        }),
      ])
    } finally {
      if (forceTimer) clearTimeout(forceTimer)
      if (timeoutTimer) clearTimeout(timeoutTimer)
    }
    if (isPidAlive(child.pid)) {
      throw new Error(`Refusing reload: ${label} (pid=${child.pid}) is still alive after shutdown.`)
    }
    console.log(`[Full Dev] Stopped ${label} (pid=${child.pid})`)
  })()
  terminating.set(child, runStop)
  try {
    await runStop
  } finally {
    terminating.delete(child)
  }
}

export function componentArgs(name) {
  return name === 'island' ? ['--background'] : []
}

function isSocketFile(path) {
  try {
    return lstatSync(path).isSocket()
  } catch {
    return false
  }
}

export function acquireLauncherLock(lockPath) {
  return new Promise((resolve, reject) => {
    const holder = spawn(
      '/usr/bin/lockf',
      ['-k', '-s', '-t', '0', lockPath, '/bin/sh', '-c', 'echo LOCKED; cat >/dev/null'],
      { stdio: ['pipe', 'pipe', 'ignore'] },
    )
    let settled = false
    let buf = ''
    const finish = (err, release) => {
      if (settled) return
      settled = true
      if (err) reject(err)
      else resolve(release)
    }
    const release = () => {
      if (holder.exitCode !== null || holder.signalCode) return Promise.resolve()
      return new Promise(done => {
        holder.once('exit', () => done())
        try { holder.stdin.end() } catch {}
        setTimeout(() => {
          try { holder.kill('SIGKILL') } catch {}
          done()
        }, 1000).unref()
      })
    }
    holder.stdout.on('data', chunk => {
      buf += String(chunk)
      if (buf.includes('LOCKED')) finish(null, release)
    })
    holder.once('error', err => finish(err))
    holder.once('exit', (code, signal) => {
      if (code === 75) {
        finish(new Error('Another ApexDriver Full Dev launcher is already running.'))
      } else {
        finish(new Error(`Unable to acquire Full Dev launcher lock at ${lockPath} (code=${code}, signal=${signal}).`))
      }
    })
  })
}

export function matchesAuthHandshake(line, marker) {
  const trimmed = line.replace(/\r$/, '')
  return trimmed === marker || trimmed.startsWith(marker + ' ')
}

export function waitForAuthHandshake(label, child, marker, isCurrent, timeoutMs = 10000) {
  return new Promise((resolve, reject) => {
    if (!isCurrent()) return resolve(false)
    if (child.exitCode !== null || child.signalCode) {
      return reject(new Error(`${label} exited before authenticated handshake (code=${child.exitCode}, signal=${child.signalCode}).`))
    }
    let settled = false
    let buf = ''
    const finish = (err, ok) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      clearInterval(poll)
      child.stdout?.off('data', onData)
      child.off('exit', onExit)
      if (err) reject(err)
      else resolve(ok)
    }
    const onData = chunk => {
      buf += String(chunk)
      let nl
      while ((nl = buf.indexOf('\n')) !== -1) {
        const line = buf.slice(0, nl)
        buf = buf.slice(nl + 1)
        if (matchesAuthHandshake(line, marker)) {
          finish(null, true)
          return
        }
      }
      if (buf.length > 16384) buf = buf.slice(-4096)
    }
    const onExit = (code, signal) => {
      if (buf && matchesAuthHandshake(buf, marker)) {
        finish(null, true)
        return
      }
      finish(new Error(`${label} exited before authenticated handshake (code=${code}, signal=${signal}).`))
    }
    const poll = setInterval(() => {
      if (!isCurrent()) finish(null, false)
    }, 50)
    const timer = setTimeout(() => {
      finish(new Error(`Timed out waiting for ${label} authenticated handshake.`))
    }, timeoutMs)
    child.stdout?.on('data', onData)
    child.once('exit', onExit)
  })
}

export function parseLsofPids(stdout) {
  const pids = []
  for (const line of String(stdout).split(/\r?\n/)) {
    const trimmed = line.trim()
    if (!trimmed) continue
    if (!/^[1-9]\d*$/.test(trimmed)) {
      throw new Error(`Unexpected lsof PID output: ${trimmed}`)
    }
    const pid = Number.parseInt(trimmed, 10)
    if (!isValidPid(pid)) throw new Error(`Invalid lsof PID: ${trimmed}`)
    if (!pids.includes(pid)) pids.push(pid)
  }
  return pids.sort((a, b) => a - b)
}

export function socketOwnerPids(socketPath) {
  if (!isSocketFile(socketPath)) return []
  const res = spawnSync('/usr/sbin/lsof', ['-t', '--', socketPath], { encoding: 'utf8' })
  if (res.error) {
    throw new Error(`Unable to inspect socket owner for ${socketPath}: ${res.error.message}`)
  }
  if (res.status === 0) return parseLsofPids(res.stdout)
  if (res.status === 1 && !String(res.stdout).trim()) return []
  throw new Error(`Unable to inspect socket owner for ${socketPath} (lsof exit ${res.status}).`)
}

export function prepareSocketForLaunch(label, socketPath, {
  isSocket = isSocketFile,
  getOwners = socketOwnerPids,
  unlink = path => rmSync(path, { force: true }),
} = {}) {
  if (!isSocket(socketPath)) return
  const owners = getOwners(socketPath)
  if (owners.length > 0) {
    const list = owners.join(' ')
    throw new Error(
      `${label} socket at ${socketPath} is already held by live process ${list}. Stop it first (kill ${list}), then relaunch.`,
    )
  }
  unlink(socketPath)
}

export async function waitForSocketReady(label, child, socketPath, isCurrent, timeoutMs = 10000, {
  isSocket = isSocketFile,
  getOwners = socketOwnerPids,
} = {}) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (!isCurrent()) return false
    if (child.exitCode !== null || child.signalCode) {
      throw new Error(`${label} exited before becoming ready (code=${child.exitCode}, signal=${child.signalCode}).`)
    }
    if (isSocket(socketPath)) {
      const owners = getOwners(socketPath)
      if (owners.includes(child.pid)) return true
      const foreign = owners.filter(pid => pid !== child.pid)
      if (foreign.length > 0) {
        const list = foreign.join(' ')
        throw new Error(
          `${label} socket at ${socketPath} is owned by unexpected PID ${list} (expected ${child.pid}). Stop it first (kill ${list}), then relaunch.`,
        )
      }
    }
    await new Promise(resolve => setTimeout(resolve, 50))
  }
  throw new Error(`Timed out waiting for ${label} socket at ${socketPath}.`)
}

async function waitForStableChild(label, child, isCurrent, stableMs = 500) {
  const deadline = Date.now() + stableMs
  while (Date.now() < deadline) {
    if (!isCurrent()) return false
    if (child.exitCode !== null || child.signalCode) {
      throw new Error(`${label} exited during startup (code=${child.exitCode}, signal=${child.signalCode}).`)
    }
    await new Promise(resolve => setTimeout(resolve, 50))
  }
  return true
}

export function createTrioSupervisor({
  spawnComponent,
  terminate = terminateProcess,
  waitForSpawn = child => once(child, 'spawn'),
  waitForReady = async (_name, child) => {
    if (child.exitCode !== null || child.signalCode) {
      throw new Error(`Component exited before ready (code=${child.exitCode}, signal=${child.signalCode}).`)
    }
    return true
  },
  log = msg => console.log(msg),
}) {
  let active = null
  let retiring = null

  function retire() {
    if (retiring) return retiring
    if (!active) return Promise.resolve()
    const current = active
    const work = (async () => {
      // Attempt cleanup of every component independently (Island -> Host -> Helper)
      // even if an earlier stop times out or throws. Clear each slot only once that
      // component exits so any survivor remains tracked and reload fails closed.
      const errors = []
      for (const [name, label] of [['island', 'Island'], ['host', 'Host'], ['helper', 'Helper']]) {
        const proc = current[name]
        if (!proc) continue
        try {
          await terminate(proc, label)
          current[name] = undefined
        } catch (err) {
          errors.push(err instanceof Error ? err.message : String(err))
        }
      }
      if (errors.length > 0) {
        throw new Error(`Incomplete shutdown: ${errors.join('; ')}`)
      }
      if (active === current) active = null
    })()
    retiring = work.finally(() => { retiring = null })
    return retiring
  }

  function watchExit(group, name, label, child) {
    child.on('exit', (code, signal) => {
      if (!retiring && active === group && group[name] === child) {
        log(`[Full Dev] ${label} exited (code=${code}, signal=${signal}). Stopping trio; save to relaunch.`)
        void retire()
      }
    })
  }

  async function startOne(group, name, label, isCurrent) {
    const child = spawnComponent(name, group)
    group[name] = child
    watchExit(group, name, label, child)
    await waitForSpawn(child)
    if (child.exitCode !== null || child.signalCode) {
      throw new Error(`${label} exited immediately (code=${child.exitCode}, signal=${child.signalCode}).`)
    }
    if (!isCurrent()) return null
    const ready = await waitForReady(name, child, isCurrent, group)
    if (!ready || !isCurrent()) return null
    if (child.exitCode !== null || child.signalCode) {
      throw new Error(`${label} exited before trio was ready (code=${child.exitCode}, signal=${child.signalCode}).`)
    }
    return child
  }

  async function launch(isCurrent, revision) {
    if (!isCurrent()) return null
    if (active) throw new Error('Refusing launch while previous trio is still active.')
    const group = { helper: undefined, host: undefined, island: undefined }
    active = group
    try {
      const helper = await startOne(group, 'helper', 'Helper', isCurrent)
      if (!helper) {
        await retire()
        return null
      }

      const host = await startOne(group, 'host', 'Host', isCurrent)
      if (!host) {
        await retire()
        return null
      }

      const island = await startOne(group, 'island', 'Island', isCurrent)
      if (!island) {
        await retire()
        return null
      }

      for (const [name, label] of [['helper', 'Helper'], ['host', 'Host'], ['island', 'Island']]) {
        const proc = group[name]
        if (!proc || proc.exitCode !== null || proc.signalCode) {
          throw new Error(`${label} exited before trio was ready.`)
        }
      }

      log(`[Full Dev] Idle launch ready (rev ${revision}) — helper=${helper.pid} host=${host.pid} island=${island.pid}`)
      return group
    } catch (error) {
      await retire().catch(() => {})
      throw error
    }
  }

  return {
    get active() { return active },
    retire,
    launch,
  }
}

export const VALID_ACCESS = ['read', 'ask', 'edits', 'full']

export const SETUP_PRESETS = [
  {
    id: 'codex-sub',
    label: 'Codex subscription (no API key needed)',
    displayName: 'Codex',
    backend: { kind: 'agent', tool: 'codex', model: 'gpt-5.3-codex' },
    keyName: null,
  },
  {
    id: 'claude-sub',
    label: 'Claude Code subscription (no API key needed)',
    displayName: 'Claude',
    backend: { kind: 'agent', tool: 'claude_code', model: 'claude-sonnet-4-5' },
    keyName: null,
  },
  {
    id: 'gemini-sub',
    label: 'Gemini subscription (no API key needed)',
    displayName: 'Gemini',
    backend: { kind: 'agent', tool: 'gemini', model: 'gemini-2.5-pro' },
    keyName: null,
  },
  {
    id: 'openai-api',
    label: 'OpenAI API (requires OPENAI_API_KEY)',
    displayName: 'OpenAI',
    backend: { kind: 'open_ai_compatible', base_url: 'https://api.openai.com/v1', model: 'gpt-4.1', api_key_env: 'OPENAI_API_KEY' },
    keyName: 'OPENAI_API_KEY',
  },
  {
    id: 'venice-api',
    label: 'Venice API (requires VENICE_API_KEY)',
    displayName: 'Venice',
    backend: { kind: 'open_ai_compatible', base_url: 'https://api.venice.ai/api/v1', model: 'deepseek-v3.2', api_key_env: 'VENICE_API_KEY' },
    keyName: 'VENICE_API_KEY',
  },
]

export function buildAgentConfig(presetId, { displayName, model, access = 'ask' } = {}) {
  const preset = SETUP_PRESETS.find(p => p.id === presetId)
  if (!preset) throw new Error(`Unknown preset: ${presetId}`)
  if (!VALID_ACCESS.includes(access)) {
    throw new Error(`Invalid access level "${access}". Expected one of: ${VALID_ACCESS.join(', ')}`)
  }
  const backend = { ...preset.backend }
  if (typeof model === 'string' && model.trim()) backend.model = model.trim()
  if (backend.kind === 'agent') {
    const trimmed = typeof backend.model === 'string' ? backend.model.trim() : ''
    if (!trimmed || trimmed.toLowerCase() === 'default') {
      throw new Error(`Preset "${presetId}" requires a concrete model name.`)
    }
    backend.model = trimmed
  }
  return {
    id: preset.id,
    display_name: (displayName || preset.displayName).trim(),
    backend,
    persona: '',
    access,
    can_read_images: true,
    effort: null,
  }
}

export function readHidden(prompt) {
  return new Promise((resolve, reject) => {
    const stdin = process.stdin
    const stdout = process.stdout
    stdout.write(prompt)
    if (!stdin.isTTY) {
      let data = ''
      const onData = chunk => { data += String(chunk) }
      const onEnd = () => {
        stdin.off('data', onData)
        stdin.pause()
        stdout.write('\n')
        resolve(data.split(/\r?\n/, 1)[0].trim())
      }
      stdin.setEncoding('utf8')
      stdin.resume()
      stdin.on('data', onData)
      stdin.once('end', onEnd)
      return
    }
    const wasRaw = Boolean(stdin.isRaw)
    let value = ''
    const cleanup = () => {
      stdin.off('data', onData)
      stdin.setRawMode(wasRaw)
      stdin.pause()
    }
    const onData = chunk => {
      const text = String(chunk)
      for (const ch of text) {
        if (ch === '\r' || ch === '\n') {
          cleanup()
          stdout.write('\n')
          resolve(value.trim())
          return
        }
        if (ch === '\u0003') {
          cleanup()
          stdout.write('\n')
          reject(new Error('Setup cancelled.'))
          return
        }
        if (ch === '\u007f' || ch === '\b') {
          value = value.slice(0, -1)
        } else if (ch >= ' ') {
          value += ch
        }
      }
    }
    stdin.setEncoding('utf8')
    stdin.setRawMode(true)
    stdin.resume()
    stdin.on('data', onData)
  })
}

export function isValidPid(pid) {
  return Number.isInteger(pid) && pid > 0
}

function runWithStdin(file, args, input) {
  const res = spawnSync(file, args, {
    cwd: root,
    env: environment(),
    input,
    encoding: 'utf8',
    stdio: ['pipe', 'pipe', 'inherit'],
  })
  if (res.status !== 0) throw new Error(`${file} ${args.join(' ')} failed (${res.status}).`)
  return res.stdout ?? ''
}

function readProviderInfo() {
  const raw = runWithStdin(HOST_BIN_PATH, ['--init-providers'], '')
  try { return JSON.parse(raw) } catch { return { agentCount: 0 } }
}

export async function runSetupWizard() {
  if (!existsSync(HOST_BIN_PATH)) {
    throw new Error('Build Full Dev first: node scripts/driver-full-dev.mjs --build-only')
  }
  const info = readProviderInfo()
  console.log(`[Full Dev Setup] Data dir: ${FULL_DEV_DATA_DIR}`)
  console.log(`[Full Dev Setup] Currently configured agents: ${info.agentCount ?? 0}`)
  console.log('\nChoose a model route to add to Full Dev (isolated from Stable):')
  SETUP_PRESETS.forEach((preset, idx) => console.log(`  ${idx + 1}) ${preset.label}`))
  const rl = createInterface({ input: process.stdin, output: process.stdout })
  let preset, modelInput, access
  try {
    const choiceRaw = (await rl.question('\nSelection [1]: ')).trim() || '1'
    const index = Number.parseInt(choiceRaw, 10) - 1
    if (!Number.isInteger(index) || index < 0 || index >= SETUP_PRESETS.length) {
      throw new Error(`Invalid selection: ${choiceRaw}`)
    }
    preset = SETUP_PRESETS[index]
    const defaultModel = preset.backend.model
    modelInput = (await rl.question(`Model [${defaultModel}]: `)).trim() || defaultModel
    console.log('\nAccess level:')
    console.log('  1) read  — observe only')
    console.log('  2) ask   — confirm actions (default)')
    console.log('  3) edits — edit without prompt where allowed')
    console.log('  4) full  — Full Access (skips per-action prompts)')
    const accessRaw = (await rl.question('Access [2]: ')).trim() || '2'
    const accessIndex = Number.parseInt(accessRaw, 10) - 1
    if (Number.isInteger(accessIndex) && accessIndex >= 0 && accessIndex < VALID_ACCESS.length) {
      access = VALID_ACCESS[accessIndex]
    } else if (VALID_ACCESS.includes(accessRaw)) {
      access = accessRaw
    } else {
      throw new Error(`Invalid access selection: ${accessRaw}`)
    }
  } finally {
    rl.close()
  }
  const config = buildAgentConfig(preset.id, { model: modelInput, access })
  if (preset.keyName) {
    const key = await readHidden(`${preset.keyName} (hidden input, stored in 0600 Full Dev store): `)
    if (!key) throw new Error(`${preset.keyName} cannot be empty.`)
    runWithStdin(HOST_BIN_PATH, ['--set-key', preset.keyName], key + '\n')
  }
  const out = runWithStdin(HOST_BIN_PATH, ['--add-agent'], JSON.stringify(config))
  if (out.trim()) console.log(out.trim())
  console.log('\n[Full Dev Setup] Done. Launch ApexDriver Full Dev.command to start.')
}

export async function startFullDev() {
  if (process.platform !== 'darwin') throw new Error('ApexDriver Full Dev requires macOS.')
  const identity = resolveSigningIdentity()
  mkdirSync(scratch, { recursive: true })
  mkdirSync(FULL_DEV_DATA_DIR, { recursive: true, mode: 0o700 })
  chmodSync(FULL_DEV_DATA_DIR, 0o700)
  const releaseLock = await acquireLauncherLock(join(FULL_DEV_DATA_DIR, 'launcher.lock'))

  let lastRevision = revisionLabel()
  const helperSocket = join(HELPER_INSTALL_DIR, 'control.sock')
  const driverSocket = join(FULL_DEV_DATA_DIR, 'driver.sock')
  try {
    prepareSocketForLaunch('Helper', helperSocket)
    prepareSocketForLaunch('Host', driverSocket)
  } catch (err) {
    await releaseLock().catch(() => {})
    throw err
  }
  const supervisor = createTrioSupervisor({
    spawnComponent: (name, group) => {
      const env = environment()
      if (name === 'helper') {
        prepareSocketForLaunch('Helper', helperSocket)
        return launchHelperViaOpen(HELPER_APP_PATH, helperSocket)
      }
      if (name === 'host') prepareSocketForLaunch('Host', driverSocket)
      const bin = name === 'host'
        ? HOST_BIN_PATH
        : join(scratch, 'ApexDriver Full Dev.app/Contents/MacOS/ApexDriverApp')
      if (name === 'island') {
        const hostPid = group?.host?.pid
        const helperPid = group?.helper?.pid
        if (!isValidPid(hostPid) || !isValidPid(helperPid)) {
          throw new Error('Refusing Island launch without valid supervised Host and Helper PIDs.')
        }
        const islandEnv = {
          ...env,
          APEX_DRIVER_EXPECTED_HOST_PID: String(hostPid),
          APEX_DRIVER_EXPECTED_HELPER_PID: String(helperPid),
        }
        const child = spawn(bin, componentArgs(name), { cwd: root, stdio: ['ignore', 'pipe', 'inherit'], env: islandEnv })
        child.stdout?.pipe(process.stdout, { end: false })
        return child
      }
      return spawn(bin, componentArgs(name), { cwd: root, stdio: 'inherit', env })
    },
    waitForReady: (name, child, isCurrent, group) => {
      if (name === 'helper') return waitForSocketReady('Helper', child, helperSocket, isCurrent)
      if (name === 'host') return waitForSocketReady('Host', child, driverSocket, isCurrent)
      const marker = `[Full Dev Island] ready auth=host,helper host_pid=${group?.host?.pid} helper_pid=${group?.helper?.pid}`
      return waitForAuthHandshake('Island', child, marker, isCurrent)
    },
  })

  const loop = reloader(
    async batch => {
      lastRevision = await buildBatch(batch, identity)
    },
    async current => {
      if (!current()) return
      if (supervisor.active) throw new Error('Refusing launch while previous trio is still active.')
      const info = readProviderInfo()
      if ((info.agentCount ?? 0) === 0) {
        console.log('[Full Dev] No models configured yet. Run: node scripts/driver-full-dev.mjs --setup')
      }
      const group = await supervisor.launch(current, lastRevision)
      if (group) {
        console.log(`[Full Dev] Data dir: ${FULL_DEV_DATA_DIR}`)
        console.log('[Full Dev] Save a native file in apex-driver/, computer-helper/spike/, or crates/ to stop, rebuild, and relaunch idle.')
      }
    },
    error => console.error('[Full Dev]', error.message),
    () => supervisor.retire(),
  )

  const watchers = ['apex-driver', 'computer-helper/spike', 'crates', '.'].map(dir =>
    watch(join(root, dir), { recursive: dir !== '.' }, (_, path) => {
      if (!path) components.forEach(loop.change)
      else loop.change(affected(join(dir, path)))
    }),
  )
  components.forEach(loop.change)

  let closing
  return () => {
    watchers.forEach(w => w.close())
    return closing ??= loop.close().finally(() => releaseLock())
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  if (args.length === 1 && args[0] === '--build-only') {
    const identity = resolveSigningIdentity()
    mkdirSync(scratch, { recursive: true })
    await buildBatch(components, identity)
  } else if (args.length === 1 && args[0] === '--check-isolation') {
    if (!existsSync(HOST_BIN_PATH)) throw new Error('Run --build-only first.')
    await run(HOST_BIN_PATH, ['--check-isolation'])
  } else if (args.length === 1 && args[0] === '--setup') {
    await runSetupWizard()
  } else if (args.length === 0) {
    const stop = await startFullDev()
    for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
      process.once(signal, () => {
        void stop().then(() => process.exit(0), err => {
          try { console.error('[Full Dev]', err?.message ?? err) } catch {}
          process.exit(1)
        })
      })
    }
  } else {
    throw new Error('Usage: node scripts/driver-full-dev.mjs [--build-only | --check-isolation | --setup]')
  }
}
