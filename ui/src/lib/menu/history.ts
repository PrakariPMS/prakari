import type { CoreCommandPayload, HistoryEntryPayload, HistoryKindPayload, MedicalHistoryPayload } from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class HistoryRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'HistoryRefused';
  }
}

export type HistoryFlow = {
  menu: NoteFlow['menu'];
  readHistory(): Promise<MedicalHistoryPayload>;
  post(command: CoreCommandPayload): Promise<void>;
  patientName: string;
  appointmentId: string | null;
};

type Listed = { kind: HistoryKindPayload; entry: HistoryEntryPayload };

export type RiskFlagChoice = { id: string; label: string; prompt: string; required: string | null };

export const RISK_FLAG_CHOICES: readonly RiskFlagChoice[] = [
  { id: 'asa', label: 'ASA class', prompt: 'Class', required: 'Enter the ASA class, I to VI.' },
  { id: 'pregnancy', label: 'Pregnancy', prompt: 'Due date or weeks', required: null },
  { id: 'premedication', label: 'Premedication', prompt: 'Regimen', required: 'Enter the premedication regimen.' },
  { id: 'anticoagulant', label: 'Anticoagulant', prompt: 'Drug', required: null },
  { id: 'bisphosphonate', label: 'Bisphosphonate', prompt: 'Drug', required: null },
  { id: 'immunosuppression', label: 'Immunosuppression', prompt: 'Cause', required: null },
  { id: 'prosthetic_joint', label: 'Prosthetic joint', prompt: 'Joint and year', required: null },
  {
    id: 'tobacco',
    label: 'Tobacco',
    prompt: 'Tobacco use',
    required: 'Enter the tobacco use: never, former, <10/day or 10+/day.',
  },
  {
    id: 'diabetes',
    label: 'Diabetes',
    prompt: 'HbA1c percent, none or hba1c unknown',
    required: 'Enter none, hba1c unknown, or the HbA1c percent, for example 7.2.',
  },
];

export const PROMPT_ALLERGEN = 'Allergen';
export const PROMPT_REACTION = 'Reaction';
export const PROMPT_MEDICATION = 'Medication';
export const PROMPT_DOSAGE = 'Dosage';
export const PROMPT_SOURCE = 'Source';
export const PROMPT_REASON = 'Reason';
export const PROMPT_RECORD_ALLERGY = 'Record allergy';
export const PROMPT_RECORD_MEDICATION = 'Record medication';
export const PROMPT_NO_KNOWN_ALLERGIES = 'No known allergies';
export const PROMPT_REVIEWED = 'Reviewed';
export const PROMPT_PATIENT_CONFIRMED = 'Patient confirmed';
export const CONFIRMED_BY_THE_PATIENT = 'The patient confirmed the lists';
export const REVIEWED_WITHOUT_THE_PATIENT = 'Reviewed without the patient';
export const PROMPT_SAVE_CORRECTION = 'Save correction';
export const PROMPT_ENTER_IN_ERROR = 'Entered in error';
export const PROMPT_PICK_TO_CORRECT = 'Entry to correct';
export const PROMPT_PICK_ERROR = 'Entry entered in error';
export const PROMPT_PICK_ENDED = 'Entry that has ended';
export const PROMPT_BLOOD_PRESSURE = 'Blood pressure';
export const PROMPT_PULSE = 'Pulse';
export const PROMPT_PICK_FLAG = 'Risk flag';
export const PROMPT_RECORD_VITALS = 'Record vitals';
export const PROMPT_RECORD_RISK_FLAG = 'Record risk flag';
export const PROMPT_PREMED_TAKEN = 'Premed taken';
export const PROMPT_END = 'End entry';
export const PROMPT_SIGNER_NAME = 'Signed by';
export const PROMPT_ACK_NOTE = 'Acknowledgment note (optional)';
export const PROMPT_ACKNOWLEDGE = 'Record acknowledgment';
export const NEEDS_SIGNER_NAME = 'Enter the name of the person who signed.';
export const NEEDS_A_BLOOD_PRESSURE = 'Enter the blood pressure, such as 120/80.';
export const NOTHING_ENDED = 'There is no history entry to end.';
export const NEEDS_AN_ALLERGEN = 'Name the allergen.';
export const NEEDS_A_MEDICATION = 'Name the medication.';
export const NEEDS_A_REASON = 'A reason is required.';
export const NOTHING_TO_CORRECT = 'There is no history entry to correct.';
export const NOTHING_IN_ERROR = 'There is no history entry to mark as entered in error.';
export const REVIEWED_LISTS: readonly HistoryKindPayload[] = ['allergy', 'medication', 'risk_flag'];

const KIND_LABEL: Readonly<Record<string, string>> = {
  allergy: 'Allergy',
  medication: 'Medication',
  risk_flag: 'Risk flag',
  vital_sign: 'Vitals',
};
const PREMEDICATION = 'premedication';

function flagChoice(id: string): RiskFlagChoice | undefined {
  return RISK_FLAG_CHOICES.find((choice) => choice.id === id);
}

function entryName(kind: HistoryKindPayload, entry: HistoryEntryPayload): string {
  return kind === 'risk_flag' ? (flagChoice(entry.name)?.label ?? entry.name) : entry.name;
}

function detailOrNull(text: string): string | null {
  const trimmed = text.trim();
  return trimmed === '' ? null : trimmed;
}

function listed(history: MedicalHistoryPayload, action: 'revise' | 'enter_in_error' | 'inactivate'): Listed[] {
  const found: Listed[] = [
    ...history.allergies.map((entry): Listed => ({ kind: 'allergy', entry })),
    ...history.medications.map((entry): Listed => ({ kind: 'medication', entry })),
    ...history.risk_flags.map((entry): Listed => ({ kind: 'risk_flag', entry })),
    ...history.vitals.map((entry): Listed => ({ kind: 'vital_sign', entry })),
  ];
  return found.filter(({ entry }) => entry.allowed_actions.includes(action));
}

export function entryOption({ kind, entry }: Listed): SelectOption {
  const pulse = kind === 'vital_sign' ? 'pulse ' : '';
  const detail = entry.detail === null ? '' : ` · ${pulse}${entry.detail}`;
  return { id: entry.id, label: `${KIND_LABEL[kind]} · ${entryName(kind, entry)}${detail}`, glyph: 'rows' };
}

async function pick(flow: HistoryFlow, found: readonly Listed[], prompt: string, empty: string): Promise<Listed> {
  if (found.length === 0) throw new HistoryRefused(empty);
  const chosen = await ask(flow, found.map(entryOption), prompt);
  const match = found.find(({ entry }) => entry.id === chosen);
  if (match === undefined) throw new MenuCancel();
  return match;
}

async function askReason(flow: HistoryFlow): Promise<string> {
  const reason = (await flow.menu.input(PROMPT_REASON)).trim();
  if (reason === '') throw new HistoryRefused(NEEDS_A_REASON);
  return reason;
}

async function runRecord(
  flow: HistoryFlow,
  kind: HistoryKindPayload,
  prompts: { name: string; detail: string; source?: string; refusal: string; save: string; noun: string },
): Promise<void> {
  const name = (await flow.menu.input(prompts.name)).trim();
  if (name === '') throw new HistoryRefused(prompts.refusal);
  const detail = detailOrNull(await flow.menu.input(prompts.detail));
  const source = prompts.source === undefined ? null : detailOrNull(await flow.menu.input(prompts.source));
  await confirm(flow, prompts.save, `Record ${prompts.noun} ${name} for ${flow.patientName}?`);
  const command: CoreCommandPayload = { command: 'record_history', kind, name, detail };
  await flow.post(source === null ? command : { ...command, source });
}

export function runAllergy(flow: HistoryFlow): Promise<void> {
  return runRecord(flow, 'allergy', {
    name: PROMPT_ALLERGEN,
    detail: PROMPT_REACTION,
    refusal: NEEDS_AN_ALLERGEN,
    save: PROMPT_RECORD_ALLERGY,
    noun: 'allergy',
  });
}

export function runMedication(flow: HistoryFlow): Promise<void> {
  return runRecord(flow, 'medication', {
    name: PROMPT_MEDICATION,
    detail: PROMPT_DOSAGE,
    source: PROMPT_SOURCE,
    refusal: NEEDS_A_MEDICATION,
    save: PROMPT_RECORD_MEDICATION,
    noun: 'medication',
  });
}

export async function runNoKnownAllergies(flow: HistoryFlow): Promise<void> {
  await confirm(flow, PROMPT_NO_KNOWN_ALLERGIES, `Record no known allergies for ${flow.patientName}?`);
  await flow.post({ command: 'no_known_allergies' });
}

export async function runReviewed(flow: HistoryFlow): Promise<void> {
  const answer = await ask(
    flow,
    [
      { id: 'y', label: CONFIRMED_BY_THE_PATIENT, key: 'y', glyph: 'check' },
      { id: 'n', label: REVIEWED_WITHOUT_THE_PATIENT, key: 'n', glyph: 'rows' },
    ],
    PROMPT_PATIENT_CONFIRMED,
  );
  const patientConfirmed = answer === 'y';
  const sentence = patientConfirmed
    ? `Mark the allergy, medication and risk flag lists reviewed and confirmed by the patient for ${flow.patientName}?`
    : `Mark the allergy, medication and risk flag lists reviewed for ${flow.patientName}?`;
  await confirm(flow, PROMPT_REVIEWED, sentence);
  const command: CoreCommandPayload = {
    command: 'review_history',
    lists: [...REVIEWED_LISTS],
    patient_confirmed: patientConfirmed,
  };
  if (flow.appointmentId === null) {
    await flow.post(command);
    return;
  }
  await flow.post({ ...command, appointment_id: flow.appointmentId });
}

type Prompts = { name: string | null; detail: string; refusal: string | null };

function correctionPrompts(kind: HistoryKindPayload, entry: HistoryEntryPayload): Prompts {
  if (kind === 'allergy') return { name: PROMPT_ALLERGEN, detail: PROMPT_REACTION, refusal: NEEDS_AN_ALLERGEN };
  if (kind === 'vital_sign') {
    return { name: PROMPT_BLOOD_PRESSURE, detail: PROMPT_PULSE, refusal: NEEDS_A_BLOOD_PRESSURE };
  }
  if (kind === 'risk_flag') {
    const choice = flagChoice(entry.name);
    return { name: null, detail: choice?.prompt ?? PROMPT_REACTION, refusal: choice?.required ?? null };
  }
  return { name: PROMPT_MEDICATION, detail: PROMPT_DOSAGE, refusal: NEEDS_A_MEDICATION };
}

export async function runCorrect(flow: HistoryFlow): Promise<void> {
  const found = listed(await flow.menu.wait(flow.readHistory()), 'revise');
  const { kind, entry } = await pick(flow, found, PROMPT_PICK_TO_CORRECT, NOTHING_TO_CORRECT);
  const reason = await askReason(flow);
  const prompts = correctionPrompts(kind, entry);
  let name = entry.name;
  if (prompts.name !== null) {
    name = (await flow.menu.input(prompts.name, { initial: entry.name })).trim();
    if (name === '') throw new HistoryRefused(prompts.refusal ?? NEEDS_A_MEDICATION);
  }
  const detail = detailOrNull(await flow.menu.input(prompts.detail, { initial: entry.detail ?? '' }));
  if (prompts.name === null && detail === null && prompts.refusal !== null) throw new HistoryRefused(prompts.refusal);
  const source =
    kind === 'medication'
      ? detailOrNull(await flow.menu.input(PROMPT_SOURCE, { initial: entry.source ?? '' }))
      : null;
  await confirm(
    flow,
    PROMPT_SAVE_CORRECTION,
    `Save correction of ${KIND_LABEL[kind].toLowerCase()} ${entryName(kind, entry)} for ${flow.patientName}?`,
  );
  const command: CoreCommandPayload = { command: 'revise_history', kind, id: entry.id, name, detail, reason };
  await flow.post(source === null ? command : { ...command, source });
}

export async function runEnteredInError(flow: HistoryFlow): Promise<void> {
  const found = listed(await flow.menu.wait(flow.readHistory()), 'enter_in_error');
  const { kind, entry } = await pick(flow, found, PROMPT_PICK_ERROR, NOTHING_IN_ERROR);
  const reason = await askReason(flow);
  await confirm(
    flow,
    PROMPT_ENTER_IN_ERROR,
    `Mark ${KIND_LABEL[kind].toLowerCase()} ${entryName(kind, entry)} entered in error for ${flow.patientName}?`,
  );
  await flow.post({ command: 'history_entered_in_error', kind, id: entry.id, reason });
}

export async function runVitals(flow: HistoryFlow): Promise<void> {
  const name = (await flow.menu.input(PROMPT_BLOOD_PRESSURE)).trim();
  if (name === '') throw new HistoryRefused(NEEDS_A_BLOOD_PRESSURE);
  const detail = detailOrNull(await flow.menu.input(PROMPT_PULSE));
  await confirm(flow, PROMPT_RECORD_VITALS, `Record blood pressure ${name} for ${flow.patientName}?`);
  await flow.post({ command: 'record_history', kind: 'vital_sign', name, detail });
}

export function sentenceLabel(label: string): string {
  return /^[A-Z]{2}/.test(label) ? label : label.charAt(0).toLowerCase() + label.slice(1);
}

const LOWERCASED_FLAGS: readonly string[] = ['tobacco', 'diabetes'];

function normalisedDetail(flag: string, raw: string): string {
  if (flag === 'asa') return raw.toUpperCase();
  return LOWERCASED_FLAGS.includes(flag) ? raw.toLowerCase() : raw;
}

export async function runRiskFlag(flow: HistoryFlow, flagId?: string): Promise<void> {
  const options = RISK_FLAG_CHOICES.map(
    (choice, index): SelectOption => ({ id: choice.id, label: choice.label, key: String(index + 1), glyph: 'rows' }),
  );
  const chosen = flagChoice(flagId ?? (await ask(flow, options, PROMPT_PICK_FLAG)));
  if (chosen === undefined) throw new MenuCancel();
  const raw = (await flow.menu.input(chosen.prompt)).trim();
  const detail = normalisedDetail(chosen.id, raw);
  if (detail === '' && chosen.required !== null) throw new HistoryRefused(chosen.required);
  await confirm(flow, PROMPT_RECORD_RISK_FLAG, `Record ${sentenceLabel(chosen.label)} for ${flow.patientName}?`);
  await flow.post({ command: 'record_history', kind: 'risk_flag', name: chosen.id, detail: detailOrNull(detail) });
}

export async function runPremedTaken(flow: HistoryFlow): Promise<void> {
  const regimen = (await flow.menu.wait(flow.readHistory())).risk_flags.find(
    (entry) => entry.name === PREMEDICATION && entry.status === 'active',
  )?.detail;
  const named = regimen === undefined || regimen === null ? '' : ` (${regimen})`;
  await confirm(flow, PROMPT_PREMED_TAKEN, `Record premedication${named} taken for ${flow.patientName}?`);
  await flow.post({ command: 'premed_taken' });
}

export async function runEnded(flow: HistoryFlow): Promise<void> {
  const found = listed(await flow.menu.wait(flow.readHistory()), 'inactivate');
  const { kind, entry } = await pick(flow, found, PROMPT_PICK_ENDED, NOTHING_ENDED);
  const reason = await askReason(flow);
  await confirm(
    flow,
    PROMPT_END,
    `End ${KIND_LABEL[kind].toLowerCase()} ${entryName(kind, entry)} for ${flow.patientName}?`,
  );
  await flow.post({ command: 'history_inactivated', kind, id: entry.id, reason });
}

export async function runAcknowledge(flow: HistoryFlow): Promise<void> {
  const signerName = (await flow.menu.input(PROMPT_SIGNER_NAME, { initial: flow.patientName })).trim();
  if (signerName === '') throw new HistoryRefused(NEEDS_SIGNER_NAME);
  const note = detailOrNull(await flow.menu.input(PROMPT_ACK_NOTE));
  await confirm(
    flow,
    PROMPT_ACKNOWLEDGE,
    `Record patient acknowledgment signed by ${signerName} for ${flow.patientName}?`,
  );
  const command: CoreCommandPayload = {
    command: 'acknowledge_history',
    signer_name: signerName,
    ...(note === null ? {} : { note }),
    ...(flow.appointmentId === null ? {} : { appointment_id: flow.appointmentId }),
  };
  await flow.post(command);
}
