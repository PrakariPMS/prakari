export const UPPER_ROW: readonly string[] = [
  '1', '2', '3', '4', '5', '6', '7', '8', '9', '10', '11', '12', '13', '14', '15', '16',
];

export const LOWER_ROW: readonly string[] = [
  '32', '31', '30', '29', '28', '27', '26', '25', '24', '23', '22', '21', '20', '19', '18', '17',
];

const PRIMARY_UPPER: readonly string[] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'];
const PRIMARY_LOWER: readonly string[] = ['T', 'S', 'R', 'Q', 'P', 'O', 'N', 'M', 'L', 'K'];
const PRIMARY_SUCCESSOR_UPPER = ['4', '5', '6', '7', '8', '9', '10', '11', '12', '13'];
const PRIMARY_SUCCESSOR_LOWER = ['29', '28', '27', '26', '25', '24', '23', '22', '21', '20'];
const PRIMARY_SUCCESSOR: Record<string, string> = Object.fromEntries([
  ...PRIMARY_UPPER.map((letter, index) => [letter, PRIMARY_SUCCESSOR_UPPER[index]]),
  ...PRIMARY_LOWER.map((letter, index) => [letter, PRIMARY_SUCCESSOR_LOWER[index]]),
]);
export const PRIMARY_SCALE = 0.62;

const SCALE = 1;
const FACIAL_LIB = 116;
const OCC_LIB = 42;

export const COL_W = 54;
export const TOOTH_W = COL_W;
export const PAD_X = 42;
export const FACIAL_H = FACIAL_LIB * SCALE;
export const OCC_H = OCC_LIB * SCALE;
export const STACK_GAP = 6;
export const CAPTION_Y = 13;
export const CHIP_Y = 18;
export const CHIP_H = 22;
export const CHIP_W = 196;
export const BRACKET_STEP = 20;
export const OVER_LIFT0_BAR = 86;
export const UPPER_TAG_Y = 112;
export const UPPER_NUMBER_Y = 134;
export const UPPER_Y = 150;
export const ARCH_GAP = 22;
export const LOWER_Y = UPPER_Y + FACIAL_H + STACK_GAP + OCC_H + ARCH_GAP;
export const LOWER_NUMBER_Y = LOWER_Y + FACIAL_H + STACK_GAP + OCC_H + 18;
export const LOWER_TAG_Y = LOWER_NUMBER_Y + 16;
export const UNDER_LIFT0_BAR = LOWER_TAG_Y + 18;
export const CHART_W = PAD_X * 2 + UPPER_ROW.length * COL_W;
export const SIDE_TRIM = 22;
export const VIEW_W = CHART_W - SIDE_TRIM * 2;
export const CHART_H = UNDER_LIFT0_BAR + BRACKET_STEP + 28;
const BARE_BOTTOM_MARGIN = 12;

export type RegionPlacement = { place: 'over' | 'under' | 'chip'; lift: number };

export function chartHeight(regions: boolean | readonly RegionPlacement[]): number {
  if (typeof regions === 'boolean') {
    return regions ? CHART_H : LOWER_TAG_Y + BARE_BOTTOM_MARGIN;
  }
  const under = regions.filter((region) => region.place === 'under');
  if (under.length === 0) return LOWER_TAG_Y + BARE_BOTTOM_MARGIN;
  const maxLift = Math.max(...under.map((region) => region.lift));
  return Math.max(CHART_H, regionLabelY('under', maxLift) + 14);
}

export type Arch = 'upper' | 'lower';
export type ToothClass = 'incisor' | 'canine' | 'premolar' | 'molar';
export type SurfaceSlot = 'M' | 'O' | 'I' | 'D' | 'B' | 'F' | 'L';

export type Place = {
  arch: Arch;
  column: number;
  supernumerary: boolean;
  outward: -1 | 1;
};

export type Point = { x: number; y: number };

export type FormKey =
  | 'U_cen' | 'U_lat' | 'U_can' | 'U_pm1' | 'U_pm2' | 'U_m1' | 'U_m2' | 'U_m3'
  | 'L_cen' | 'L_lat' | 'L_can' | 'L_pm1' | 'L_pm2' | 'L_m1' | 'L_m2' | 'L_m3';

export type ToothForm = {
  key: FormKey;
  arch: 'U' | 'L';
  index: number;
  side: -1 | 1;
  name: string;
};

export type SurfaceRegions = {
  mesial: Point[];
  occlusal: Point[];
  distal: Point[];
  buccal: Point[];
  lingual: Point[];
};

export type SurfacePaint = { facial: string | null; occlusal: string | null };

export type ToothArt = {
  crown: string;
  roots: string[];
  facialGrooves: string;
  occlusal: string;
  occlusalGrooves: string;
  canals: string;
  screw: string;
  screwThreads: string;
  post: string;
  veneer: string;
  fracture: string;
  apexes: Point[];
  facialCross: string;
  rootCross: string;
  occlusalCross: string;
  gum: string;
  paint: Record<SurfaceSlot, SurfacePaint>;
  facialSpan: { top: number; bottom: number };
  occlusalSpan: { top: number; bottom: number };
};

const FORM_KEYS = ['cen', 'lat', 'can', 'pm1', 'pm2', 'm1', 'm2', 'm3'] as const;
const FORM_NAMES = [
  'central incisor',
  'lateral incisor',
  'canine',
  'first premolar',
  'second premolar',
  'first molar',
  'second molar',
  'third molar',
] as const;

const PRIMARY_KIND: Record<string, (typeof FORM_KEYS)[number]> = {
  A: 'm2', B: 'm1', C: 'can', D: 'lat', E: 'cen',
  F: 'cen', G: 'lat', H: 'can', I: 'm1', J: 'm2',
  K: 'm2', L: 'm1', M: 'can', N: 'lat', O: 'cen',
  P: 'cen', Q: 'lat', R: 'can', S: 'm1', T: 'm2',
};

type Mark = readonly [number, number] | readonly [number, number, 'c'];
type Pair = readonly [number, number];

type RootSpec = {
  id: string;
  x0: number;
  x1: number;
  ax: number;
  ay: number;
  tip: number;
  p: number;
  k?: number;
  lv?: number;
  canals?: number;
};

type OccSpec = {
  a: number;
  b: number;
  n: number;
  tau: number;
  sh: number;
  gr: readonly (readonly Pair[])[];
};

type FormSpec = {
  h: number;
  cw: number;
  crown: readonly Mark[];
  roots: readonly RootSpec[];
  occ: OccSpec;
  bg?: readonly (readonly Pair[])[];
};

const FORMS: Record<FormKey, FormSpec> = {
  U_cen: {
    h: 44, cw: 16.2,
    crown: [[-12.4, 0, 'c'], [-14.2, 0.2], [-15.7, 0.48], [-16.2, 0.68], [-15.6, 0.86], [-13.4, 0.97], [-8, 1.01], [0, 1], [8, 1], [13.2, 0.98], [15.7, 0.9], [16.2, 0.76], [15.5, 0.5], [13.6, 0.22], [12.4, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -11.8, x1: 11.8, ax: -2.5, ay: 15, tip: 1.1, p: 0.95 }],
    occ: { a: 16.2, b: 13, n: 2.3, tau: 0.14, sh: 0, gr: [[[-12, -3], [0, -5], [12, -3]], [[-8, 4], [0, 7], [8, 4]], [[-11, -2], [-9, 3]], [[11, -2], [9, 3]]] },
  },
  U_lat: {
    h: 38, cw: 12.4,
    crown: [[-9.6, 0, 'c'], [-11.2, 0.2], [-12.3, 0.5], [-12.4, 0.7], [-11.6, 0.88], [-9.5, 0.97], [-5, 1.01], [0, 1.01], [5, 1], [9.4, 0.97], [11.8, 0.88], [12.4, 0.72], [11.7, 0.5], [10.5, 0.22], [9.6, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -9.1, x1: 9.1, ax: -5.5, ay: 22, tip: 1, p: 0.95 }],
    occ: { a: 12.5, b: 11.5, n: 2.3, tau: 0.14, sh: 0, gr: [[[-9, -2.5], [0, -4], [9, -2.5]], [[-6, 3.5], [0, 6], [6, 3.5]], [[-8, -1.5], [-6.5, 3]], [[8, -1.5], [6.5, 3]]] },
  },
  U_can: {
    h: 42, cw: 14.2,
    crown: [[-11, 0, 'c'], [-13, 0.2], [-14.1, 0.46], [-14.2, 0.62], [-12.4, 0.76], [-7.5, 0.9], [1.5, 1.04, 'c'], [8.5, 0.9], [12.8, 0.77], [14.2, 0.6], [13.4, 0.4], [11.8, 0.18], [11, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -10.6, x1: 10.6, ax: -3.5, ay: 4, tip: 1.2, p: 0.8 }],
    occ: { a: 14.2, b: 15.5, n: 1.9, tau: 0.15, sh: 0, gr: [[[1, -3], [1, -12]], [[1, -3], [10, 2]], [[1, -3], [-10, 3]], [[1, -3], [1, 10]]] },
  },
  U_pm1: {
    h: 36, cw: 13.3,
    crown: [[-10.2, 0, 'c'], [-12.3, 0.2], [-13.2, 0.48], [-13.2, 0.66], [-11.8, 0.8], [-7.5, 0.92], [0.5, 1.03, 'c'], [7, 0.93], [11.2, 0.82], [13.1, 0.66], [13.2, 0.46], [12, 0.24], [10.2, 0, 'c'], [0, -0.1]],
    roots: [
      { id: 'root_p', lv: 0, x0: -4, x1: 10, ax: 6.5, ay: 26, tip: 1, p: 0.95 },
      { id: 'root_b', x0: -10, x1: 4, ax: -7, ay: 24, tip: 1, p: 0.95 },
    ],
    occ: { a: 13.3, b: 17.5, n: 2.4, tau: 0.12, sh: 0, gr: [[[-10, 0], [-3, 0.5], [3, -0.5], [10, 0]], [[0, -9], [-3, -2]], [[0, -9], [3, -2]], [[0.5, 9], [-3, 2]], [[0.5, 9], [3, 2]]] },
  },
  U_pm2: {
    h: 36, cw: 12.4,
    crown: [[-9.6, 0, 'c'], [-11.3, 0.2], [-12.3, 0.48], [-12.3, 0.66], [-11, 0.82], [-6.5, 0.95], [0, 1.02], [6.5, 0.96], [11, 0.83], [12.3, 0.66], [12.3, 0.46], [11.2, 0.24], [9.6, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -9.2, x1: 9.2, ax: -3, ay: 22, tip: 1.1, p: 0.9 }],
    occ: { a: 12.4, b: 16.5, n: 2.5, tau: 0.1, sh: 0, gr: [[[-9, 0], [0, 0.5], [9, 0]], [[0, 0.5], [-3.5, -4]], [[0, 0.5], [3.5, 4]]] },
  },
  U_m1: {
    h: 31.5, cw: 19,
    crown: [[-15.2, 0, 'c'], [-17.4, 0.28], [-18.8, 0.52], [-18.8, 0.72], [-16.8, 0.9], [-12.5, 1], [-8, 1.04], [-3.6, 0.97], [0.2, 0.8, 'c'], [4, 0.96], [9, 1.04], [14, 1], [17.5, 0.9], [19, 0.7], [18.7, 0.48], [17.4, 0.26], [15.2, 0, 'c'], [0, -0.07]],
    bg: [[[0.2, 0.8], [0.6, 0.55], [0, 0.28]]],
    roots: [
      { id: 'root_p', lv: 0, x0: -8, x1: 8, ax: 1, ay: 29, tip: 1.2, p: 0.9, k: 1.5 },
      { id: 'root_mb', x0: -4, x1: 14.9, ax: 9.5, ay: 35, tip: 1, p: 0.95, canals: 2 },
      { id: 'root_db', x0: -14.9, x1: 4, ax: -12, ay: 38, tip: 1, p: 0.95 },
    ],
    occ: { a: 19, b: 20, n: 2.9, tau: 0, sh: 0.12, gr: [[[11, -4], [5, -3], [0, -2], [-5, 0]], [[1, -3], [0, -11], [0, -19]], [[-5, 0], [-9, 3], [-14, 3]], [[-5, 0], [-5, 8], [-4, 19]], [[11, -4], [14, -8]]] },
  },
  U_m2: {
    h: 29.4, cw: 17,
    crown: [[-13.5, 0, 'c'], [-15.6, 0.28], [-16.8, 0.52], [-16.8, 0.72], [-15, 0.9], [-11, 1], [-7, 1.03], [-3, 0.96], [1, 0.8, 'c'], [4.5, 0.96], [8.5, 1.03], [13, 1], [15.8, 0.9], [17, 0.7], [16.8, 0.48], [15.6, 0.26], [13.5, 0, 'c'], [0, -0.07]],
    bg: [[[1, 0.8], [1.3, 0.55], [0.5, 0.28]]],
    roots: [
      { id: 'root_p', lv: 0, x0: -7, x1: 7, ax: 0, ay: 36, tip: 1.2, p: 0.9, k: 1.5 },
      { id: 'root_mb', x0: -3.5, x1: 13.8, ax: 7, ay: 41, tip: 1, p: 0.95 },
      { id: 'root_db', x0: -13.8, x1: 3.5, ax: -7.5, ay: 42, tip: 1, p: 0.95 },
    ],
    occ: { a: 17, b: 19.5, n: 2.8, tau: 0, sh: 0.1, gr: [[[9, -2], [2, -1], [-4, 0]], [[0, -2], [0, -9], [0, -19]], [[-4, 0], [-3, 8], [-2, 18]], [[9, -2], [12, -6]]] },
  },
  U_m3: {
    h: 27, cw: 16,
    crown: [[-12.8, 0, 'c'], [-14.8, 0.3], [-15.9, 0.55], [-15.8, 0.75], [-13.6, 0.92], [-9, 1], [-4, 0.98], [0, 0.88], [4, 0.98], [9, 1.02], [13.4, 0.96], [15.6, 0.78], [16, 0.56], [14.7, 0.3], [12.8, 0, 'c'], [0, -0.07]],
    roots: [{ id: 'root', x0: -12.4, x1: 12.4, ax: -3, ay: 45, tip: 2.4, p: 0.75, canals: 3 }],
    occ: { a: 16, b: 17.5, n: 2.5, tau: 0.05, sh: 0.08, gr: [[[0, 0], [0, -15]], [[0, 0], [-10, 4]], [[0, 0], [9, 3]], [[0, 0], [1, 14]]] },
  },
  L_cen: {
    h: 38, cw: 9.5,
    crown: [[-6.6, 0, 'c'], [-8, 0.25], [-9.3, 0.55], [-9.5, 0.75], [-8.8, 0.93], [-6, 1], [0, 1.01], [6, 1], [8.8, 0.93], [9.5, 0.75], [9.3, 0.55], [8, 0.25], [6.6, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -6.2, x1: 6.2, ax: -1, ay: 27, tip: 1, p: 0.9 }],
    occ: { a: 9.5, b: 11.5, n: 2.3, tau: 0.1, sh: 0, gr: [[[-6, -1.5], [0, -2.5], [6, -1.5]], [[-4, 4], [0, 6], [4, 4]]] },
  },
  L_lat: {
    h: 40, cw: 10.5,
    crown: [[-7.6, 0, 'c'], [-9, 0.25], [-10.2, 0.55], [-10.4, 0.72], [-9.8, 0.88], [-6.5, 0.97], [0, 1.01], [6, 1.01], [9.5, 0.99], [10.5, 0.85], [10.2, 0.6], [8.8, 0.3], [7.6, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -7.2, x1: 7.2, ax: -2.5, ay: 20, tip: 1, p: 0.9 }],
    occ: { a: 10.5, b: 12, n: 2.3, tau: 0.1, sh: 0, gr: [[[-7, -1.5], [0, -2.5], [7, -1.5]], [[-5, 4], [0, 6.5], [5, 4]]] },
  },
  L_can: {
    h: 46, cw: 13.3,
    crown: [[-10.5, 0, 'c'], [-12.1, 0.2], [-13.2, 0.5], [-13.2, 0.68], [-10.8, 0.82], [-5, 0.93], [1, 1.03, 'c'], [7, 0.93], [11.5, 0.8], [13.3, 0.62], [12.8, 0.4], [11.4, 0.18], [10.5, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -10.1, x1: 10.1, ax: -3, ay: 5, tip: 1.2, p: 0.8 }],
    occ: { a: 13.3, b: 14.5, n: 1.9, tau: 0.12, sh: 0, gr: [[[0, -1], [0, -11]], [[0, -1], [9, 2]], [[0, -1], [-9, 2]], [[0, -1], [0, 9]]] },
  },
  L_pm1: {
    h: 36, cw: 13.3,
    crown: [[-9.5, 0, 'c'], [-11.6, 0.2], [-13, 0.5], [-13.2, 0.68], [-11.4, 0.82], [-6.5, 0.94], [0, 1.03, 'c'], [6.5, 0.94], [11.4, 0.82], [13.2, 0.66], [12.9, 0.46], [11.4, 0.22], [9.5, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -9, x1: 9, ax: -1.5, ay: 23, tip: 1.1, p: 0.85 }],
    occ: { a: 13.3, b: 14, n: 2.3, tau: 0.08, sh: 0, gr: [[[-10, 2], [-3, 1], [4, 1.5], [10, 3]], [[0, -4], [1, 7]]] },
  },
  L_pm2: {
    h: 34, cw: 13.3,
    crown: [[-10.2, 0, 'c'], [-12.2, 0.2], [-13.2, 0.5], [-13.2, 0.68], [-11.4, 0.84], [-6.5, 0.96], [0, 1.02], [6.5, 0.96], [11.4, 0.84], [13.2, 0.68], [13.2, 0.48], [12, 0.24], [10.2, 0, 'c'], [0, -0.1]],
    roots: [{ id: 'root', x0: -9.7, x1: 9.7, ax: -2, ay: 23, tip: 1.1, p: 0.85 }],
    occ: { a: 13.3, b: 15, n: 2.5, tau: 0.06, sh: 0, gr: [[[0.5, 1], [9, 0]], [[0.5, 1], [-9, 0]], [[0.5, 1], [0, 10]]] },
  },
  L_m1: {
    h: 31.5, cw: 20.9,
    crown: [[-17, 0, 'c'], [-19.5, 0.3], [-20.8, 0.55], [-20.4, 0.76], [-18, 0.92], [-14, 1], [-10, 0.97], [-7.5, 0.8, 'c'], [-4, 0.96], [0, 1.03], [4, 1], [7.5, 0.78, 'c'], [11, 0.98], [16, 1.02], [19.5, 0.92], [20.9, 0.72], [20.4, 0.5], [19, 0.28], [17, 0, 'c'], [0, -0.07]],
    bg: [[[-7.5, 0.8], [-7, 0.55], [-7, 0.3]], [[7.5, 0.78], [7.5, 0.52], [7.5, 0.3]]],
    roots: [
      { id: 'root_m', x0: -3.5, x1: 16.7, ax: 10, ay: 28, tip: 1.1, p: 0.95, canals: 2 },
      { id: 'root_d', x0: -16.7, x1: 3.5, ax: -11, ay: 30, tip: 1, p: 0.95 },
    ],
    occ: { a: 20.8, b: 19.8, n: 3, tau: 0, sh: -0.05, gr: [[[12, 0], [4, 1], [-4, 1], [-12, -1]], [[6, 0.5], [6, -8], [6, -19]], [[-7, 0], [-7, -8], [-7, -19]], [[-1, 1], [-1, 10], [-1, 19]]] },
  },
  L_m2: {
    h: 29.4, cw: 19,
    crown: [[-15.2, 0, 'c'], [-17.4, 0.28], [-18.8, 0.52], [-18.8, 0.72], [-16.8, 0.9], [-12, 1], [-7, 1.03], [-2.5, 0.96], [0.5, 0.8, 'c'], [4, 0.96], [8.5, 1.03], [13.5, 1], [17, 0.9], [19, 0.7], [18.7, 0.48], [17.4, 0.26], [15.2, 0, 'c'], [0, -0.07]],
    bg: [[[0.5, 0.8], [0.9, 0.55], [0.3, 0.3]]],
    roots: [
      { id: 'root_m', x0: -3.5, x1: 14.8, ax: 8, ay: 34, tip: 1.1, p: 0.95 },
      { id: 'root_d', x0: -14.8, x1: 3.5, ax: -9.5, ay: 36, tip: 1, p: 0.95 },
    ],
    occ: { a: 19, b: 19, n: 3, tau: 0, sh: 0, gr: [[[-13, 0], [0, 0], [13, 0]], [[0, -18], [0, 0], [0, 18]]] },
  },
  L_m3: {
    h: 29, cw: 18.5,
    crown: [[-14.5, 0, 'c'], [-16.8, 0.3], [-18.3, 0.55], [-18.2, 0.75], [-15.6, 0.92], [-10.5, 1], [-5, 0.98], [0.5, 0.86], [5, 0.99], [10, 1.02], [15.2, 0.96], [18, 0.78], [18.5, 0.56], [17, 0.3], [14.5, 0, 'c'], [0, -0.07]],
    roots: [{ id: 'root', x0: -14, x1: 14, ax: -4, ay: 44, tip: 2.2, p: 0.75, canals: 2 }],
    occ: { a: 19, b: 18, n: 2.6, tau: 0, sh: 0.05, gr: [[[-12, 1], [0, 0], [12, 1]], [[0, -14], [0, 0], [1, 14]]] },
  },
};

type Knot = { x: number; y: number; corner: boolean };
type Seg = [Point, Point, Point, Point];

type OccGeom = {
  out: Point[];
  reg: Record<'M' | 'C' | 'D' | 'B' | 'L', Point[]>;
  grooves: Point[][];
};

const TAU = Math.PI * 2;
const crownCache = new Map<FormKey, { segs: Seg[]; points: Point[] }>();
const occCache = new Map<FormKey, OccGeom>();
const rootCache = new Map<string, Point[]>();

export function isPrimaryDesignation(tooth: string): boolean {
  return /^[A-T]$/.test(tooth) || /^[A-T]S$/.test(tooth);
}

export function permanentNumber(tooth: string): number | null {
  const value = Number(tooth);
  if (!Number.isInteger(value)) return null;
  if (value >= 1 && value <= 32) return value;
  if (value >= 51 && value <= 82) return value - 50;
  return null;
}

function columnOf(base: string): { arch: Arch; column: number } | null {
  const numbered = PRIMARY_SUCCESSOR[base] ?? base;
  const upper = UPPER_ROW.indexOf(numbered);
  if (upper >= 0) return { arch: 'upper', column: upper };
  const lower = LOWER_ROW.indexOf(numbered);
  if (lower >= 0) return { arch: 'lower', column: lower };
  return null;
}

function baseOf(tooth: string, parent: string | null): string | null {
  if (parent) return parent;
  const permanent = permanentNumber(tooth);
  if (permanent !== null && permanent <= 32 && Number(tooth) <= 32) return String(permanent);
  const letter = tooth.match(/^([A-T])S?$/);
  if (letter) return letter[1];
  return null;
}

export function placeOf(tooth: string, parent: string | null): Place | null {
  const base = baseOf(tooth, parent);
  if (!base) return null;
  const placed = columnOf(base);
  if (!placed) return null;
  const supernumerary = parent !== null || (permanentNumber(tooth) ?? 0) > 32 || /^[A-T]S$/.test(tooth);
  return {
    arch: placed.arch,
    column: placed.column,
    supernumerary,
    outward: placed.column < 8 ? -1 : 1,
  };
}

export function columnX(column: number): number {
  return PAD_X + column * COL_W;
}

export function toothClassOf(tooth: string, parent: string | null): ToothClass {
  const base = baseOf(tooth, parent) ?? tooth;
  const number = permanentNumber(base);
  if (number !== null) {
    if ([1, 2, 3, 14, 15, 16, 17, 18, 19, 30, 31, 32].includes(number)) return 'molar';
    if ([4, 5, 12, 13, 20, 21, 28, 29].includes(number)) return 'premolar';
    if ([6, 11, 22, 27].includes(number)) return 'canine';
    return 'incisor';
  }
  if ('ABHIJLMQRST'.includes(base)) return 'molar';
  if ('CDGHKN'.includes(base)) return 'canine';
  return 'incisor';
}

export function anterior(tooth: string, parent: string | null): boolean {
  const base = baseOf(tooth, parent) ?? tooth;
  const number = permanentNumber(base);
  if (number !== null) return [6, 7, 8, 9, 10, 11, 22, 23, 24, 25, 26, 27].includes(number);
  return 'CDEFGHKLMNOPQR'.includes(base);
}

export function formOf(id: number): ToothForm {
  const up = id <= 16;
  const index = up ? (id <= 8 ? 8 - id : id - 9) : id <= 24 ? 24 - id : id - 25;
  const side: -1 | 1 = up ? (id <= 8 ? -1 : 1) : id <= 24 ? 1 : -1;
  const arch: 'U' | 'L' = up ? 'U' : 'L';
  const key = `${arch}_${FORM_KEYS[index]}` as FormKey;
  return { key, arch, index, side, name: `${up ? 'Maxillary' : 'Mandibular'} ${FORM_NAMES[index]}` };
}

export function formForTooth(tooth: string, parent: string | null): ToothForm | null {
  const fromParent = parent === null ? null : permanentNumber(parent);
  if (fromParent !== null && fromParent <= 32) return formOf(fromParent);
  const own = permanentNumber(tooth);
  if (own !== null && own <= 32) return formOf(own);
  const letter = baseOf(tooth, parent);
  const kind = letter === null ? undefined : PRIMARY_KIND[letter];
  if (!kind) return null;
  const placed = placeOf(tooth, parent);
  if (!placed) return null;
  const arch: 'U' | 'L' = placed.arch === 'upper' ? 'U' : 'L';
  const index = FORM_KEYS.indexOf(kind);
  const side: -1 | 1 = placed.column < 8 ? -1 : 1;
  const key = `${arch}_${FORM_KEYS[index]}` as FormKey;
  return { key, arch, index, side, name: `${arch === 'U' ? 'Maxillary' : 'Mandibular'} ${FORM_NAMES[index]}` };
}

export function rootCount(form: ToothForm): number {
  const roots = FORMS[form.key].roots;
  const only = roots[0];
  if (roots.length === 1 && only?.canals) return only.canals;
  return roots.length;
}

export function rootCountOf(tooth: string, parent: string | null, arch: Arch): number {
  const form = formForTooth(tooth, parent);
  if (!form) return arch === 'upper' ? 2 : 1;
  return rootCount(form);
}

export function surfaceRegions(id: number): SurfaceRegions {
  const geom = occGeom(formOf(id).key);
  return {
    mesial: geom.reg.M,
    occlusal: geom.reg.C,
    distal: geom.reg.D,
    buccal: geom.reg.B,
    lingual: geom.reg.L,
  };
}

export function stackHeight(): number {
  return FACIAL_H + STACK_GAP + OCC_H;
}

export function facialOrigin(arch: Arch): number {
  return arch === 'upper' ? 0 : OCC_H + STACK_GAP;
}

export function occlusalOrigin(arch: Arch): number {
  return arch === 'upper' ? FACIAL_H + STACK_GAP : 0;
}

export function crownMidY(arch: Arch): number {
  const origin = arch === 'upper' ? UPPER_Y : LOWER_Y;
  const bite = arch === 'upper' ? FACIAL_H : OCC_H + STACK_GAP;
  return origin + (arch === 'upper' ? bite - 18 : bite + 18);
}

export function poseShift(arch: Arch, pose: 'none' | 'unerupted' | 'impacted'): string {
  if (pose === 'none') return '';
  const drop = arch === 'upper' ? -30 : 30;
  if (pose === 'unerupted') return `translate(0 ${drop})`;
  const pivot = arch === 'upper' ? FACIAL_H * 0.78 : OCC_H + STACK_GAP + 24;
  const tilt = arch === 'upper' ? -18 : 18;
  return `translate(0 ${drop}) rotate(${tilt} ${COL_W / 2} ${pivot})`;
}

export function labelLocal(arch: Arch): { tag: number; number: number } {
  if (arch === 'upper') return { tag: UPPER_TAG_Y - UPPER_Y, number: UPPER_NUMBER_Y - UPPER_Y };
  return { tag: LOWER_TAG_Y - LOWER_Y, number: LOWER_NUMBER_Y - LOWER_Y };
}

const CHIP_COLS = 4;
const CHIP_GAP_X = 8;
const CHIP_GAP_Y = 6;
const CHIP_TOP_CLEARANCE = 34;
const CHIP_ROW_SPAN = CHART_W - PAD_X * 2;
const CHIP_SLOT_W = (CHIP_ROW_SPAN - (CHIP_COLS - 1) * CHIP_GAP_X) / CHIP_COLS;

export function chipFrame(): { x: number; y: number; width: number; height: number } {
  return { x: (CHART_W - CHIP_W) / 2, y: CHIP_Y, width: CHIP_W, height: CHIP_H };
}

export function chipFrames(
  regions: readonly RegionPlacement[],
): { x: number; y: number; width: number; height: number }[] {
  const chipCount = regions.filter((region) => region.place === 'chip').length;
  if (chipCount === 0) return [];
  const overLabels = regions
    .filter((region) => region.place === 'over')
    .map((region) => regionLabelY('over', region.lift));
  const highestOverTop = overLabels.length > 0 ? Math.min(...overLabels) - 12 : UPPER_TAG_Y - 22;
  const rows = Math.ceil(chipCount / CHIP_COLS);
  const chipsBottom = Math.min(highestOverTop - 8, UPPER_TAG_Y - 28);
  const chipsStartY = chipsBottom - (rows * CHIP_H + (rows - 1) * CHIP_GAP_Y);
  const frames: { x: number; y: number; width: number; height: number }[] = [];
  for (let index = 0; index < chipCount; index += 1) {
    const row = Math.floor(index / CHIP_COLS);
    const col = index % CHIP_COLS;
    const inRow = Math.min(CHIP_COLS, chipCount - row * CHIP_COLS);
    const rowWidth = inRow * CHIP_SLOT_W + (inRow - 1) * CHIP_GAP_X;
    const rowStartX = (CHART_W - rowWidth) / 2;
    frames.push({
      x: rowStartX + col * (CHIP_SLOT_W + CHIP_GAP_X),
      y: chipsStartY + row * (CHIP_H + CHIP_GAP_Y),
      width: CHIP_SLOT_W,
      height: CHIP_H,
    });
  }
  return frames;
}

export function regionBarY(place: 'over' | 'under', lift: number): number {
  if (place === 'over') return OVER_LIFT0_BAR - lift * BRACKET_STEP;
  return UNDER_LIFT0_BAR + lift * BRACKET_STEP;
}

export function regionLabelY(place: 'over' | 'under', lift: number): number {
  const bar = regionBarY(place, lift);
  return place === 'over' ? bar - 5 : bar + 13;
}

export function orientationY(): number {
  return UPPER_Y + FACIAL_H + STACK_GAP + OCC_H + ARCH_GAP / 2 + 3;
}

const TOP_ABOVE_TAGS = 28;
const TOP_ABOVE_LABEL = 20;

export function chartTop(regions: readonly RegionPlacement[]): number {
  const baseTop = UPPER_TAG_Y - TOP_ABOVE_TAGS;
  const chips = chipFrames(regions);
  if (chips.length > 0) {
    return Math.min(baseTop, chips[0].y - CHIP_TOP_CLEARANCE);
  }
  const labels = regions
    .filter((region) => region.place === 'over')
    .map((region) => regionLabelY('over', region.lift));
  if (labels.length === 0) return baseTop;
  return Math.min(baseTop, Math.min(...labels) - TOP_ABOVE_LABEL);
}

export function midlineEnds(): { x: number; y1: number; y2: number } {
  return {
    x: PAD_X + 8 * COL_W,
    y1: UPPER_Y - 4,
    y2: LOWER_Y + stackHeight() + 6,
  };
}

function n(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  if (Object.is(rounded, -0)) return '0';
  return String(rounded);
}

function at(pts: Knot[], index: number, closed: boolean): Knot {
  const count = pts.length;
  if (!closed) return pts[Math.max(0, Math.min(count - 1, index))];
  return pts[((index % count) + count) % count];
}

function splineSegs(pts: Knot[], closed: boolean): Seg[] {
  const segs: Seg[] = [];
  const last = closed ? pts.length : pts.length - 1;
  for (let i = 0; i < last; i++) {
    const p0 = at(pts, i - 1, closed);
    const p1 = at(pts, i, closed);
    const p2 = at(pts, i + 1, closed);
    const p3 = at(pts, i + 2, closed);
    const c1 = p1.corner
      ? { x: p1.x + (p2.x - p1.x) / 3, y: p1.y + (p2.y - p1.y) / 3 }
      : { x: p1.x + (p2.x - p0.x) / 6, y: p1.y + (p2.y - p0.y) / 6 };
    const c2 = p2.corner
      ? { x: p2.x - (p2.x - p1.x) / 3, y: p2.y - (p2.y - p1.y) / 3 }
      : { x: p2.x - (p3.x - p1.x) / 6, y: p2.y - (p3.y - p1.y) / 6 };
    segs.push([p1, c1, c2, p2]);
  }
  return segs;
}

function flat(segs: Seg[], samples: number): Point[] {
  const out: Point[] = [];
  for (const seg of segs) {
    for (let i = 0; i < samples; i++) {
      const t = i / samples;
      const u = 1 - t;
      const a = u * u * u;
      const b = 3 * u * u * t;
      const c = 3 * u * t * t;
      const e = t * t * t;
      out.push({
        x: a * seg[0].x + b * seg[1].x + c * seg[2].x + e * seg[3].x,
        y: a * seg[0].y + b * seg[1].y + c * seg[2].y + e * seg[3].y,
      });
    }
  }
  return out;
}

function crownGeometry(key: FormKey): { segs: Seg[]; points: Point[] } {
  const cached = crownCache.get(key);
  if (cached) return cached;
  const spec = FORMS[key];
  const knots = spec.crown.map((mark) => ({
    x: mark[0],
    y: mark[1] * spec.h,
    corner: mark.length === 3 && mark[2] === 'c',
  }));
  const segs = splineSegs(knots, true);
  const value = { segs, points: flat(segs, 10) };
  crownCache.set(key, value);
  return value;
}

function rootPoints(key: FormKey, root: RootSpec, multi: boolean): Point[] {
  const cacheKey = `${key}:${root.id}`;
  const cached = rootCache.get(cacheKey);
  if (cached) return cached;
  const spec = FORMS[key];
  const mid = (root.x0 + root.x1) / 2;
  const halfBase = (root.x1 - root.x0) / 2;
  const tip = root.tip || 1;
  const power = (root.p || 0.9) * (multi ? 1 : 0.6);
  const bend = root.k || 1.8;
  const y0 = 0.1 * spec.h;
  const y1 = root.ay - FACIAL_LIB + spec.h;
  const left: Point[] = [];
  const right: Point[] = [];
  for (let i = 0; i <= 14; i++) {
    const t = i / 14;
    const cx = mid + (root.ax - mid) * Math.pow(t, bend);
    const half = tip + (halfBase - tip) * Math.pow(1 - t, power);
    const y = y0 + (y1 - y0) * t;
    left.push({ x: cx - half, y });
    right.push({ x: cx + half, y });
  }
  const points = left.concat(right.reverse());
  rootCache.set(cacheKey, points);
  return points;
}

function occShape(occ: OccSpec, phi: number): [number, number] {
  const cosine = Math.cos(phi);
  const sine = Math.sin(phi);
  const y = (sine < 0 ? -1 : 1) * Math.pow(Math.abs(sine), 2 / occ.n) * occ.b;
  let x = (cosine < 0 ? -1 : 1) * Math.pow(Math.abs(cosine), 2 / occ.n) * (occ.a / (1 + occ.tau)) * (1 + occ.tau * (-y / occ.b));
  x -= occ.sh * y;
  return [x, -y];
}

function shapeRange(occ: OccSpec): { mid: number; half: number } {
  let lo = 1e9;
  let hi = -1e9;
  for (let i = 0; i < 180; i++) {
    const point = occShape(occ, (TAU * i) / 180);
    if (point[0] < lo) lo = point[0];
    if (point[0] > hi) hi = point[0];
  }
  return { mid: (lo + hi) / 2, half: (hi - lo) / 2 };
}

function occGeom(key: FormKey): OccGeom {
  const cached = occCache.get(key);
  if (cached) return cached;
  const occ = FORMS[key].occ;
  const range = shapeRange(occ);
  const samples = 96;
  const out: Point[] = [];
  const angle: number[] = [];
  for (let i = 0; i < samples; i++) {
    const point = occShape(occ, (TAU * i) / samples);
    const x = point[0] - range.mid;
    const y = -point[1];
    out.push({ x, y });
    angle.push(Math.atan2(y / occ.b, x / range.half));
  }
  const near = (target: number) => {
    let index = 0;
    let best = 9;
    for (let i = 0; i < samples; i++) {
      const delta = Math.abs(angle[i] - target);
      const wrapped = Math.min(delta, TAU - delta);
      if (wrapped < best) {
        best = wrapped;
        index = i;
      }
    }
    return index;
  };
  const i45 = near(Math.PI / 4);
  const i135 = near((3 * Math.PI) / 4);
  const i225 = near((-3 * Math.PI) / 4);
  const i315 = near(-Math.PI / 4);
  const walk = (start: number, end: number) => {
    const indexes: number[] = [];
    for (let i = start; ; i = (i + 1) % samples) {
      indexes.push(i);
      if (i === end) break;
    }
    return indexes;
  };
  const sectors = {
    M: walk(i315, i45),
    L: walk(i45, i135),
    D: walk(i135, i225),
    B: walk(i225, i315),
  };
  const reg = { M: [] as Point[], C: [] as Point[], D: [] as Point[], B: [] as Point[], L: [] as Point[] };
  for (const name of ['M', 'L', 'D', 'B'] as const) {
    const indexes = sectors[name];
    const outer = indexes.map((index) => out[index]);
    const inner = indexes.slice().reverse().map((index) => ({ x: out[index].x * 0.5, y: out[index].y * 0.5 }));
    reg[name] = outer.concat(inner);
  }
  reg.C = out.map((point) => ({ x: point.x * 0.5, y: point.y * 0.5 }));
  const value = {
    out,
    reg,
    grooves: occ.gr.map((line) => line.map((point) => ({ x: point[0] - range.mid, y: point[1] }))),
  };
  occCache.set(key, value);
  return value;
}

function mapFacial(up: boolean, height: number, sx: number, point: Point): Point {
  const biteY = up ? FACIAL_H : OCC_H + STACK_GAP;
  const y = up ? biteY + (point.y - height) * SCALE : biteY - (point.y - height) * SCALE;
  return { x: COL_W / 2 + sx * point.x * SCALE, y };
}

function mapOcc(up: boolean, sx: number, point: Point): Point {
  const centerY = up ? FACIAL_H + STACK_GAP + OCC_H / 2 : OCC_H / 2;
  const sy = up ? 1 : -1;
  return { x: COL_W / 2 + sx * point.x * SCALE, y: centerY + sy * point.y * SCALE };
}

function closedPath(points: Point[]): string {
  if (points.length < 3) return '';
  return `M ${points.map((point) => `${n(point.x)} ${n(point.y)}`).join(' L ')} Z`;
}

function openPath(points: Point[]): string {
  if (points.length < 2) return '';
  return `M ${points.map((point) => `${n(point.x)} ${n(point.y)}`).join(' L ')}`;
}

function bezier(segs: Seg[], map: (point: Point) => Point): string {
  if (segs.length === 0) return '';
  const start = map(segs[0][0]);
  let d = `M ${n(start.x)} ${n(start.y)}`;
  for (const seg of segs) {
    const c1 = map(seg[1]);
    const c2 = map(seg[2]);
    const end = map(seg[3]);
    d += ` C ${n(c1.x)} ${n(c1.y)} ${n(c2.x)} ${n(c2.y)} ${n(end.x)} ${n(end.y)}`;
  }
  return `${d} Z`;
}

function clipHalf(points: Point[], inside: (point: Point) => boolean, cut: (a: Point, b: Point) => Point): Point[] {
  if (points.length === 0) return [];
  const out: Point[] = [];
  let prev = points[points.length - 1];
  let prevIn = inside(prev);
  for (const curr of points) {
    const currIn = inside(curr);
    if (currIn) {
      if (!prevIn) out.push(cut(prev, curr));
      out.push(curr);
    } else if (prevIn) {
      out.push(cut(prev, curr));
    }
    prev = curr;
    prevIn = currIn;
  }
  return out;
}

function clipAtX(points: Point[], edge: number, keepGreater: boolean): Point[] {
  return clipHalf(
    points,
    (point) => (keepGreater ? point.x >= edge : point.x <= edge),
    (a, b) => {
      const denom = b.x - a.x;
      const t = denom === 0 ? 0 : (edge - a.x) / denom;
      return { x: edge, y: a.y + (b.y - a.y) * t };
    },
  );
}

function clipAtY(points: Point[], edge: number, keepGreater: boolean): Point[] {
  return clipHalf(
    points,
    (point) => (keepGreater ? point.y >= edge : point.y <= edge),
    (a, b) => {
      const denom = b.y - a.y;
      const t = denom === 0 ? 0 : (edge - a.y) / denom;
      return { x: a.x + (b.x - a.x) * t, y: edge };
    },
  );
}

function spanOf(points: Point[]): { top: number; bottom: number } {
  let top = Infinity;
  let bottom = -Infinity;
  for (const point of points) {
    if (point.y < top) top = point.y;
    if (point.y > bottom) bottom = point.y;
  }
  return { top, bottom };
}

function boxPath(points: Point[], inset: number): string {
  if (points.length === 0) return '';
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const point of points) {
    if (point.x < minX) minX = point.x;
    if (point.y < minY) minY = point.y;
    if (point.x > maxX) maxX = point.x;
    if (point.y > maxY) maxY = point.y;
  }
  const x = minX + inset;
  const y = minY + inset;
  const width = maxX - minX - inset * 2;
  const height = maxY - minY - inset * 2;
  if (width <= 1 || height <= 1) return '';
  return `M ${n(x)} ${n(y)} L ${n(x + width)} ${n(y + height)} M ${n(x + width)} ${n(y)} L ${n(x)} ${n(y + height)}`;
}

function canalLines(root: RootSpec, spec: FormSpec, count: number): Point[][] {
  const mid = (root.x0 + root.x1) / 2;
  const halfBase = (root.x1 - root.x0) / 2;
  const yEnd = root.ay - FACIAL_LIB + spec.h;
  const lines: Point[][] = [];
  for (let i = 0; i < count; i++) {
    const offset = count === 1 ? 0 : (i / (count - 1) - 0.5) * halfBase * 0.85;
    lines.push([
      { x: mid + offset, y: spec.h * 0.48 },
      { x: root.ax, y: yEnd },
    ]);
  }
  return lines;
}

function screwArt(map: (point: Point) => Point, height: number): { body: string; threads: string } {
  const y0 = 0.04 * height;
  const y1 = -58;
  const neck = y0 + (y1 - y0) * 0.18;
  const mid = y0 + (y1 - y0) * 0.75;
  const body = closedPath([
    { x: -4.6, y: y0 },
    { x: 4.6, y: y0 },
    { x: 3.8, y: neck },
    { x: 2.1, y: mid },
    { x: 0, y: y1 },
    { x: -2.1, y: mid },
    { x: -3.8, y: neck },
  ].map(map));
  const threads: string[] = [];
  for (let i = 1; i <= 5; i++) {
    const t = i / 6;
    const y = y0 + (y1 - y0) * t;
    const half = 4.3 * (1 - t * 0.72);
    threads.push(openPath([map({ x: -half, y }), map({ x: half, y })]));
  }
  return { body, threads: threads.join(' ') };
}

function blankPaint(): SurfacePaint {
  return { facial: null, occlusal: null };
}

export function toothArt(tooth: string, parent: string | null): ToothArt | null {
  const form = formForTooth(tooth, parent);
  if (!form) return null;
  const spec = FORMS[form.key];
  const up = form.arch === 'U';
  const sx = form.side === -1 ? 1 : -1;
  const mapF = (point: Point) => mapFacial(up, spec.h, sx, point);
  const mapO = (point: Point) => mapOcc(up, sx, point);
  const crown = crownGeometry(form.key);
  const multi = spec.roots.length > 1;
  const ordered = [...spec.roots].sort((a, b) => (a.lv === 0 ? 0 : 1) - (b.lv === 0 ? 0 : 1));
  const rootPaths: string[] = [];
  const rootScreen: Point[] = [];
  const canalParts: string[] = [];
  const apexes: Point[] = [];
  for (const root of ordered) {
    const screen = rootPoints(form.key, root, multi).map(mapF);
    rootScreen.push(...screen);
    rootPaths.push(closedPath(screen));
    const count = multi ? 1 : root.canals ?? 1;
    for (const line of canalLines(root, spec, count)) canalParts.push(openPath(line.map(mapF)));
    apexes.push(mapF({ x: root.ax, y: root.ay - FACIAL_LIB + spec.h }));
  }
  const occ = occGeom(form.key);
  const occScreen = occ.out.map(mapO);
  const facialPoints = crown.points.map(mapF).concat(rootScreen);
  const front = anterior(tooth, parent);
  const mesial = closedPath(clipAtX(crown.points, spec.cw * 0.6, true).map(mapF));
  const distal = closedPath(clipAtX(crown.points, spec.cw * -0.6, false).map(mapF));
  const edge = closedPath(clipAtY(crown.points, spec.h * 0.72, true).map(mapF));
  const crownPath = bezier(crown.segs, mapF);
  const occM = closedPath(occ.reg.M.map(mapO));
  const occD = closedPath(occ.reg.D.map(mapO));
  const occB = closedPath(occ.reg.B.map(mapO));
  const occL = closedPath(occ.reg.L.map(mapO));
  const occC = closedPath(occ.reg.C.map(mapO));
  const cracks = [-0.9, -0.55, -0.2, 0.15, 0.5, 0.9];
  const crackY = [0, -4, 3, -5, 2.5, -3];
  return {
    crown: crownPath,
    roots: rootPaths,
    facialGrooves: (spec.bg ?? []).map((line) => openPath(line.map(([x, frac]) => mapF({ x, y: frac * spec.h })))).join(' '),
    occlusal: closedPath(occScreen),
    occlusalGrooves: occ.grooves.map((line) => openPath(line.map(mapO))).join(' '),
    canals: canalParts.join(' '),
    screw: screwArt(mapF, spec.h).body,
    screwThreads: screwArt(mapF, spec.h).threads,
    post: openPath([
      mapF({ x: spec.cw * -0.32, y: spec.h * 0.36 }),
      mapF({ x: spec.cw * 0.32, y: spec.h * 0.36 }),
    ]),
    veneer: closedPath(clipAtY(clipAtY(crown.points, spec.h * 0.08, true), spec.h * 0.58, false).map(mapF)),
    fracture: openPath(cracks.map((factor, index) => mapF({ x: factor * spec.cw, y: spec.h * 0.58 + crackY[index] }))),
    apexes,
    facialCross: boxPath(facialPoints, 3),
    rootCross: boxPath(rootScreen, 2),
    occlusalCross: boxPath(occScreen, 2),
    gum: `M 1 ${n(mapF({ x: 0, y: 0 }).y)} H ${n(COL_W - 1)}`,
    paint: {
      M: { facial: mesial, occlusal: occM },
      D: { facial: distal, occlusal: occD },
      L: { facial: null, occlusal: occL },
      O: front ? blankPaint() : { facial: edge, occlusal: occC },
      I: front ? { facial: edge, occlusal: occC } : blankPaint(),
      B: front ? blankPaint() : { facial: crownPath, occlusal: occB },
      F: front ? { facial: crownPath, occlusal: occB } : blankPaint(),
    },
    facialSpan: spanOf(facialPoints),
    occlusalSpan: spanOf(occScreen),
  };
}
