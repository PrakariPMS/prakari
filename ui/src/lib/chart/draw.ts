import type {
  ChartStatePayload,
  FindingTypePayload,
  LayerPayload,
  LegendPayload,
  ToothStatePayload,
} from '../api/types.ts';
import { findingName } from './findingLabels.ts';
import {
  type Arch,
  type Place,
  type SurfaceSlot,
  anterior,
  isPrimaryDesignation,
  placeOf,
} from './geometry.ts';
import { type Dash, type Shade, dashFor, shadeFor } from './paint.ts';

const BRIDGE_KINDS = new Set(['bridge_retainer', 'pontic']);

const WHOLE_KINDS = new Set([
  'root_canal',
  'post_core',
  'crown',
  'veneer',
  'bridge_retainer',
  'pontic',
  'implant',
  'extraction',
  'fracture',
  'periapical_lesion',
]);

const SURFACE_FIELDS = [
  ['mesial', 'M'],
  ['occlusal_incisal', 'O'],
  ['distal', 'D'],
  ['buccal_facial', 'B'],
  ['lingual', 'L'],
] as const;

const TAG_TEXT: Record<string, string> = {
  crown: 'CR',
  root_canal: 'RCT',
  implant: 'IMP',
  bridge_retainer: 'RET',
  pontic: 'PON',
  extraction: 'EXT',
  sealant: 'SEAL',
  veneer: 'VN',
  post_core: 'P&C',
  fracture: 'FX',
  unerupted: 'UNE',
  impacted: 'IMPA',
  periapical_lesion: 'PA',
};

export type Pose = 'none' | 'unerupted' | 'impacted';

export type DrawnGlyph = {
  testId: string;
  kind: string;
  legend: LegendPayload;
  shade: Shade;
  dash: Dash;
};

export type DrawnSurface = {
  testId: string;
  slot: SurfaceSlot;
  kind: string;
  legend: LegendPayload;
  shade: Shade;
  dash: Dash;
};

export type DrawnTag = {
  text: string;
  legend: LegendPayload;
};

export type DrawnTooth = {
  id: string;
  parent: string | null;
  place: Place;
  pose: Pose;
  ghost: boolean;
  hideRoots: boolean;
  screw: boolean;
  selected: boolean;
  referred: boolean;
  glyphs: DrawnGlyph[];
  surfaces: DrawnSurface[];
  tags: DrawnTag[];
};

export type DrawnBridge = {
  testId: string;
  legend: LegendPayload;
  shade: Shade;
  dash: Dash;
  arch: Arch;
  fromColumn: number;
  toColumn: number;
};

export type DrawnRegion = {
  testId: string;
  label: string;
  code: string;
  legend: LegendPayload;
  shade: Shade;
  dash: Dash;
  place: 'over' | 'under' | 'chip';
  fromColumn: number;
  toColumn: number;
  lift: number;
  referred: boolean;
};

export type ChartDrawing = {
  teeth: DrawnTooth[];
  bridges: DrawnBridge[];
  regions: DrawnRegion[];
};

type Span = { arch: Arch; from: number; to: number; place: 'over' | 'under' };

const SPANS: Record<string, Span> = {
  'quadrant:upper_right': { arch: 'upper', from: 0, to: 7, place: 'over' },
  'quadrant:upper_left': { arch: 'upper', from: 8, to: 15, place: 'over' },
  'quadrant:lower_left': { arch: 'lower', from: 8, to: 15, place: 'under' },
  'quadrant:lower_right': { arch: 'lower', from: 0, to: 7, place: 'under' },
  'sextant:upper_right': { arch: 'upper', from: 0, to: 4, place: 'over' },
  'sextant:upper_anterior': { arch: 'upper', from: 5, to: 10, place: 'over' },
  'sextant:upper_left': { arch: 'upper', from: 11, to: 15, place: 'over' },
  'sextant:lower_left': { arch: 'lower', from: 11, to: 15, place: 'under' },
  'sextant:lower_anterior': { arch: 'lower', from: 5, to: 10, place: 'under' },
  'sextant:lower_right': { arch: 'lower', from: 0, to: 4, place: 'under' },
};

const PAINT_ORDER: LegendPayload[] = ['existing', 'completed', 'condition', 'planned'];

function legendRank(legend: LegendPayload): number {
  return PAINT_ORDER.indexOf(legend);
}

function stackedInPaintOrder(layers: readonly LayerPayload[]): LayerPayload[] {
  const firstSeen = (kind: string) => layers.findIndex((layer) => layer.kind === kind);
  return [...layers].sort(
    (left, right) => firstSeen(left.kind) - firstSeen(right.kind) || legendRank(left.legend) - legendRank(right.legend),
  );
}

function stackedId(base: string, legend: LegendPayload, taken: boolean): string {
  return taken ? `${base}~${legend}` : base;
}

function glyph(tooth: string, kind: string, legend: LegendPayload, material: string | null, taken = false): DrawnGlyph {
  return {
    testId: stackedId(`glyph-${tooth}-${kind}`, legend, taken),
    kind,
    legend,
    shade: shadeFor(material),
    dash: kind === 'missing' ? 'none' : dashFor(legend),
  };
}

function surfaceLetter(field: (typeof SURFACE_FIELDS)[number][0], slot: string, tooth: string, parent: string | null): SurfaceSlot {
  if (field === 'occlusal_incisal') return anterior(tooth, parent) ? 'I' : 'O';
  if (field === 'buccal_facial') return anterior(tooth, parent) ? 'F' : 'B';
  if (slot === 'M' || slot === 'D' || slot === 'L') return slot;
  return 'O';
}

function poseOf(tooth: ToothStatePayload): Pose {
  if (tooth.presence.kind !== 'unerupted') return 'none';
  return tooth.presence.impacted ? 'impacted' : 'unerupted';
}

function tagsFor(glyphs: DrawnGlyph[], surfaces: DrawnSurface[]): DrawnTag[] {
  const tags: DrawnTag[] = [];
  const push = (text: string, legend: LegendPayload) => {
    const tag = tags.find((item) => item.text === text);
    if (tag) {
      if (tag.legend === 'planned') tag.legend = legend;
      return;
    }
    tags.push({ text, legend });
  };
  for (const item of glyphs) {
    const text = TAG_TEXT[item.kind];
    if (text) push(text, item.legend);
  }
  for (const item of surfaces) {
    if (item.kind === 'sealant') push('SEAL', item.legend);
  }
  return tags;
}

function isReferred(tooth: ToothStatePayload): boolean {
  const layers = [...tooth.layers, ...SURFACE_FIELDS.flatMap(([field]) => tooth.surfaces[field])];
  return layers.some((layer) => layer.referred);
}

function drawnTooth(tooth: ToothStatePayload, selected: ReadonlySet<string>): DrawnTooth | null {
  const place = placeOf(tooth.tooth, tooth.parent);
  if (!place) return null;
  const glyphs: DrawnGlyph[] = [];
  if (tooth.presence.kind === 'missing') glyphs.push(glyph(tooth.tooth, 'missing', 'condition', null));
  if (tooth.presence.kind === 'unerupted') {
    glyphs.push(glyph(tooth.tooth, tooth.presence.impacted ? 'impacted' : 'unerupted', 'condition', null));
  }
  const layered = new Set(tooth.layers.map((layer) => layer.kind));
  if (tooth.presence.kind === 'implant' && !layered.has('implant')) {
    glyphs.push(glyph(tooth.tooth, 'implant', 'existing', null));
  }
  if (tooth.presence.kind === 'pontic' && !layered.has('pontic')) {
    glyphs.push(glyph(tooth.tooth, 'pontic', 'existing', null));
  }
  for (const layer of stackedInPaintOrder(tooth.layers)) {
    if (!WHOLE_KINDS.has(layer.kind)) continue;
    if (glyphs.some((item) => item.kind === layer.kind && item.legend === layer.legend)) continue;
    const taken = glyphs.some((item) => item.kind === layer.kind);
    glyphs.push(glyph(tooth.tooth, layer.kind, layer.legend, layer.material, taken));
  }
  const surfaces: DrawnSurface[] = [];
  for (const [field, slot] of SURFACE_FIELDS) {
    const layers = tooth.surfaces[field];
    const layer = layers[layers.length - 1];
    if (!layer) continue;
    const letter = surfaceLetter(field, slot, tooth.tooth, tooth.parent);
    surfaces.push({
      testId: `surface-${tooth.tooth}-${letter}`,
      slot: letter,
      kind: layer.kind,
      legend: layer.legend,
      shade: shadeFor(layer.material),
      dash: dashFor(layer.legend),
    });
  }
  const pontic = tooth.presence.kind === 'pontic' || layered.has('pontic');
  const screw = tooth.presence.kind === 'implant' || layered.has('implant');
  return {
    id: tooth.tooth,
    parent: tooth.parent,
    place,
    pose: poseOf(tooth),
    ghost: tooth.presence.kind === 'missing',
    hideRoots: pontic || screw,
    screw,
    selected: selected.has(tooth.tooth),
    referred: isReferred(tooth),
    glyphs,
    surfaces,
    tags: tagsFor(glyphs, surfaces),
  };
}

function runs(numbers: number[]): number[][] {
  const groups: number[][] = [];
  for (const number of [...numbers].sort((left, right) => left - right)) {
    const last = groups[groups.length - 1];
    if (last && last[last.length - 1] === number - 1) last.push(number);
    else groups.push([number]);
  }
  return groups;
}

function bridgeShade(teeth: ToothStatePayload[], numbers: number[], legend: LegendPayload): Shade {
  for (const number of numbers) {
    const tooth = teeth.find((item) => item.tooth === String(number));
    const layer = tooth?.layers.find((item) => BRIDGE_KINDS.has(item.kind) && item.legend === legend && item.material);
    if (layer) return shadeFor(layer.material);
  }
  return 'base';
}

function numbersFor(teeth: ToothStatePayload[], legend: LegendPayload, arch: Arch): number[] {
  const low = arch === 'upper' ? 1 : 17;
  const high = arch === 'upper' ? 16 : 32;
  const numbers: number[] = [];
  for (const tooth of teeth) {
    const number = Number(tooth.tooth);
    if (!Number.isInteger(number) || number < low || number > high) continue;
    const matches = tooth.layers.some((layer) => BRIDGE_KINDS.has(layer.kind) && layer.legend === legend);
    if (matches) numbers.push(number);
  }
  return numbers;
}

function bridgesOf(teeth: ToothStatePayload[]): DrawnBridge[] {
  const legends = new Set<LegendPayload>();
  for (const tooth of teeth) {
    for (const layer of tooth.layers) {
      if (BRIDGE_KINDS.has(layer.kind)) legends.add(layer.legend);
    }
  }
  const drawn: DrawnBridge[] = [];
  for (const legend of [...legends].sort((left, right) => legendRank(left) - legendRank(right))) {
    for (const arch of ['upper', 'lower'] as const) {
      for (const run of runs(numbersFor(teeth, legend, arch))) {
        if (run.length < 2) continue;
        const columns = run
          .map((number) => placeOf(String(number), null)?.column)
          .filter((column): column is number => column !== undefined);
        if (columns.length < 2) continue;
        const first = run[0];
        const last = run[run.length - 1];
        const base = `bridge-${first}-${last}`;
        drawn.push({
          testId: stackedId(base, legend, drawn.some((item) => item.testId === base)),
          legend,
          shade: bridgeShade(teeth, run, legend),
          dash: dashFor(legend),
          arch,
          fromColumn: Math.min(...columns),
          toColumn: Math.max(...columns),
        });
      }
    }
  }
  return drawn;
}

const FINDING_OF_KIND: Partial<Record<LayerPayload['kind'], FindingTypePayload>> = {
  denture_full: 'existing_denture_full',
  denture_partial: 'existing_denture_partial',
};

function subjectLabel(layer: LayerPayload): string {
  const finding = FINDING_OF_KIND[layer.kind];
  if (!layer.subject) return finding ? findingName(finding) : layer.kind;
  if (layer.subject.kind === 'procedure_code') return layer.subject.description;
  return findingName(layer.subject.finding_type);
}

function subjectCode(layer: LayerPayload): string {
  if (!layer.subject) return FINDING_OF_KIND[layer.kind] ?? layer.kind;
  if (layer.subject.kind === 'procedure_code') return layer.subject.code;
  return layer.subject.finding_type;
}

function regionId(kind: string, region: string | null): string {
  if (kind === 'whole_mouth') return 'region-whole-mouth';
  if (kind === 'arch' && region) return `region-${region}`;
  if (region) return `region-${kind}-${region}`;
  return `region-${kind}`;
}

function pushRegions(drawn: DrawnRegion[], kind: string, region: string | null, layers: LayerPayload[], span: Span | null, lift: number) {
  layers.forEach((layer, index) => {
    const base = regionId(kind, region);
    const place = span?.place ?? 'chip';
    drawn.push({
      testId: layers.length > 1 ? `${base}-${index}` : base,
      label: subjectLabel(layer),
      code: subjectCode(layer),
      legend: layer.legend,
      shade: shadeFor(layer.material),
      dash: dashFor(layer.legend),
      place: span ? place : 'chip',
      fromColumn: span?.from ?? 0,
      toColumn: span?.to ?? 15,
      lift,
      referred: layer.referred,
    });
  });
}

function packRegionLifts(drawn: DrawnRegion[], place: 'over' | 'under') {
  const indices = drawn
    .map((region, index) => ({ region, index }))
    .filter(({ region }) => region.place === place);
  indices.sort((a, b) => {
    const spanA = a.region.toColumn - a.region.fromColumn;
    const spanB = b.region.toColumn - b.region.fromColumn;
    if (spanA !== spanB) return spanA - spanB;
    return a.index - b.index;
  });
  const lanes: { from: number; to: number }[][] = [];
  for (const { region } of indices) {
    let lane = 0;
    while (
      lane < lanes.length &&
      lanes[lane].some((used) => used.from <= region.toColumn && region.fromColumn <= used.to)
    ) {
      lane += 1;
    }
    if (lane === lanes.length) lanes.push([]);
    lanes[lane].push({ from: region.fromColumn, to: region.toColumn });
    region.lift = lane;
  }
}

function regionsOf(state: ChartStatePayload): DrawnRegion[] {
  const drawn: DrawnRegion[] = [];
  pushRegions(drawn, 'arch', 'upper', state.upper_arch, { arch: 'upper', from: 0, to: 15, place: 'over' }, 1);
  pushRegions(drawn, 'arch', 'lower', state.lower_arch, { arch: 'lower', from: 0, to: 15, place: 'under' }, 1);
  for (const region of state.regions) {
    if (region.region_kind === 'whole_mouth' || region.region === null) {
      pushRegions(drawn, region.region_kind, region.region, region.layers, null, 0);
      continue;
    }
    const span = SPANS[`${region.region_kind}:${region.region}`] ?? null;
    pushRegions(drawn, region.region_kind, region.region, region.layers, span, 0);
  }
  packRegionLifts(drawn, 'over');
  packRegionLifts(drawn, 'under');
  return drawn;
}

export function wholeMouthRegions(state: ChartStatePayload): DrawnRegion[] {
  return regionsOf(state).filter((region) => region.place === 'chip');
}

export function chartDrawing(
  state: ChartStatePayload,
  selected: readonly string[],
  showPrimary: boolean,
): ChartDrawing {
  const chosen = new Set(selected);
  const teeth = state.teeth
    .filter((tooth) => showPrimary || !isPrimaryDesignation(tooth.tooth))
    .map((tooth) => drawnTooth(tooth, chosen))
    .filter((tooth): tooth is DrawnTooth => tooth !== null);
  return {
    teeth,
    bridges: bridgesOf(state.teeth),
    regions: regionsOf(state),
  };
}
