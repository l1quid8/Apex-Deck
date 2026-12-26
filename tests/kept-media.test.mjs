import test from 'node:test';
import assert from 'node:assert/strict';
import { keptMedia, unknownModel } from '../src/media.ts';

const media = { aspect_ratio: '16:9', quality: 'high' };
const api = (model, base_url = 'https://api.venice.ai/api/v1') => ({ kind: 'open_ai_compatible', base_url, model, api_key_env: 'VENICE_API_KEY' });
const painter = { id: 'p', display_name: 'Painter', persona: '', access: 'read', effort: null, backend: api('flux'), media };
const models = [{ id: 'flux', kind: 'image' }, { id: 'sora', kind: 'video' }, { id: 'qwen' }];

test('editing a picture agent keeps its picture settings', () => {
  assert.equal(keptMedia(painter, api('flux'), []), media, 'also when the model list did not load');
  assert.equal(keptMedia(painter, api('sora'), models), media);
});

test('a slash at the end of the address is not another provider', () => {
  assert.equal(keptMedia(painter, api('flux', 'https://api.venice.ai/api/v1/'), []), media);
  assert.equal(keptMedia({ ...painter, backend: api('flux', 'https://api.venice.ai/api/v1//') }, api('sora'), models), media);
});

test('a model the list does not name keeps them, and the form asks for the list first', () => {
  assert.equal(keptMedia(painter, api('flux-2'), []), media);
  assert.equal(keptMedia(painter, api('flux-2'), models), media);
  assert.equal(unknownModel(painter, api('flux-2'), []), true);
  assert.equal(unknownModel(painter, api('qwen'), models), false, 'already listed');
  assert.equal(unknownModel(painter, api('flux'), []), false, 'the same model');
  assert.equal(unknownModel({ ...painter, media: null }, api('flux-2'), []), false, 'nothing to keep');
  assert.equal(unknownModel(painter, api('flux-2', 'https://api.openai.com/v1'), []), false, 'another provider');
  assert.equal(unknownModel(null, api('flux-2'), []), false);
});

test('an agent that stops making pictures loses them', () => {
  assert.equal(keptMedia(painter, api('qwen'), models), undefined);
  assert.equal(keptMedia(painter, api('flux', 'https://api.openai.com/v1'), models), undefined);
  assert.equal(keptMedia(painter, { kind: 'agent', tool: 'codex', model: null }, models), undefined);
});

test('a new agent, or one with no picture settings, gets none', () => {
  assert.equal(keptMedia(null, api('flux'), models), undefined);
  assert.equal(keptMedia({ ...painter, media: null }, api('flux'), models), undefined);
});
