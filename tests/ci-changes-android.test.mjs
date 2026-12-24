import assert from "node:assert/strict";
import test from "node:test";
import { classifyAndroidChanges } from "../scripts/ci-changes.mjs";

test("runs android build on push, manual dispatch, and relevant PR files", () => {
  assert.deepEqual(classifyAndroidChanges(null, { event: "push" }), { conflicted: false, android: true });
  assert.deepEqual(classifyAndroidChanges(null, { event: "workflow_dispatch" }), { conflicted: false, android: true });

  const relevant = [
    "android/app/build.gradle",
    "src/phone/PhoneApp.tsx",
    "crates/iroh-mobile/src/android.rs",
    "crates/apex-pairing/src/lib.rs",
    "shared/ssh-bootstrap/index.ts",
    "scripts/android-verify-apk.mjs",
    "scripts/build-iroh-mobile-android.sh",
    "scripts/build-phone.mjs",
    "scripts/ci-changes.mjs",
    "tests/android-parity.test.mjs",
    "tests/phone-pairing.test.mjs",
    "docs/android-plugins.json",
    "tsconfig.json",
    "package.json",
    "capacitor.config.json",
    ".github/workflows/android-build.yml",
  ];
  for (const file of relevant) {
    assert.equal(classifyAndroidChanges([file], { event: "pull_request" }).android, true, file);
  }
});

test("skips unrelated PR files and fails fast on merge conflicts", () => {
  assert.deepEqual(
    classifyAndroidChanges(["README.md", "docs/desktop.md", "iphone/App/App/AppDelegate.swift"], { event: "pull_request" }),
    { conflicted: false, android: false },
  );
  assert.deepEqual(
    classifyAndroidChanges(["android/app/build.gradle"], { event: "pull_request", conflicted: true }),
    { conflicted: true, android: false },
  );
});
