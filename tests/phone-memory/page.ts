// The page the memory test puts in the real phone app: it takes the test
// host's lines through the real plugin and says what arrived. run.mjs reads
// the "SOAK" lines from the app's console.
import { remotePlugin } from "../../src/phone/remotePlugin";

const say = (value: object) => console.log(`SOAK ${JSON.stringify(value)}`);
const { plan, stallAfter, stallSeconds, reconnect } = (globalThis as unknown as { SOAK: { plan: string; stallAfter: number; stallSeconds: number; reconnect: boolean } }).SOAK;

let lines = 0;
let outOfOrder = 0;
let ended = false;

async function run(attempt: number) {
  const plugin = remotePlugin();
  if (!plugin) return say({ error: "no plugin" });
  const handle = await plugin.connect(attempt ? "soak:1000:50:2" : plan, []);
  let next = 0;
  plugin.listen(handle, (event) => {
    if (event.type === "line") {
      if (Number.parseInt(event.line, 10) !== next) outOfOrder += 1;
      next += 1;
      lines += 1;
    } else if (event.type === "closed") {
      say({ closed: event.code, reason: event.reason, received: next, outOfOrder, attempt });
      if (event.code === 1001 && reconnect && attempt === 0) void run(1);
      else ended = true;
    }
  });
}

const began = Date.now();
if (stallSeconds) setTimeout(() => {
  say({ stalling: stallSeconds });
  const until = Date.now() + stallSeconds * 1000;
  while (Date.now() < until);
  say({ stalled: stallSeconds });
}, stallAfter * 1000);
const report = setInterval(() => {
  say({ at: Math.round((Date.now() - began) / 1000), lines, outOfOrder });
  if (ended) clearInterval(report);
}, 1000);
void run(0).catch((error) => say({ error: String(error) }));
