import type { IdleLockPayload, SetIdleLockRequest } from '../api/types.ts';
import type { MenuSurface } from './controller.ts';
import { confirmWith } from './register.ts';

export class IdleLockStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'IdleLockStopped';
  }
}

export const MIN_IDLE_LOCK_MINUTES = 1;
export const MAX_IDLE_LOCK_MINUTES = 30;
export const IDLE_LOCK_RANGE_REFUSAL = 'The idle lock must be between 1 and 30 minutes.';

const PROMPT_MINUTES = 'Idle lock minutes (1\u201330)';
const SAVE = 'save';

export type IdleLockFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  save: (body: SetIdleLockRequest) => Promise<IdleLockPayload>;
  newKey: () => string;
};

function minuteUnit(minutes: number): string {
  return minutes === 1 ? 'minute' : 'minutes';
}

export function idleLockToast(minutes: number): string {
  return `Idle lock set to ${minutes} ${minuteUnit(minutes)}.`;
}

export async function runSetIdleLock(flow: IdleLockFlow): Promise<IdleLockPayload> {
  await Promise.resolve();
  const raw = await flow.menu.typed(PROMPT_MINUTES, { kind: 'number' });
  const minutes = Number(raw);
  if (!Number.isInteger(minutes) || minutes < MIN_IDLE_LOCK_MINUTES || minutes > MAX_IDLE_LOCK_MINUTES) {
    throw new IdleLockStopped(IDLE_LOCK_RANGE_REFUSAL);
  }
  const span = `${minutes} ${minuteUnit(minutes)}`;
  await confirmWith(
    flow,
    { id: SAVE, label: `Set idle lock to ${span}`, glyph: 'check' },
    `Lock idle workstations after ${span}?`,
  );
  return flow.save({ idempotency_key: flow.newKey(), minutes });
}
