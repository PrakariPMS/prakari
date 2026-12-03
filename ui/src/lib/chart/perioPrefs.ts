import {
  isValidProbePass,
  STANDARD_PASSES,
  type ProbePass,
  type ProbeScript,
  type ProbeScriptId,
} from './probePath.ts';

export type PerioProbePrefs = {
  skipImplants: boolean;
  alternateRecession: boolean;
  scriptId: ProbeScriptId;
  customPasses: ProbePass[];
};

const VALID_SCRIPT_IDS = new Set<ProbeScriptId>(['standard', 'arch_bl', 'quadrant', 'custom']);

export const DEFAULT_PROBE_PREFS: PerioProbePrefs = {
  skipImplants: false,
  alternateRecession: false,
  scriptId: 'standard',
  customPasses: STANDARD_PASSES.map((pass) => ({ ...pass })),
};

function key(userId: string): string {
  return `prakari.perio-probe.${userId}`;
}

function parseCustomPasses(raw: unknown): ProbePass[] {
  if (!Array.isArray(raw)) return STANDARD_PASSES.map((pass) => ({ ...pass }));
  const parsed: ProbePass[] = [];
  for (const item of raw) {
    if (typeof item !== 'object' || item === null) continue;
    const candidate = item as Record<string, unknown>;
    const pass: ProbePass = {
      band: candidate.band === 'lingual' ? 'lingual' : 'buccal',
      first: typeof candidate.first === 'number' ? candidate.first : 0,
      last: typeof candidate.last === 'number' ? candidate.last : 0,
    };
    if ((candidate.band === 'buccal' || candidate.band === 'lingual') && isValidProbePass(pass)) {
      parsed.push(pass);
    }
  }
  return parsed.length > 0 ? parsed : STANDARD_PASSES.map((pass) => ({ ...pass }));
}

export function scriptFromPrefs(prefs: PerioProbePrefs): ProbeScript {
  return prefs.scriptId === 'custom'
    ? { id: 'custom', customPasses: prefs.customPasses }
    : { id: prefs.scriptId };
}

export function parseProbePrefs(raw: string | null): PerioProbePrefs {
  if (raw === null) return DEFAULT_PROBE_PREFS;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return DEFAULT_PROBE_PREFS;
    const { skipImplants, alternateRecession, scriptId, customPasses } = value as Record<string, unknown>;
    const resolvedScript: ProbeScriptId =
      typeof scriptId === 'string' && VALID_SCRIPT_IDS.has(scriptId as ProbeScriptId)
        ? (scriptId as ProbeScriptId)
        : 'standard';
    return {
      skipImplants: skipImplants === true,
      alternateRecession: alternateRecession === true,
      scriptId: resolvedScript,
      customPasses: parseCustomPasses(customPasses),
    };
  } catch {
    return DEFAULT_PROBE_PREFS;
  }
}

export function loadProbePrefs(userId: string, storage: () => Storage = () => localStorage): PerioProbePrefs {
  try {
    return parseProbePrefs(storage().getItem(key(userId)));
  } catch {
    return DEFAULT_PROBE_PREFS;
  }
}

export function saveProbePrefs(
  userId: string,
  prefs: PerioProbePrefs,
  storage: () => Storage = () => localStorage,
): void {
  try {
    storage().setItem(key(userId), JSON.stringify(prefs));
  } catch {
    return;
  }
}
