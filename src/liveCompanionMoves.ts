/**
 * The companion's 16-move physics catalogue.
 *
 * Poses are authored explicitly and played back with linear timeline progression
 * (no global cubic-bezier easing). Every move starts and finishes upright at
 * (0, 0) with scale (1, 1) so consecutive moves never drift.
 */

export type CompanionTier = "relaxed" | "playful" | "surprise";

/** One authored keyframe pose. Lengths are px; angles are degrees. */
export interface CompanionPose {
  offset: number;
  y: number;
  x: number;
  rot: number;
  /** Y-axis rotation in degrees (used by the upright coin flip). */
  ry: number;
  sx: number;
  sy: number;
}

export interface CompanionMove {
  id: string;
  tier: CompanionTier;
  /** Inclusive duration range in ms. */
  duration: readonly [number, number];
  /** Inclusive vertical peak amplitude in px. */
  amplitude: readonly [number, number];
  /** Maximum lateral displacement magnitude in px (clamped to ±2.5px). */
  lateral: number;
  /** Whether rotation direction (CW / CCW) applies to this move. */
  turns: boolean;
  /** Whether this move aligns with the shared 12%/40%/52%/64%/89%/100% transformation timeline. */
  transformReady?: boolean;
  /** Build the ordered keyframe poses for one play. */
  poses: (amp: number, dir: 1 | -1, lat: number) => CompanionPose[];
}

const pose = (offset: number, y = 0, x = 0, rot = 0, ry = 0, sx = 1, sy = 1): CompanionPose => ({
  offset, y, x, rot, ry, sx, sy,
});

/**
 * Approved reference 770ms 360° spin jump keyframes:
 *   [offset, y px (for 4.5px peak), rotation deg, scaleX, scaleY]
 * Peak hits at 52% (~400ms on 770ms), contact at 89% (~685ms), neutral at 100%.
 */
const REFERENCE_SPIN_JUMP: readonly [number, number, number, number, number][] = [
  [0.00, 0, 0, 1, 1],
  [0.12, 1, 0, 1.12, 0.88],
  [0.22, -1.6, 27, 0.97, 1.04],
  [0.34, -3.7, 82, 1, 1],
  [0.43, -4.3, 131, 1, 1],
  [0.52, -4.5, 180, 1, 1],
  [0.61, -4.3, 229, 1, 1],
  [0.70, -3.7, 278, 1, 1],
  [0.80, -1.6, 333, 0.99, 1.01],
  [0.89, 1, 360, 1.08, 0.92],
  [0.95, -0.35, 360, 0.99, 1.02],
  [1.00, 0, 360, 1, 1],
];

/** Scale the approved reference spin-jump trajectory to any peak height and turn count. */
function referenceJumpPoses(peak: number, dir: 1 | -1, lat: number, turns: number): CompanionPose[] {
  const heightScale = peak / 4.5;
  const side = (offset: number) => (offset <= 0.12 || offset >= 0.89 ? 0 : lat * Math.sin(Math.PI * ((offset - 0.12) / 0.77)));
  return REFERENCE_SPIN_JUMP.map(([offset, refY, refRot, sx, sy]) => {
    const y = offset >= 0.22 && offset <= 0.80 ? refY * heightScale : refY;
    return pose(offset, y, side(offset), dir * refRot * turns, 0, sx, sy);
  });
}

export const COMPANION_MOVES: readonly CompanionMove[] = [
  // ---- Relaxed (60%) ----
  {
    id: "bounce", tier: "relaxed", duration: [650, 900], amplitude: [2, 3], lateral: 0, turns: false,
    poses: (amp) => [
      pose(0),
      pose(0.14, 0.55, 0, 0, 0, 1.08, 0.91),
      pose(0.32, -amp * 0.72, 0, 0, 0, 0.98, 1.03),
      pose(0.50, -amp, 0, 0, 0, 1, 1),
      pose(0.68, -amp * 0.74, 0, 0, 0, 1, 1),
      pose(0.87, 0.45, 0, 0, 0, 1.07, 0.93),
      pose(0.95, -0.2, 0, 0, 0, 0.99, 1.01),
      pose(1),
    ],
  },
  {
    id: "lean-left", tier: "relaxed", duration: [700, 950], amplitude: [2.5, 3], lateral: 2.5, turns: false,
    poses: (amp, _dir, lat) => {
      const dx = Math.abs(lat);
      return [
        pose(0),
        pose(0.14, 0.45, 0, 0, 0, 1.07, 0.92),
        pose(0.38, -amp, -dx, -7, 0, 0.98, 1.03),
        pose(0.58, -amp * 0.9, -dx, -5, 0, 1, 1),
        pose(0.86, 0.35, -dx * 0.3, -1, 0, 1.06, 0.93),
        pose(0.94, -0.15, -dx * 0.1, 0, 0, 0.99, 1.01),
        pose(1),
      ];
    },
  },
  {
    id: "lean-right", tier: "relaxed", duration: [700, 950], amplitude: [2.5, 3], lateral: 2.5, turns: false,
    poses: (amp, _dir, lat) => {
      const dx = Math.abs(lat);
      return [
        pose(0),
        pose(0.14, 0.45, 0, 0, 0, 1.07, 0.92),
        pose(0.38, -amp, dx, 7, 0, 0.98, 1.03),
        pose(0.58, -amp * 0.9, dx, 5, 0, 1, 1),
        pose(0.86, 0.35, dx * 0.3, 1, 0, 1.06, 0.93),
        pose(0.94, -0.15, dx * 0.1, 0, 0, 0.99, 1.01),
        pose(1),
      ];
    },
  },
  {
    id: "stretch", tier: "relaxed", duration: [800, 1100], amplitude: [1, 2], lateral: 0, turns: false,
    poses: (amp) => [
      pose(0),
      pose(0.18, 0.45, 0, 0, 0, 1.08, 0.91),
      pose(0.46, -amp, 0, 0, 0, 0.94, 1.09),
      pose(0.68, -amp * 0.92, 0, 0, 0, 0.96, 1.07),
      pose(0.89, 0.3, 0, 0, 0, 1.05, 0.95),
      pose(0.96, -0.12, 0, 0, 0, 0.99, 1.01),
      pose(1),
    ],
  },
  {
    id: "tilt", tier: "relaxed", duration: [650, 950], amplitude: [1, 2], lateral: 0, turns: false,
    poses: (amp, dir) => [
      pose(0),
      pose(0.16, 0.3, 0, 0, 0, 1.05, 0.94),
      pose(0.42, -amp, 0, dir * 11, 0, 0.99, 1.02),
      pose(0.64, -amp * 0.9, 0, dir * 10, 0, 1, 1),
      pose(0.84, 0.25, 0, dir * 2, 0, 1.04, 0.95),
      pose(0.94, -0.15, 0, 0, 0, 0.99, 1.01),
      pose(1),
    ],
  },
  {
    id: "float", tier: "relaxed", duration: [950, 1250], amplitude: [3, 4], lateral: 2.5, turns: false,
    poses: (amp, dir, lat) => {
      const sign = lat === 0 ? dir : Math.sign(lat);
      return [
        pose(0),
        pose(0.14, 0.55, 0, 0, 0, 1.07, 0.92),
        pose(0.36, -amp * 0.82, lat * 0.65, sign * 4, 0, 0.98, 1.03),
        pose(0.54, -amp, lat, sign * 6, 0, 1, 1),
        pose(0.72, -amp * 0.84, lat * 0.65, sign * 3, 0, 1, 1),
        pose(0.88, 0.4, lat * 0.15, 0, 0, 1.06, 0.93),
        pose(0.95, -0.2, 0, 0, 0, 0.99, 1.01),
        pose(1),
      ];
    },
  },
  {
    id: "impatient", tier: "relaxed", duration: [550, 800], amplitude: [1.8, 2.2], lateral: 0, turns: false,
    poses: (amp) => [
      pose(0),
      pose(0.10, 0.35, 0, 0, 0, 1.06, 0.93),
      pose(0.25, -amp, 0, 0, 0, 0.98, 1.03),
      pose(0.38, 0.3, 0, 0, 0, 1.06, 0.94),
      pose(0.52, -amp * 0.85, 0, 0, 0, 0.98, 1.02),
      pose(0.66, 0.25, 0, 0, 0, 1.05, 0.95),
      pose(0.80, -amp * 0.55, 0, 0, 0, 0.99, 1.01),
      pose(0.92, 0.2, 0, 0, 0, 1.04, 0.96),
      pose(1),
    ],
  },

  // ---- Playful (25%) ----
  {
    id: "double-bounce", tier: "playful", duration: [750, 1000], amplitude: [3.6, 4.2], lateral: 0, turns: false,
    poses: (amp) => [
      pose(0),
      pose(0.11, 0.75, 0, 0, 0, 1.1, 0.89),
      pose(0.30, -amp, 0, 0, 0, 0.96, 1.05),
      pose(0.46, 0.5, 0, 0, 0, 1.09, 0.9),
      pose(0.64, -amp * 0.5, 0, 0, 0, 0.98, 1.03),
      pose(0.84, 0.35, 0, 0, 0, 1.07, 0.92),
      pose(0.94, -0.2, 0, 0, 0, 0.99, 1.01),
      pose(1),
    ],
  },
  {
    id: "spring", tier: "playful", duration: [700, 950], amplitude: [3.6, 4.2], lateral: 0, turns: false,
    poses: (amp, dir) => [
      pose(0),
      pose(0.12, 0.85, 0, 0, 0, 1.15, 0.85),
      pose(0.34, -amp, 0, dir * 7, 0, 0.91, 1.11),
      pose(0.52, -amp * 0.72, 0, dir * 3, 0, 1.04, 0.96),
      pose(0.70, 0.55, 0, -dir * 2, 0, 1.1, 0.9),
      pose(0.84, -amp * 0.24, 0, 0, 0, 0.97, 1.04),
      pose(0.94, 0.2, 0, 0, 0, 1.04, 0.96),
      pose(1),
    ],
  },
  {
    id: "quarter-turn", tier: "playful", duration: [750, 1000], amplitude: [4, 5], lateral: 0, turns: true, transformReady: true,
    poses: (amp, dir) => [
      pose(0),
      pose(0.12, 0.8, 0, 0, 0, 1.11, 0.88),
      pose(0.32, -amp * 0.88, 0, dir * 56, 0, 0.97, 1.04),
      pose(0.52, -amp, 0, dir * 92, 0, 1, 1),
      pose(0.66, -amp * 0.86, 0, dir * 96, 0, 1, 1),
      pose(0.81, -amp * 0.25, 0, dir * 34, 0, 0.99, 1.01),
      pose(0.89, 0.55, 0, 0, 0, 1.08, 0.91),
      pose(0.95, -0.25, 0, 0, 0, 0.99, 1.02),
      pose(1),
    ],
  },
  {
    id: "coin-flip", tier: "playful", duration: [800, 1100], amplitude: [4, 5], lateral: 0, turns: true, transformReady: true,
    poses: (amp, dir) => [
      pose(0, 0, 0, 0, 0, 1, 1),
      pose(0.12, 0.8, 0, 0, 0, 1.11, 0.89),
      pose(0.26, -amp * 0.72, 0, 0, dir * 45, 0.98, 1.03),
      pose(0.39, -amp * 0.96, 0, 0, dir * 110, 1, 1),
      pose(0.52, -amp, 0, 0, dir * 180, 1, 1),
      pose(0.65, -amp * 0.96, 0, 0, dir * 250, 1, 1),
      pose(0.78, -amp * 0.65, 0, 0, dir * 315, 0.99, 1.01),
      pose(0.89, 0.65, 0, 0, dir * 360, 1.08, 0.92),
      pose(0.95, -0.25, 0, 0, dir * 360, 0.99, 1.02),
      pose(1, 0, 0, 0, dir * 360, 1, 1),
    ],
  },
  {
    id: "side-arc", tier: "playful", duration: [850, 1100], amplitude: [3.6, 4.2], lateral: 2.5, turns: false,
    poses: (amp, dir, lat) => {
      const sign = lat === 0 ? dir : Math.sign(lat);
      return [
        pose(0),
        pose(0.12, 0.65, 0, 0, 0, 1.1, 0.9),
        pose(0.32, -amp, lat, sign * 9, 0, 0.98, 1.03),
        pose(0.50, -amp * 0.82, lat * 0.8, sign * 5, 0, 1, 1),
        pose(0.70, -amp * 0.45, -lat * 0.85, -sign * 6, 0, 1, 1),
        pose(0.88, 0.4, -lat * 0.25, -sign * 1, 0, 1.08, 0.92),
        pose(0.95, -0.2, 0, 0, 0, 0.99, 1.01),
        pose(1),
      ];
    },
  },

  // ---- Surprise (15%) ----
  {
    id: "spin-jump", tier: "surprise", duration: [770, 1050], amplitude: [4.5, 6], lateral: 2.5, turns: true, transformReady: true,
    poses: (amp, dir, lat) => referenceJumpPoses(amp, dir, lat, 1),
  },
  {
    id: "fake-out", tier: "surprise", duration: [1000, 1300], amplitude: [5, 6], lateral: 0, turns: true,
    poses: (amp, dir) => [
      pose(0),
      pose(0.08, 0.8, 0, 0, 0, 1.13, 0.87),
      pose(0.17, -amp * 0.24, 0, 0, 0, 0.97, 1.04),
      pose(0.26, 0.9, 0, 0, 0, 1.14, 0.86),
      pose(0.38, -amp * 0.62, 0, dir * 45, 0, 0.98, 1.03),
      pose(0.52, -amp, 0, dir * 180, 0, 1, 1),
      pose(0.66, -amp * 0.92, 0, dir * 285, 0, 1, 1),
      pose(0.79, -amp * 0.4, 0, dir * 340, 0, 0.99, 1.01),
      pose(0.89, 1, 0, dir * 360, 0, 1.1, 0.9),
      pose(0.95, -0.35, 0, dir * 360, 0, 0.99, 1.02),
      pose(1, 0, 0, dir * 360, 0, 1, 1),
    ],
  },
  {
    id: "high-jump", tier: "surprise", duration: [950, 1250], amplitude: [5.5, 6], lateral: 2, turns: true, transformReady: true,
    poses: (amp, dir, lat) => {
      const side = (offset: number) => (offset <= 0.12 || offset >= 0.89 ? 0 : lat * Math.sin(Math.PI * ((offset - 0.12) / 0.77)));
      return [
        pose(0),
        pose(0.12, 1, 0, 0, 0, 1.14, 0.86),
        pose(0.24, -amp * 0.68, side(0.24), 0, 0, 0.96, 1.05),
        pose(0.36, -amp * 0.94, side(0.36), dir * 22, 0, 1, 1),
        pose(0.52, -amp, side(0.52), dir * 180, 0, 1, 1),
        pose(0.66, -amp * 0.94, side(0.66), dir * 290, 0, 1, 1),
        pose(0.79, -amp * 0.45, side(0.79), dir * 344, 0, 0.99, 1.01),
        pose(0.89, 1, 0, dir * 360, 0, 1.1, 0.9),
        pose(0.95, -0.35, 0, dir * 360, 0, 0.99, 1.02),
        pose(1, 0, 0, dir * 360, 0, 1, 1),
      ];
    },
  },
  {
    id: "double-spin", tier: "surprise", duration: [1150, 1450], amplitude: [5.5, 6], lateral: 2.5, turns: true, transformReady: true,
    poses: (amp, dir, lat) => referenceJumpPoses(amp, dir, lat, 2),
  },
];

const BY_ID = new Map(COMPANION_MOVES.map((move) => [move.id, move]));

export function companionMove(id: string): CompanionMove | undefined {
  return BY_ID.get(id);
}

export const RELAXED_MOVES: readonly CompanionMove[] = COMPANION_MOVES.filter((move) => move.tier === "relaxed");
export const TRANSFORM_MOVES: readonly CompanionMove[] = COMPANION_MOVES.filter((move) => move.transformReady === true);

export interface CompanionFrames {
  /** Translation + bottom-origin squash/stretch keyframes for `.lc-mover` (`transform-origin: 50% 100%`). */
  body: Keyframe[];
  /** Center-origin Z-rotation and Y-axis coin-flip keyframes for `.lc-rotor` (`transform-origin: 50% 50%`). */
  spin: Keyframe[];
}

/**
 * Convert authored poses into separated linear WAAPI keyframes:
 * - `body` moves and squashes/stretches `.lc-mover` around its bottom edge (`50% 100%`).
 * - `spin` rotates `.lc-rotor` around its geometric center (`50% 50%`), so a 180° peak
 *   spin stays at `-amp` instead of swinging downward around the feet.
 */
export function buildCompanionFrames(poses: readonly CompanionPose[]): CompanionFrames {
  const uses3D = poses.some((pose) => pose.ry !== 0);
  const body: Keyframe[] = [];
  const spin: Keyframe[] = [];
  for (const pose of poses) {
    body.push({
      offset: pose.offset,
      transform: `translate3d(${pose.x.toFixed(2)}px, ${pose.y.toFixed(2)}px, 0) scale(${pose.sx.toFixed(3)}, ${pose.sy.toFixed(3)})`,
    });
    const rot = `rotate(${pose.rot.toFixed(2)}deg)`;
    spin.push({
      offset: pose.offset,
      transform: uses3D ? `perspective(120px) ${rot} rotateY(${pose.ry.toFixed(2)}deg)` : rot,
    });
  }
  return { body, spin };
}
