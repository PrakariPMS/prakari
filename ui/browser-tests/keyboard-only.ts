export const POINTER_EVENTS_KEY = '__abPointerEvents';

export type PointerEvidence = { type: string; target: string };

export const CLEAR_POINTER_EVENTS = `(() => { sessionStorage.removeItem(${JSON.stringify(POINTER_EVENTS_KEY)}); return true; })()`;

export const READ_POINTER_EVENTS = `(() => sessionStorage.getItem(${JSON.stringify(POINTER_EVENTS_KEY)}) || '[]')()`;

export function parsePointerEvents(raw: unknown): PointerEvidence[] {
  if (typeof raw !== 'string') throw new Error(`pointer event log is not a string: ${JSON.stringify(raw)}`);
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) throw new Error(`pointer event log is not a list: ${raw}`);
  return parsed as PointerEvidence[];
}

export function pointerHelperMessage(helper: string): string {
  return `${helper} is not available in keyboard-only mode; drive the screen with keys`;
}

export function pointerReport(events: PointerEvidence[]): string | null {
  const first = events[0];
  if (first === undefined) return null;
  return `keyboard-only test saw ${events.length} pointer event${events.length === 1 ? '' : 's'}; first was ${first.type} on ${first.target}`;
}
