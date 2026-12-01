import type { ReferralSourcePayload, SetReferralSourceRequest } from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, type NoteFlow } from './notes.ts';

export class ReferralRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ReferralRefused';
  }
}

export const PROMPT_SOURCE = 'How did they hear about us?';
export const PROMPT_NOTE = 'Anything else they mentioned (optional)';
export const PROMPT_SET_REFERRAL = 'Set referral source';
export const PROMPT_SOURCES = 'Referral sources';
export const PROMPT_SOURCE_NAME = 'Referral source name';
export const PROMPT_NEW_NAME = 'New name';
export const PROMPT_ADD_SOURCE = 'Add referral source';
export const PROMPT_RENAME_SOURCE = 'Rename referral source';
export const PROMPT_RETIRE_SOURCE = 'Retire referral source';
export const PROMPT_RESTORE_SOURCE = 'Restore referral source';
export const NAME_REQUIRED = 'Name the referral source.';

const NOT_ASKED = 'none';
const ADD = 'add';
const RENAME = 'rename';
const RETIRE = 'retire';
const RESTORE = 'restore';
const OPTION_KEYS = 9;

export type ReferralChoice = { sourceId: string; sourceName: string; note: string | null };

export type ReferralBody = { referral_source_id: string | null; note: string | null };

export type SourceBody = Omit<SetReferralSourceRequest, 'idempotency_key'>;

export type ReferralAsker = { menu: NoteFlow['menu'] };

export type ReferralFlow = ReferralAsker & {
  patientName: string;
  sources(): Promise<readonly ReferralSourcePayload[]>;
  save(body: ReferralBody): Promise<void>;
};

export type SourcesFlow = ReferralAsker & {
  read(): Promise<readonly ReferralSourcePayload[]>;
  save(body: SourceBody): Promise<void>;
};

function numbered(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

export function sourceOptions(sources: readonly ReferralSourcePayload[]): SelectOption[] {
  const live = sources.filter((source) => !source.retired);
  return [
    ...live.map((source, index) => ({ id: source.id, label: source.name, key: numbered(index), glyph: 'user' as const })),
    { id: NOT_ASKED, label: 'Not asked', key: 'n', glyph: 'x' },
  ];
}

export function referralPhrase(choice: ReferralChoice): string {
  return choice.note === null ? choice.sourceName : `${choice.sourceName} (also: ${choice.note})`;
}

export async function askReferral(
  flow: ReferralAsker,
  sources: readonly ReferralSourcePayload[],
): Promise<ReferralChoice | null> {
  const chosen = await ask(flow, sourceOptions(sources), PROMPT_SOURCE);
  if (chosen === NOT_ASKED) return null;
  const source = sources.find((row) => row.id === chosen);
  if (source === undefined) throw new MenuCancel();
  const note = (await flow.menu.input(PROMPT_NOTE)).trim();
  return { sourceId: source.id, sourceName: source.name, note: note === '' ? null : note };
}

export async function runPatientReferral(flow: ReferralFlow): Promise<string> {
  const choice = await askReferral(flow, await flow.menu.wait(flow.sources()));
  if (choice === null) {
    await confirm(flow, PROMPT_SET_REFERRAL, `Clear ${flow.patientName}'s referral source?`);
    await flow.save({ referral_source_id: null, note: null });
    return `Cleared the referral source for ${flow.patientName}.`;
  }
  await confirm(
    flow,
    PROMPT_SET_REFERRAL,
    `Set ${flow.patientName}'s referral source to ${referralPhrase(choice)}?`,
  );
  await flow.save({ referral_source_id: choice.sourceId, note: choice.note });
  return `Set referral source for ${flow.patientName}.`;
}

function listOptions(sources: readonly ReferralSourcePayload[]): SelectOption[] {
  const rows = sources.map((source, index): SelectOption => {
    const row: SelectOption = { id: source.id, label: source.name, key: numbered(index), glyph: 'rows' };
    if (source.retired) row.description = 'Retired';
    return row;
  });
  return [{ id: ADD, label: 'Add source…', key: 'a', glyph: 'user' }, ...rows];
}

function changeOptions(source: ReferralSourcePayload): SelectOption[] {
  const rename: SelectOption = { id: RENAME, label: 'Rename…', key: 'r', glyph: 'rows' };
  if (source.retired) return [rename, { id: RESTORE, label: 'Restore', key: 'u', glyph: 'undo' }];
  return [rename, { id: RETIRE, label: 'Retire', key: 't', glyph: 'x' }];
}

async function askName(flow: ReferralAsker, prompt: string): Promise<string> {
  const name = (await flow.menu.input(prompt)).trim();
  if (name === '') throw new ReferralRefused(NAME_REQUIRED);
  return name;
}

async function addSource(flow: SourcesFlow): Promise<string> {
  const name = await askName(flow, PROMPT_SOURCE_NAME);
  await confirm(flow, PROMPT_ADD_SOURCE, `Add “${name}” to the referral sources?`);
  await flow.save({ name, retired: false });
  return `Added “${name}” to the referral sources.`;
}

async function renameSource(flow: SourcesFlow, source: ReferralSourcePayload): Promise<string> {
  const name = await askName(flow, PROMPT_NEW_NAME);
  await confirm(flow, PROMPT_RENAME_SOURCE, `Rename “${source.name}” to “${name}”?`);
  await flow.save({ id: source.id, name, retired: source.retired });
  return `Renamed “${source.name}” to “${name}”.`;
}

async function retireSource(flow: SourcesFlow, source: ReferralSourcePayload): Promise<string> {
  await confirm(
    flow,
    PROMPT_RETIRE_SOURCE,
    `Retire “${source.name}”? Patients who already have it keep it.`,
  );
  await flow.save({ id: source.id, name: source.name, retired: true });
  return `Retired “${source.name}”.`;
}

async function restoreSource(flow: SourcesFlow, source: ReferralSourcePayload): Promise<string> {
  await confirm(flow, PROMPT_RESTORE_SOURCE, `Restore “${source.name}”?`);
  await flow.save({ id: source.id, name: source.name, retired: false });
  return `Restored “${source.name}”.`;
}

export async function runReferralSources(flow: SourcesFlow): Promise<string> {
  const sources = await flow.menu.wait(flow.read());
  const chosen = await ask(flow, listOptions(sources), PROMPT_SOURCES);
  if (chosen === ADD) return addSource(flow);
  const source = sources.find((row) => row.id === chosen);
  if (source === undefined) throw new MenuCancel();
  const action = await ask(flow, changeOptions(source), source.name);
  if (action === RENAME) return renameSource(flow, source);
  if (action === RETIRE) return retireSource(flow, source);
  return restoreSource(flow, source);
}
