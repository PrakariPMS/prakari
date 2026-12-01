import type { ProcedureCodePayload } from '../api/types.ts';

export type QuickLineOption = {
  token: string;
  label: string;
  detail: string;
  insert: string;
};

export type QuickLineHints = {
  heading: string;
  options: QuickLineOption[];
};

export type QuickLineHintInput = {
  text: string;
  caret: number;
  perioTab: boolean;
  selection: readonly number[];
  codes?: readonly ProcedureCodePayload[];
};

type TokenSlice = {
  prior: string[];
  prefix: string;
  start: number;
  end: number;
};

const MAX_OPTIONS = 10;

const CHART_CONCEPT_OPTIONS: readonly QuickLineOption[] = [
  { token: 'r', label: 'Resin composite', detail: 'procedure / existing', insert: 'r' },
  { token: 'c', label: 'Crown', detail: 'procedure / existing', insert: 'c' },
  { token: 'a', label: 'Amalgam', detail: 'procedure / existing', insert: 'a' },
  { token: 'rc', label: 'Root canal', detail: 'procedure / existing', insert: 'rc' },
  { token: 'x', label: 'Extraction', detail: 'procedure', insert: 'x' },
  { token: 's', label: 'Sealant', detail: 'procedure / existing', insert: 's' },
  { token: 'i', label: 'Implant', detail: 'procedure / existing', insert: 'i' },
  { token: 'b', label: 'Bridge', detail: 'procedure', insert: 'b' },
  { token: 'caries', label: 'Caries', detail: 'condition', insert: 'caries' },
  { token: 'fracture', label: 'Fracture', detail: 'condition', insert: 'fracture' },
  { token: 'defective', label: 'Defective restoration', detail: 'condition', insert: 'defective' },
  { token: 'impacted', label: 'Impacted', detail: 'condition', insert: 'impacted' },
  { token: 'unerupted', label: 'Unerupted', detail: 'condition', insert: 'unerupted' },
  { token: 'lesion', label: 'Periapical lesion', detail: 'condition', insert: 'lesion' },
  { token: 'veneer', label: 'Veneer', detail: 'existing', insert: 'veneer' },
  { token: 'post', label: 'Post and core', detail: 'existing', insert: 'post' },
  { token: 'retainer', label: 'Bridge retainer', detail: 'existing', insert: 'retainer' },
  { token: 'pontic', label: 'Pontic', detail: 'existing', insert: 'pontic' },
  { token: 'denture', label: 'Full denture', detail: 'existing', insert: 'denture' },
  { token: 'partial', label: 'Partial denture', detail: 'existing', insert: 'partial' },
  { token: 'prophy', label: 'Prophylaxis', detail: 'procedure', insert: 'prophy' },
  { token: 'scaling', label: 'Scaling & root planing', detail: 'procedure', insert: 'scaling' },
  { token: 'maintenance', label: 'Perio maintenance', detail: 'procedure', insert: 'maintenance' },
  { token: 'present', label: 'Present', detail: 'finding', insert: 'present' },
  { token: 'other', label: 'Other finding', detail: 'finding', insert: 'other' },
];

const STATE_OPTIONS: readonly QuickLineOption[] = [
  { token: 'p', label: 'Plan', detail: 'state', insert: 'p' },
  { token: 'd', label: 'Done', detail: 'state', insert: 'd' },
  { token: 'e', label: 'Existing', detail: 'state', insert: 'e' },
  { token: 'c', label: 'Condition', detail: 'state', insert: 'c' },
  { token: 'm', label: 'Missing', detail: 'state', insert: 'm' },
];

const SURFACE_OPTIONS: readonly QuickLineOption[] = [
  { token: 'o', label: 'Occlusal', detail: 'surface', insert: 'o' },
  { token: 'mo', label: 'Mesial-Occlusal', detail: 'surface', insert: 'mo' },
  { token: 'do', label: 'Distal-Occlusal', detail: 'surface', insert: 'do' },
  { token: 'mod', label: 'Mesial-Occlusal-Distal', detail: 'surface', insert: 'mod' },
  { token: 'b', label: 'Buccal', detail: 'surface', insert: 'b' },
  { token: 'l', label: 'Lingual', detail: 'surface', insert: 'l' },
  { token: 'm', label: 'Mesial', detail: 'surface', insert: 'm' },
  { token: 'd', label: 'Distal', detail: 'surface', insert: 'd' },
  { token: 'i', label: 'Incisal', detail: 'surface', insert: 'i' },
  { token: 'f', label: 'Facial', detail: 'surface', insert: 'f' },
];

const MATERIAL_OPTIONS: readonly QuickLineOption[] = [
  { token: 'porcelain', label: 'Porcelain / ceramic', detail: 'material', insert: 'porcelain' },
  { token: 'pfm', label: 'Porcelain fused to metal', detail: 'material', insert: 'pfm' },
  { token: 'gold', label: 'Gold', detail: 'material', insert: 'gold' },
  { token: 'composite', label: 'Composite', detail: 'material', insert: 'composite' },
  { token: 'amalgam', label: 'Amalgam', detail: 'material', insert: 'amalgam' },
  { token: 'gi', label: 'Glass ionomer', detail: 'material', insert: 'gi' },
  { token: 'temp', label: 'Temporary', detail: 'material', insert: 'temp' },
];

const ALLOY_OPTIONS: readonly QuickLineOption[] = [
  { token: 'high-noble', label: 'High noble alloy', detail: 'alloy', insert: 'high-noble' },
  { token: 'noble', label: 'Noble alloy', detail: 'alloy', insert: 'noble' },
  { token: 'base', label: 'Base metal alloy', detail: 'alloy', insert: 'base' },
];

const MISSING_REASON_OPTIONS: readonly QuickLineOption[] = [
  { token: 'extracted', label: 'Extracted', detail: 'missing reason', insert: 'extracted' },
  { token: 'congenital', label: 'Congenitally missing', detail: 'missing reason', insert: 'congenital' },
  { token: 'exfoliated', label: 'Exfoliated', detail: 'missing reason', insert: 'exfoliated' },
  { token: 'perio', label: 'Periodontal loss', detail: 'missing reason', insert: 'perio' },
  { token: 'caries', label: 'Lost to caries', detail: 'missing reason', insert: 'caries' },
  { token: 'trauma', label: 'Lost to trauma', detail: 'missing reason', insert: 'trauma' },
  { token: 'other', label: 'Other reason', detail: 'missing reason', insert: 'other' },
];

const REGION_OPTIONS: readonly QuickLineOption[] = [
  { token: 'ur', label: 'Upper right quadrant', detail: 'region', insert: 'ur' },
  { token: 'ul', label: 'Upper left quadrant', detail: 'region', insert: 'ul' },
  { token: 'll', label: 'Lower left quadrant', detail: 'region', insert: 'll' },
  { token: 'lr', label: 'Lower right quadrant', detail: 'region', insert: 'lr' },
  { token: 'upper', label: 'Upper arch', detail: 'region', insert: 'upper' },
  { token: 'lower', label: 'Lower arch', detail: 'region', insert: 'lower' },
];

const PERIO_START_OPTIONS: readonly QuickLineOption[] = [
  { token: '1-32', label: 'Full mouth teeth 1–32', detail: 'range', insert: '1-32' },
  { token: '1-16', label: 'Upper arch teeth 1–16', detail: 'range', insert: '1-16' },
  { token: '17-32', label: 'Lower arch teeth 17–32', detail: 'range', insert: '17-32' },
  { token: 'carry', label: 'Carry forward last exam', detail: 'command', insert: 'carry' },
  { token: 'bop', label: 'Bleeding on probing', detail: 'finding', insert: 'bop' },
  { token: 'sup', label: 'Suppuration', detail: 'finding', insert: 'sup' },
  { token: 'rec', label: 'Recession (mm)', detail: 'finding', insert: 'rec' },
  { token: 'mob', label: 'Mobility (1–3)', detail: 'finding', insert: 'mob' },
  { token: 'furc', label: 'Furcation (1–3)', detail: 'finding', insert: 'furc' },
];

const PERIO_MODIFIER_OPTIONS: readonly QuickLineOption[] = [
  { token: 'bleeding', label: 'Bleeding on probing', detail: 'modifier', insert: 'bleeding' },
  { token: 'sup', label: 'Suppuration', detail: 'modifier', insert: 'sup' },
  { token: 'recession', label: 'Recession (mm)', detail: 'modifier', insert: 'recession' },
  { token: 'mobility', label: 'Mobility (1–3)', detail: 'modifier', insert: 'mobility' },
  { token: 'furcation', label: 'Furcation (1–3)', detail: 'modifier', insert: 'furcation' },
  { token: 'under', label: 'Fill empty sites under threshold', detail: 'modifier', insert: 'under' },
  { token: 'mgj', label: 'Mucogingival junction (mm)', detail: 'modifier', insert: 'mgj' },
];

const PERIO_SITE_OPTIONS: readonly QuickLineOption[] = [
  { token: 'mb', label: 'Mesio-buccal', detail: 'site', insert: 'mb' },
  { token: 'b', label: 'Buccal', detail: 'site', insert: 'b' },
  { token: 'db', label: 'Disto-buccal', detail: 'site', insert: 'db' },
  { token: 'ml', label: 'Mesio-lingual', detail: 'site', insert: 'ml' },
  { token: 'l', label: 'Lingual', detail: 'site', insert: 'l' },
  { token: 'dl', label: 'Disto-lingual', detail: 'site', insert: 'dl' },
];

const PERIO_DEPTH_OPTIONS: readonly QuickLineOption[] = [
  { token: '2', label: '2 mm pocket depth', detail: 'depth', insert: '2' },
  { token: '3', label: '3 mm pocket depth', detail: 'depth', insert: '3' },
  { token: '4', label: '4 mm pocket depth', detail: 'depth', insert: '4' },
  { token: '5', label: '5 mm pocket depth', detail: 'depth', insert: '5' },
  { token: '6', label: '6 mm pocket depth', detail: 'depth', insert: '6' },
];

const SURFACE_CONCEPTS = new Set(['r', 'resin', 'a', 'amalgam', 'restoration', 'filling', 's', 'sealant', 'caries', 'decay', 'defective']);
const MATERIAL_CONCEPTS = new Set(['c', 'crown', 'b', 'bridge', 'restoration', 'filling', 'veneer', 'retainer', 'pontic']);
const ALLOY_MATERIALS = new Set(['gold', 'pfm', 'porcelain_fused_to_metal']);
const ALL_STATES = new Set(['p', 'plan', 'planned', 'd', 'done', 'e', 'existing', 'c', 'condition', 'm', 'missing']);
const ALL_MATERIALS = new Set(['amalgam', 'composite', 'gold', 'porcelain', 'ceramic', 'pfm', 'porcelain_fused_to_metal', 'glass-ionomer', 'ionomer', 'gi', 'temp', 'temporary', 'unknown']);
const ALL_ALLOYS = new Set(['high-noble', 'high_noble', 'highnoble', 'noble', 'base']);
const ALL_REGIONS = new Set(['ur', 'ul', 'll', 'lr', 'q1', 'q2', 'q3', 'q4', 's1', 's2', 's3', 's4', 's5', 's6', 'upper', 'lower']);
const ALL_CONCEPT_TOKENS = new Set(CHART_CONCEPT_OPTIONS.map((o) => o.token));
const DELETE_TOKENS = new Set(['del', 'delete', 'eie', 'error']);

function sliceAtCaret(text: string, caret: number): TokenSlice {
  const safeCaret = Math.max(0, Math.min(caret, text.length));
  let start = safeCaret;
  while (start > 0 && !/\s/.test(text[start - 1])) start -= 1;
  let end = safeCaret;
  while (end < text.length && !/\s/.test(text[end])) end += 1;
  const before = text.slice(0, start).trim();
  const prior = before === '' ? [] : before.split(/\s+/);
  const prefix = text.slice(start, safeCaret);
  return { prior, prefix, start, end };
}

function isToothOrRange(token: string): boolean {
  return /^(?:[1-9]|[12]\d|3[0-2])(?:-(?:[1-9]|[12]\d|3[0-2]))?(?:\/[a-z]+)?$/i.test(token);
}

function isSurfacesToken(token: string): boolean {
  return /^[modblif]{1,6}$/i.test(token);
}

function dedupe(options: readonly QuickLineOption[]): QuickLineOption[] {
  const seen = new Set<string>();
  const out: QuickLineOption[] = [];
  for (const item of options) {
    if (seen.has(item.token)) continue;
    seen.add(item.token);
    out.push(item);
    if (out.length >= MAX_OPTIONS) break;
  }
  return out;
}

function suggestPerio(slice: TokenSlice, selection: readonly number[]): QuickLineHints {
  const lowerPrefix = slice.prefix.toLowerCase();
  if (lowerPrefix !== '') {
    const pool = [...PERIO_START_OPTIONS, ...PERIO_MODIFIER_OPTIONS, ...PERIO_SITE_OPTIONS];
    const matched = dedupe(
      pool.filter((o) => o.token.startsWith(lowerPrefix) || o.label.toLowerCase().includes(lowerPrefix)),
    );
    return {
      heading: `Perio completions for "${slice.prefix}"`,
      options: matched.length > 0 ? matched : PERIO_MODIFIER_OPTIONS.slice(0, 6),
    };
  }
  if (slice.prior.length === 0) {
    const selectedOptions: QuickLineOption[] =
      selection.length > 0
        ? [
            {
              token: selection.length === 1 ? String(selection[0]) : `${selection[0]}-${selection[selection.length - 1]}`,
              label: `Selected tooth ${selection.join(', ')}`,
              detail: 'target',
              insert: selection.length === 1 ? String(selection[0]) : `${selection[0]}-${selection[selection.length - 1]}`,
            },
          ]
        : [];
    return {
      heading: 'Perio quick line options',
      options: dedupe([...selectedOptions, ...PERIO_START_OPTIONS]),
    };
  }
  const hasDepth = slice.prior.some((token) => /^\d{1,2}$/.test(token) && Number(token) <= 15 && slice.prior.indexOf(token) > 0);
  const last = slice.prior[slice.prior.length - 1];
  if (!hasDepth) {
    return {
      heading: `Next after "${last}"`,
      options: dedupe([...PERIO_DEPTH_OPTIONS, ...PERIO_MODIFIER_OPTIONS.slice(0, 4), ...PERIO_SITE_OPTIONS.slice(0, 3)]),
    };
  }
  return {
    heading: `Modifiers after "${last}"`,
    options: dedupe(PERIO_MODIFIER_OPTIONS),
  };
}

function suggestChartPrefix(slice: TokenSlice, codes: readonly ProcedureCodePayload[]): QuickLineHints {
  const lower = slice.prefix.toLowerCase();
  const hasTarget = slice.prior.some((token) => isToothOrRange(token) || ALL_REGIONS.has(token.toLowerCase()));
  const codeMatches: QuickLineOption[] =
    lower.startsWith('d') && /^d\d*/.test(lower)
      ? codes
          .filter((code) => code.code.toLowerCase().startsWith(lower))
          .slice(0, 5)
          .map((code) => ({
            token: code.code,
            label: code.label,
            detail: 'CDT code',
            insert: code.code,
          }))
      : [];

  const pool: QuickLineOption[] = [
    ...codeMatches,
    ...(hasTarget && isSurfacesToken(lower) ? SURFACE_OPTIONS : []),
    ...CHART_CONCEPT_OPTIONS,
    ...MATERIAL_OPTIONS,
    ...ALLOY_OPTIONS,
    ...STATE_OPTIONS,
    ...MISSING_REASON_OPTIONS,
    ...REGION_OPTIONS,
  ];
  const starts = pool.filter((o) => o.token.toLowerCase().startsWith(lower));
  const contains = pool.filter((o) => !o.token.toLowerCase().startsWith(lower) && o.label.toLowerCase().includes(lower));
  return {
    heading: `Completions for "${slice.prefix}"`,
    options: dedupe([...starts, ...contains]),
  };
}

export function suggestQuickLineNext(input: QuickLineHintInput): QuickLineHints {
  const slice = sliceAtCaret(input.text, input.caret);
  if (input.perioTab) return suggestPerio(slice, input.selection);
  const codes = input.codes ?? [];
  if (slice.prefix !== '') return suggestChartPrefix(slice, codes);

  const lowerPrior = slice.prior.map((t) => t.toLowerCase());
  if (lowerPrior.length === 0) {
    if (input.selection.length > 0) {
      const label = input.selection.length === 1 ? `tooth ${input.selection[0]}` : `teeth ${input.selection.join(', ')}`;
      return {
        heading: `Next for selected ${label}`,
        options: dedupe([
          ...CHART_CONCEPT_OPTIONS.slice(0, 6),
          ...STATE_OPTIONS.slice(0, 4),
        ]),
      };
    }
    return {
      heading: 'Start a chart quick line',
      options: dedupe([
        { token: '14', label: 'Tooth number (1–32)', detail: 'target', insert: '14' },
        { token: '14-16', label: 'Tooth range', detail: 'target', insert: '14-16' },
        ...REGION_OPTIONS.slice(0, 4),
        { token: 'prophy', label: 'Prophylaxis', detail: 'procedure', insert: 'prophy' },
        { token: 'scaling', label: 'Scaling & root planing', detail: 'procedure', insert: 'scaling' },
        { token: 'maintenance', label: 'Perio maintenance', detail: 'procedure', insert: 'maintenance' },
        { token: '@', label: 'Jump to chart date (@YYYY-MM-DD)', detail: 'navigation', insert: '@' },
      ]),
    };
  }

  const last = slice.prior[slice.prior.length - 1];
  const hasDelete = lowerPrior.some((t) => DELETE_TOKENS.has(t));
  if (hasDelete) {
    return {
      heading: `Enter in error options after "${last}"`,
      options: dedupe([
        { token: 'reason', label: 'Add reason for entering in error', detail: 'modifier', insert: 'reason' },
        ...CHART_CONCEPT_OPTIONS.slice(0, 6),
      ]),
    };
  }

  const hasMissing = lowerPrior.includes('m') || lowerPrior.includes('missing');
  const hasMissingReason = lowerPrior.some((t) => MISSING_REASON_OPTIONS.some((o) => o.token === t));
  if (hasMissing && !hasMissingReason) {
    return {
      heading: `Missing reason after "${last}"`,
      options: dedupe(MISSING_REASON_OPTIONS),
    };
  }

  const hasAlloyMaterial = lowerPrior.some((t) => ALLOY_MATERIALS.has(t));
  const hasAlloy = lowerPrior.some((t) => ALL_ALLOYS.has(t));
  if (hasAlloyMaterial && !hasAlloy) {
    return {
      heading: `Alloy grade after "${last}"`,
      options: dedupe([...ALLOY_OPTIONS, ...STATE_OPTIONS.slice(0, 3)]),
    };
  }

  const hasSurfaceConcept = lowerPrior.some((t) => SURFACE_CONCEPTS.has(t));
  const hasSurfaces = lowerPrior.some((t) => isSurfacesToken(t) && !ALL_CONCEPT_TOKENS.has(t) && !ALL_STATES.has(t));
  if (hasSurfaceConcept && !hasSurfaces) {
    return {
      heading: `Surfaces or state after "${last}"`,
      options: dedupe([...SURFACE_OPTIONS.slice(0, 6), ...STATE_OPTIONS.slice(0, 3)]),
    };
  }

  const hasMaterialConcept = lowerPrior.some((t) => MATERIAL_CONCEPTS.has(t));
  const hasMaterial = lowerPrior.some((t) => ALL_MATERIALS.has(t));
  if (hasMaterialConcept && !hasMaterial) {
    return {
      heading: `Material or state after "${last}"`,
      options: dedupe([...MATERIAL_OPTIONS.slice(0, 6), ...STATE_OPTIONS.slice(0, 3)]),
    };
  }

  const hasConcept = lowerPrior.some((t) => ALL_CONCEPT_TOKENS.has(t) || /^d\d{4}$/i.test(t));
  const hasState = lowerPrior.some((t) => ALL_STATES.has(t));
  if (!hasConcept) {
    return {
      heading: `Procedure, finding, or surface after "${last}"`,
      options: dedupe([
        ...CHART_CONCEPT_OPTIONS.slice(0, 6),
        ...SURFACE_OPTIONS.slice(0, 3),
        ...STATE_OPTIONS.slice(0, 1),
      ]),
    };
  }

  if (!hasState) {
    return {
      heading: `State after "${last}"`,
      options: dedupe([
        ...STATE_OPTIONS.slice(0, 4),
        { token: 'phase 2', label: 'Plan in phase 2', detail: 'phase', insert: 'phase 2' },
      ]),
    };
  }

  return {
    heading: `Optional modifiers after "${last}"`,
    options: dedupe([
      { token: 'phase 2', label: 'Plan in phase 2', detail: 'phase', insert: 'phase 2' },
      ...MATERIAL_OPTIONS.slice(0, 4),
      ...STATE_OPTIONS.slice(0, 3),
    ]),
  };
}

export function applyQuickLineOption(
  text: string,
  caret: number,
  option: QuickLineOption,
): { text: string; caret: number } {
  const slice = sliceAtCaret(text, caret);
  const before = text.slice(0, slice.start);
  const after = text.slice(slice.end);
  const needsLeadingSpace = before.length > 0 && !/\s$/.test(before);
  const needsTrailingSpace = option.insert !== '@' && (after.length === 0 || !/^\s/.test(after));
  const inserted = `${needsLeadingSpace ? ' ' : ''}${option.insert}${needsTrailingSpace ? ' ' : ''}`;
  const nextText = before + inserted + after;
  return { text: nextText, caret: before.length + inserted.length };
}
