// Incremental source checks only. No installed daemon, package build or provider credentials.
import { execFile } from 'node:child_process'
import { watch } from 'node:fs'
import { promisify } from 'node:util'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const flags = new Set(process.argv.slice(2))
if (process.platform !== 'darwin' || [...flags].some(f => !['--watch', '--fixture', '--full'].includes(f))) {
  console.error('macOS: npm run driver:test -- [--watch] [--fixture] [--full]')
  process.exit(2)
}
const full = flags.has('--full')
const fixture = flags.has('--fixture')
// Never inherit one-off permission to change global shortcuts or rewrite test data.
const env = { ...process.env }
delete env.APEX_TEST_GLOBAL_SHORTCUTS
delete env.APEX_WRITE_FIXTURES
delete env.APEX_DRIVER_TEST_FIXTURE
const cargo = ['cargo', 'test', '--offline', '--locked', '-p']
const helper = ['swift', 'test', '--package-path', 'computer-helper/spike', '-Xswiftc', '-DAPEXDRIVER_PREVIEW']
const suites = [
  ['Host', [...cargo, 'apex-host', '--features', 'apexdriver-preview', '--lib', 'apex_driver::'],
    /note_without_quotes_is_private_and_requires_one_approval .* ok/],
  ['Island', ['swift', 'test', '--package-path', 'apex-driver',
    ...(full ? [] : ['--filter', 'IslandControllerTests|IslandEventModelTests|RuntimeSessionTests'])],
    /typingDuringListeningDropsASpeechGoalWaitingBehindOnset.*passed/,
    /pauseDuringApprovalSendsPauseAndResumeDoesNotReplayTheAction.*passed/],
  ['Helper', [...helper, '--filter',
    'ApexDriverTests|LiveSessionTests|LiveHelperBackendTests|AXDialTests|' +
      (full ? 'SpikeCoreTests' : 'LivePolicyTests|LiveVerifierTests|LiveProposalTests|ActionCheckTests')],
    /testValueOnlyWithReplaceFieldAndRulesAreEnforced.*passed/],
]
if (full) {
  suites.push(['Dev app', ['swift', 'test', '--package-path', 'apex-driver', '--scratch-path', 'target/driver-dev/test',
    '-Xswiftc', '-DAPEXDRIVER_PREVIEW', '-Xswiftc', '-DAPEX_DRIVER_DEV', '--filter', 'DriverBuildTests'],
    /devNamesOnlyDevPeersAndData.*passed/])
  suites.push(['Dev launcher', [process.execPath, '--test', 'tests/driver-dev.test.mjs']])
  suites.push(['Release trust', ['bash', 'scripts/check-driver-release.sh'], /PASS: release builds/])
  suites.push(['Planner', [...cargo, 'apex-adapters', '--test', 'live_decision'],
    /oracle_model_qualifies_as_supervised .* ok/])
}

async function run([name, [file, ...args], ...required]) {
  const start = performance.now()
  console.log('Starting ' + name)
  let output
  try {
    const result = await promisify(execFile)(file, args, { cwd: root, env, maxBuffer: 16 * 1024 * 1024 })
    output = result.stdout + '\n' + result.stderr
    // Both Cargo and SwiftPM can exit successfully with zero matching tests.
    for (const expected of required) {
      if (!expected.test(output)) throw new Error('Missing required test result: ' + expected)
    }
    console.log(name + ' passed in ' + seconds(start))
    return true
  } catch (error) {
    output ??= [error.stdout, error.stderr].join('\n')
    console.error(name + ' failed in ' + seconds(start), error.code ?? error.message)
    console.error(output.split('\n').filter(line => /\bfailed\b|error:|panicked|✘/i.test(line)).slice(0, 30).join('\n'))
    console.error(output.trim().split('\n').slice(-25).join('\n'))
    return false
  }
}

function seconds(start) { return ((performance.now() - start) / 1000).toFixed(1) + 's' }

async function check() {
  // Keep cold builds from competing with timing-sensitive transport checks.
  const results = []
  if (full) {
    for (const suite of suites) results.push(await run(suite))
  } else {
    results.push(...await Promise.all(suites.map(run)))
  }
  // Keep the opt-in window test separate from other SwiftPM jobs and screen activity.
  if (fixture && results.every(Boolean)) {
    results.push(await run(['Note window', ['computer-helper/fixtures/LiveFixture/scripts/run.sh',
      full ? '--check' : '--check-note'], /testNoteField.*passed/, ...(full ? [/testLiveWindow.*passed/] : [])]))
  }
  return results.every(Boolean)
}

// Coalesce editor saves. An edit during compilation invalidates the in-flight
// result and schedules another pass, even if the previous build failed.
let revision = 0
let wake
if (flags.has('--watch')) {
  for (const dir of ['apex-driver', 'computer-helper/spike', 'computer-helper/fixtures/LiveFixture',
    'crates/apex-host', 'crates/apex-adapters', 'crates/apex-core']) {
    watch(root + dir, { recursive: true }, (_, path) => {
      if (path && !/^(Sources\/|Tests\/|src\/|tests\/|scripts\/|Package\.swift$|Cargo\.toml$)/.test(path)) return
      revision++
      wake?.()
    })
  }
}
do {
  const before = revision
  const start = performance.now()
  const passed = await check()
  if (before === revision) {
    console.log('ApexDriver ' + (passed ? 'PASS' : 'FAIL') + ' in ' + seconds(start))
    process.exitCode = passed ? 0 : 1
    if (!flags.has('--watch')) break
    console.log('Watching for changes. Press Ctrl-C to stop.')
    await new Promise(resolve => { wake = resolve })
    wake = undefined
  } else {
    console.log('Sources changed during checks. Retesting.')
  }
  await delay(350)
} while (true)
