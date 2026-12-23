import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { EventEmitter } from 'node:events'
import test from 'node:test'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  SETUP_PRESETS,
  acquireLauncherLock,
  affected,
  buildAgentConfig,
  componentArgs,
  createTrioSupervisor,
  findDeveloperIDIdentity,
  isSocketOwnedByExpectedApp,
  isValidPid,
  launchHelperViaOpen,
  matchesAuthHandshake,
  parseLaunchdAppPids,
  parseLsofPids,
  parsePsParentAndCommand,
  prepareSocketForLaunch,
  reloader,
  terminateProcess,
  waitForAuthHandshake,
  waitForSocketReady,
} from './driver-full-dev.mjs'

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

test('reloader refuses to build or launch when shutdown fails, then recovers on retry', async () => {
  const events = []
  let failRetire = true
  const loop = reloader(
    async batch => { events.push('build:' + batch.join(',')) },
    async () => { events.push('launch') },
    err => { events.push('error:' + err.message) },
    async () => {
      events.push('retire')
      if (failRetire) throw new Error('shutdown refused')
    },
    10,
  )
  loop.change('helper')
  await new Promise(r => setTimeout(r, 40))
  assert.ok(!events.some(e => e.startsWith('build:')), 'must not build after failed shutdown')
  assert.ok(!events.includes('launch'), 'must not launch after failed shutdown')
  assert.ok(events.includes('error:shutdown refused'))
  assert.deepEqual(loop.dirty, ['helper'])

  // Once shutdown succeeds again, the next save must retry retire, build, and launch.
  failRetire = false
  loop.change('helper')
  await new Promise(r => setTimeout(r, 40))
  assert.deepEqual(events.slice(-3), ['retire', 'build:helper', 'launch'])
  assert.deepEqual(loop.dirty, [])
  await loop.close()
})

function mockChild(pid) {
  const child = new EventEmitter()
  child.pid = pid
  child.exitCode = null
  child.signalCode = null
  child.signals = []
  child.kill = sig => {
    child.signals.push(sig)
    child.signalCode = sig
    queueMicrotask(() => child.emit('exit', null, sig))
  }
  return child
}

test('createTrioSupervisor retires host and helper when island startup fails', async () => {
  const spawned = {}
  const terminated = []
  const supervisor = createTrioSupervisor({
    spawnComponent: name => {
      const pid = name === 'helper' ? 101 : name === 'host' ? 102 : 103
      spawned[name] = mockChild(pid)
      return spawned[name]
    },
    waitForSpawn: async child => {
      if (child.pid === 103) throw new Error('island failed to spawn')
    },
    terminate: async (child, label) => {
      terminated.push(label)
      child.kill('SIGTERM')
    },
    log: () => {},
  })

  await assert.rejects(() => supervisor.launch(() => true, 'testrev'), /island failed to spawn/)
  assert.deepEqual(terminated, ['Island', 'Host', 'Helper'])
  assert.equal(supervisor.active, null)
  assert.deepEqual(spawned.helper.signals, ['SIGTERM'])
  assert.deepEqual(spawned.host.signals, ['SIGTERM'])
  assert.deepEqual(spawned.island.signals, ['SIGTERM'])
})

test('createTrioSupervisor serializes shutdown with no duplicate termination signals', async () => {
  const spawned = {}
  const terminated = []
  const supervisor = createTrioSupervisor({
    spawnComponent: name => {
      const pid = name === 'helper' ? 201 : name === 'host' ? 202 : 203
      spawned[name] = mockChild(pid)
      return spawned[name]
    },
    waitForSpawn: async () => {},
    terminate: async (child, label) => {
      terminated.push(label)
      child.kill('SIGTERM')
      await new Promise(resolve => setTimeout(resolve, 10))
    },
    log: () => {},
  })

  await supervisor.launch(() => true, 'testrev')
  await Promise.all([supervisor.retire(), supervisor.retire()])
  assert.deepEqual(terminated, ['Island', 'Host', 'Helper'])
  assert.deepEqual(spawned.island.signals, ['SIGTERM'])
  assert.deepEqual(spawned.host.signals, ['SIGTERM'])
  assert.deepEqual(spawned.helper.signals, ['SIGTERM'])
  assert.equal(supervisor.active, null)
})

test('componentArgs launches Island in background mode', () => {
  assert.deepEqual(componentArgs('island'), ['--background'])
  assert.deepEqual(componentArgs('host'), [])
  assert.deepEqual(componentArgs('helper'), [])
})

test('createTrioSupervisor fails closed if host or helper exits during startup', async () => {
  const logs = []
  const terminated = []
  const supervisor = createTrioSupervisor({
    spawnComponent: name => {
      const pid = name === 'helper' ? 301 : 302
      const child = mockChild(pid)
      if (name === 'host') {
        child.exitCode = 1
      }
      return child
    },
    waitForSpawn: async () => {},
    terminate: async (child, label) => {
      terminated.push(label)
      child.kill('SIGTERM')
    },
    log: msg => logs.push(msg),
  })

  await assert.rejects(() => supervisor.launch(() => true, 'testrev'), /Host exited immediately/)
  assert.ok(!logs.some(line => line.includes('Idle launch ready')), 'must never report ready after exit')
  assert.deepEqual(terminated, ['Host', 'Helper'])
  assert.equal(supervisor.active, null)
})

test('createTrioSupervisor retires entire trio when helper exits unexpectedly after launch', async () => {
  const spawned = {}
  const terminated = []
  const logs = []
  const supervisor = createTrioSupervisor({
    spawnComponent: name => {
      const pid = name === 'helper' ? 401 : name === 'host' ? 402 : 403
      spawned[name] = mockChild(pid)
      return spawned[name]
    },
    waitForSpawn: async () => {},
    terminate: async (child, label) => {
      terminated.push(label)
      child.kill('SIGTERM')
    },
    log: msg => logs.push(msg),
  })

  await supervisor.launch(() => true, 'testrev')
  assert.ok(logs.some(line => line.includes('Idle launch ready')))

  spawned.helper.exitCode = 1
  spawned.helper.emit('exit', 1, null)
  await new Promise(resolve => setTimeout(resolve, 20))
  assert.deepEqual(terminated, ['Island', 'Host', 'Helper'])
  assert.equal(supervisor.active, null)
})

test('createTrioSupervisor still stops host and helper when island shutdown times out', async () => {
  const spawned = {}
  const terminated = []
  const supervisor = createTrioSupervisor({
    spawnComponent: name => {
      const pid = name === 'helper' ? 501 : name === 'host' ? 502 : 503
      spawned[name] = mockChild(pid)
      return spawned[name]
    },
    waitForSpawn: async () => {},
    terminate: async (child, label) => {
      terminated.push(label)
      if (label === 'Island') throw new Error('Timed out stopping Island')
      child.kill('SIGTERM')
    },
    log: () => {},
  })

  await supervisor.launch(() => true, 'testrev')
  await assert.rejects(() => supervisor.retire(), /Timed out stopping Island/)
  assert.deepEqual(terminated, ['Island', 'Host', 'Helper'])
  assert.deepEqual(spawned.host.signals, ['SIGTERM'])
  assert.deepEqual(spawned.helper.signals, ['SIGTERM'])
  assert.ok(supervisor.active, 'must remain active so reload fails closed while Island is unstopped')
})

test('waitForAuthHandshake requires explicit authenticated handshake marker with supervised PIDs', async () => {
  const child = mockChild(601)
  child.stdout = new EventEmitter()
  const marker = '[Full Dev Island] ready auth=host,helper host_pid=502 helper_pid=501'
  const okPromise = waitForAuthHandshake('Island', child, marker, () => true, 200)
  child.stdout.emit('data', Buffer.from('[Full Dev Island] starting\n'))
  child.stdout.emit('data', Buffer.from('[Full Dev Island] ready auth=host,helper host_pid=502 helper_pid=501 rev=abc1234\n'))
  assert.equal(await okPromise, true)

  const stale = mockChild(603)
  stale.stdout = new EventEmitter()
  const stalePromise = waitForAuthHandshake('Island', stale, marker, () => true, 80)
  stale.stdout.emit('data', Buffer.from('[Full Dev Island] ready auth=host,helper host_pid=502 helper_pid=999 rev=abc1234\n'))
  await assert.rejects(
    () => stalePromise,
    /Timed out waiting for Island authenticated handshake/,
  )

  const silent = mockChild(602)
  silent.stdout = new EventEmitter()
  await assert.rejects(
    () => waitForAuthHandshake('Island', silent, marker, () => true, 60),
    /Timed out waiting for Island authenticated handshake/,
  )
})

test('createTrioSupervisor passes supervised host and helper PIDs to island spawn and ready check', async () => {
  let seenAtSpawn = null
  let seenAtReady = null
  const supervisor = createTrioSupervisor({
    spawnComponent: (name, group) => {
      const pid = name === 'helper' ? 701 : name === 'host' ? 702 : 703
      if (name === 'island') {
        seenAtSpawn = { host: group?.host?.pid, helper: group?.helper?.pid }
      }
      return mockChild(pid)
    },
    waitForSpawn: async () => {},
    waitForReady: async (name, _child, _isCurrent, group) => {
      if (name === 'island') {
        seenAtReady = { host: group?.host?.pid, helper: group?.helper?.pid }
      }
      return true
    },
    terminate: async child => { child.kill('SIGTERM') },
    log: () => {},
  })

  await supervisor.launch(() => true, 'testrev')
  assert.deepEqual(seenAtSpawn, { host: 702, helper: 701 })
  assert.deepEqual(seenAtReady, { host: 702, helper: 701 })
  await supervisor.retire()
})

test('acquireLauncherLock enforces race-free mutual exclusion with lockf', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'full-dev-lock-'))
  try {
    const lockPath = join(dir, 'launcher.lock')
    const results = await Promise.allSettled(
      Array.from({ length: 8 }, () => acquireLauncherLock(lockPath)),
    )
    const winners = results.filter(r => r.status === 'fulfilled')
    const losers = results.filter(r => r.status === 'rejected')
    assert.equal(winners.length, 1, 'exactly one concurrent launcher must acquire the lock')
    assert.equal(losers.length, 7)
    for (const loser of losers) {
      assert.match(loser.reason.message, /already running/)
    }
    await winners[0].value()
    const next = await acquireLauncherLock(lockPath)
    await next()
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('isValidPid rejects missing, zero, negative, and non-integer PIDs', () => {
  assert.equal(isValidPid(1234), true)
  assert.equal(isValidPid(0), false)
  assert.equal(isValidPid(-5), false)
  assert.equal(isValidPid(12.5), false)
  assert.equal(isValidPid('1234'), false)
  assert.equal(isValidPid(undefined), false)
})

test('waitForAuthHandshake requires exact supervised PID match (rejects prefix match like 123 vs 1234)', async () => {
  const marker = '[Full Dev Island] ready auth=host,helper host_pid=12 helper_pid=123'
  assert.equal(matchesAuthHandshake(marker, marker), true)
  assert.equal(matchesAuthHandshake(`${marker} rev=abc1234`, marker), true)
  assert.equal(matchesAuthHandshake(`${marker}4`, marker), false)
  assert.equal(matchesAuthHandshake(`${marker}4 rev=abc1234`, marker), false)

  const prefixChild = mockChild(604)
  prefixChild.stdout = new EventEmitter()
  const prefixPromise = waitForAuthHandshake('Island', prefixChild, marker, () => true, 80)
  prefixChild.stdout.emit('data', Buffer.from('[Full Dev Island] ready auth=host,helper host_pid=12 helper_pid=1234 rev=abc1234\n'))
  await assert.rejects(
    () => prefixPromise,
    /Timed out waiting for Island authenticated handshake/,
  )

  const exactChild = mockChild(605)
  exactChild.stdout = new EventEmitter()
  const exactPromise = waitForAuthHandshake('Island', exactChild, marker, () => true, 200)
  exactChild.stdout.emit('data', Buffer.from('[Full Dev Island] ready auth=host,helper host_pid=12 helper_pid=123 rev=abc1234\n'))
  assert.equal(await exactPromise, true)
})

test('buildAgentConfig produces valid subscription and API configs without embedding keys', () => {
  const codex = buildAgentConfig('codex-sub')
  assert.equal(codex.id, 'codex-sub')
  assert.equal(codex.backend.kind, 'agent')
  assert.equal(codex.backend.tool, 'codex')
  assert.equal(codex.backend.model, 'gpt-5.3-codex')
  assert.equal(codex.access, 'ask')

  const full = buildAgentConfig('claude-sub', { access: 'full' })
  assert.equal(full.access, 'full')
  assert.equal(full.backend.model, 'claude-sonnet-4-5')

  const openai = buildAgentConfig('openai-api', { model: 'gpt-4.1-mini', access: 'full' })
  assert.equal(openai.backend.kind, 'open_ai_compatible')
  assert.equal(openai.backend.model, 'gpt-4.1-mini')
  assert.equal(openai.backend.api_key_env, 'OPENAI_API_KEY')
  assert.equal('api_key' in openai.backend, false)

  assert.throws(() => buildAgentConfig('codex-sub', { access: 'read_only' }), /Invalid access/)
  assert.throws(() => buildAgentConfig('codex-sub', { model: 'default' }), /concrete model/)
  assert.throws(() => buildAgentConfig('unknown-preset'), /Unknown preset/)
})

test('all SETUP_PRESETS pass the real Rust ParticipantConfig parser when Host binary is built', t => {
  const hostBin = join(process.cwd(), 'target/driver-full-dev/ApexDriver Full Dev Host.app/Contents/MacOS/apexdriver-fulldev')
  if (!existsSync(hostBin)) {
    t.skip('Full Dev Host binary not built yet')
    return
  }
  for (const preset of SETUP_PRESETS) {
    for (const access of ['ask', 'full']) {
      const cfg = buildAgentConfig(preset.id, { access })
      const res = spawnSync(hostBin, ['--validate-agent'], {
        input: JSON.stringify(cfg),
        encoding: 'utf8',
      })
      assert.equal(res.status, 0, `Rust rejected preset ${preset.id} (${access}): ${res.stderr}`)
      const parsed = JSON.parse(res.stdout)
      assert.equal(parsed.id, preset.id)
      assert.equal(parsed.access, access)
    }
  }
})

test('terminateProcess never sends SIGKILL when a process waits on pending input release', async () => {
  const child = new EventEmitter()
  child.pid = 999999
  child.exitCode = null
  child.signalCode = null
  child.signals = []
  child.kill = sig => {
    child.signals.push(sig)
    // Intentionally ignore SIGTERM to simulate a helper waiting to finish input release.
  }

  await assert.rejects(
    () => terminateProcess(child, 'Helper', { timeoutMs: 60 }),
    /refusing force-kill while input release may be pending/,
  )
  assert.deepEqual(child.signals, ['SIGTERM'])
  assert.ok(!child.signals.includes('SIGKILL'), 'must never send SIGKILL during graceful shutdown')
})

test('parseLsofPids parses, deduplicates, sorts, and rejects bad output', () => {
  assert.deepEqual(parseLsofPids('58008\n1234\n58008\n\n'), [1234, 58008])
  assert.deepEqual(parseLsofPids(''), [])
  assert.throws(() => parseLsofPids('58008\nnot-a-pid\n'), /Unexpected lsof PID/)
  assert.throws(() => parseLsofPids('0\n'), /Unexpected lsof PID/)
})

test('prepareSocketForLaunch refuses live owners and removes dead sockets', () => {
  let unlinked = []
  assert.throws(
    () => prepareSocketForLaunch('Helper', '/tmp/control.sock', {
      isSocket: () => true,
      getOwners: () => [58008],
      unlink: path => unlinked.push(path),
    }),
    /already held by live process 58008.*kill 58008/,
  )
  assert.deepEqual(unlinked, [])

  prepareSocketForLaunch('Helper', '/tmp/control.sock', {
    isSocket: () => true,
    getOwners: () => [],
    unlink: path => unlinked.push(path),
  })
  assert.deepEqual(unlinked, ['/tmp/control.sock'])

  unlinked = []
  prepareSocketForLaunch('Helper', '/tmp/control.sock', {
    isSocket: () => false,
    getOwners: () => { throw new Error('must not inspect missing socket') },
    unlink: path => unlinked.push(path),
  })
  assert.deepEqual(unlinked, [])
})

test('waitForSocketReady requires the spawned PID to own the socket', async () => {
  const child = mockChild(58712)
  await assert.rejects(
    () => waitForSocketReady('Helper', child, '/tmp/control.sock', () => true, 200, {
      isSocket: () => true,
      getOwners: () => [58008],
    }),
    /owned by unexpected PID 58008 \(expected 58712\).*kill 58008/,
  )

  let polls = 0
  const ok = await waitForSocketReady('Helper', child, '/tmp/control.sock', () => true, 500, {
    isSocket: () => true,
    getOwners: () => (++polls < 2 ? [] : [58712]),
  })
  assert.equal(ok, true)
  assert.equal(polls, 2)
})

test('parsePsParentAndCommand and isSocketOwnedByExpectedApp verify launchd parent and exact path', () => {
  const expected = '/Users/me/Library/Application Support/Apex Driver Full Dev Helper/Unified Computer Use Full Dev.app/Contents/MacOS/SpikeApp'
  assert.deepEqual(parsePsParentAndCommand(`    1 ${expected}\n`), { ppid: 1, comm: expected })
  assert.deepEqual(parsePsParentAndCommand(`86010 ${expected}`), { ppid: 86010, comm: expected })
  assert.equal(parsePsParentAndCommand(''), null)
  assert.equal(parsePsParentAndCommand('bad output'), null)

  assert.deepEqual(
    isSocketOwnedByExpectedApp(4242, expected, { getInfo: () => ({ ppid: 1, comm: expected }) }),
    { ok: true },
  )
  assert.equal(
    isSocketOwnedByExpectedApp(4242, expected, { getInfo: () => ({ ppid: 86010, comm: expected }) }).ok,
    false,
  )
  assert.equal(
    isSocketOwnedByExpectedApp(4242, expected, { getInfo: () => ({ ppid: 1, comm: '/other/SpikeApp' }) }).ok,
    false,
  )
  assert.equal(
    isSocketOwnedByExpectedApp(4242, expected, { getInfo: () => null }).ok,
    false,
  )
})

function mockOpener({ code = 0, stderr = '' } = {}) {
  const opener = new EventEmitter()
  opener.stderr = new EventEmitter()
  queueMicrotask(() => {
    if (stderr) opener.stderr.emit('data', Buffer.from(stderr))
    opener.emit('exit', code, null)
  })
  return opener
}

test('launchHelperViaOpen binds launchd-owned Helper PID and stops it cleanly', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []
  let opened = false
  let isAlive = true
  let polls = 0

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => ++polls >= 2,
    getOwners: () => [71001],
    getInfo: pid => (pid === 71001 ? { ppid: 1, comm: expected } : null),
    listPids: () => (opened ? [71001] : []),
    alive: () => isAlive,
    killPid: (pid, sig) => {
      sent.push([pid, sig])
      isAlive = false
    },
    pollMs: 5,
    exitPollMs: 10,
    timeoutMs: 300,
  })

  await new Promise((resolve, reject) => {
    handle.once('spawn', resolve)
    handle.once('error', reject)
  })
  assert.equal(handle.pid, 71001)
  await terminateProcess(handle, 'Helper', { timeoutMs: 200 })
  assert.deepEqual(sent, [[71001, 'SIGTERM']])
  assert.equal(handle.signalCode, 'SIGTERM')
})

test('launchHelperViaOpen rejects non-launchd owner, multiple owners, and failed open', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`

  const terminalOwned = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => true,
    getOwners: () => [71002],
    getInfo: () => ({ ppid: 86010, comm: expected }),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      terminalOwned.once('spawn', resolve)
      terminalOwned.once('error', reject)
    }),
    /has parent 86010 instead of launchd \(1\)/,
  )

  const multiOwned = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => true,
    getOwners: () => [71002, 71003],
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      multiOwned.once('spawn', resolve)
      multiOwned.once('error', reject)
    }),
    /multiple PIDs \(71002 71003\)/,
  )

  const failedOpen = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener({ code: 1, stderr: 'Unable to find application' }),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      failedOpen.once('spawn', resolve)
      failedOpen.once('error', reject)
    }),
    /Failed to launch Helper via LaunchServices.*Unable to find application/,
  )
})

test('launchHelperViaOpen stops a newly launched Helper if shutdown arrives before discovery finishes', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []
  let opened = false
  let isAlive = true
  let polls = 0

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => ++polls >= 3,
    getOwners: () => [71004],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => (opened ? [71004] : []),
    alive: () => isAlive,
    killPid: (pid, sig) => {
      sent.push([pid, sig])
      isAlive = false
    },
    pollMs: 10,
    exitPollMs: 10,
    timeoutMs: 300,
  })

  await terminateProcess(handle, 'Helper', { timeoutMs: 300 })
  assert.equal(handle.pid, 71004)
  assert.deepEqual(sent, [[71004, 'SIGTERM']])
})

test('parseLaunchdAppPids matches only launchd-parented processes at exact path', () => {
  const expected = '/Users/me/Library/Application Support/Apex Driver Full Dev Helper/Unified Computer Use Full Dev.app/Contents/MacOS/SpikeApp'
  const stdout = [
    `  100     1 /sbin/launchd`,
    `71010     1 ${expected}`,
    `71011 86010 ${expected}`,
    `71012     1 /other/Unified Computer Use Full Dev.app/Contents/MacOS/SpikeApp`,
    `71010     1 ${expected}`,
    `71005     1 ${expected}`,
  ].join('\n')
  assert.deepEqual(parseLaunchdAppPids(stdout, expected), [71005, 71010])
  assert.deepEqual(parseLaunchdAppPids('', expected), [])
})

test('launchHelperViaOpen stops newly launched Helper on delayed socket binding timeout', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const sent = []
  let opened = false
  let isAlive = true

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened ? [71005] : []),
    alive: () => isAlive,
    killPid: (pid, sig) => {
      sent.push([pid, sig])
      isAlive = false
    },
    pollMs: 5,
    exitPollMs: 10,
    timeoutMs: 40,
  })

  await assert.rejects(
    () => new Promise((resolve, reject) => {
      handle.once('spawn', resolve)
      handle.once('error', reject)
    }),
    /Timed out waiting for LaunchServices Helper socket.*sent SIGTERM to Helper \(pid=71005\)/,
  )
  assert.equal(handle.pid, 71005)
  assert.deepEqual(sent, [[71005, 'SIGTERM']])
  await terminateProcess(handle, 'Helper', { timeoutMs: 200 })
  assert.equal(handle.signalCode, 'SIGTERM')
})

test('launchHelperViaOpen ignores pre-existing launchd PIDs and stops only new ones on timeout', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const sent = []
  let opened = false
  let isAlive = true

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened ? [70000, 71006] : [70000]),
    alive: () => isAlive,
    killPid: (pid, sig) => {
      sent.push([pid, sig])
      isAlive = false
    },
    pollMs: 5,
    exitPollMs: 10,
    timeoutMs: 40,
  })

  await assert.rejects(
    () => new Promise((resolve, reject) => {
      handle.once('spawn', resolve)
      handle.once('error', reject)
    }),
    /sent SIGTERM to Helper \(pid=71006\)/,
  )
  assert.deepEqual(sent, [[71006, 'SIGTERM']])
  await terminateProcess(handle, 'Helper', { timeoutMs: 200 })
})

test('launchHelperViaOpen stops unbound Helper early when shutdown arrives during delayed socket binding', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const sent = []
  let opened = false
  let isAlive = true

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened ? [71007] : []),
    alive: () => isAlive,
    killPid: (pid, sig) => {
      sent.push([pid, sig])
      isAlive = false
    },
    pollMs: 5,
    exitPollMs: 10,
    timeoutMs: 5000,
  })

  const started = Date.now()
  await terminateProcess(handle, 'Helper', { timeoutMs: 300 })
  assert.ok(Date.now() - started < 1000, 'should stop promptly without waiting for full socket timeout')
  assert.equal(handle.pid, 71007)
  assert.deepEqual(sent, [[71007, 'SIGTERM']])
})

test('launchHelperViaOpen rejects instead of hanging when Helper exits before readiness', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`

  // Case 1: Helper bound the socket, then died before readiness check.
  let openedAfterBind = false
  const diedAfterBind = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      openedAfterBind = true
      return mockOpener()
    },
    isSocket: () => true,
    getOwners: () => [71008],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => (openedAfterBind ? [71008] : []),
    alive: () => false,
    pollMs: 5,
    timeoutMs: 500,
  })

  let exited = null
  diedAfterBind.once('exit', (code, signal) => { exited = { code, signal } })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      diedAfterBind.once('spawn', resolve)
      diedAfterBind.once('error', reject)
    }),
    /Helper \(pid=71008\) exited before becoming ready/,
  )
  assert.equal(diedAfterBind.pid, 71008)
  assert.deepEqual(exited, { code: 0, signal: null })

  // Case 2: Helper appeared in ps, then died before binding the socket.
  let opened = false
  let polls = 0
  const diedBeforeBind = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened ? [71009] : []),
    alive: () => ++polls < 2,
    pollMs: 5,
    timeoutMs: 5000,
  })

  const started = Date.now()
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      diedBeforeBind.once('spawn', resolve)
      diedBeforeBind.once('error', reject)
    }),
    /Helper \(pid=71009\) exited before binding/,
  )
  assert.ok(Date.now() - started < 1000, 'should fail promptly instead of waiting for full socket timeout')
  assert.equal(diedBeforeBind.pid, 71009)
  assert.equal(diedBeforeBind.exitCode, 0)
})

test('launchHelperViaOpen rejects instead of hanging when shutdown SIGTERM throws non-ESRCH', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  let opened = false
  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => true,
    getOwners: () => [71010],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => (opened ? [71010] : []),
    alive: () => true,
    killPid: () => {
      const err = new Error('operation not permitted')
      err.code = 'EPERM'
      throw err
    },
    pollMs: 5,
    timeoutMs: 500,
  })

  handle.kill('SIGTERM')
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      handle.once('spawn', resolve)
      handle.once('error', reject)
    }),
    /operation not permitted/,
  )
  assert.equal(handle.pid, 71010)
})

test('launchHelperViaOpen refuses pre-existing socket owner without terminating it', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []

  // Case 1: Pre-existing helper binds after open during normal startup.
  const startupHandle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => true,
    getOwners: () => [70010],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => [70010],
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      startupHandle.once('spawn', resolve)
      startupHandle.once('error', reject)
    }),
    /Refusing pre-existing Helper socket owner 70010.*kill 70010/,
  )
  assert.equal(startupHandle.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 2: Shutdown arrives before socket check completes; still must not kill pre-existing owner.
  const stopHandle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => true,
    getOwners: () => [70011],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => [70011],
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  stopHandle.kill('SIGTERM')
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      stopHandle.once('spawn', resolve)
      stopHandle.once('error', reject)
    }),
    /Refusing pre-existing Helper socket owner 70011.*kill 70011/,
  )
  assert.equal(stopHandle.pid, undefined)
  assert.deepEqual(sent, [])
})

test('launchHelperViaOpen fails closed when process snapshot fails before launch', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  let opened = false
  const sent = []

  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    listPids: () => null,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      handle.once('spawn', resolve)
      handle.once('error', reject)
    }),
    /Unable to inspect running Helper processes before launching/,
  )
  assert.equal(opened, false)
  assert.equal(handle.pid, undefined)
  assert.deepEqual(sent, [])
})

test('launchHelperViaOpen never terminates multiple newly discovered helpers on shutdown or timeout', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []

  // Case 1: Early shutdown while two new unbound helpers exist.
  let opened1 = false
  const stopMulti = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened1 = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened1 ? [71020, 71021] : []),
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 500,
  })
  stopMulti.kill('SIGTERM')
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      stopMulti.once('spawn', resolve)
      stopMulti.once('error', reject)
    }),
    /Shutdown requested.*multiple new Helper PIDs \(71020 71021\).*refusing to terminate them automatically.*kill 71020 71021/,
  )
  assert.equal(stopMulti.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 2: Timeout with two new unbound helpers (even without stopRequested).
  let opened2 = false
  const timeoutMulti = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened2 = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => (opened2 ? [71022, 71023] : []),
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 40,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      timeoutMulti.once('spawn', resolve)
      timeoutMulti.once('error', reject)
    }),
    /Multiple new Helper PIDs \(71022 71023\).*refusing to claim or terminate them automatically.*kill 71022 71023/,
  )
  assert.equal(timeoutMulti.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 3: Timeout reached directly while two new helpers first appear on the final check.
  let opened3 = false
  let listCalls = 0
  const finalMulti = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened3 = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => {
      listCalls++
      if (!opened3) return []
      return listCalls >= 3 ? [71024, 71025] : []
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 2,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      finalMulti.once('spawn', resolve)
      finalMulti.once('error', reject)
    }),
    /Timed out.*multiple new Helper PIDs \(71024 71025\).*refusing to terminate them automatically.*kill 71024 71025/,
  )
  assert.equal(finalMulti.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 4: Socket bound by one helper while two new helpers exist.
  let opened4 = false
  const socketMulti = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened4 = true
      return mockOpener()
    },
    isSocket: () => true,
    getOwners: () => [71026],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => (opened4 ? [71026, 71027] : []),
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      socketMulti.once('spawn', resolve)
      socketMulti.once('error', reject)
    }),
    /Refusing Helper socket owner 71026: multiple new Helper PIDs \(71026 71027\).*kill 71026 71027/,
  )
  assert.equal(socketMulti.pid, undefined)
  assert.deepEqual(sent, [])
})

test('launchHelperViaOpen refuses when tracked helper PID changes before binding or owning socket', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []
  let opened = false
  let polls = 0

  // Case 1: Tracked PID 71030 disappears and PID 71031 owns the socket.
  const handle = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened = true
      return mockOpener()
    },
    isSocket: () => ++polls >= 2,
    getOwners: () => [71031],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => {
      if (!opened) return []
      return polls === 1 ? [71030] : [71031]
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      handle.once('spawn', resolve)
      handle.once('error', reject)
    }),
    /Refusing Helper socket owner 71031: expected newly launched Helper PID 71030.*kill 71031 71030/,
  )
  assert.equal(handle.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 2: Tracked PID 71032 is replaced by 71033 before binding on early shutdown.
  let opened2 = false
  let listCalls = 0
  const changedOnStop = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => {
      opened2 = true
      return mockOpener()
    },
    isSocket: () => false,
    listPids: () => {
      if (!opened2) return []
      listCalls++
      if (listCalls === 1) return [71032]
      return [71033]
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  setTimeout(() => changedOnStop.kill('SIGTERM'), 1)
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      changedOnStop.once('spawn', resolve)
      changedOnStop.once('error', reject)
    }),
    /71032.*71033/,
  )
  assert.equal(changedOnStop.pid, undefined)
  assert.deepEqual(sent, [])
})

test('launchHelperViaOpen refuses to claim or terminate helper when latest process check is empty', async () => {
  const appPath = '/tmp/Helper/Unified Computer Use Full Dev.app'
  const expected = `${appPath}/Contents/MacOS/SpikeApp`
  const sent = []

  // Case 1: Socket owner matches launchd/path, but latest process check returns empty (even on shutdown).
  const emptySocketOwner = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => true,
    getOwners: () => [71040],
    getInfo: () => ({ ppid: 1, comm: expected }),
    listPids: () => [],
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 200,
  })
  emptySocketOwner.kill('SIGTERM')
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      emptySocketOwner.once('spawn', resolve)
      emptySocketOwner.once('error', reject)
    }),
    /Refusing Helper socket owner 71040: process check found no matching newly launched Helper PID.*kill 71040/,
  )
  assert.equal(emptySocketOwner.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 2: Helper discovered on poll 1, then disappears on early shutdown.
  let listCalls2 = 0
  const emptyOnStop = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => false,
    listPids: () => {
      listCalls2++
      if (listCalls2 === 2) {
        queueMicrotask(() => emptyOnStop.kill('SIGTERM'))
        return [71041]
      }
      return []
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 500,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      emptyOnStop.once('spawn', resolve)
      emptyOnStop.once('error', reject)
    }),
    /Shutdown requested.*71041.*no longer present in the latest process check.*refusing to claim or terminate/,
  )
  assert.equal(emptyOnStop.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 3: Helper discovered on poll 1, then process check fails (returns null) on early shutdown.
  let listCalls3 = 0
  const nullOnStop = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => false,
    listPids: () => {
      listCalls3++
      if (listCalls3 === 1) return []
      if (listCalls3 === 2) {
        queueMicrotask(() => nullOnStop.kill('SIGTERM'))
        return [71042]
      }
      return null
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 5,
    timeoutMs: 500,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      nullOnStop.once('spawn', resolve)
      nullOnStop.once('error', reject)
    }),
    /Shutdown requested.*could not inspect running Helper processes/,
  )
  assert.equal(nullOnStop.pid, undefined)
  assert.deepEqual(sent, [])

  // Case 4: Helper discovered on poll 1, then disappears by timeout.
  let listCalls4 = 0
  const emptyOnTimeout = launchHelperViaOpen(appPath, '/tmp/Helper/control.sock', {
    openCmd: () => mockOpener(),
    isSocket: () => false,
    listPids: () => {
      listCalls4++
      return listCalls4 === 2 ? [71043] : []
    },
    alive: () => true,
    killPid: (pid, sig) => sent.push([pid, sig]),
    pollMs: 10,
    timeoutMs: 30,
  })
  await assert.rejects(
    () => new Promise((resolve, reject) => {
      emptyOnTimeout.once('spawn', resolve)
      emptyOnTimeout.once('error', reject)
    }),
    /Timed out.*71043.*no longer present in the latest process check.*refusing to claim or terminate/,
  )
  assert.equal(emptyOnTimeout.pid, undefined)
  assert.deepEqual(sent, [])
})
