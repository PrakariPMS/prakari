export type ToastHold = { pointer: boolean; focus: boolean; deadline: number | null };

export function toastHold(
  state: ToastHold,
  source: 'pointer' | 'focus',
  held: boolean,
  now: number,
  timeout: number,
): ToastHold {
  const next = { ...state, [source]: held };
  return { ...next, deadline: next.pointer || next.focus ? null : now + timeout };
}
