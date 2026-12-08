import type {
  FileSignedFormRequest,
  FormTypePayload,
  HipaaRefusalReasonPayload,
  RecordHipaaRefusalRequest,
  RegistrationPayload,
} from '../api/types.ts';
import { entryDateOf } from '../chart/entryDate.ts';
import type { MenuController, MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused } from './notes.ts';

export class FormsRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'FormsRefused';
  }
}

export const PROMPT_FORMS = 'Intake forms';
export const PROMPT_FILE = 'File';
export const PROMPT_FORM_TYPE = 'Form type';
export const PROMPT_SIGNER = 'Signer';
export const PROMPT_SIGNED_ON = 'Signed on';
export const PROMPT_CONFIRM_FILE = 'File intake form';
export const PROMPT_REFUSAL_REASON = 'HIPAA refusal reason';
export const PROMPT_REFUSAL_NOTE = 'Good-faith effort note (optional)';
export const PROMPT_DOCUMENTED_ON = 'Documented on';
export const PROMPT_CONFIRM_REFUSAL = 'Record HIPAA refusal';

export const NO_NEW_FILES = "No new files in the patient's folder.";
export const SIGNER_REQUIRED = 'Enter the name written on the signed form.';
export const SIGNED_DATE_REFUSAL = 'Enter the signed date as YYYY-MM-DD.';
export const DOCUMENTED_DATE_REFUSAL = 'Enter the documented date as YYYY-MM-DD.';

const ACTION_FILE = 'file';
const ACTION_REFUSAL = 'refusal';
const OPTION_KEYS = 9;

export const FORM_TYPE_LABEL: Readonly<Record<FormTypePayload, string>> = {
  hipaa_acknowledgment: 'HIPAA acknowledgment',
  financial_policy: 'Financial policy',
  treatment_consent: 'Treatment consent',
};

export const HIPAA_REFUSAL_REASON_LABEL: Readonly<Record<HipaaRefusalReasonPayload, string>> = {
  patient_refused: 'Patient refused to sign',
  emergency: 'Emergency',
  communication_barrier: 'Communication barrier',
  other: 'Other',
};

const ACTION_OPTIONS: readonly SelectOption[] = [
  { id: ACTION_FILE, key: 'f', label: 'File signed form', glyph: 'rows' },
  { id: ACTION_REFUSAL, key: 'd', label: 'Record HIPAA refusal', glyph: 'rows' },
];

const FORM_TYPE_OPTIONS: readonly SelectOption[] = [
  { id: 'hipaa_acknowledgment', key: 'h', label: FORM_TYPE_LABEL.hipaa_acknowledgment, glyph: 'rows' },
  { id: 'financial_policy', key: 'f', label: FORM_TYPE_LABEL.financial_policy, glyph: 'rows' },
  { id: 'treatment_consent', key: 't', label: FORM_TYPE_LABEL.treatment_consent, glyph: 'rows' },
];

const REFUSAL_REASON_OPTIONS: readonly SelectOption[] = [
  { id: 'patient_refused', key: 'p', label: HIPAA_REFUSAL_REASON_LABEL.patient_refused, glyph: 'rows' },
  { id: 'emergency', key: 'e', label: HIPAA_REFUSAL_REASON_LABEL.emergency, glyph: 'rows' },
  {
    id: 'communication_barrier',
    key: 'c',
    label: HIPAA_REFUSAL_REASON_LABEL.communication_barrier,
    glyph: 'rows',
  },
  { id: 'other', key: 'o', label: HIPAA_REFUSAL_REASON_LABEL.other, glyph: 'rows' },
];

export type FormsFlow = {
  menu: Pick<MenuController, 'select' | 'input'> & Pick<MenuSurface, 'wait'>;
  patientName: string;
  today: string;
  files(): Promise<string[]>;
  registration(): Promise<RegistrationPayload>;
  fileForm(body: Omit<FileSignedFormRequest, 'idempotency_key'>): Promise<void>;
  recordRefusal(body: Omit<RecordHipaaRefusalRequest, 'idempotency_key'>): Promise<void>;
};

function keyFor(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

function fileName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

export function defaultSignerFor(registration: RegistrationPayload): {
  name: string;
  personId: string;
} {
  if (registration.responsible_party?.is_guardian) {
    return {
      name: registration.responsible_party.display_name,
      personId: registration.responsible_party.person_id,
    };
  }
  return {
    name: registration.display_name,
    personId: registration.person_id,
  };
}

async function runFileSignedForm(flow: FormsFlow): Promise<string> {
  const [files, registration] = await flow.menu.wait(
    Promise.all([flow.files(), flow.registration()]),
  );
  if (files.length === 0) throw new FormsRefused(NO_NEW_FILES);
  const fileOptions: SelectOption[] = files.map((path, index) => ({
    id: path,
    label: fileName(path),
    key: keyFor(index),
    glyph: 'rows',
  }));
  const relativePath = await ask(flow, fileOptions, PROMPT_FILE);
  const formType = (await ask(flow, FORM_TYPE_OPTIONS, PROMPT_FORM_TYPE)) as FormTypePayload;
  const fallback = defaultSignerFor(registration);
  const rawSigner = await flow.menu.input(PROMPT_SIGNER, { initial: fallback.name });
  const signerName = rawSigner.trim();
  if (signerName === '') throw new FormsRefused(SIGNER_REQUIRED);
  const signerPersonId = signerName === fallback.name ? fallback.personId : null;
  const rawDate = await flow.menu.input(PROMPT_SIGNED_ON, { initial: flow.today });
  const signedOn = entryDateOf(rawDate);
  if (signedOn === null) throw new FormsRefused(SIGNED_DATE_REFUSAL);
  const formLabel = FORM_TYPE_LABEL[formType];
  const shortFile = fileName(relativePath);
  await confirm(
    flow,
    PROMPT_CONFIRM_FILE,
    `File ${formLabel} for ${flow.patientName} (${shortFile}), signed by ${signerName} on ${signedOn}?`,
  );
  await flow.fileForm({
    relative_path: relativePath,
    form_type: formType,
    signer_name: signerName,
    signer_person_id: signerPersonId,
    signed_on: signedOn,
  });
  return `Filed ${formLabel} for ${flow.patientName}.`;
}

async function runHipaaRefusal(flow: FormsFlow): Promise<string> {
  const reason = (await ask(
    flow,
    REFUSAL_REASON_OPTIONS,
    PROMPT_REFUSAL_REASON,
  )) as HipaaRefusalReasonPayload;
  const rawNote = await flow.menu.input(PROMPT_REFUSAL_NOTE, { initial: '' });
  const trimmedNote = rawNote.trim();
  const note = trimmedNote === '' ? null : trimmedNote;
  const rawDate = await flow.menu.input(PROMPT_DOCUMENTED_ON, { initial: flow.today });
  const signedOn = entryDateOf(rawDate);
  if (signedOn === null) throw new FormsRefused(DOCUMENTED_DATE_REFUSAL);
  const reasonLabel = HIPAA_REFUSAL_REASON_LABEL[reason];
  await confirm(
    flow,
    PROMPT_CONFIRM_REFUSAL,
    `Record HIPAA refusal (${reasonLabel}) for ${flow.patientName} on ${signedOn}?`,
  );
  await flow.recordRefusal({
    reason,
    note,
    signed_on: signedOn,
  });
  return `Recorded HIPAA refusal for ${flow.patientName}.`;
}

export async function runManageForms(flow: FormsFlow): Promise<string> {
  const action = await ask(flow, ACTION_OPTIONS, PROMPT_FORMS);
  if (action === ACTION_REFUSAL) return runHipaaRefusal(flow);
  return runFileSignedForm(flow);
}
