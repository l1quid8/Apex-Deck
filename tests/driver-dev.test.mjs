import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { affected, appBundle, backendBuild, devLauncher, digest, infoPlist, isDevBackend, reloader, runningApps, staleBackend, usesDevDriver } from '../desktop/driverDev.mjs'
import { hmrFolder, hmrDaemon, folder } from '../desktop/dev-test/profile.mjs'

const read = file => fs.readFileSync(new URL('../' + file, import.meta.url), 'utf8')

test('only the macOS Dev-HMR backend of this checkout has a dev ApexDriver', () => {
  const repo = '/checkout'
  const dev = { platform: 'darwin', dataDir: hmrFolder, binary: hmrDaemon(repo), repo }
  assert.ok(usesDevDriver(dev))
  for (const other of [{ platform: 'win32' }, { platform: 'linux' }, { packaged: true }, { dataDir: folder }, { dataDir: undefined },
    { dataDir: '/stable' }, { binary: '/installed/apex-daemon' }, { binary: undefined }, { binary: hmrDaemon('/other') }]) {
    assert.equal(usesDevDriver({ ...dev, ...other }), false, JSON.stringify(other))
  }
})

test('nothing of the dev app reaches a packaged Deck or a release build', () => {
  assert.match(read('electron-builder.yml'), /- "!desktop\/driverDev\.mjs"/)
  // The packaged app has no such file, and never asks for it.
  assert.match(read('desktop/main.mjs'), /!app\.isPackaged && devUrl \? \(await import\('\.\/driverDev\.mjs'\)\)/)
  assert.equal(read('desktop/main.mjs').match(/driverDev\.mjs/g).length, 1)
  const scripts = fs.readdirSync(new URL('../scripts', import.meta.url)).filter(name => /^(package|nightly|stable|notarize|upgrade)/.test(name))
  assert.ok(scripts.includes('package-mac.mjs') && scripts.includes('package-mac-preview.mjs'))
  for (const name of [...scripts.map(name => 'scripts/' + name), '.github/workflows/nightly-macos.yml', 'apex-driver/scripts/build-preview.sh']) {
    assert.doesNotMatch(read(name), /apexdriver-dev|APEX_DRIVER_DEV|APEX_DEV_HMR|APEX_CHANNEL['"]?\s*[:=]\s*['"]?dev\b/, name)
  }
  for (const [name, command] of Object.entries(JSON.parse(read('package.json')).scripts)) {
    if (command.includes('apexdriver-dev')) assert.equal(name, 'desktop:dev')
  }
})

test('a Rust save rebuilds exactly the backend that desktop:dev started with', () => {
  const script = JSON.parse(read('package.json')).scripts['desktop:dev']
  assert.ok(script.includes('cargo ' + backendBuild.filter(arg => arg !== '--locked').join(' ')), script)
})

test('the dev app has its own name and identity', () => {
  assert.match(infoPlist, /<key>CFBundleIdentifier<\/key><string>dev\.apexdeck\.driver\.dev<\/string>/)
  assert.match(infoPlist, /<key>CFBundleName<\/key><string>ApexDriver Dev<\/string>/)
  assert.equal(appBundle('/r'), path.join('/r', 'target/driver-dev/ApexDriver Dev.app'))
})

test('native sources rebuild their own part, ignoring generated files, tests and Vite edits', () => {
  for (const [file, name] of Object.entries({
    'apex-driver/Sources/ApexDriverApp/IslandModel.swift': 'app',
    'apex-driver/Resources/ApexDriver.entitlements': 'app',
    'computer-helper/spike/Package.swift': 'helper',
    'computer-helper/spike/Sources/SpikeCore/X.swift': 'helper',
    'computer-helper/spike/scripts/build-spike.sh': 'helper',
    'crates/apex-host/src/apex_driver/mod.rs': 'backend',
    'crates/apex-provenance/native/peer.m': 'backend',
    'crates/apex-core/Cargo.toml': 'backend', 'Cargo.lock': 'backend',
  })) assert.equal(affected(file), name, file)
  for (const file of ['src/App.tsx', 'target/driver-dev/build', 'computer-helper/spike/.build-dev/output', 'apex-driver/Tests/A.swift',
    'crates/apex-host/tests/test.rs']) assert.equal(affected(file), undefined, file)
})

test('a part is rebuilt when a source, its name or the signer changes, and not otherwise', t => {
  const repo = fs.mkdtempSync(path.join(os.tmpdir(), 'driver-digest-'))
  t.after(() => fs.rmSync(repo, { recursive: true, force: true }))
  fs.mkdirSync(path.join(repo, 'src/deep'), { recursive: true })
  fs.writeFileSync(path.join(repo, 'src/a'), 'one')
  fs.writeFileSync(path.join(repo, 'src/deep/b'), 'two')
  const first = digest(repo, ['src'], 'me')
  fs.utimesSync(path.join(repo, 'src/a'), 1, 1)
  assert.equal(digest(repo, ['src'], 'me'), first)
  assert.notEqual(digest(repo, ['src'], 'you'), first)
  fs.writeFileSync(path.join(repo, 'src/deep/b'), 'three')
  const second = digest(repo, ['src'], 'me')
  assert.notEqual(second, first)
  fs.renameSync(path.join(repo, 'src/deep/b'), path.join(repo, 'src/deep/c'))
  assert.notEqual(digest(repo, ['src'], 'me'), second)
})

async function until(condition) {
  for (let i = 0; i < 400; i++) {
    if (condition()) return
    await wait(5)
  }
  assert.fail('expected reload event never arrived')
}

test('a failed part is reported and tried again with the next save', async () => {
  const events = []
  const loop = reloader(async name => {
    events.push(name)
    if (events.length === 1) throw Error('does not compile')
  }, (name, error) => events.push(name + ': ' + error.message), 1)
  loop.change('helper')
  loop.change('helper')
  await until(() => events.length === 2)
  assert.deepEqual(events, ['helper', 'helper: does not compile'])
  loop.change('app')
  await until(() => events.length === 4)
  assert.deepEqual(events.slice(2).sort(), ['app', 'helper'])
  await loop.close()
})

test('a save during a build never puts the stale result in place', async () => {
  const placed = []
  let builds = 0
  const loop = reloader(async (name, current) => {
    const build = ++builds
    if (build === 1) loop.change(name)
    await wait(5)
    if (current()) placed.push(build)
  }, assert.fail, 1)
  loop.change('app')
  await until(() => placed.length)
  await loop.close()
  assert.deepEqual(placed, [2])
})

test('closing during a build puts nothing in place and ignores later saves', async () => {
  const gate = Promise.withResolvers()
  let current
  const loop = reloader(async (_name, valid) => { current = valid; await gate.promise }, assert.fail, 1)
  loop.change('app')
  await until(() => current)
  assert.equal(current(), true)
  const closed = loop.close()
  loop.change('helper')
  assert.equal(current(), false)
  gate.resolve()
  await closed
})

test('a backend older than the build, or without the ApexDriver endpoint, is replaced', t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'driver-stale-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const dataDir = path.join(root, 'data'), binary = hmrDaemon(root)
  fs.mkdirSync(dataDir)
  fs.mkdirSync(path.dirname(binary), { recursive: true })
  fs.writeFileSync(binary, '')
  const info = path.join(dataDir, 'daemon.json')
  assert.equal(staleBackend(root, { dataDir }), null, 'nothing has run')
  fs.writeFileSync(info, JSON.stringify({ pid: 4242 }))
  fs.utimesSync(binary, 100, 100)
  assert.deepEqual(staleBackend(root, { dataDir }), { pid: 4242 }, 'no endpoint')
  fs.writeFileSync(path.join(dataDir, 'driver.sock'), '')
  assert.equal(staleBackend(root, { dataDir }), null)
  fs.utimesSync(info, 50, 50)
  assert.deepEqual(staleBackend(root, { dataDir }), { pid: 4242 }, 'older than the build')
  for (const pid of [1, 0, -5, '4242', null]) {
    fs.writeFileSync(info, JSON.stringify({ pid }))
    fs.utimesSync(info, 50, 50)
    assert.equal(staleBackend(root, { dataDir }), null, `never stops pid ${pid}`)
  }
})

test('only a Dev-HMR backend is ever stopped', async () => {
  const says = stdout => ({ dataDir: '/data/Dev-HMR', execute: async () => ({ stdout }) })
  assert.equal(await isDevBackend(5, says('/r/target/debug/apex-daemon-dev serve --data-dir /data/Dev-HMR\n')), true)
  for (const command of ['/r/target/debug/apex-daemon serve --data-dir /data/Dev-HMR', '/r/target/debug/apex-daemon-dev serve --data-dir /data/Stable',
    '/Applications/Apex Deck.app/Contents/Resources/bin/apex-daemon serve', '/r/target/debug/apex-daemon-dev doctor --data-dir /data/Dev-HMR', '']) {
    assert.equal(await isDevBackend(5, says(command)), false, command)
  }
  assert.equal(await isDevBackend(5, { execute: async () => { throw Error('gone') } }), false)
})

test('running dev apps are found by their exact place in a checkout', async () => {
  const stdout = `  101 /r/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp
  102 /Applications/ApexDriver.app/Contents/MacOS/ApexDriverApp
 7103 /other/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp
  104 /usr/bin/ssh
`
  assert.deepEqual(await runningApps(async () => ({ stdout })), [
    [101, '/r/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp'],
    [7103, '/other/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp'],
  ])
})

test('the sidebar opens the app in this checkout, and only from the dev page', () => {
  const launcher = devLauncher({ repo: '/r', page: 'http://localhost:5173/', dataDir: '/stable', binary: '/installed' })
  assert.equal(launcher.bundle, appBundle('/r'))
  assert.equal(launcher.page, 'http://localhost:5173/')
  assert.equal(launcher.enabled, false, 'a dev window on other data has no icon')
})
