import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import {
  COMPANION_SHAPES,
  COMPANION_SHAPE_IDS,
  buildMorphPlan,
  companionShapeMarkup,
  companionShapePixels,
} from '../src/liveCompanionShapes.ts';
import { COMPANION_MOVES, TRANSFORM_MOVES, buildCompanionFrames } from '../src/liveCompanionMoves.ts';
import {
  COMPANION_PHRASES,
  CompanionDirector,
  LANDING_OFFSET_RATIO,
  LONG_REST_MAX_MS,
  LONG_REST_MIN_MS,
  MAX_LATERAL,
  NORMAL_REST_MAX_MS,
  PHRASE_MEMORY,
  QUICK_REST_MAX_MS,
  TRANSFORM_MAX_MS,
  TRANSFORM_MIN_MS,
  createCompanionRng,
  planNextCompanionStep,
  seededRng,
} from '../src/liveCompanionEngine.ts';
import { companionModeFor, companionStatusFor } from '../src/liveCompanionState.ts';

const director = (seed = 12345) => new CompanionDirector(seededRng(seed));
const EPS = 0.001;

function assertRest(frame, label) {
  assert.ok(Math.abs(frame.y) < EPS, `${label}: y back to 0 (got ${frame.y})`);
  assert.ok(Math.abs(frame.x) < EPS, `${label}: x back to 0 (got ${frame.x})`);
  assert.ok(Math.abs(frame.rot % 360) < EPS, `${label}: upright rot (got ${frame.rot})`);
  assert.ok(Math.abs(frame.ry % 360) < EPS, `${label}: upright ry (got ${frame.ry})`);
  assert.ok(Math.abs(frame.sx - 1) < EPS, `${label}: scaleX 1 (got ${frame.sx})`);
  assert.ok(Math.abs(frame.sy - 1) < EPS, `${label}: scaleY 1 (got ${frame.sy})`);
}

test('shape library has all 12 balanced, centered, two-tone 18x18 pixel shapes', () => {
  assert.equal(COMPANION_SHAPES.length, 12);
  assert.equal(new Set(COMPANION_SHAPE_IDS).size, 12);
  for (const id of ['apex', 'crystal', 'spark', 'cube', 'hex', 'hourglass', 'bolt', 'orbit', 'gear', 'ghost', 'invader', 'duck']) {
    assert.ok(COMPANION_SHAPE_IDS.includes(id), `missing shape ${id}`);
  }

  for (const shape of COMPANION_SHAPES) {
    assert.equal(shape.rows.length, 18, `${shape.id}: 18 rows`);
    for (const row of shape.rows) {
      assert.equal(row.length, 18, `${shape.id}: 18 cols`);
      assert.match(row, /^[.ps]+$/, `${shape.id}: only ., p, s`);
    }
    assert.equal(shape.rows[0].replaceAll('.', ''), '', `${shape.id}: top row clear for headroom`);
    const pixels = companionShapePixels(shape.id);
    assert.ok(pixels.length >= 45, `${shape.id}: strong silhouette at 18px (${pixels.length} px)`);
    assert.ok(pixels.some((p) => p.tone === 'p') && pixels.some((p) => p.tone === 's'), `${shape.id}: uses both tones`);

    const meanX = pixels.reduce((sum, p) => sum + p.x, 0) / pixels.length;
    const meanY = pixels.reduce((sum, p) => sum + p.y, 0) / pixels.length;
    assert.ok(Math.abs(meanX - 8.5) <= 2.2, `${shape.id}: centered horizontally (${meanX.toFixed(2)})`);
    assert.ok(Math.abs(meanY - 8.5) <= 2.2, `${shape.id}: centered vertically (${meanY.toFixed(2)})`);

    const markup = companionShapeMarkup(shape.id);
    assert.match(markup, /^<svg /);
    assert.match(markup, /class="lc-p"/);
    assert.match(markup, /class="lc-s"/);
  }

  // Pixel-by-pixel morph plans always keep a dense opaque core (never empty frames).
  const plan = buildMorphPlan('apex', 'duck');
  const movers = plan.filter((p) => p.kind === 'move');
  assert.ok(movers.length >= 45, `morph keeps ${movers.length} continuously opaque pixels`);
  assert.equal(companionShapeMarkup('unknown-id').includes('data-shape="apex"'), true);
});

test('16-move physics catalogue covers 3 tiers, stays within ±2.5px lateral, and ends upright at rest', () => {
  assert.equal(COMPANION_MOVES.length, 16);
  assert.equal(new Set(COMPANION_MOVES.map((m) => m.id)).size, 16);
  const counts = { relaxed: 0, playful: 0, surprise: 0 };

  for (const move of COMPANION_MOVES) {
    counts[move.tier]++;
    assert.ok(move.duration[0] <= move.duration[1], `${move.id}: valid duration range`);
    assert.ok(move.amplitude[1] <= 6, `${move.id}: peak <= 6px`);
    assert.ok(move.lateral <= MAX_LATERAL, `${move.id}: lateral <= ±2.5px`);

    for (const dir of [1, -1]) {
      const poses = move.poses(move.amplitude[1], dir, move.lateral * dir);
      assert.ok(poses.length >= 7, `${move.id}: dense authored poses`);
      assert.equal(poses[0].offset, 0);
      assert.equal(poses.at(-1).offset, 1);
      for (let i = 1; i < poses.length; i++) {
        assert.ok(poses[i].offset > poses[i - 1].offset, `${move.id}: strictly ascending offsets`);
      }
      assertRest(poses[0], `${move.id} start`);
      assertRest(poses.at(-1), `${move.id} end`);
      for (const pose of poses) {
        assert.ok(Math.abs(pose.x) <= MAX_LATERAL + EPS, `${move.id}: x within ±2.5px`);
      }
    }
  }

  assert.equal(counts.relaxed, 7);
  assert.equal(counts.playful, 5);
  assert.equal(counts.surprise, 4);

  // lean-left always leans left and tilts CCW; lean-right always leans right and tilts CW.
  const leanLeft = COMPANION_MOVES.find((m) => m.id === 'lean-left');
  const leanRight = COMPANION_MOVES.find((m) => m.id === 'lean-right');
  for (const dir of [1, -1]) {
    const leftPoses = leanLeft.poses(3, dir, 2 * dir);
    assert.ok(leftPoses.some((p) => p.x < -1), 'lean-left moves left');
    assert.ok(leftPoses.every((p) => p.x <= EPS && p.rot <= EPS), 'lean-left never drifts right');
    const rightPoses = leanRight.poses(3, dir, 2 * dir);
    assert.ok(rightPoses.some((p) => p.x > 1), 'lean-right moves right');
    assert.ok(rightPoses.every((p) => p.x >= -EPS && p.rot >= -EPS), 'lean-right never drifts left');
  }
});

test('reference 770ms spin jump matches exact approved keyframes and mirrors CCW cleanly', () => {
  const spin = COMPANION_MOVES.find((m) => m.id === 'spin-jump');
  const poses = spin.poses(4.5, 1, 0);
  const byOffset = new Map(poses.map((p) => [p.offset, p]));

  assert.equal(byOffset.get(0.12).y, 1, '12% anticipation squash y=+1');
  assert.equal(byOffset.get(0.12).sx, 1.12);
  assert.equal(byOffset.get(0.12).sy, 0.88);
  assert.equal(byOffset.get(0.52).y, -4.5, '52% apex y=-4.5 (~400ms on 770ms)');
  assert.equal(byOffset.get(0.52).rot, 180);
  assert.equal(byOffset.get(0.89).y, 1, '89% landing contact y=+1 (~685ms on 770ms)');
  assert.equal(byOffset.get(0.89).rot, 360);
  assert.equal(byOffset.get(0.89).sx, 1.08);
  assert.equal(byOffset.get(0.89).sy, 0.92);
  assert.equal(byOffset.get(0.95).y, -0.35, '95% recovery rebound');
  assert.equal(byOffset.get(1).y, 0);
  assert.equal(byOffset.get(1).rot, 360);

  const mirror = spin.poses(4.5, -1, 0);
  assert.ok(mirror.every((p, i) => Math.abs(p.rot + poses[i].rot) < EPS), 'CCW mirrors rotation');

  // All transform-ready moves align with 12% squash, 52% peak, 89% landing.
  assert.ok(TRANSFORM_MOVES.length >= 3);
  for (const move of TRANSFORM_MOVES) {
    const tPoses = move.poses(move.amplitude[1], 1, 1.5);
    const tMap = new Map(tPoses.map((p) => [p.offset, p]));
    assert.ok(tMap.get(0.12)?.y > 0 && tMap.get(0.12)?.sy < 0.95, `${move.id}: 12% anticipation`);
    assert.ok(tMap.get(0.52)?.y <= -move.amplitude[1] + EPS, `${move.id}: 52% maximum height`);
    assert.ok(tMap.get(0.89)?.y > 0 && tMap.get(0.89)?.sy < 0.95, `${move.id}: 89% landing`);
  }
});

test('coin flip performs a true Y-axis 360° flip with consistent 3D WAAPI transform functions', () => {
  const flip = COMPANION_MOVES.find((m) => m.id === 'coin-flip');
  const cw = flip.poses(4.5, 1, 0);
  const ccw = flip.poses(4.5, -1, 0);
  const angles = cw.map((p) => p.ry);
  assert.ok(angles.includes(180), 'passes through 180°');
  assert.ok(angles.some((a) => a > 0 && a < 90), 'passes through first quadrant');
  assert.ok(angles.some((a) => a > 90 && a < 180), 'passes through second quadrant');
  assert.ok(angles.some((a) => a > 180 && a < 270), 'passes through third quadrant');
  assert.ok(angles.some((a) => a > 270 && a < 360), 'passes through fourth quadrant');
  assert.equal(angles.at(-1), 360);
  assert.ok(ccw.every((p, i) => Math.abs(p.ry + cw[i].ry) < EPS), 'coin flip mirrors direction');

  const keyframes = buildCompanionFrames(cw);
  assert.ok(keyframes.body.every((kf) => String(kf.transform).includes('translate3d(') && String(kf.transform).includes('scale(') && !String(kf.transform).includes('rotate')),
    'body keyframes carry only translation and bottom-origin squash/stretch');
  assert.ok(keyframes.spin.every((kf) => String(kf.transform).includes('perspective(120px)') && String(kf.transform).includes('rotateY(') && !String(kf.transform).includes('translate')),
    'every spin keyframe uses identical 3D transform function list on the center-origin rotor');
});

test('simultaneous companions get independent per-instance randomness', () => {
  const realNow = Date.now;
  Date.now = () => 1_777_777_777_000; // Freeze wall-clock to the exact same millisecond.
  try {
    const signatures = new Set();
    for (let i = 0; i < 20; i++) {
      const draw = new CompanionDirector(createCompanionRng());
      const firstShape = draw.nextShape();
      const firstPhrase = draw.nextPhrase();
      const firstPlay = draw.nextPlay();
      const secondPlay = draw.nextPlay();
      signatures.add(`${firstShape}|${firstPhrase}|${firstPlay.move.id}:${firstPlay.duration}|${secondPlay.move.id}:${secondPlay.duration}`);
    }
    assert.equal(signatures.size, 20, 'all 20 simultaneously mounted companions receive independent sequences');
  } finally {
    Date.now = realNow;
  }
});

test('shape bag exhausts all 12 without boundary repeats and without Apex bias', () => {
  const draw = director(7);
  let prev = null;
  const counts = Object.fromEntries(COMPANION_SHAPE_IDS.map((id) => [id, 0]));
  for (let round = 0; round < 50; round++) {
    const bag = new Set();
    for (let i = 0; i < 12; i++) {
      const shape = draw.nextShape();
      if (i === 0 && prev !== null) assert.notEqual(shape, prev, 'no repeat across bag boundary');
      bag.add(shape);
      counts[shape]++;
      prev = shape;
    }
    assert.equal(bag.size, 12, 'every bag deals all 12 shapes');
  }
  for (const id of COMPANION_SHAPE_IDS) assert.equal(counts[id], 50, `${id}: exact equal frequency`);
});

test('opening shape and phrase are randomized, and phrases avoid the last 8', () => {
  const openings = new Set();
  const initialPhrases = new Set();
  for (let seed = 1; seed <= 80; seed++) {
    const draw = director(seed);
    openings.add(draw.nextShape());
    initialPhrases.add(draw.nextPhrase());
  }
  assert.ok(openings.size >= 10, `opening shape randomized (${openings.size}/12)`);
  assert.ok(initialPhrases.size >= 12, `opening phrase randomized (${initialPhrases.size}/24)`);

  const draw = director(99);
  const recent = [];
  for (let i = 0; i < 500; i++) {
    const phrase = draw.nextPhrase();
    assert.ok(!recent.includes(phrase), `phrase "${phrase}" repeated within last ${PHRASE_MEMORY}`);
    assert.ok(COMPANION_PHRASES.includes(phrase));
    recent.push(phrase);
    if (recent.length > PHRASE_MEMORY) recent.shift();
  }
});

test('moves obey non-repetition, no consecutive surprises, <=2 same-direction turns, and 60/25/15 tier split', () => {
  for (const seed of [1, 2, 3, 4, 5]) {
    const draw = director(seed);
    let lastId = null;
    let lastTier = null;
    let turnRun = 0;
    let lastDir = null;
    for (let i = 0; i < 500; i++) {
      const play = draw.nextPlay();
      assert.notEqual(play.move.id, lastId, 'never repeat previous move');
      assert.ok(!(play.move.tier === 'surprise' && lastTier === 'surprise'), 'never chain surprises');
      if (play.move.turns) {
        if (play.dir === lastDir) turnRun++;
        else turnRun = 1;
        assert.ok(turnRun <= 2, 'at most 2 consecutive rotations in same direction');
        lastDir = play.dir;
      }
      assert.ok(Math.abs(play.lateral) <= MAX_LATERAL + EPS);
      lastId = play.move.id;
      lastTier = play.move.tier;
    }
  }

  const draw = director(31);
  const tiers = { relaxed: 0, playful: 0, surprise: 0 };
  const seen = new Set();
  for (let i = 0; i < 4000; i++) {
    const play = draw.nextPlay();
    tiers[play.move.tier]++;
    seen.add(play.move.id);
  }
  assert.equal(seen.size, 16, 'all 16 moves appear');
  assert.ok(Math.abs(tiers.relaxed / 4000 - 0.60) < 0.06, `relaxed ~60% (${tiers.relaxed})`);
  assert.ok(Math.abs(tiers.playful / 4000 - 0.25) < 0.06, `playful ~25% (${tiers.playful})`);
  assert.ok(Math.abs(tiers.surprise / 4000 - 0.15) < 0.06, `surprise ~15% (${tiers.surprise})`);

  const gentle = director(4);
  for (let i = 0; i < 300; i++) assert.equal(gentle.nextPlay(true).move.tier, 'relaxed');
});

test('rests follow 35/45/20 distribution with zero consecutive long rests', () => {
  const draw = director(8);
  let quick = 0; let normal = 0; let long = 0; let prevLong = false;
  for (let i = 0; i < 4000; i++) {
    const rest = draw.nextRest();
    if (rest <= 280) { quick++; assert.ok(rest >= 100); prevLong = false; }
    else if (rest <= 700) { normal++; assert.ok(rest >= 350); prevLong = false; }
    else { long++; assert.ok(rest >= 800 && rest <= 1300); assert.equal(prevLong, false, 'no consecutive long rests'); prevLong = true; }
  }
  assert.ok(Math.abs(quick / 4000 - 0.35) < 0.06, `quick ~35% (${quick})`);
  assert.ok(Math.abs(normal / 4000 - 0.45) < 0.06, `normal ~45% (${normal})`);
  assert.ok(Math.abs(long / 4000 - 0.20) < 0.06, `long ~20% (${long})`);
});

test('1,000 two-minute landing-deadline simulations enforce 5–8s cadence, 60/25/15 overall tier balance, and zero consecutive long rests', () => {
  let maxInterval = 0;
  let minInterval = Infinity;
  let totalLandings = 0;
  let totalMoves = 0;
  let totalRests = 0;
  let quickRests = 0;
  let normalRests = 0;
  let longRests = 0;
  let consecutiveLongRests = 0;
  let consecutiveSurprises = 0;
  const tiers = { relaxed: 0, playful: 0, surprise: 0 };
  const movesSeen = new Set();

  for (let seed = 1; seed <= 1000; seed++) {
    const draw = director(seed * 7919 + 17);
    let now = 0;
    let lastLandingAt = 0;
    let targetLandingAt = draw.nextTransformDelay();
    let immediate = true;
    let prevTier = null;
    let prevMoveId = null;
    let prevRestLong = false;
    let lastDir = null;
    let turnRun = 0;

    const shapes = [draw.nextShape()];
    const phrases = [draw.nextPhrase()];

    while (now < 120_000) {
      const plan = planNextCompanionStep(draw, now, lastLandingAt, targetLandingAt, immediate);
      if (!immediate) {
        totalRests++;
        assert.ok(plan.restMs >= 100 && plan.restMs <= LONG_REST_MAX_MS,
          `seed ${seed}: scheduled rest ${plan.restMs}ms stays inside [100, ${LONG_REST_MAX_MS}]ms`);
        assert.ok(!(plan.restMs > NORMAL_REST_MAX_MS && plan.restMs < LONG_REST_MIN_MS),
          `seed ${seed}: scheduled rest ${plan.restMs}ms avoids ambiguous 701–799ms gap`);
        const isLong = plan.restMs >= LONG_REST_MIN_MS;
        assert.equal(draw.wasLastRestLong(), isLong, `seed ${seed}: director tracks actual scheduled rest (${plan.restMs}ms)`);
        if (isLong && prevRestLong) consecutiveLongRests++;
        prevRestLong = isLong;
        if (plan.restMs <= QUICK_REST_MAX_MS) quickRests++;
        else if (plan.restMs <= NORMAL_REST_MAX_MS) normalRests++;
        else longRests++;
      } else {
        assert.equal(plan.restMs, 0);
        assert.equal(draw.wasLastRestLong(), false);
        prevRestLong = false;
      }
      immediate = false;
      now += plan.restMs;

      assert.notEqual(plan.play.move.id, prevMoveId, `seed ${seed}: never repeat previous move (${plan.play.move.id})`);
      if (plan.play.move.tier === 'surprise' && prevTier === 'surprise') {
        consecutiveSurprises++;
      }
      if (plan.play.move.turns) {
        if (plan.play.dir === lastDir) turnRun++;
        else turnRun = 1;
        assert.ok(turnRun <= 2, `seed ${seed}: at most 2 consecutive same-direction turns`);
        lastDir = plan.play.dir;
      }
      assert.ok(plan.play.duration >= plan.play.move.duration[0] && plan.play.duration <= plan.play.move.duration[1],
        `seed ${seed}: ${plan.play.move.id} duration ${plan.play.duration} inside authored bounds`);

      tiers[plan.play.move.tier]++;
      movesSeen.add(plan.play.move.id);

      if (plan.kind === 'transform') {
        assert.equal(plan.play.move.transformReady, true);
        const landAt = now + plan.landOffset;
        const interval = landAt - lastLandingAt;
        assert.ok(interval >= TRANSFORM_MIN_MS && interval <= TRANSFORM_MAX_MS,
          `seed ${seed}: landing interval ${interval}ms must stay within [${TRANSFORM_MIN_MS}, ${TRANSFORM_MAX_MS}]ms`);
        if (interval > maxInterval) maxInterval = interval;
        if (interval < minInterval) minInterval = interval;
        totalLandings++;
        lastLandingAt = landAt;
        targetLandingAt = lastLandingAt + draw.nextTransformDelay();
        shapes.push(draw.nextShape());
        phrases.push(draw.nextPhrase());
      }

      now += plan.play.duration;
      prevMoveId = plan.play.move.id;
      prevTier = plan.play.move.tier;
      totalMoves++;
    }

    if (seed <= 25) {
      assert.ok(shapes.length >= 15, `seed ${seed}: >= 15 shapes in 2 min (got ${shapes.length})`);
      assert.equal(new Set(shapes.slice(0, 12)).size, 12, `seed ${seed}: first 12 shapes exhaust the full library`);
      for (let i = 1; i < shapes.length; i++) assert.notEqual(shapes[i], shapes[i - 1], 'no consecutive duplicate shapes');
      for (let i = PHRASE_MEMORY; i < phrases.length; i++) {
        assert.ok(!phrases.slice(i - PHRASE_MEMORY, i).includes(phrases[i]), 'no phrase repeat inside last 8');
      }
    }
  }

  assert.equal(consecutiveSurprises, 0, `expected 0 consecutive surprise moves across 1,000 runs (got ${consecutiveSurprises})`);
  assert.equal(consecutiveLongRests, 0, `expected 0 consecutive long rests across 1,000 runs (got ${consecutiveLongRests})`);
  assert.equal(movesSeen.size, 16, 'all 16 moves appear across scheduled runs');
  assert.ok(totalLandings >= 15_000 && totalMoves >= 50_000, `tested ${totalLandings} landings and ${totalMoves} moves`);
  assert.ok(minInterval >= TRANSFORM_MIN_MS && maxInterval <= TRANSFORM_MAX_MS,
    `intervals stayed in [${minInterval}ms, ${maxInterval}ms]`);

  const relaxedShare = tiers.relaxed / totalMoves;
  const playfulShare = tiers.playful / totalMoves;
  const surpriseShare = tiers.surprise / totalMoves;
  assert.ok(Math.abs(relaxedShare - 0.60) <= 0.025, `overall relaxed ~60% (got ${(relaxedShare * 100).toFixed(2)}%)`);
  assert.ok(Math.abs(playfulShare - 0.25) <= 0.025, `overall playful ~25% (got ${(playfulShare * 100).toFixed(2)}%)`);
  assert.ok(Math.abs(surpriseShare - 0.15) <= 0.025, `overall surprise ~15% (got ${(surpriseShare * 100).toFixed(2)}%)`);

  const quickShare = quickRests / totalRests;
  const normalShare = normalRests / totalRests;
  const longShare = longRests / totalRests;
  assert.ok(Math.abs(quickShare - 0.35) <= 0.03, `scheduled quick rests ~35% (got ${(quickShare * 100).toFixed(2)}%)`);
  assert.ok(Math.abs(normalShare - 0.45) <= 0.03, `scheduled normal rests ~45% (got ${(normalShare * 100).toFixed(2)}%)`);
  assert.ok(Math.abs(longShare - 0.20) <= 0.03, `scheduled long rests ~20% (got ${(longShare * 100).toFixed(2)}%)`);
});

test('gentle relaxedOnly plays do not skew full-mode tier balance afterward', () => {
  const draw = director(42);
  for (let i = 0; i < 40; i++) assert.equal(draw.nextPlay(true).move.tier, 'relaxed');
  const tiers = { relaxed: 0, playful: 0, surprise: 0 };
  for (let i = 0; i < 1000; i++) tiers[draw.nextPlay(false).move.tier]++;
  assert.ok(Math.abs(tiers.relaxed / 1000 - 0.60) < 0.05, `relaxed ~60% after gentle period (${tiers.relaxed})`);
  assert.ok(Math.abs(tiers.playful / 1000 - 0.25) < 0.05, `playful ~25% after gentle period (${tiers.playful})`);
  assert.ok(Math.abs(tiers.surprise / 1000 - 0.15) < 0.05, `surprise ~15% after gentle period (${tiers.surprise})`);
});

test('state precedence and truthful labels never shadow Waiting, Quiet, Writing, or Planning', () => {
  const base = { running: true, quiet: false, asking: false, curating: false, planning: false, writing: false, toolOutsideWindow: false };
  const labels = { quiet: 'Quiet for 2m', curatingText: 'Curating context', toolText: 'Reading package.json', phaseText: 'Writing' };

  assert.equal(companionModeFor({ ...base, running: false }), null);
  assert.equal(companionModeFor({ ...base, quiet: true }), null);
  assert.equal(companionStatusFor({ ...base, quiet: true }, labels), 'Quiet for 2m');
  assert.equal(companionModeFor({ ...base, asking: true, writing: true, planning: true, toolOutsideWindow: true }), 'waiting');
  assert.equal(companionStatusFor({ ...base, asking: true, writing: true, planning: true, toolOutsideWindow: true }, labels), 'Waiting for you');
  assert.equal(companionModeFor({ ...base, curating: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, curating: true }, labels), 'Curating context');
  // Writing and Planning must keep their own truthful labels even if a toolText exists.
  assert.equal(companionModeFor({ ...base, writing: true, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, writing: true, toolOutsideWindow: true }, labels), 'Writing');
  assert.equal(companionModeFor({ ...base, planning: true, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, planning: true, toolOutsideWindow: true }, labels), 'Planning');
  assert.equal(companionModeFor({ ...base, toolOutsideWindow: true }), 'gentle');
  assert.equal(companionStatusFor({ ...base, toolOutsideWindow: true }, labels), 'Reading package.json');
  assert.equal(companionModeFor(base), 'full');
});

test('component separates bottom-origin mover from center-origin rotor, uses linear WAAPI timing, and guards document.hidden', async () => {
  const source = await readFile(new URL('../src/LiveActivityCompanion.tsx', import.meta.url), 'utf8');
  const css = await readFile(new URL('../src/styles.css', import.meta.url), 'utf8');
  assert.match(source, /className="lc-mover"[\s\S]{0,120}className="lc-rotor"[\s\S]{0,300}className="lc-layer lc-morph"/);
  assert.match(source, /easing: "linear"/);
  assert.doesNotMatch(source, /cubic-bezier/);
  assert.match(source, /offset: 0\.4/);
  assert.match(source, /offset: 0\.64/);
  assert.equal(LANDING_OFFSET_RATIO, 0.89);
  assert.match(source, /prefers-reduced-motion: reduce/);
  assert.match(source, /visibilitychange/);
  assert.match(source, /if \(!document\.hidden\) startLoop\(\)/);
  assert.match(css, /\.lc-mover\s*\{[^}]*transform-origin:\s*50% 100%/);
  assert.match(css, /\.lc-rotor\s*\{[^}]*transform-origin:\s*50% 50%/);
  // The artwork is sized in em against the phrase's text size (14px at 13px
  // wording) so it stays proportionate across platforms, zoom and phone widths.
  assert.match(css, /\.lc\s*\{[^}]*--lc-art:\s*1\.08em;[^}]*--lc-slot:\s*1\.54em;[^}]*font-size:\s*13px;/);
  assert.match(css, /\.lc-slot\s*\{[^}]*width:\s*var\(--lc-slot\);\s*height:\s*var\(--lc-slot\)/);
  assert.match(css, /\.lc-mover\s*\{[^}]*width:\s*var\(--lc-art\);\s*height:\s*var\(--lc-art\)/);
  assert.match(css, /\.lc-phrase\s*\{[^}]*font-size:\s*1em/);
});

test('live steps bias the thread batch, with no repeats or raw activity reflected', () => {
  const d = director();
  const phrases = ['Hunting pixels…', 'Tracing toolbar edges…', 'Negotiating margins…'];
  assert.equal(d.nextPhrase(phrases, 'Toolbar styles'), phrases[1]);
  const seen = [phrases[1]];
  for (let i = 1; i < 100; i++) {
    const line = d.nextPhrase(phrases, 'Toolbar styles');
    assert.ok(!seen.slice(-PHRASE_MEMORY).includes(line));
    assert.ok(phrases.includes(line) || COMPANION_PHRASES.includes(line));
    seen.push(line);
  }
  assert.deepEqual(new Set(seen.slice(0, 3)), new Set(phrases));
  const full = Array.from({length: 10}, (_, i) => 'Phrase ' + i);
  for (let i = 0; i < 100; i++) assert.ok(full.includes(d.nextPhrase(full)));
  for (const batch of [undefined, full]) {
    const live = d.nextPhrase(batch, 'Running npm test /untrusted-path');
    assert.match(live, /edge cases|tests|cracks/);
    assert.doesNotMatch(live, /untrusted/);
  }
});
