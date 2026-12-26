// Throwaway: the same launch with the Developer ID clauses taken out of the dev checks, so both ends can meet on a hosted Mac.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import * as d from '../desktop/driverDev.mjs'
import * as t from '../desktop/dev-test/profile.mjs'
import { localDaemon } from '../desktop/sidecar.mjs'
const repo = process.cwd(), bin = t.hmrDaemon(repo), dataDir = t.hmrFolder
const sleep = ms => new Promise(r => setTimeout(r, ms))
const until = async (f, ms, what) => { const e = Date.now() + ms; while (!await f()) { if (Date.now() > e) throw Error('timed out: ' + what); await sleep(200) } }
fs.mkdirSync(dataDir, { recursive: true, mode: 0o700 })
fs.writeFileSync(path.join(dataDir, 'driver-preview-enabled.json'), '{"enabled":true}', { mode: 0o600 })
const start = () => localDaemon({ bin, dataDir, development: true, log: console.log })
await start()
const words = [], stop = d.startDriverDev(repo, { log: x => { words.push(x); console.log(x) }, warn: x => { words.push(x); console.log(x) } })
await until(() => fs.existsSync(d.helperBundle()) && words.some(w => /Ready/.test(w)), 900000, 'first build')
const launch = d.devLauncher({ repo, page: 'x', dataDir, binary: bin, ask: async () => true, restart: start })
assert.equal(await launch.verify(), true)
assert.equal(await launch.prepare({}), true)
execFileSync('open', ['-g', launch.bundle])
await sleep(25000)
const logs = execFileSync('find', [dataDir, '-type', 'f', '-newer', path.join(dataDir, 'driver-preview-enabled.json')]).toString()
console.log(logs)
for (const f of logs.split('\n').filter(x => /driver/i.test(x) && !/sock$/.test(x))) console.log('---', f, '\n' + fs.readFileSync(f, 'utf8').slice(0, 6000))
console.log(execFileSync('ps', ['-axww', '-o', 'pid=,comm=']).toString().split('\n').filter(x => /ApexDriver|SpikeApp|apex-daemon/.test(x)).join('\n'))
await stop(); process.exit(0)
