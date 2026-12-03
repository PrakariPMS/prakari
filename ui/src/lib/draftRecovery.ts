const DRAFT_PREFIX = 'prakari:draft:';

export type NoteDraftRecord = {
  userId: string;
  chartId: string;
  kind: 'note';
  sections: Record<string, string>;
  body: string;
  teeth: string[];
  appointmentId: string | null;
  idempotencyKey: string;
  failedError: string | null;
  updatedAt: number;
};

function storageKey(userId: string, chartId: string, kind: NoteDraftRecord['kind']): string {
  return `${DRAFT_PREFIX}${userId}:${chartId}:${kind}`;
}

function getStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.sessionStorage : null;
  } catch {
    return null;
  }
}

export function saveNoteDraft(record: NoteDraftRecord): void {
  const store = getStorage();
  if (store === null || record.userId === '' || record.chartId === '') return;
  try {
    store.setItem(storageKey(record.userId, record.chartId, record.kind), JSON.stringify(record));
  } catch {
    // ignore quota errors
  }
}

export function loadNoteDraft(userId: string, chartId: string): NoteDraftRecord | null {
  const store = getStorage();
  if (store === null || userId === '' || chartId === '') return null;
  try {
    const raw = store.getItem(storageKey(userId, chartId, 'note'));
    if (raw === null) return null;
    const parsed = JSON.parse(raw) as Partial<NoteDraftRecord>;
    if (
      parsed.userId !== userId ||
      parsed.chartId !== chartId ||
      parsed.kind !== 'note' ||
      typeof parsed.idempotencyKey !== 'string' ||
      parsed.idempotencyKey === '' ||
      typeof parsed.sections !== 'object' ||
      parsed.sections === null
    ) {
      return null;
    }
    return {
      userId: parsed.userId,
      chartId: parsed.chartId,
      kind: 'note',
      sections: parsed.sections as Record<string, string>,
      body: typeof parsed.body === 'string' ? parsed.body : '',
      teeth: Array.isArray(parsed.teeth) ? parsed.teeth.filter((t): t is string => typeof t === 'string') : [],
      appointmentId: typeof parsed.appointmentId === 'string' ? parsed.appointmentId : null,
      idempotencyKey: parsed.idempotencyKey,
      failedError: typeof parsed.failedError === 'string' ? parsed.failedError : null,
      updatedAt: typeof parsed.updatedAt === 'number' ? parsed.updatedAt : Date.now(),
    };
  } catch {
    return null;
  }
}

export function clearNoteDraft(userId: string, chartId: string): void {
  const store = getStorage();
  if (store === null || userId === '' || chartId === '') return;
  try {
    store.removeItem(storageKey(userId, chartId, 'note'));
  } catch {
    // ignore storage errors
  }
}

export function clearAllDrafts(): void {
  const store = getStorage();
  if (store === null) return;
  try {
    const keys: string[] = [];
    for (let i = 0; i < store.length; i += 1) {
      const key = store.key(i);
      if (key !== null && key.startsWith(DRAFT_PREFIX)) keys.push(key);
    }
    for (const key of keys) store.removeItem(key);
  } catch {
    // ignore storage errors
  }
}

export function clearDraftsExceptUser(activeUserId: string): void {
  const store = getStorage();
  if (store === null) return;
  try {
    const keepPrefix = `${DRAFT_PREFIX}${activeUserId}:`;
    const keys: string[] = [];
    for (let i = 0; i < store.length; i += 1) {
      const key = store.key(i);
      if (key !== null && key.startsWith(DRAFT_PREFIX) && !key.startsWith(keepPrefix)) {
        keys.push(key);
      }
    }
    for (const key of keys) store.removeItem(key);
  } catch {
    // ignore storage errors
  }
}
