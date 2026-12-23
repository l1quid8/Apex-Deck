// Full-access debug-only ApexDriver Dev-HMR watcher and launcher.
//
// Builds and Developer ID signs the isolated trio:
//   * apexdriver-fulldev       (dev.apexdeck.driver.fulldev.host)
//   * ApexDriver Full Dev.app  (dev.apexdeck.driver.fulldev, ApexDriverFullDev=1)
//   * Unified Computer Use Dev.app (dev.apexdeck.unified-computer-use.dev, ApexDriverFullDev=1)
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
import { once } from 'node:events'
import {
  watch, mkdirSync, mkdtempSync, copyFileSync, writeFileSync, rmSync, existsSync, chmodSync,
} from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const scratch = join(root, 'target/driver-full-dev')
const TEAM_ID = '75N5HW62JH'
const HOST_ID = 'dev.apexdeck.driver.fulldev.host'
const ISLAND_ID = 'dev.apexdeck.driver.fulldev'
const HELPER_ID = 'dev.apexdeck.unified-computer-use.dev'
const HELPER_INSTALL_DIR = join(homedir(), 'Library/Application Support/Apex Unified Computer Use Dev')
const HELPER_APP_PATH = join(HELPER_INSTALL_DIR, 'Unified Computer Use Dev.app')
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
// compilation starts. Failed components stay dirty until they build cleanly.
// Never launches a partially updated trio.
export function reloader(build, launch, report, retire, debounce = 250) {
  const dirty = new Set()
  let timer, running, stopped = false
  let retiring = Promise.resolve()
  function invalidate() {
    retiring = retiring.then(retire).catch(report)
  }
  function change(name) {
    if (stopped || !name) return
    if (!dirty.size) invalidate()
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
      await retiring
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

async function buildHost(identity) {
  await run('cargo', [
    'build', '--offline', '--locked',
    '-p', 'apex-host',
    '--features', 'driver-full-dev',
    '--bin', 'apexdriver-fulldev',
    '--target-dir', join(root, 'target'),
  ])
  const bin = join(root, 'target/debug/apexdriver-fulldev')
  await run('/usr/bin/codesign', [
    '--force', '--options', 'runtime', '--timestamp=none',
    '--identifier', HOST_ID,
    '--sign', identity, bin,
  ])
  const req = `anchor apple generic and identifier "${HOST_ID}" and certificate leaf[subject.OU] = "${TEAM_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists`
  await run('/usr/bin/codesign', ['--verify', '--strict', `-R=${req}`, bin])
  return bin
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
  mkdirSync(HELPER_INSTALL_DIR, { recursive: true, mode: 0o700 })
  chmodSync(HELPER_INSTALL_DIR, 0o700)
  const staging = mkdtempSync(join(scratch, 'helper-bundle-'))
  try {
    const app = join(staging, 'Unified Computer Use Dev.app')
    mkdirSync(join(app, 'Contents/MacOS'), { recursive: true })
    mkdirSync(join(app, 'Contents/Helpers'), { recursive: true })
    copyFileSync(join(scratch, 'helper/debug/SpikeApp'), join(app, 'Contents/MacOS/SpikeApp'))
    const mcpSrc = join(scratch, 'helper/debug/SpikeMCP')
    if (existsSync(mcpSrc)) {
      copyFileSync(mcpSrc, join(app, 'Contents/Helpers/SpikeMCP'))
    }
    writeInfoPlist(join(app, 'Contents/Info.plist'), {
      ApexDriverFullDev: '1',
      ApexDriverDevRevision: revision,
      CFBundleIdentifier: HELPER_ID,
      CFBundleName: 'Unified Computer Use Dev',
      CFBundleExecutable: 'SpikeApp',
      CFBundlePackageType: 'APPL',
      CFBundleVersion: '1',
      LSUIElement: true,
      NSHighResolutionCapable: true,
    })
    await run('/usr/bin/plutil', ['-lint', join(app, 'Contents/Info.plist')])
    await run('/usr/bin/codesign', [
      '--force', '--options', 'runtime', '--timestamp=none',
      '--sign', identity, app,
    ])
    const req = `anchor apple generic and identifier "${HELPER_ID}" and certificate leaf[subject.OU] = "${TEAM_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverFullDev] = "1"`
    await run('/usr/bin/codesign', ['--verify', '--strict', `-R=${req}`, app])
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
    if (name === 'host') await buildHost(identity)
    else if (name === 'helper') await buildHelper(identity, revision)
    else if (name === 'island') await buildIsland(identity, revision)
  }
  return revision
}

async function terminateProcess(child, label) {
  if (!child?.pid || child.exitCode !== null || child.signalCode) return
  const done = once(child, 'exit')
  child.kill('SIGTERM')
  const timer = setTimeout(() => {
    try { child.kill('SIGKILL') } catch {}
  }, 2000)
  try { await done } finally { clearTimeout(timer) }
  console.log(`[Full Dev] Stopped ${label} (pid=${child.pid})`)
}

export function startFullDev() {
  if (process.platform !== 'darwin') throw new Error('ApexDriver Full Dev requires macOS.')
  const identity = resolveSigningIdentity()
  mkdirSync(scratch, { recursive: true })
  mkdirSync(FULL_DEV_DATA_DIR, { recursive: true, mode: 0o700 })
  chmodSync(FULL_DEV_DATA_DIR, 0o700)

  let active
  let lastRevision = revisionLabel()

  async function retire() {
    if (!active) return
    const { island, host, helper } = active
    active = undefined
    // Stop Island first, then Host, then Helper so input & media halt immediately.
    await terminateProcess(island, 'Island')
    await terminateProcess(host, 'Host')
    await terminateProcess(helper, 'Helper')
  }

  const loop = reloader(
    async batch => {
      lastRevision = await buildBatch(batch, identity)
    },
    async current => {
      if (!current()) return
      const env = environment()
      const helper = spawn(join(HELPER_APP_PATH, 'Contents/MacOS/SpikeApp'), [], { cwd: root, stdio: 'inherit', env })
      await once(helper, 'spawn')
      if (!current()) { await terminateProcess(helper, 'Helper'); return }
      const host = spawn(join(root, 'target/debug/apexdriver-fulldev'), [], { cwd: root, stdio: 'inherit', env })
      await once(host, 'spawn')
      if (!current()) { await terminateProcess(host, 'Host'); await terminateProcess(helper, 'Helper'); return }
      const island = spawn(join(scratch, 'ApexDriver Full Dev.app/Contents/MacOS/ApexDriverApp'), [], { cwd: root, stdio: 'inherit', env })
      await once(island, 'spawn')
      active = { helper, host, island }
      console.log(`[Full Dev] Idle launch ready (rev ${lastRevision}) — helper=${helper.pid} host=${host.pid} island=${island.pid}`)
      console.log(`[Full Dev] Data dir: ${FULL_DEV_DATA_DIR}`)
      console.log('[Full Dev] Save a native file in apex-driver/, computer-helper/spike/, or crates/ to stop, rebuild, and relaunch idle.')
      island.on('exit', code => {
        if (active?.island === island) {
          console.log(`[Full Dev] Island exited (${code}). Stopping trio; save to relaunch.`)
          void retire()
        }
      })
    },
    error => console.error('[Full Dev]', error.message),
    retire,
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
    return closing ??= loop.close()
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  if (args.length === 1 && args[0] === '--build-only') {
    const identity = resolveSigningIdentity()
    mkdirSync(scratch, { recursive: true })
    await buildBatch(components, identity)
  } else if (args.length === 1 && args[0] === '--check-isolation') {
    const bin = join(root, 'target/debug/apexdriver-fulldev')
    if (!existsSync(bin)) throw new Error('Run --build-only first.')
    await run(bin, ['--check-isolation'])
  } else if (args.length === 0) {
    const stop = startFullDev()
    for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.once(signal, () => void stop())
  } else {
    throw new Error('Usage: node scripts/driver-full-dev.mjs [--build-only | --check-isolation]')
  }
}
