export type PerioProbePrefs = {
  skipImplants: boolean;
  alternateRecession: boolean;
};

export const DEFAULT_PROBE_PREFS: PerioProbePrefs = { skipImplants: false, alternateRecession: false };

function key(userId: string): string {
  return `prakari.perio-probe.${userId}`;
}

export function parseProbePrefs(raw: string | null): PerioProbePrefs {
  if (raw === null) return DEFAULT_PROBE_PREFS;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return DEFAULT_PROBE_PREFS;
    const { skipImplants, alternateRecession } = value as Record<string, unknown>;
    return { skipImplants: skipImplants === true, alternateRecession: alternateRecession === true };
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
