// Throwaway: the dev launch on a hosted Mac. Ad hoc signing can't pass the Developer ID checks, so refusals are the expected end.
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import * as d from '../desktop/driverDev.mjs'
import * as t from '../desktop/dev-test/profile.mjs'
import { localDaemon } from '../desktop/sidecar.mjs'
const repo = process.cwd(), bin = t.hmrDaemon(repo), dataDir = t.hmrFolder
const sleep = ms => new Promise(r => setTimeout(r, ms))
const until = async (f, ms, what) => { const e = Date.now() + ms; while (!await f()) { if (Date.now() > e) throw Error('timed out: ' + what); await sleep(200) } }
fs.mkdirSync(dataDir, { recursive: true, mode: 0o700 })
const start = () => localDaemon({ bin, dataDir, development: true, log: console.log })
await start()
const sock = path.join(dataDir, 'driver.sock')
assert.ok(fs.statSync(sock).isSocket()); console.log('driver.sock is there, mode', (fs.statSync(sock).mode & 0o777).toString(8), 'length', sock.length)
assert.equal(d.staleBackend(repo), null)
const pid = JSON.parse(fs.readFileSync(path.join(dataDir, 'daemon.json'))).pid
console.log(execFileSync('ps', ['-ww', '-o', 'command=', '-p', pid]).toString())
assert.ok(await d.isDevBackend(pid))
// an unsigned program on the endpoint gets nothing
const answer = await new Promise(r => { const s = net.createConnection(sock); let got = ''; s.on('data', x => got += x); s.on('close', () => r(got)); s.on('error', () => r('error')); s.write('{"version":1,"op":"profiles"}\n') })
console.log('unsigned program got', JSON.stringify(answer)); assert.equal(answer, '')
// builds
const words = [], stop = d.startDriverDev(repo, { log: x => { words.push(x); console.log(x) }, warn: x => { words.push(x); console.log(x) } })
const bundle = d.appBundle(repo), helper = d.helperBundle()
await until(() => fs.existsSync(helper) && words.some(w => /Ready/.test(w)), 900000, 'first build')
console.log(execFileSync('codesign', ['-dv', '--entitlements', '-', bundle], { stdio: ['ignore', 'pipe', 'inherit'] }).toString())
const launch = d.devLauncher({ repo, page: 'x', dataDir, binary: bin, ask: async () => { console.log('asked'); return true }, restart: start })
assert.equal(launch.enabled, true)
assert.equal(await launch.verify(), false, 'ad hoc is refused')
assert.equal(await launch.prepare({}), true)
execFileSync('open', ['-g', bundle])
await until(async () => (await d.runningApps()).length === 1, 20000, 'app running'); console.log(await d.runningApps())
await sleep(3000)
execFileSync('screencapture', ['-x', '/tmp/shot.png'])
const mtime = fs.statSync(path.join(bundle, 'Contents/MacOS/ApexDriverApp')).mtimeMs, first = (await d.runningApps())[0][0]
// Swift save
const f = 'apex-driver/Sources/ApexDriverApp/DriverBuild.swift'; fs.appendFileSync(f, '// touched\n'); const s0 = Date.now()
await until(async () => { const r = await d.runningApps(); return r.length === 1 && r[0][0] !== first && fs.statSync(path.join(bundle, 'Contents/MacOS/ApexDriverApp')).mtimeMs !== mtime }, 300000, 'swift reload'); console.log('swift save to new app', Date.now() - s0, 'ms')
// broken Swift save keeps the app
const second = (await d.runningApps())[0][0]; const good = fs.readFileSync(f); fs.appendFileSync(f, 'nonsense!\n')
await until(() => words.some(w => /app didn't build/.test(w)), 120000, 'failure'); assert.equal((await d.runningApps())[0][0], second)
fs.writeFileSync(f, good)
await sleep(3000)
// Rust save
const r0 = Date.now(); fs.appendFileSync('crates/apex-host/src/apex_driver/mod.rs', '// touched\n')
await until(() => words.some(w => /New backend/.test(w)), 600000, 'rust rebuild'); console.log('rust save to new backend', Date.now() - r0, 'ms')
assert.deepEqual(d.staleBackend(repo), { pid })
assert.equal(await launch.prepare({}), true)
assert.equal(d.staleBackend(repo), null)
const pid2 = JSON.parse(fs.readFileSync(path.join(dataDir, 'daemon.json'))).pid; assert.notEqual(pid2, pid); console.log('backend', pid, '->', pid2)
await stop(); console.log('closed')
// second start reuses both builds
words.length = 0; const again = d.startDriverDev(repo, { log: x => words.push(x), warn: x => words.push(x) }); await sleep(8000); console.log('second start said', words); assert.deepEqual(words, []); await again()
for (const [p] of await d.runningApps()) process.kill(p)
process.kill(pid2); console.log('ALL GOOD'); process.exit(0)
