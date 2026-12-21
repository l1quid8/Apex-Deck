import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { telemetryLayerMode } from '../src/telemetryLayer.ts';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');

test('a legacy, null or unknown saved mode reads as Off', () => {
  assert.equal(telemetryLayerMode(null), 'off');
  assert.equal(telemetryLayerMode({}), 'off');
  assert.equal(telemetryLayerMode({ replySuggestions: 'next_steps' }), 'off');
  assert.equal(telemetryLayerMode({ telemetryLayerMode: null }), 'off');
  assert.equal(telemetryLayerMode({ telemetryLayerMode: 'ultra' }), 'off');
  assert.equal(telemetryLayerMode({ telemetryLayerMode: 'minimal' }), 'minimal');
  assert.equal(telemetryLayerMode({ telemetryLayerMode: 'full' }), 'full');
});

test('the prompt module is UTF-8 without a BOM, LF only, with intact emojis', () => {
  const bytes = fs.readFileSync(path.join(root, 'crates', 'apex-core', 'src', 'telemetry_layer.rs'));
  assert.notDeepEqual([...bytes.subarray(0, 3)], [0xef, 0xbb, 0xbf]);
  assert.equal(bytes.includes(0x0d), false, 'no CR bytes');
  const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  for (const emoji of ['🚀', '🛡️', '🗃️', '⚙️', '⏱️', '⚠️']) assert.ok(text.includes(emoji), emoji);
  const round = JSON.parse(JSON.stringify({ text })).text;
  assert.equal(Buffer.compare(Buffer.from(round, 'utf8'), bytes), 0);
});

test('every client can send the setting and the phone only shows it to a Host that has it', () => {
  const protocol = fs.readFileSync(path.join(root, 'src', 'generated', 'protocol.ts'), 'utf8');
  assert.match(protocol, /export type TelemetryLayerMode = "off" \| "minimal" \| "full";/);
  assert.match(protocol, /"telemetry_layer_v1"/);
  const setting = fs.readFileSync(path.join(root, 'src', 'TelemetryLayerSetting.tsx'), 'utf8');
  assert.ok(setting.includes('Native deck layer that simplifies replies and adds autonomous emoji status tracking without using persona character budget.'));
  assert.ok(setting.includes('{ value: "off", text: "Off" }') && setting.includes('{ value: "minimal", text: "Minimal" }') && setting.includes('{ value: "full", text: "Full" }'));
  const phone = fs.readFileSync(path.join(root, 'src', 'phone', 'PhoneApp.tsx'), 'utf8');
  assert.match(phone, /supports\("telemetry_layer_v1"\)[\s\S]{0,200}<TelemetryLayerSetting/);
  const desktop = fs.readFileSync(path.join(root, 'src', 'SettingsPage.tsx'), 'utf8');
  assert.match(desktop, /id="telemetry-layer"[\s\S]{0,80}<TelemetryLayerSetting/);
});
