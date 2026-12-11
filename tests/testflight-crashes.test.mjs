import { test } from "node:test";
import assert from "node:assert/strict";
import { crashSummary } from "../scripts/testflight-crashes.mjs";

const log = `Incident Identifier: X
Version:             1.1 (7)

Exception Type:  EXC_CRASH (SIGABRT)
Exception Codes: 0x0000000000000000, 0x0000000000000000
Termination Reason: TCC 0 
This app has crashed because it attempted to access privacy-sensitive data without a usage description.

Triggered by Thread:  5

Thread 4:
0   libsystem_kernel.dylib        	0x0000000253323f44 idle + 8

Thread 5 Crashed:
0   libsystem_kernel.dylib        	0x0000000253323f44 0x253311000 + 77636
1   TCC                           	0x00000001d2f4b99c 0x1d2f41000 + 43420

Thread 6:
0   libsystem_pthread.dylib       	0x00000001d2f4b99c start_wqthread + 8
`;

test("crashSummary reads the build, exception, Apple's explanation and the crashing thread", () => {
  const s = crashSummary(log);
  assert.equal(s.version, "1.1 (7)");
  assert.equal(s.exception, "EXC_CRASH (SIGABRT)");
  assert.equal(s.termination, "TCC 0");
  assert.match(s.explanation, /privacy-sensitive data/);
  assert.deepEqual(s.frames, ["0 libsystem_kernel.dylib 0x253311000 + 77636", "1 TCC 0x1d2f41000 + 43420"]);
});

test("crashSummary copes with an empty log", () => {
  assert.deepEqual(crashSummary(""), { version: "", exception: "", termination: "", explanation: "", frames: [] });
});
