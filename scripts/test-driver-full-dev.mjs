import assert from 'node:assert/strict'
import test from 'node:test'
import { affected, findDeveloperIDIdentity, reloader } from './driver-full-dev.mjs'

test('affected routes Swift, Helper, and Rust changes accurately', () => {
  assert.equal(affected('apex-driver/Sources/ApexDriverApp/FullDevRuntime.swift'), 'island')
  assert.equal(affected('apex-driver/Package.swift'), 'island')
  assert.equal(affected('computer-helper/spike/Sources/SpikeApp/DriverRegistry.swift'), 'helper')
  assert.equal(affected('computer-helper/spike/Package.resolved'), 'helper')
  assert.equal(affected('crates/apex-host/src/apex_driver/full_dev.rs'), 'host')
  assert.equal(affected('crates/apex-provenance/native/peer.m'), 'host')
  assert.equal(affected('Cargo.toml'), 'host')
  assert.equal(affected('README.md'), undefined)
})

test('findDeveloperIDIdentity matches only team 75N5HW62JH Developer ID', () => {
  const sample = `
  1) AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA "Apple Development: Someone (AXKRZ8KD2P)"
  2) E09617312F31FD950BACBA75567BED2B49EF20EF "Developer ID Application: Tyler Caldwell (75N5HW62JH)"
  `
  assert.deepEqual(findDeveloperIDIdentity(sample), {
    sha1: 'E09617312F31FD950BACBA75567BED2B49EF20EF',
    label: 'Developer ID Application: Tyler Caldwell (75N5HW62JH)',
  })
  assert.equal(findDeveloperIDIdentity('1) BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB "Apple Development: Other (ZZZZZZZZZZ)"'), undefined)
})

test('reloader retires before build, keeps failed components dirty, and fails closed', async () => {
  const events = []
  let failNext = true
  const loop = reloader(
    async batch => {
      events.push('build:' + batch.join(','))
      if (failNext) {
        failNext = false
        throw new Error('compile error')
      }
    },
    async () => { events.push('launch') },
    err => { events.push('error:' + err.message) },
    async () => { events.push('retire') },
    10,
  )
  loop.change('host')
  await new Promise(r => setTimeout(r, 40))
  assert.deepEqual(events, ['retire', 'build:host', 'error:compile error'])
  assert.deepEqual(loop.dirty, ['host'])

  // Saving another component retries both dirty components and launches idle once both pass.
  loop.change('island')
  await new Promise(r => setTimeout(r, 40))
  assert.deepEqual(events.slice(3), ['build:host,island', 'launch'])
  assert.deepEqual(loop.dirty, [])
  await loop.close()
  assert.equal(events.at(-1), 'retire')
})
