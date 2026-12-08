import type {
  PrescriptionPayload,
  PrescriptionSafetyPayload,
  WritePrescriptionRequest,
} from '../api/types.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { NoteRefused } from './notes.ts';

export class PrescriptionRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PrescriptionRefused';
  }
}

export type FormularyDrug = {
  id: string;
  key: string;
  name: string;
  strength: string;
  directions: string;
  quantity: string;
  refills: number;
};

export const FORMULARY: readonly FormularyDrug[] = [
  {
    id: 'amoxicillin',
    key: 'a',
    name: 'Amoxicillin',
    strength: '500 mg',
    directions: 'Take 1 capsule by mouth three times daily for 7 days',
    quantity: '21 capsules',
    refills: 0,
  },
  {
    id: 'doxycycline',
    key: 'd',
    name: 'Doxycycline',
    strength: '100 mg',
    directions: 'Take 1 capsule by mouth twice daily for 7 days',
    quantity: '14 capsules',
    refills: 0,
  },
  {
    id: 'ibuprofen',
    key: 'i',
    name: 'Ibuprofen',
    strength: '600 mg',
    directions: 'Take 1 tablet by mouth every 6 hours as needed for pain',
    quantity: '20 tablets',
    refills: 0,
  },
  {
    id: 'hydrocodone',
    key: 'h',
    name: 'Hydrocodone/Acetaminophen',
    strength: '5-325 mg',
    directions: 'Take 1 tablet by mouth every 6 hours as needed for severe pain',
    quantity: '12 tablets',
    refills: 0,
  },
  {
    id: 'azithromycin',
    key: 'z',
    name: 'Azithromycin',
    strength: '250 mg',
    directions: 'Take 2 tablets day 1, then 1 tablet daily for 4 days',
    quantity: '6 tablets',
    refills: 0,
  },
  {
    id: 'chlorhexidine',
    key: 'c',
    name: 'Chlorhexidine',
    strength: '0.12%',
    directions: 'Rinse with 15 mL twice daily for 30 seconds and expectorate',
    quantity: '473 mL',
    refills: 0,
  },
  {
    id: 'diazepam',
    key: 'v',
    name: 'Diazepam',
    strength: '5 mg',
    directions: 'Take 1 tablet 1 hour prior to dental appointment',
    quantity: '2 tablets',
    refills: 0,
  },
];

const OTHER_DRUG_ID = 'other';
const PROMPT_MEDICATION = 'Medication';
const PROMPT_STRENGTH = 'Strength';
const PROMPT_DIRECTIONS = 'Directions';
const PROMPT_QUANTITY = 'Quantity';
const PROMPT_REFILLS = 'Refills';
const PROMPT_OVERRIDE_REASON = 'Override reason';
const PROMPT_SIGN_PRESCRIPTION = 'Sign prescription';
const PROMPT_PICK_PRESCRIPTION = 'Prescription to annotate';
const PROMPT_ANNOTATION = 'Annotation';
const PROMPT_SAVE_ANNOTATION = 'Add annotation';
const NEEDS_MEDICATION = 'Enter the medication name.';
const NEEDS_STRENGTH = 'Enter the medication strength.';
const NEEDS_DIRECTIONS = 'Enter the prescribing directions.';
const NEEDS_QUANTITY = 'Enter the quantity to dispense.';
const INVALID_REFILLS = 'Enter a whole number of refills, 0 or more.';
const NEEDS_OVERRIDE_REASON = 'An override reason is required.';
const NOTHING_TO_ANNOTATE = 'There is no prescription to annotate.';
const NEEDS_ANNOTATION = 'Enter an annotation note.';

export type PrescriptionWriteInput = Omit<WritePrescriptionRequest, 'idempotency_key'>;

export type PrescriptionFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'wait'>;
  patientName: string;
  checkSafety(drugName: string): Promise<PrescriptionSafetyPayload>;
  write(input: PrescriptionWriteInput): Promise<void>;
  readPrescriptions(): Promise<PrescriptionPayload[]>;
  annotate(prescriptionId: string, note: string): Promise<void>;
};

function drugOptions(): SelectOption[] {
  return [
    ...FORMULARY.map((drug): SelectOption => ({
      id: drug.id,
      key: drug.key,
      label: drug.name,
      description: `${drug.strength} · ${drug.quantity}`,
      glyph: 'rows',
    })),
    {
      id: OTHER_DRUG_ID,
      key: 'o',
      label: 'Other drug',
      glyph: 'rows',
    },
  ];
}

function allergyBlockTitle(safety: PrescriptionSafetyPayload): string {
  const first = safety.allergy_alerts[0];
  if (first === undefined) return 'Allergy block';
  const reaction = first.reaction !== null && first.reaction !== '' ? ` (${first.reaction})` : '';
  return `Allergy block: ${first.allergen}${reaction}`;
}

function allergyAlertNote(safety: PrescriptionSafetyPayload): string {
  return safety.allergy_alerts.map((alert) => alert.message).join('\n');
}

function pregnancyRiskNote(safety: PrescriptionSafetyPayload): string | undefined {
  if (safety.pregnancy_warning === null) return undefined;
  return `Pregnancy risk (Category ${safety.pregnancy_warning.category}): ${safety.pregnancy_warning.message}`;
}

function parseRefills(raw: string): number {
  const trimmed = raw.trim();
  if (trimmed === '') return 0;
  if (!/^\d+$/.test(trimmed)) throw new PrescriptionRefused(INVALID_REFILLS);
  return Number.parseInt(trimmed, 10);
}

export async function runWritePrescription(flow: PrescriptionFlow): Promise<void> {
  const picked = await flow.menu.select(drugOptions(), { prompt: PROMPT_MEDICATION });
  if (typeof picked !== 'string') throw new MenuCancel();
  const preset = FORMULARY.find((drug) => drug.id === picked) ?? null;
  let drugName = preset?.name ?? '';
  if (preset === null) {
    drugName = (await flow.menu.input(PROMPT_MEDICATION)).trim();
    if (drugName === '') throw new PrescriptionRefused(NEEDS_MEDICATION);
  }
  const safety = await flow.menu.wait(flow.checkSafety(drugName));
  let overrideReason: string | null = null;
  if (safety.requires_allergy_override) {
    const alertNote = allergyAlertNote(safety);
    const decision = await flow.menu.select(
      [
        { id: 'cancel', key: 'c', label: 'Cancel prescription', glyph: 'x' },
        { id: 'override', key: 'o', label: 'Override with reason', glyph: 'rows' },
      ],
      {
        prompt: allergyBlockTitle(safety),
        note: alertNote,
        confirms: true,
      },
    );
    if (decision !== 'override') throw new MenuCancel();
    const entered = (await flow.menu.input(PROMPT_OVERRIDE_REASON, { note: alertNote })).trim();
    if (entered === '') throw new PrescriptionRefused(NEEDS_OVERRIDE_REASON);
    overrideReason = entered;
  }
  const pregNote = pregnancyRiskNote(safety);
  const strength = (
    await flow.menu.input(PROMPT_STRENGTH, {
      initial: preset?.strength ?? '',
      ...(pregNote === undefined ? {} : { note: pregNote }),
    })
  ).trim();
  if (strength === '') throw new PrescriptionRefused(NEEDS_STRENGTH);
  const directions = (
    await flow.menu.input(PROMPT_DIRECTIONS, {
      initial: preset?.directions ?? '',
      ...(pregNote === undefined ? {} : { note: pregNote }),
    })
  ).trim();
  if (directions === '') throw new PrescriptionRefused(NEEDS_DIRECTIONS);
  const quantity = (
    await flow.menu.input(PROMPT_QUANTITY, {
      initial: preset?.quantity ?? '',
      ...(pregNote === undefined ? {} : { note: pregNote }),
    })
  ).trim();
  if (quantity === '') throw new PrescriptionRefused(NEEDS_QUANTITY);
  const refillsText = await flow.menu.input(PROMPT_REFILLS, {
    initial: String(preset?.refills ?? 0),
    ...(pregNote === undefined ? {} : { note: pregNote }),
  });
  const refills = parseRefills(refillsText);
  const summaryLines = [
    ...(pregNote === undefined ? [] : [pregNote]),
    `${flow.patientName}: ${drugName} ${strength} · ${quantity} · ${refills} ${refills === 1 ? 'refill' : 'refills'}`,
    `Directions: ${directions}`,
    ...(safety.dea_schedule === null ? [] : [`Controlled substance: Schedule ${safety.dea_schedule}`]),
    ...(overrideReason === null ? [] : [`Allergy override reason: ${overrideReason}`]),
  ];
  const signLabel = safety.requires_pregnancy_acknowledgment
    ? 'Acknowledge pregnancy risk and sign'
    : 'Sign and transmit';
  const confirmed = await flow.menu.select(
    [
      { id: 'sign', key: 'y', label: signLabel, glyph: 'check' },
      { id: 'cancel', key: 'n', label: 'Cancel', glyph: 'x' },
    ],
    {
      prompt: PROMPT_SIGN_PRESCRIPTION,
      note: summaryLines.join('\n'),
      confirms: true,
    },
  );
  if (confirmed !== 'sign') throw new MenuCancel();
  await flow.write({
    drug_name: drugName,
    strength,
    directions,
    quantity,
    refills,
    dea_schedule: safety.dea_schedule,
    pregnancy_category: safety.pregnancy_category,
    prescriber_provider_id: null,
    office_id: null,
    allergy_override_reason: overrideReason,
    pregnancy_warning_acknowledged: safety.requires_pregnancy_acknowledgment,
  });
}

export async function runAnnotatePrescription(flow: PrescriptionFlow): Promise<void> {
  const existing = await flow.menu.wait(flow.readPrescriptions());
  if (existing.length === 0) throw new PrescriptionRefused(NOTHING_TO_ANNOTATE);
  const options: SelectOption[] = existing.map((rx, index) => ({
    id: rx.id,
    label: `${rx.drug_name} ${rx.strength} · ${rx.written_on}`,
    description: rx.prescriber_name,
    ...(index < 9 ? { key: String(index + 1) } : {}),
    glyph: 'rows',
  }));
  const chosenId = await flow.menu.select(options, { prompt: PROMPT_PICK_PRESCRIPTION });
  if (typeof chosenId !== 'string') throw new MenuCancel();
  const target = existing.find((rx) => rx.id === chosenId);
  if (target === undefined) throw new MenuCancel();
  const note = (await flow.menu.input(PROMPT_ANNOTATION)).trim();
  if (note === '') throw new PrescriptionRefused(NEEDS_ANNOTATION);
  const confirmed = await flow.menu.select(
    [
      { id: 'save', key: 'y', label: 'Add annotation', glyph: 'check' },
      { id: 'cancel', key: 'n', label: 'Cancel', glyph: 'x' },
    ],
    {
      prompt: PROMPT_SAVE_ANNOTATION,
      note: `${target.drug_name} ${target.strength} (${target.written_on}): ${note}`,
      confirms: true,
    },
  );
  if (confirmed !== 'save') throw new MenuCancel();
  await flow.annotate(target.id, note);
}
