import type { ChartEntryPayload, CoreCommandPayload, DocumentKindPayload, OfficeProviderPayload } from '../api/types.ts';
import { documentKindLabel } from '../labels.ts';
import { recallDay } from '../chart/banner.ts';
import { entryDateOf } from '../chart/entryDate.ts';
import { formatChartTeeth } from './chart.ts';
import { MenuCancel, type MenuController, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class ImageRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'ImageRefused';
  }
}

export type ImageFlow = {
  menu: Pick<MenuController, 'select' | 'input'> & Pick<MenuSurface, 'wait'>;
  files(): Promise<string[]>;
  providers(): Promise<OfficeProviderPayload[]>;
  entries(): readonly ChartEntryPayload[];
  teeth: readonly number[];
  providerId: string;
  today(): string;
  post(command: CoreCommandPayload, notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_FILE = 'File';
export const PROMPT_KIND = 'Kind';
export const PROMPT_TOOTH = 'Tooth';
export const PROMPT_PROCEDURE = 'Procedure';
export const PROMPT_DATE = 'Acquired on';
export const PROMPT_PROVIDER = 'Provider';
export const PROMPT_CONFIRM = 'File image';
export const NO_NEW_FILES = "No new files in the patient's folder.";
export const NO_TOOTH = 'Choose at least one tooth.';
export const NO_PROVIDER = 'No provider to attribute this file to.';
export const DATE_REFUSAL = 'Enter the acquired-on day as YYYY-MM-DD.';

const OPTION_KEYS = 9;
const NONE = 'none';
const COMPLETED = 'completed';
const FIRST_TOOTH = 1;
const LAST_TOOTH = 32;

const KINDS: readonly (readonly [DocumentKindPayload, string, string])[] = [
  ['radiograph', 'r', 'Radiograph'],
  ['photo', 'p', 'Photo'],
  ['scan', 's', 'Scan'],
  ['form', 'f', 'Form'],
  ['perio_chart', 'c', 'Periodontal chart'],
  ['narrative', 'n', 'Narrative'],
  ['cbct', 'b', 'CBCT volume'],
  ['other', 'o', 'Other'],
];

const kindOptions: SelectOption[] = KINDS.map(([id, key, label]) => ({ id, key, label, glyph: 'rows' }));

const toothOptions: SelectOption[] = Array.from({ length: LAST_TOOTH - FIRST_TOOTH + 1 }, (_, index) => ({
  id: String(index + FIRST_TOOTH),
  label: `#${index + FIRST_TOOTH}`,
}));

function keyFor(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

function fileName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

function completedOn(entries: readonly ChartEntryPayload[], teeth: readonly string[]): ChartEntryPayload[] {
  return entries
    .filter((entry) => entry.stream === 'procedure' && entry.status === COMPLETED)
    .filter((entry) => entry.tooth !== null && teeth.includes(entry.tooth))
    .sort((left, right) => right.date.localeCompare(left.date) || right.position - left.position);
}

function toothText(teeth: readonly string[]): string {
  const numbers = teeth.map(Number);
  return teeth.length === 1 ? `tooth ${teeth[0]}` : `teeth ${formatChartTeeth(numbers)}`;
}

function visitProviderFirst(providers: readonly OfficeProviderPayload[], providerId: string): OfficeProviderPayload[] {
  const visit = providers.filter((provider) => provider.id === providerId);
  return [...visit, ...providers.filter((provider) => provider.id !== providerId)];
}

async function chooseTeeth(flow: ImageFlow): Promise<string[]> {
  if (flow.teeth.length > 0) return flow.teeth.map(String);
  const picked = await flow.menu.select(toothOptions, { multiple: true, prompt: PROMPT_TOOTH });
  const chosen = typeof picked === 'string' ? [picked] : [...picked];
  if (chosen.length === 0) throw new ImageRefused(NO_TOOTH);
  return chosen.sort((left, right) => Number(left) - Number(right));
}

async function chooseProcedure(flow: ImageFlow, teeth: readonly string[]): Promise<ChartEntryPayload | null> {
  const procedures = completedOn(flow.entries(), teeth);
  const today = flow.today();
  const options: SelectOption[] = procedures.map((entry, index) => ({
    id: entry.id,
    label: `${entry.label} · #${entry.tooth} · ${recallDay(entry.date, today)}`,
    key: keyFor(index),
    glyph: 'rows',
  }));
  options.push({ id: NONE, label: 'None', key: 'n', glyph: 'rows' });
  const chosen = await ask(flow, options, PROMPT_PROCEDURE);
  return procedures.find((entry) => entry.id === chosen) ?? null;
}

async function chooseProvider(flow: ImageFlow): Promise<OfficeProviderPayload> {
  const providers = visitProviderFirst(await flow.menu.wait(flow.providers()), flow.providerId);
  if (providers.length === 0) throw new ImageRefused(NO_PROVIDER);
  const options: SelectOption[] = providers.map((provider, index) => ({
    id: provider.id,
    label: provider.name,
    key: keyFor(index),
    glyph: 'rows',
  }));
  const chosen = await ask(flow, options, PROMPT_PROVIDER);
  const provider = providers.find((candidate) => candidate.id === chosen);
  if (provider === undefined) throw new MenuCancel();
  return provider;
}

export async function runAttachImage(flow: ImageFlow): Promise<void> {
  const files = await flow.menu.wait(flow.files());
  if (files.length === 0) throw new ImageRefused(NO_NEW_FILES);
  const fileOptions: SelectOption[] = files.map((path, index) => ({
    id: path,
    label: fileName(path),
    key: keyFor(index),
    glyph: 'rows',
  }));
  const path = await ask(flow, fileOptions, PROMPT_FILE);
  const kind = (await ask(flow, kindOptions, PROMPT_KIND)) as DocumentKindPayload;
  const teeth = await chooseTeeth(flow);
  const procedure = await chooseProcedure(flow, teeth);
  const dayText = await flow.menu.input(PROMPT_DATE, { initial: flow.today() });
  const day = entryDateOf(dayText);
  if (day === null) throw new ImageRefused(DATE_REFUSAL);
  const provider = await chooseProvider(flow);
  const name = fileName(path);
  const procedureText = procedure === null ? 'no procedure' : `procedure ${procedure.label}`;
  await confirm(
    flow,
    PROMPT_CONFIRM,
    `File ${name} for ${flow.patientName}: ${documentKindLabel(kind)}, ${toothText(teeth)}, ${procedureText}, by ${provider.name}, acquired ${recallDay(day, flow.today())}?`,
  );
  const command: CoreCommandPayload = {
    command: 'register_document',
    relative_path: path,
    kind,
    teeth,
    provider_id: provider.id,
    acquired_on: day,
  };
  if (procedure !== null) command.procedure_id = procedure.id;
  await flow.post(command, `Filed ${name} for ${flow.patientName}`);
}
