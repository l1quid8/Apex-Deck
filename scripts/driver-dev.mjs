// Native companion to Vite HMR. No daemon changes, installed paths or persistent service.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { watch, mkdirSync, mkdtempSync, copyFileSync, readFileSync, writeFileSync, rmSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import * as profile from '../desktop/dev-test/profile.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const scratch = join(root, 'target/driver-dev')
const swift = {
  island: ['apex-driver', 'ApexDriverApp'],
  helper: ['computer-helper/spike', 'SpikeApp'],
  fixture: ['computer-helper/fixtures/LiveFixture', 'LiveFixture'],
}
// `--live` runs the shipped driver on real apps with a real model, which costs that model's usage. Without it the
// Island only practises on its own window.
const liveModel = 'gpt-6.1-terra'
const parts = live => ['host', ...Object.keys(swift).filter(name => !live || name !== 'fixture')]
const built = (name, live) => join(scratch, live ? 'live-' + name : name)

/** Only this model's own test results, so the dev Host can use nothing else. */
export function qualifiedOnly(records, model) {
  const kept = records.filter(r => r.model === model && r.route === 'subscription')
  if (!kept.length) throw new Error(`${model} hasn't been tested in ApexDriver on this Mac.`)
  return kept
}

export function allowCompanion(env, repo, platform = process.platform, selected = profile.hmrSelected) {
  return platform === 'darwin' && env.APEX_DRIVER_HMR === '1' &&
    env.APEX_DECK_USE_LIVE_DAEMON !== '1' && env.APEX_DECK_DATA_DIR === profile.hmrFolder &&
    env.APEX_DAEMON_BIN === profile.hmrDaemon(repo) &&
    selected({ platform, packaged: false, dataDir: env.APEX_DECK_DATA_DIR, binary: env.APEX_DAEMON_BIN, repo })
}

export function affected(file) {
  for (const [name, [dir]] of Object.entries(swift)) {
    if (file.startsWith(dir + '/Sources/') || file === dir + '/Package.swift' || file === dir + '/Package.resolved') return name
  }
  if (/^(Cargo\.(toml|lock)|crates\/[^/]+\/(src\/.+|Cargo\.toml|build\.rs))$/.test(file)) return 'host'
}

// An edit during compilation invalidates the whole pending generation. Failed
// components stay dirty until they build. Never launch a partially updated trio.
export function reloader(build, launch, report, retire, debounce = 250) {
  const dirty = new Set()
  let timer, running, stopped = false
  let retiring = Promise.resolve()
  // Close the Stop socket on the first save, even if compilation later fails.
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
  return { change, async close() {
    stopped = true
    clearTimeout(timer)
    invalidate()
    await retiring
    await running
  } }
}

function environment() {
  return Object.fromEntries(['PATH', 'HOME', 'TMPDIR', 'USER', 'LOGNAME', 'LANG', 'DEVELOPER_DIR']
    .filter(key => process.env[key]).map(key => [key, process.env[key]]))
}

async function run(file, args) {
  const child = spawn(file, args, { cwd: root, env: environment(), stdio: 'inherit' })
  const [code] = await once(child, 'exit')
  if (code !== 0) throw new Error(file + ' failed. Save again to retry.')
}

async function build(batch, live = false) {
  console.log('[Driver Dev] Building ' + batch.join(', '))
  for (const name of batch) {
    if (name === 'host') {
      await run('cargo', ['build', '--offline', '--locked', '-p', 'apex-host', '--features', 'driver-practice',
        '--bin', 'apexdriver-practice', '--target-dir', join(root, 'target')])
    } else {
      const [dir, product] = swift[name]
      const flags = name === 'fixture' ? [] : ['-Xswiftc', '-DAPEXDRIVER_PREVIEW', '-Xswiftc', live ? '-DAPEX_DRIVER_DEV_LIVE' : '-DAPEX_DRIVER_PRACTICE']
      await run('swift', ['build', '--package-path', dir, '--scratch-path', built(name, live), '--product', product, ...flags])
    }
  }
}

async function bundle(dir, name, component, id, live = false) {
  const exe = swift[component][1]
  const app = join(dir, name + '.app')
  mkdirSync(join(app, 'Contents/MacOS'), { recursive: true })
  const bin = join(app, 'Contents/MacOS', exe)
  copyFileSync(join(built(component, live), 'debug', exe), bin)
  writeFileSync(join(app, 'Contents/Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>${id}</string>
<key>CFBundleName</key><string>${name}</string>
<key>CFBundleExecutable</key><string>${exe}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>`)
  await run('/usr/bin/codesign', ['--force', '--sign', '-', app])
  return bin
}

function liveData() {
  const data = join(scratch, 'live-data')
  mkdirSync(data, { recursive: true, mode: 0o700 })
  const records = JSON.parse(readFileSync(join(homedir(), 'Library/Application Support/dev.apexdeck.app/driver-qualifications.json'), 'utf8'))
  writeFileSync(join(data, 'driver-qualifications.json'), JSON.stringify(qualifiedOnly(records, liveModel)), { mode: 0o600 })
  return { APEX_DRIVER_DEV_DATA: data, APEX_DRIVER_DEV_MODEL: liveModel }
}

export function startDriverDev({ live = false } = {}) {
  if (process.platform !== 'darwin') throw new Error('Driver Dev requires macOS.')
  mkdirSync(scratch, { recursive: true })
  let active
  async function retire() {
    if (!active) return
    const { child, dir } = active
    active = undefined
    if (child.pid && child.exitCode === null && !child.signalCode) {
      const done = once(child, 'exit')
      child.kill('SIGTERM')
      const timer = setTimeout(() => child.kill('SIGKILL'), 2000)
      try { await done } finally { clearTimeout(timer) }
    }
    rmSync(dir, { recursive: true, force: true })
  }
  const extra = live ? liveData() : {}
  const components = parts(live)
  const loop = reloader(batch => build(batch, live), async current => {
    const dir = mkdtempSync(join(scratch, 'run-'))
    try {
      const bin = await bundle(dir, 'ApexDriver Dev', 'island', live ? 'dev.apexdeck.driver.dev' : 'dev.apexdeck.driver.practice', live)
      if (!live) await bundle(dir, 'Practice', 'fixture', 'test.apexdriver.practice')
      copyFileSync(join(root, 'target/debug/apexdriver-practice'), join(dir, 'apexdriver-practice'))
      copyFileSync(join(built('helper', live), 'debug/SpikeApp'), join(dir, 'SpikeApp'))
      if (!current()) return
      const child = spawn(bin, [], { cwd: dir, stdio: 'inherit', env: { ...environment(), ...extra } })
      active = { child, dir }
      await once(child, 'spawn')
      console.log('[Driver Dev] Launched ' + (live ? 'live' : 'practice') + ' Island pid=' + child.pid)
      child.on('exit', code => {
        if (active?.child === child) console.log('[Driver Dev] Island exited (' + code + '). Save again to relaunch.')
      })
    } finally {
      if (active?.dir !== dir) rmSync(dir, { recursive: true, force: true })
    }
  }, error => console.error('[Driver Dev]', error.message), retire)
  const watchers = [...Object.values(swift).map(([dir]) => dir), 'crates', '.'].map(dir =>
    watch(join(root, dir), { recursive: dir !== '.' }, (_, path) => {
      if (!path) components.forEach(loop.change)
      else {
        const name = affected(join(dir, path))
        if (components.includes(name)) loop.change(name)
      }
    }))
  components.forEach(loop.change)
  let closing
  return () => {
    watchers.forEach(w => w.close())
    return closing ??= loop.close()
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  const live = args.includes('--live')
  const rest = args.filter(a => a !== '--live')
  if (rest.length === 1 && rest[0] === '--build-only') {
    await build(parts(live), live)
  } else if (!rest.length) {
    const stop = startDriverDev({ live })
    for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.once(signal, () => void stop())
  } else {
    throw new Error('Usage: npm run driver:dev -- [--live] [--build-only]')
  }
}
