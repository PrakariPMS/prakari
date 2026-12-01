import type { ChartStatePayload, EntryIdPayload, SurfacesPayload, ToothStatePayload } from '../api/types.ts';

export type HistoryEntry = {
  id: string;
  stream: string;
  tooth: string | null;
  surfaces?: string | null;
  date: string;
  kind: string;
  status: string;
  provider: string | null;
  position: number;
};

export type GlyphSelection =
  | { action: 'select'; entryId: string }
  | { action: 'choose'; tooth: string; entryIds: string[] }
  | { action: 'none' };

export type ToothSelection = { action: 'choose'; entryIds: string[] } | { action: 'none' };

type ParsedGlyph = { form: 'glyph' | 'surface'; tooth: string; name: string; legend: string | null };

const SURFACE_FIELDS: Record<string, keyof SurfacesPayload> = {
  M: 'mesial',
  O: 'occlusal_incisal',
  I: 'occlusal_incisal',
  D: 'distal',
  B: 'buccal_facial',
  F: 'buccal_facial',
  L: 'lingual',
};

export function parseGlyphId(glyphId: string): ParsedGlyph | null {
  const matched = /^(glyph|surface)-(.+)-([A-Za-z0-9_]+)(?:~([a-z]+))?$/.exec(glyphId);
  if (!matched) return null;
  const tooth = matched[2];
  const name = matched[3];
  if (!tooth || !name) return null;
  return { form: matched[1] === 'surface' ? 'surface' : 'glyph', tooth, name, legend: matched[4] ?? null };
}

export function toothOfGlyph(glyphId: string): string | null {
  return parseGlyphId(glyphId)?.tooth ?? null;
}

export function orderToothHistory<T extends HistoryEntry>(entries: readonly T[], tooth: string): T[] {
  return entries
    .map((entry, index) => ({ entry, index }))
    .filter(({ entry }) => entry.tooth === tooth)
    .sort((left, right) => {
      if (left.entry.date < right.entry.date) return -1;
      if (left.entry.date > right.entry.date) return 1;
      if (left.entry.position < right.entry.position) return -1;
      if (left.entry.position > right.entry.position) return 1;
      return left.index - right.index;
    })
    .map(({ entry }) => entry);
}

export function selectionForTooth(entries: readonly HistoryEntry[], tooth: string): ToothSelection {
  const listed = orderToothHistory(entries, tooth);
  if (listed.length < 2) return { action: 'none' };
  return { action: 'choose', entryIds: listed.map((entry) => entry.id) };
}

function presenceSource(tooth: ToothStatePayload, kind: string): EntryIdPayload[] {
  const source = tooth.presence_set_by;
  if (!source) return [];
  const presence = tooth.presence;
  if (kind === 'missing' && presence.kind === 'missing') return [source];
  if (kind === 'unerupted' && presence.kind === 'unerupted' && !presence.impacted) return [source];
  if (kind === 'impacted' && presence.kind === 'unerupted' && presence.impacted) return [source];
  if (kind === 'implant' && presence.kind === 'implant') return [source];
  if (kind === 'pontic' && presence.kind === 'pontic') return [source];
  return [];
}

function sourcesFor(state: ChartStatePayload, parsed: ParsedGlyph): EntryIdPayload[] {
  const tooth = state.teeth.find((item) => item.tooth === parsed.tooth);
  if (!tooth) return [];
  if (parsed.form === 'surface') {
    const field = SURFACE_FIELDS[parsed.name];
    if (!field) return [];
    return tooth.surfaces[field].map((layer) => layer.source);
  }
  const layered = tooth.layers
    .filter((layer) => layer.kind === parsed.name && (parsed.legend === null || layer.legend === parsed.legend))
    .map((layer) => layer.source);
  if (layered.length > 0) return layered;
  return presenceSource(tooth, parsed.name);
}

function sameEntry(entry: HistoryEntry, source: EntryIdPayload): boolean {
  if (source.kind === 'plan_item') return false;
  return entry.id === source.id && entry.stream === source.kind;
}

export function entryIdsForGlyph(
  state: ChartStatePayload,
  entries: readonly HistoryEntry[],
  glyphId: string,
): string[] {
  const parsed = parseGlyphId(glyphId);
  if (!parsed) return [];
  const seen = new Set<string>();
  const ids: string[] = [];
  for (const source of sourcesFor(state, parsed)) {
    const entry = entries.find((item) => sameEntry(item, source));
    if (!entry || seen.has(entry.id)) continue;
    seen.add(entry.id);
    ids.push(entry.id);
  }
  const order = new Map(orderToothHistory(entries, parsed.tooth).map((entry, index) => [entry.id, index]));
  ids.sort((left, right) => (order.get(left) ?? ids.length) - (order.get(right) ?? ids.length));
  return ids;
}

export function selectionForGlyph(
  state: ChartStatePayload,
  entries: readonly HistoryEntry[],
  glyphId: string,
): GlyphSelection {
  const parsed = parseGlyphId(glyphId);
  if (!parsed) return { action: 'none' };
  const entryIds = entryIdsForGlyph(state, entries, glyphId);
  const only = entryIds.length === 1 ? entryIds[0] : undefined;
  if (only) return { action: 'select', entryId: only };
  if (entryIds.length > 1) return { action: 'choose', tooth: parsed.tooth, entryIds };
  return { action: 'none' };
}
