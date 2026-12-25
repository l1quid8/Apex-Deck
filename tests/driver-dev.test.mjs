import test from 'node:test'
import assert from 'node:assert/strict'
import { setTimeout as wait } from 'node:timers/promises'
import { affected, allowCompanion, qualifiedOnly, reloader } from '../scripts/driver-dev.mjs'
import { hmrFolder, hmrDaemon, folder } from '../desktop/dev-test/profile.mjs'

test('only an explicit verified macOS Dev-HMR profile can start a companion', () => {
  const repo = '/checkout'
  const env = { APEX_DRIVER_HMR: '1', APEX_DECK_DATA_DIR: hmrFolder, APEX_DAEMON_BIN: hmrDaemon(repo) }
  const verified = config => config.repo === repo && !config.packaged &&
    config.dataDir === hmrFolder && config.binary === hmrDaemon(repo)
  assert.ok(allowCompanion(env, repo, 'darwin', verified))
  for (const override of [{ APEX_DRIVER_HMR: '' }, { APEX_DECK_USE_LIVE_DAEMON: '1' },
    { APEX_DECK_DATA_DIR: folder }, { APEX_DECK_DATA_DIR: '/stable' }, { APEX_DAEMON_BIN: '/installed' }]) {
    assert.equal(allowCompanion({ ...env, ...override }, repo, 'darwin', () => true), false)
  }
  assert.equal(allowCompanion(env, repo, 'win32', verified), false)
  assert.equal(allowCompanion(env, repo, 'darwin', () => false), false)
})

test('native sources rebuild their own component, ignoring generated files and Vite edits', () => {
  for (const [file, name] of Object.entries({
    'apex-driver/Sources/ApexDriverApp/IslandModel.swift': 'island',
    'computer-helper/spike/Package.swift': 'helper',
    'computer-helper/spike/Sources/SpikeCore/X.swift': 'helper',
    'computer-helper/fixtures/LiveFixture/Sources/LiveFixture/main.swift': 'fixture',
    'crates/apex-host/src/apex_driver/mod.rs': 'host',
    'crates/apex-core/Cargo.toml': 'host', 'Cargo.lock': 'host',
  })) assert.equal(affected(file), name)
  for (const path of ['src/App.tsx', 'target/driver-dev/helper', 'computer-helper/spike/.build/output',
    'crates/apex-host/tests/test.rs']) assert.equal(affected(path), undefined)
})

async function until(condition) {
  for (let i = 0; i < 200; i++) {
    if (condition()) return
    await wait(5)
  }
  assert.fail('expected reload event never arrived')
}

test('retire before compiling even on failure, retry the entire failed batch on save', async () => {
  const events = []
  const loop = reloader(async names => {
    events.push(names.join('+'))
    if (events.length === 2) throw Error('compile failure')
  }, () => events.push('launch'), e => events.push(e.message), () => events.push('stop'), 1)
  loop.change('helper')
  loop.change('helper')
  await until(() => events.includes('compile failure'))
  assert.deepEqual(events, ['stop', 'helper', 'compile failure'])
  loop.change('host')
  await until(() => events.includes('launch'))
  assert.deepEqual(events.slice(-2), ['helper+host', 'launch'])
  await loop.close()
  assert.equal(events.at(-1), 'stop')
})

test('a save during compilation never opens the stale build', async () => {
  const builds = []
  let launches = 0
  const loop = reloader(async names => {
    builds.push(names)
    if (builds.length === 1) loop.change('helper')
  }, () => { launches++ }, assert.fail, () => {}, 1)
  loop.change('host')
  await until(() => launches === 1)
  assert.deepEqual(builds, [['host'], ['helper']])
  await loop.close()
  assert.equal(launches, 1)
})

test('shutting down during signing cancels launch and ignores subsequent saves', async () => {
  const gate = Promise.withResolvers()
  let current
  const loop = reloader(async () => {}, async valid => {
    current = valid
    await gate.promise
  }, assert.fail, () => {}, 1)
  loop.change('island')
  await until(() => current)
  assert.equal(current(), true)
  const stop = loop.close()
  loop.change('helper')
  assert.equal(current(), false)
  gate.resolve()
  await stop
})

test('a live dev session can use only the model it was started for', () => {
  const terra = { model: 'gpt-6.1-terra', route: 'subscription' }
  assert.deepEqual(qualifiedOnly([terra, { model: 'other', route: 'subscription' },
    { model: 'gpt-6.1-terra', route: 'responses' }], 'gpt-6.1-terra'), [terra])
  assert.throws(() => qualifiedOnly([], 'gpt-6.1-terra'), /hasn't been tested/)
})
