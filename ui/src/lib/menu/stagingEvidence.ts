import type {
  CoreCommandPayload,
  LostToothPayload,
  MissingReasonPayload,
  StagingEvidencePayload,
} from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { romanStage } from '../chart/perioSummary.ts';
import { missingReasonLabel, needsPermission } from '../labels.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export type RiskFlagId = 'tobacco' | 'diabetes';

export type StagingEvidenceFlow = {
  menu: NoteFlow['menu'];
  evidence(): Promise<StagingEvidencePayload | null>;
  permissions(): readonly string[];
  today(): string;
  patientName: string;
  post(command: CoreCommandPayload, notice: string): Promise<void>;
  recordRiskFlag(flag: RiskFlagId): Promise<void>;
  stage(): Promise<void>;
};

export const NO_PERIO_EXAM = 'No perio exam.';
export const STAGING_FOOTER = 'This panel lists evidence. It does not suggest a stage or grade.';
export const BONE_LOSS_SENTENCE = 'Bone loss is a whole percentage from 0 to 100.';
export const NO_CAUSE_TO_REVISE = 'No missing tooth has a cause to revise.';
export const NEEDS_A_REASON = 'A reason is required.';
export const PROMPT_BONE_LOSS = 'Bone loss percent';
export const PROMPT_TOOTH = 'Lost tooth';
export const PROMPT_CAUSE = 'Cause of loss';
export const PROMPT_CAUSE_REASON = 'Reason';
export const PROMPT_CAUSE_CONFIRM = 'Cause of loss';

const NOT_RECORDED = 'not recorded';
const NO_ATTACHMENT = 'no site has both depth and recession';
const CHART_VIEW = 'chart.view';
const CHART_RECORD = 'chart.record';
const CHART_CORRECT_OWN = 'chart.correct_own';
const WHOLE_NUMBER = /^-?\d+$/;

type RowId = 'attachment' | 'bone_loss' | 'tooth_loss' | 'tobacco' | 'diabetes' | 'stage';

export const ROW_PERMISSIONS: Readonly<Record<RowId, readonly string[]>> = {
  attachment: [CHART_VIEW],
  bone_loss: [CHART_RECORD, CHART_VIEW],
  tooth_loss: [CHART_CORRECT_OWN, CHART_VIEW],
  tobacco: [CHART_RECORD, CHART_VIEW],
  diabetes: [CHART_RECORD, CHART_VIEW],
  stage: [CHART_RECORD, CHART_VIEW],
};

export const CAUSE_OPTIONS: readonly SelectOption[] = [
  { id: 'periodontal', label: 'Periodontal', key: 'p', glyph: 'tooth' },
  { id: 'caries', label: 'Decay', key: 'd', glyph: 'tooth' },
  { id: 'trauma', label: 'Trauma', key: 't', glyph: 'tooth' },
  { id: 'extracted', label: 'Extracted', key: 'e', glyph: 'tooth' },
  { id: 'congenital', label: 'Congenital', key: 'c', glyph: 'tooth' },
  { id: 'exfoliated', label: 'Exfoliated', key: 'x', glyph: 'tooth' },
  { id: 'unknown', label: 'Unknown', key: 'u', glyph: 'tooth' },
  { id: 'other', label: 'Other', key: 'o', glyph: 'tooth' },
];

const PROCEDURE_CAUSES: readonly string[] = ['periodontal', 'caries', 'trauma', 'unknown', 'other'];

export const PROCEDURE_CAUSE_OPTIONS: readonly SelectOption[] = CAUSE_OPTIONS.filter((option) =>
  PROCEDURE_CAUSES.includes(option.id),
);

function teethList(teeth: readonly LostToothPayload[]): string {
  return teeth.map((lost) => `#${lost.tooth}`).join(', ');
}

function attachmentText(evidence: StagingEvidencePayload): string {
  const worst = evidence.worst_attachment;
  return worst === null ? NO_ATTACHMENT : `worst CAL ${worst.cal_mm} mm at #${worst.tooth} ${worst.site}`;
}

function toothLossText(evidence: StagingEvidencePayload): string {
  const { periodontal, cause_not_recorded, not_counted } = evidence.tooth_loss;
  const parts = [`perio: ${periodontal.length}${periodontal.length === 0 ? '' : ` (${teethList(periodontal)})`}`];
  if (cause_not_recorded.length > 0) parts.push(`cause not recorded: ${teethList(cause_not_recorded)}`);
  if (not_counted.length > 0) {
    parts.push(`not counted: ${not_counted.map((lost) => `#${lost.tooth} ${lost.reason === null ? '' : missingReasonLabel(lost.reason)}`.trim()).join(', ')}`);
  }
  return parts.join(' · ');
}

function diabetesText(detail: string | null): string {
  if (detail === null) return NOT_RECORDED;
  if (detail === 'none') return detail;
  if (detail === 'hba1c unknown') return 'HbA1c unknown';
  return `HbA1c ${detail}`;
}

function stageText(evidence: StagingEvidencePayload, today: string): string {
  if (evidence.stage === null) return NOT_RECORDED;
  return `${romanStage(evidence.stage)} ${evidence.grade ?? ''}, ${recallDay(evidence.exam_on, today)}`;
}

function missingPermission(id: RowId, held: readonly string[]): string | undefined {
  return ROW_PERMISSIONS[id].find((permission) => !held.includes(permission));
}

export function evidenceRows(
  evidence: StagingEvidencePayload,
  held: readonly string[],
  today: string,
): SelectOption[] {
  const row = (id: RowId, key: string, name: string, text: string): SelectOption => {
    const missing = missingPermission(id, held);
    return {
      id,
      key,
      label: `${name} · ${text}`,
      glyph: 'rows',
      ...(missing === undefined ? {} : { disabled: needsPermission(missing) }),
    };
  };
  return [
    row('attachment', 'a', 'Attachment', attachmentText(evidence)),
    row('bone_loss', 'b', 'Bone loss', evidence.bone_loss_pct === null ? NOT_RECORDED : `${evidence.bone_loss_pct}%`),
    row('tooth_loss', 'l', 'Tooth loss', toothLossText(evidence)),
    row('tobacco', 't', 'Tobacco', evidence.tobacco ?? NOT_RECORDED),
    row('diabetes', 'd', 'Diabetes', diabetesText(evidence.diabetes)),
    row('stage', 's', 'Stage', stageText(evidence, today)),
  ];
}

export function stagingTitle(patientName: string, examOn: string, today: string): string {
  return `Staging evidence · ${patientName} · ${recallDay(examOn, today)} exam`;
}

async function runBoneLoss(flow: StagingEvidenceFlow, evidence: StagingEvidencePayload): Promise<void> {
  const typed = (await flow.menu.input(PROMPT_BONE_LOSS)).trim().replace(/%$/, '').trim();
  if (!WHOLE_NUMBER.test(typed)) throw new NoteRefused(BONE_LOSS_SENTENCE);
  const percent = Number(typed);
  await flow.post(
    { command: 'record_bone_loss', exam_id: evidence.exam_id, bone_loss_pct: percent },
    `Recorded bone loss ${percent}% for ${flow.patientName}`,
  );
}

function causeLabel(reason: MissingReasonPayload | null): string {
  return reason === null ? 'cause not recorded' : missingReasonLabel(reason);
}

type RevisableTooth = {
  lost: LostToothPayload;
  entryId: string;
  subject: { finding_id: string } | { procedure_id: string };
};

function revisable(lost: LostToothPayload): RevisableTooth | null {
  if (lost.finding_id !== null) return { lost, entryId: lost.finding_id, subject: { finding_id: lost.finding_id } };
  if (lost.procedure_id !== null) {
    return { lost, entryId: lost.procedure_id, subject: { procedure_id: lost.procedure_id } };
  }
  return null;
}

function revisableTeeth(evidence: StagingEvidencePayload): RevisableTooth[] {
  const { periodontal, cause_not_recorded, not_counted } = evidence.tooth_loss;
  return [...periodontal, ...cause_not_recorded, ...not_counted].flatMap((lost) => revisable(lost) ?? []);
}

async function runToothLoss(flow: StagingEvidenceFlow, evidence: StagingEvidencePayload): Promise<void> {
  const teeth = revisableTeeth(evidence);
  if (teeth.length === 0) throw new NoteRefused(NO_CAUSE_TO_REVISE);
  const picked = await ask(
    flow,
    teeth.map(({ lost, entryId }): SelectOption => ({
      id: entryId,
      label: `#${lost.tooth} · ${causeLabel(lost.reason)}`,
      glyph: 'tooth',
    })),
    PROMPT_TOOTH,
  );
  const chosen = teeth.find((tooth) => tooth.entryId === picked);
  if (chosen === undefined) throw new MenuCancel();
  const options = 'procedure_id' in chosen.subject ? PROCEDURE_CAUSE_OPTIONS : CAUSE_OPTIONS;
  const cause = await ask(flow, options, PROMPT_CAUSE);
  const reason = (await flow.menu.input(PROMPT_CAUSE_REASON)).trim();
  if (reason === '') throw new NoteRefused(NEEDS_A_REASON);
  const causeWord = missingReasonLabel(cause);
  await confirm(
    flow,
    PROMPT_CAUSE_CONFIRM,
    `Set the cause of #${chosen.lost.tooth} to ${causeWord} for ${flow.patientName}?`,
  );
  await flow.post(
    { command: 'revise_missing_reason', ...chosen.subject, missing_reason: cause as MissingReasonPayload, reason },
    `Set the cause of #${chosen.lost.tooth} to ${causeWord} for ${flow.patientName}`,
  );
}

export async function runStagingEvidence(flow: StagingEvidenceFlow): Promise<void> {
  const evidence = await flow.evidence();
  if (evidence === null) throw new NoteRefused(NO_PERIO_EXAM);
  const today = flow.today();
  const picked = await flow.menu.select(
    evidenceRows(evidence, flow.permissions(), today),
    { prompt: stagingTitle(flow.patientName, evidence.exam_on, today), note: STAGING_FOOTER },
  );
  if (typeof picked !== 'string') throw new MenuCancel();
  const row = picked;
  if (row === 'bone_loss') return runBoneLoss(flow, evidence);
  if (row === 'tooth_loss') return runToothLoss(flow, evidence);
  if (row === 'tobacco' || row === 'diabetes') return flow.recordRiskFlag(row);
  if (row === 'stage') return flow.stage();
}
