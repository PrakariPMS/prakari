import type { LabPayload, SetLabRequest } from '../api/types.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm } from './notes.ts';

export class SetupLabsRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'SetupLabsRefused';
  }
}

export const PROMPT_LABS = 'Labs';
export const PROMPT_LAB_NAME = 'Lab name';
export const PROMPT_LAB_PHONE = 'Lab phone (optional)';
export const PROMPT_LAB_TURNAROUND = 'Turnaround business days (1 to 60)';
export const PROMPT_ADD_LAB = 'Add lab';
export const PROMPT_UPDATE_LAB = 'Update lab';
export const LAB_NAME_REQUIRED = 'Enter the name of the lab.';
export const LAB_TURNAROUND_RANGE = 'Turnaround must be 1 to 60 business days.';

const ADD = 'add';
const OPTION_KEYS = 9;
const MIN_TURNAROUND = 1;
const MAX_TURNAROUND = 60;
const SEPARATOR = ' \u00B7 ';

export type LabBody = Omit<SetLabRequest, 'idempotency_key'>;

export type SetupLabsFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  read(): Promise<readonly LabPayload[]>;
  save(body: LabBody): Promise<void>;
};

function numbered(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

function turnaroundText(days: number): string {
  return `${days} ${days === 1 ? 'business day' : 'business days'}`;
}

function phonePhrase(phone: string | null): string {
  return phone === null ? 'no phone' : `phone ${phone}`;
}

function labDescription(lab: LabPayload): string {
  const turnaround = turnaroundText(lab.turnaround_business_days);
  return lab.phone === null ? turnaround : `${lab.phone}${SEPARATOR}${turnaround}`;
}

function listOptions(labs: readonly LabPayload[]): SelectOption[] {
  const rows = labs.map((lab, index): SelectOption => ({
    id: lab.id,
    label: lab.name,
    description: labDescription(lab),
    key: numbered(index),
    glyph: 'rows',
  }));
  return [{ id: ADD, label: 'Add lab\u2026', key: 'a', glyph: 'rows' }, ...rows];
}

function parseTurnaround(raw: string): number {
  const days = Number(raw);
  if (!Number.isInteger(days) || days < MIN_TURNAROUND || days > MAX_TURNAROUND) {
    throw new SetupLabsRefused(LAB_TURNAROUND_RANGE);
  }
  return days;
}

function optionalPhone(text: string): string | null {
  const trimmed = text.trim();
  return trimmed === '' ? null : trimmed;
}

async function addLab(flow: SetupLabsFlow): Promise<string> {
  const name = (await flow.menu.input(PROMPT_LAB_NAME)).trim();
  if (name === '') throw new SetupLabsRefused(LAB_NAME_REQUIRED);
  const phone = optionalPhone(await flow.menu.input(PROMPT_LAB_PHONE));
  const turnaround = parseTurnaround(await flow.menu.typed(PROMPT_LAB_TURNAROUND, { kind: 'number' }));
  await confirm(flow, PROMPT_ADD_LAB, `Add ${name}, ${phonePhrase(phone)}, turnaround ${turnaroundText(turnaround)}?`);
  await flow.save({ name, phone, turnaround_business_days: turnaround });
  return `Added ${name} (${turnaroundText(turnaround)}).`;
}

async function updateLab(flow: SetupLabsFlow, lab: LabPayload): Promise<string> {
  const phone = optionalPhone(await flow.menu.input(PROMPT_LAB_PHONE, { initial: lab.phone ?? '' }));
  const raw = await flow.menu.typed(PROMPT_LAB_TURNAROUND, {
    kind: 'number',
    optional: true,
    blankHint: `Press Enter to keep ${lab.turnaround_business_days}.`,
  });
  const turnaround = raw === null ? lab.turnaround_business_days : parseTurnaround(raw);
  await confirm(
    flow,
    PROMPT_UPDATE_LAB,
    `Update ${lab.name}: ${phonePhrase(phone)}, turnaround ${turnaroundText(turnaround)}?`,
  );
  await flow.save({ name: lab.name, phone, turnaround_business_days: turnaround });
  return `Updated ${lab.name} (${turnaroundText(turnaround)}).`;
}

export async function runLabs(flow: SetupLabsFlow): Promise<string> {
  const labs = await flow.menu.wait(flow.read());
  const chosen = await ask(flow, listOptions(labs), PROMPT_LABS);
  if (chosen === ADD) return addLab(flow);
  const lab = labs.find((row) => row.id === chosen);
  if (lab === undefined) throw new MenuCancel();
  return updateLab(flow, lab);
}
