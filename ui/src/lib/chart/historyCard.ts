import type {
  AllergyStatusPayload,
  HistoryEntryPayload,
  LastReviewPayload,
  MedicalHistoryAcknowledgmentPayload,
  MedicalHistoryPayload,
  PremedTakenPayload,
  SupersededVersionPayload,
} from '../api/types.ts';
import { localDateOf } from '../menu/notes.ts';
import { clockAt, localDateTime } from '../time.ts';

export const NOT_REVIEWED = 'Not reviewed';
export const ACTIVE_STATUS = 'active';

const STATUS_TEXT: Readonly<Record<AllergyStatusPayload, string>> = {
  unknown_history: 'Allergies not asked',
  no_known_allergies: 'No known allergies',
  has_allergies: 'Has allergies',
};

export function statusText(status: AllergyStatusPayload): string {
  return STATUS_TEXT[status];
}

const LIST_WORDS: Readonly<Record<string, string>> = {
  allergy: 'allergies',
  medication: 'medications',
  problem: 'problems',
  risk_flag: 'risk flags',
  vital_sign: 'vital signs',
};

export function reviewText(review: LastReviewPayload | null, timeZone: string): string {
  if (review === null) return NOT_REVIEWED;
  const lists = review.lists.map((list) => LIST_WORDS[list] ?? list).join(', ');
  const confirmed = review.patient_confirmed ? ' · confirmed by the patient' : '';
  const visit = review.at_visit ? ' · at the visit' : '';
  return `Reviewed by ${review.user_name} · ${localDateTime(timeZone, review.recorded_at)} · ${lists}${confirmed}${visit}`;
}

export function activeEntries(entries: readonly HistoryEntryPayload[]): HistoryEntryPayload[] {
  return entries.filter((entry) => entry.status === ACTIVE_STATUS);
}

export function entryText(entry: Pick<HistoryEntryPayload, 'name' | 'detail'>): string {
  return entry.detail === null ? entry.name : `${entry.name} · ${entry.detail}`;
}

export function medicationMetaText(entry: Pick<HistoryEntryPayload, 'recorded_on' | 'source'>): string {
  return entry.source === null ? entry.recorded_on : `${entry.recorded_on} · ${entry.source}`;
}

export function supersededText(version: SupersededVersionPayload, timeZone: string): string {
  const parts = [version.name, version.detail, version.source].filter((part): part is string => part !== null);
  return `was: ${parts.join(' · ')}, superseded ${localDateOf(timeZone, version.superseded_at)}, ${version.reason}`;
}

export const ASA = 'asa';
export const PREMEDICATION = 'premedication';
export const NOT_RECORDED = 'Not recorded';

const WARNING_ASA_CLASSES: readonly string[] = ['III', 'IV', 'V', 'VI'];
const WARNING_SYSTOLIC = 180;
const WARNING_DIASTOLIC = 110;

const ALERT_FLAGS: Readonly<Record<string, string>> = {
  premedication: 'Premed',
  pregnancy: 'Pregnant',
  anticoagulant: 'Anticoagulant',
  bisphosphonate: 'Bisphosphonate',
  immunosuppression: 'Immunosuppressed',
  prosthetic_joint: 'Prosthetic joint',
};

const ALERT_ORDER = Object.keys(ALERT_FLAGS);

export function alertFlags(flags: readonly HistoryEntryPayload[]): HistoryEntryPayload[] {
  return activeEntries(flags)
    .filter((entry) => entry.name in ALERT_FLAGS)
    .sort((left, right) => ALERT_ORDER.indexOf(left.name) - ALERT_ORDER.indexOf(right.name));
}

export function alertFlagLabel(name: string): string {
  return ALERT_FLAGS[name] ?? name;
}

export function flagText(entry: Pick<HistoryEntryPayload, 'name' | 'detail'>): string {
  if (entry.name === ASA) return `ASA ${entry.detail ?? ''}`.trim();
  const label = alertFlagLabel(entry.name);
  return entry.detail === null ? label : `${label} · ${entry.detail}`;
}

export function activeFlags(flags: readonly HistoryEntryPayload[]): HistoryEntryPayload[] {
  const active = activeEntries(flags);
  return [...active.filter((entry) => entry.name === ASA), ...alertFlags(flags)];
}

export function premedTakenText(taken: PremedTakenPayload, timeZone: string): string {
  return `taken ${clockAt(timeZone, taken.recorded_at)}`;
}

function riskItemText(entry: HistoryEntryPayload, taken: PremedTakenPayload | null, timeZone: string): string {
  const text = flagText(entry);
  return entry.name === PREMEDICATION && taken !== null ? `${text} · ${premedTakenText(taken, timeZone)}` : text;
}

export function asaNeedsWarning(entry: Pick<HistoryEntryPayload, 'detail'>): boolean {
  return WARNING_ASA_CLASSES.includes(entry.detail ?? '');
}

export function latestVital(vitals: readonly HistoryEntryPayload[]): HistoryEntryPayload | null {
  return activeEntries(vitals).reduce<HistoryEntryPayload | null>(
    (latest, entry) => (latest === null || entry.recorded_at >= latest.recorded_at ? entry : latest),
    null,
  );
}

export function bloodPressureNeedsWarning(reading: Pick<HistoryEntryPayload, 'name'>): boolean {
  const [systolic, diastolic] = reading.name.split('/').map(Number);
  return systolic >= WARNING_SYSTOLIC || diastolic >= WARNING_DIASTOLIC;
}

export function vitalsText(vital: HistoryEntryPayload | null, today: string, timeZone: string): string {
  if (vital === null) return NOT_RECORDED;
  const pulse = vital.detail === null ? [] : [`pulse ${vital.detail}`];
  const day = vital.recorded_on === today ? 'today' : vital.recorded_on;
  return [vital.name, ...pulse, `${day} ${clockAt(timeZone, vital.recorded_at)}`].join(' · ');
}

export function riskLineText(flags: readonly HistoryEntryPayload[], taken: PremedTakenPayload | null, timeZone: string): string {
  return activeFlags(flags)
    .map((entry) => riskItemText(entry, taken, timeZone))
    .join('; ');
}

export function latestAcknowledgment(
  history: Pick<MedicalHistoryPayload, 'acknowledgments'>,
): MedicalHistoryAcknowledgmentPayload | null {
  return history.acknowledgments[0] ?? null;
}

export function acknowledgmentText(ack: MedicalHistoryAcknowledgmentPayload, timeZone: string): string {
  const note = ack.note === null ? '' : ` · ${ack.note}`;
  return `Acknowledged by ${ack.signer_name} · ${ack.signed_on} · recorded by ${ack.recorded_by_name} (${localDateTime(timeZone, ack.acknowledged_at)})${note}`;
}
