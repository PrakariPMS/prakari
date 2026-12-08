import type {
  AnatomicalTargetPayload,
  AttachClaimDocumentsRequest,
  ChartEntryPayload,
  AttachableDocumentPayload,
  ClaimActionPayload,
  ClaimActionRequest,
  ClaimAttachmentPayload,
  ClaimCreatedPayload,
  ClaimEventPayload,
  ClaimKindPayload,
  ClaimLinePayload,
  ClaimPayload,
  ClaimProblemPayload,
  ClaimRefusalPayload,
  CoreCommandPayload,
  CoverageOrdinalPayload,
  CreateClaimRequest,
  DenyClaimRequest,
  EobLineRequest,
  EobPostedPayload,
  HeldPaymentPayload,
  InsurerMethodPayload,
  OfficePayload,
  PatientClaimsPayload,
  PostEobRequest,
  PredeterminationMismatchPayload,
  RecoupmentPostedPayload,
  RecoupmentRequest,
  RejectClaimRequest,
  SubmitClaimRequest,
  UnclaimedDayPayload,
  UnpostPaymentRequest,
  UnpostedPaymentPayload,
} from '../api/types.ts';
import { ApiError } from '../api/api.ts';
import { monthAndDay } from '../chart/labCase.ts';
import { basisMark } from '../chart/planCard.ts';
import { subscriberRelationshipLabel } from '../labels.ts';
import { officeFor } from '../shellState.ts';
import { shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import { AMOUNT_ABOVE_ZERO, NO_VALUE, formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, confirmWith } from './register.ts';

export class ClaimsRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ClaimsRefused';
  }
}

export const NOTHING_TO_CLAIM = 'Nothing to claim.';
export const NO_COVERAGE_IN_FORCE = 'No insurance coverage is in force.';
export const SELECT_A_CLAIM_FIRST = 'Select a claim first.';
export const CLAIM_CREATED = 'Claim created.';
export const CLAIM_ATTACHED = 'Attachments added.';
export const CLAIM_SUBMITTED = 'Claim submitted.';
export const CLAIM_CLOSED = 'Claim closed.';
export const CLAIM_REJECTED = 'Claim rejected.';
export const CLAIM_DENIED = 'Claim denied.';
export const CLAIM_DISCARDED = 'Claim discarded.';
export const CLAIM_REPLACED = 'Claim replaced.';
export const CARD_NOT_REFRESHED = 'The card could not be refreshed.';
export const CARD_STALE_NOTICE =
  'This view could not refresh after your last change, so what it shows may be out of date. The next action refreshes it first without saving.';
export const CARD_REREAD = 'Refreshed. No changes were saved.';
export const CARD_STILL_UNREAD = 'Still could not refresh. No changes were saved.';
export const CLAIM_CLOSE_CONFIRM = 'Close this claim without an explanation of benefits?';
export const CLAIM_DISCARD_CONFIRM = 'Discard this draft claim? Its procedures go back to Not yet claimed.';
export const CLAIM_REPLACE_CONFIRM = 'Replace this claim with a corrected one?';
export const NO_DOCUMENTS_TO_ATTACH = 'No documents on file to attach.';
export const ALL_DOCUMENTS_ATTACHED = 'Every document on file is already attached to this claim.';
export const NOT_ALLOWED_FOR_CLAIM = 'Not allowed for this claim now';
export const NOTHING_TO_FIX = 'Nothing on this claim can be fixed here.';
export const REPLACE_BEFORE_FIX = 'Replace the claim first, then fix the new draft.';
export const NOTHING_TO_RECOUP = 'Nothing paid on this claim can be recouped.';
export const PROCEDURE_NOT_ON_CHART = 'That procedure is not on the patient chart.';
export const NO_CHART_TO_FIX = 'The patient chart is not available to fix a line.';
export const REASON_REQUIRED = 'A reason is required.';
export const SURFACES_REQUIRED = 'Type the surfaces, like MO.';
export const CODE_REQUIRED = 'Type a procedure code.';
export const REFUSAL_UNPERMITTED =
  'Needs claim preparation access to reject or claim adjudication access to deny';
export const REFUSAL_CODE_REQUIRED = 'Type the code the payer gave.';
export const CAPITATION_ENCOUNTER_LABEL = 'Capitation encounter';
export const CAPITATION_ENCOUNTER_NOTE =
  'Capitation encounter — reported to the DHMO carrier under the monthly capitation payment, with $0.00 expected per claim.';

const POST = 'post';
const EOB_DISPLACES = 'eob_displaces_patient_payments';
const BALANCE_BILLING_BLOCKED = 'balance_billing_blocked';
const PROMPT_BALANCE_BILLING_OVERRIDE = 'Override reason';
const OPTION_KEY_LIMIT = 9;
const PROMPT_COVERAGE = 'Coverage';
const PROMPT_SERVICE_DATE = 'Service date';
const PROMPT_ATTACHMENTS = 'Attachments';
const NO_ATTACHMENT = 'no-attachment';
const NO_ATTACHMENT_LABEL = 'No attachment';
const NO_DATE = 'no date';
const PROMPT_METHOD = 'Payment method';
const PROMPT_PAYMENT = 'Pay this EOB from';
const NEW_PAYMENT = 'new';
const HELD_KEY_LIMIT = 9;
const PROMPT_OVERRIDE_REASON = 'Reason to submit despite the warning';
const PROMPT_PROBLEM = 'Problem to fix';
const PROMPT_FIX_LINE = 'Line to fix';
const PROMPT_FIX_REASON = 'Reason for the correction';
const PROMPT_REFUSAL = 'Payer refused';
const PROMPT_REFUSAL_CODE = 'Code';
const PROMPT_REFUSAL_TEXT = 'Reason as the payer wrote it';
const PROMPT_APPEAL = 'Appeal deadline';
const PROMPT_RECOUP_LINE = 'Line to recoup';
const PROMPT_RECOUP_REASON = 'Reason for the recoupment';
const PROMPT_UNPOST_REASON = 'Reason for un-posting';
const ADJUDICATED_STATUS = 'adjudicated';
const WARNING = 'warning';
const NUMBERING_SYSTEM = 'universal';
const WHOLE_MOUTH = 'whole_mouth';
const TYPE_CODE = 'type';
const SUGGESTION_PREFIX = 'code:';
const SEPARATOR = ' · ';

type FixField = 'tooth' | 'surfaces' | 'quadrant' | 'code';

const FIX_FIELDS: readonly (SelectOption & { id: FixField })[] = [
  { id: 'tooth', label: 'Tooth', key: 't', glyph: 'check' },
  { id: 'surfaces', label: 'Surfaces', key: 's', glyph: 'check' },
  { id: 'quadrant', label: 'Quadrant', key: 'q', glyph: 'check' },
  { id: 'code', label: 'Code', key: 'c', glyph: 'check' },
];

const QUADRANTS: readonly SelectOption[] = [
  { id: 'upper_right', label: 'Upper right (UR)', key: '1', glyph: 'check' },
  { id: 'upper_left', label: 'Upper left (UL)', key: '2', glyph: 'check' },
  { id: 'lower_left', label: 'Lower left (LL)', key: '3', glyph: 'check' },
  { id: 'lower_right', label: 'Lower right (LR)', key: '4', glyph: 'check' },
];

const REGION_WORD: Readonly<Record<string, string>> = {
  upper_right: 'UR',
  upper_left: 'UL',
  lower_left: 'LL',
  lower_right: 'LR',
  upper: 'Upper',
  lower: 'Lower',
};

const KIND_WORD: Readonly<Record<string, string>> = {
  radiograph: 'Radiograph',
  photo: 'Photo',
  scan: 'Scan',
  form: 'Form',
  perio_chart: 'Periodontal chart',
  narrative: 'Narrative',
  cbct: 'CBCT volume',
  other: 'Other',
};

const STATUS_LABEL: Readonly<Record<string, string>> = {
  created: 'Created',
  submitted: 'Submitted',
  acknowledged: 'Acknowledged, not approved',
  rejected: 'Rejected',
  denied: 'Denied',
  adjudicated: 'Adjudicated',
  closed: 'Closed',
  discarded: 'Discarded',
};

const STATUS_NOTE: Readonly<Record<string, string>> = {
  acknowledged: 'Acknowledged, not approved — no payment is expected or posted from acknowledgment alone.',
  rejected: 'Rejected at acknowledgment — never entered adjudication.',
};

const REFUSAL_KINDS: readonly (SelectOption & { id: RefusalKind })[] = [
  { id: 'reject', label: 'Rejected, not accepted for processing', key: 'r', glyph: 'check' },
  { id: 'deny', label: 'Denied after processing', key: 'd', glyph: 'check' },
];
const REJECT_PERMISSION = 'claim.prepare';
const DENY_PERMISSION = 'claim.adjudicate';

const METHODS: readonly (SelectOption & { id: InsurerMethodPayload })[] = [
  { id: 'check', label: 'Check', key: 'k', glyph: 'check' },
  { id: 'eft', label: 'EFT', key: 'e', glyph: 'check' },
];

export type UnclaimedView = {
  id: string;
  code: string;
  tooth: string;
  surfaces: string;
  provider: string;
  fee: string;
};

export type UnclaimedGroup = { date: string; rows: UnclaimedView[] };

export type ClaimRowView = {
  id: string;
  kind: ClaimKindPayload;
  summary: string;
  highlighted: boolean;
};

export type ClaimLineView = {
  id: string;
  code: string;
  tooth: string;
  surfaces: string;
  provider: string;
  npi: string;
  fee: string;
  billed: string | null;
  held: string | null;
  primaryPaid: string | null;
  primaryAllowed: string | null;
  allowed: string;
  eob: string;
  open: string;
  expected: string;
  expectedTitle: string | null;
};

export type ClaimDetailView = {
  lines: ClaimLineView[];
  showBilled: boolean;
  showHeld: boolean;
  showPrimary: boolean;
  link: string | null;
  kindNote: string | null;
  statusNote: string | null;
  refusal: string | null;
  billing: string;
  identifiers: string;
  attachments: string | null;
  predetermination: string | null;
  predeterminationWarnings: readonly PredeterminationMismatchPayload[];
  clinicalWarnings: readonly { procedureId: string; code: string; message: string }[];
};

export type NewClaimFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  data: PatientClaimsPayload;
  documents: () => Promise<readonly AttachableDocumentPayload[]>;
  create: (body: CreateClaimRequest) => Promise<ClaimCreatedPayload>;
  newKey: () => string;
};

export type AttachFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  claim: ClaimPayload;
  documents: () => Promise<readonly AttachableDocumentPayload[]>;
  attach: (body: AttachClaimDocumentsRequest) => Promise<ClaimEventPayload>;
  newKey: () => string;
};

export type SubmitFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  submit: (body: SubmitClaimRequest) => Promise<ClaimEventPayload>;
  newKey: () => string;
};

export type SubmitDraft = { overrideReason: string | null };

export type SubmitStep = (flow: SubmitFlow, draft: SubmitDraft) => Promise<void>;

export type ProblemSeverity = 'error' | 'warning';

export type ProblemRowView = {
  id: string;
  severity: ProblemSeverity;
  label: string;
  text: string;
  suggestion: string | null;
  fixable: boolean;
};

export type ReviseProcedureCommand = Extract<CoreCommandPayload, { command: 'revise_procedure' }>;

export type FixFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  claim: ClaimPayload;
  chartId: string | null;
  entries: (chartId: string) => Promise<ChartEntryPayload[]>;
  revise: (chartId: string, command: ReviseProcedureCommand) => Promise<unknown>;
};

export type RefusalKind = 'reject' | 'deny';

export type RefuseFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  today: string;
  permissions: readonly string[];
  officePermissions: readonly string[];
  reject: (body: RejectClaimRequest) => Promise<ClaimEventPayload>;
  deny: (body: DenyClaimRequest) => Promise<ClaimEventPayload>;
  newKey: () => string;
};

export type CloseFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  close: (body: ClaimActionRequest) => Promise<ClaimEventPayload>;
  newKey: () => string;
};

export type EobFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  officeId: string;
  patientName?: string;
  post: (body: PostEobRequest) => Promise<EobPostedPayload>;
  newKey: () => string;
};

export type RecoupFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  post: (body: RecoupmentRequest) => Promise<RecoupmentPostedPayload>;
  newKey: () => string;
};

export type UnpostFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  claim: ClaimPayload;
  post: (body: UnpostPaymentRequest) => Promise<UnpostedPaymentPayload>;
  newKey: () => string;
};

export type UnpostSent = {
  entry_id: string;
  amount_cents: number;
  carrier: string;
};

export type RecoupSent = {
  recoupment_id: string;
  entry_id: string;
  amount_cents: number;
  method: InsurerMethodPayload;
};

function orDash(value: string | null): string {
  return value === null || value === '' ? NO_VALUE : value;
}

function targetDisplay(tooth: string | null, region: string | null): string {
  if (tooth !== null && tooth !== '') return tooth;
  if (region !== null && region !== '') return REGION_WORD[region] ?? region;
  return NO_VALUE;
}

function sentence(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1);
}

export function statusLabel(status: string): string {
  return STATUS_LABEL[status] ?? sentence(status.replaceAll('_', ' '));
}

const CARD_KEYS: Readonly<Record<string, { route: string; actions: readonly ClaimActionPayload[] }>> = {
  n: { route: 'claims.new', actions: [] },
  t: { route: 'claims.attach', actions: ['attach'] },
  s: { route: 'claims.submit', actions: ['submit'] },
  e: { route: 'claims.eob', actions: ['post_eob'] },
  b: { route: 'claims.recoup', actions: [] },
  x: { route: 'claims.unpost', actions: ['unpost_payment'] },
  c: { route: 'claims.close', actions: ['close'] },
  r: { route: 'claims.refuse', actions: ['reject', 'deny'] },
  d: { route: 'claims.discard', actions: ['discard'] },
  a: { route: 'claims.amend', actions: ['replace'] },
  f: { route: 'claims.fix', actions: [] },
};

export type CardKeyResult = { route: string } | { refusal: string } | null;

function fixRefusal(actions: readonly string[]): string {
  return actions.includes('replace') ? REPLACE_BEFORE_FIX : NOTHING_TO_FIX;
}

export function cardKey(key: string, actions: readonly string[], fixable: boolean, recoupable = false): CardKeyResult {
  if (!Object.hasOwn(CARD_KEYS, key)) return null;
  const { route, actions: needed } = CARD_KEYS[key];
  if (route === 'claims.fix' && !fixable) return { refusal: fixRefusal(actions) };
  if (route === 'claims.recoup' && !recoupable) return { refusal: NOTHING_TO_RECOUP };
  if (needed.length > 0 && !needed.some((action) => actions.includes(action))) return { refusal: NOT_ALLOWED_FOR_CLAIM };
  return { route };
}

export function claimActionsOf(claim: ClaimPayload | null): readonly string[] {
  return claim === null ? [] : claim.allowed_actions;
}

export function highlightedClaim(claims: readonly ClaimPayload[], id: string | null): ClaimPayload | null {
  return claims.find((claim) => claim.claim_id === id) ?? claims[0] ?? null;
}

export function stepHighlight(claims: readonly ClaimPayload[], id: string | null, step: number): string | null {
  const current = highlightedClaim(claims, id);
  if (current === null) return null;
  const index = claims.indexOf(current) + step;
  return claims[Math.min(Math.max(index, 0), claims.length - 1)].claim_id;
}

export function claimOpenCents(claim: ClaimPayload): number {
  if (claim.status !== ADJUDICATED_STATUS) return 0;
  return claim.lines.reduce((sum, line) => sum + line.open_cents, 0);
}

const CLAIM_ORDINAL_LABEL: Readonly<Record<CoverageOrdinalPayload, string>> = {
  primary: 'Primary',
  secondary: 'Secondary',
};

export function claimSummary(claim: ClaimPayload): string {
  const open = claimOpenCents(claim);
  return [
    CLAIM_ORDINAL_LABEL[claim.coverage_ordinal],
    claim.carrier,
    claim.plan,
    ...(claim.claim_kind === 'encounter' ? [CAPITATION_ENCOUNTER_LABEL] : []),
    statusLabel(claim.status),
    `Fee ${formatCents(claim.fee_cents)}`,
    `Allowed ${formatCents(claim.allowed_cents)}`,
    ...(open > 0 ? [`Open ${formatCents(open)}`] : []),
  ].join(SEPARATOR);
}

export function refusalText(refusal: ClaimRefusalPayload): string {
  return [
    sentence(refusal.kind),
    refusal.code,
    refusal.text,
    ...(refusal.appeal_due_on === null ? [] : [`appeal by ${shortDate(refusal.appeal_due_on)}`]),
  ].join(SEPARATOR);
}

export function claimRows(claims: readonly ClaimPayload[], id: string | null): ClaimRowView[] {
  const shown = highlightedClaim(claims, id);
  return claims.map((claim) => ({
    id: claim.claim_id,
    kind: claim.claim_kind,
    summary: claimSummary(claim),
    highlighted: claim === shown,
  }));
}

export function unclaimedGroups(data: PatientClaimsPayload): UnclaimedGroup[] {
  return data.unclaimed.map((day) => ({
    date: day.service_date,
    rows: day.procedures.map((procedure) => ({
      id: procedure.procedure_id,
      code: procedure.code,
      tooth: targetDisplay(procedure.tooth, procedure.region),
      surfaces: orDash(procedure.surfaces),
      provider: procedure.provider,
      fee: formatCents(procedure.fee_cents),
    })),
  }));
}

function eobText(claim: ClaimPayload, line: ClaimLinePayload): string {
  if (line.eob === null) return NO_VALUE;
  const writeOff =
    (claim.held_write_off_cents ?? 0) > 0
      ? `Write-off ${formatCents(line.eob.write_off)} held`
      : `Write-off ${formatCents(line.eob.write_off)}`;
  return [`Allowed ${formatCents(line.eob.allowed)}`, writeOff, `Paid ${formatCents(line.eob.paid)}`, `Patient ${formatCents(line.eob.patient)}`].join(SEPARATOR);
}

function openText(claim: ClaimPayload, line: ClaimLinePayload): string {
  return claim.status === ADJUDICATED_STATUS && line.eob !== null ? formatCents(line.open_cents) : NO_VALUE;
}

function expectedView(line: ClaimLinePayload): { expected: string; expectedTitle: string | null } {
  const mark = line.expected_basis.kind === 'unknown' ? basisMark(line.expected_basis) : null;
  if (mark !== null) return { expected: mark.word, expectedTitle: mark.title };
  return { expected: line.expected_cents === null ? NO_VALUE : formatCents(line.expected_cents), expectedTitle: null };
}

function moneyOrDash(cents: number | null | undefined): string {
  return cents == null ? NO_VALUE : formatCents(cents);
}

function followedEob(claim: ClaimPayload, line: ClaimLinePayload, claims: readonly ClaimPayload[]) {
  if (claim.follows_claim_id == null) return null;
  const followed = claims.find((other) => other.claim_id === claim.follows_claim_id);
  const earlier = followed?.lines.find((other) => other.procedure_id === line.procedure_id);
  return earlier?.eob ?? null;
}

function earliestServiceDate(claim: ClaimPayload): string | null {
  const dates = claim.lines.map((line) => line.service_date).filter((date) => date !== '').sort();
  return dates[0] ?? null;
}

export function claimLink(claim: ClaimPayload, claims: readonly ClaimPayload[]): string | null {
  if (claim.follows_claim_id != null) {
    const followed = claims.find((other) => other.claim_id === claim.follows_claim_id);
    const day = followed === undefined ? null : earliestServiceDate(followed);
    return followed === undefined || day === null ? null : `Secondary to the ${followed.carrier} claim of ${shortDate(day)}`;
  }
  if (claim.replaces_claim_id != null) {
    const replaced = claims.find((other) => other.claim_id === claim.replaces_claim_id);
    const day = replaced?.refused_on ?? null;
    return day === null ? null : `Replaces the claim denied ${shortDate(day)}`;
  }
  return null;
}

export function claimDetail(claim: ClaimPayload, claims: readonly ClaimPayload[] = [claim]): ClaimDetailView {
  const showBilled = claim.lines.some((line) => line.billed_cents != null);
  const showHeld = claim.lines.some((line) => line.held_write_off_cents != null);
  const primary = claim.lines.map((line) => followedEob(claim, line, claims));
  const showPrimary = primary.some((entry) => entry !== null);
  return {
    showBilled,
    showHeld,
    showPrimary,
    link: claimLink(claim, claims),
    kindNote: claim.claim_kind === 'encounter' ? CAPITATION_ENCOUNTER_NOTE : null,
    statusNote: STATUS_NOTE[claim.status] ?? null,
    refusal: claim.refusal === null ? null : refusalText(claim.refusal),
    lines: claim.lines.map((line, index) => ({
      id: line.procedure_id,
      code: line.code,
      tooth: targetDisplay(line.tooth, line.region),
      surfaces: orDash(line.surfaces),
      provider: line.provider,
      npi: orDash(line.npi),
      fee: formatCents(line.fee_cents),
      billed: showBilled ? moneyOrDash(line.billed_cents) : null,
      held: showHeld ? moneyOrDash(line.held_write_off_cents) : null,
      primaryPaid: showPrimary ? moneyOrDash(primary[index]?.paid) : null,
      primaryAllowed: showPrimary ? moneyOrDash(primary[index]?.allowed) : null,
      allowed: formatCents(line.allowed_cents),
      eob: eobText(claim, line),
      open: openText(claim, line),
      ...expectedView(line),
    })),
    billing: [
      `Billing NPI ${orDash(claim.billing.billing_npi)}`,
      `Tax ID ${orDash(claim.billing.tax_id)}`,
      `Place of service ${claim.billing.place_of_service}`,
    ].join(SEPARATOR),
    identifiers: [
      `Member ${orDash(claim.identifiers.member_id)}`,
      `Group ${orDash(claim.identifiers.group_number)}`,
      `Subscriber ${claim.identifiers.subscriber} (${subscriberRelationshipLabel(claim.identifiers.relationship)})`,
      `Claim no. ${claim.claim_id}`,
    ].join(SEPARATOR),
    attachments: claimAttachments(claim),
    predetermination:
      claim.predetermination_number !== null ? `Predetermination #${claim.predetermination_number}` : null,
    predeterminationWarnings: claim.predetermination_warnings,
    clinicalWarnings: claim.lines
      .filter((line): line is ClaimLinePayload & { clinical_warning: string } => line.clinical_warning !== null)
      .map((line) => ({
        procedureId: line.procedure_id,
        code: line.code,
        message: line.clinical_warning,
      })),
  };
}

function kindWord(kind: string): string {
  return KIND_WORD[kind] ?? kind;
}

function toothMarks(teeth: readonly string[]): string {
  return teeth.map((tooth) => `#${tooth}`).join(' ');
}

function acquiredDay(acquiredOn: string | null): string {
  return acquiredOn === null ? NO_DATE : monthAndDay(acquiredOn);
}

function attachmentOption(document: AttachableDocumentPayload): string {
  return [kindWord(document.kind), toothMarks(document.teeth), document.procedure_code ?? '', acquiredDay(document.acquired_on)]
    .filter((part) => part !== '')
    .join(SEPARATOR);
}

function attachmentPhrase(attachment: ClaimAttachmentPayload): string {
  const base = [kindWord(attachment.kind), toothMarks(attachment.teeth), acquiredDay(attachment.acquired_on)]
    .filter((part) => part !== '')
    .join(' ');
  return attachment.sent ? `${base} (sent)` : base;
}

function claimAttachments(claim: ClaimPayload): string | null {
  if (claim.attachments.length === 0) return null;
  return `Attachments: ${claim.attachments.map(attachmentPhrase).join('; ')}`;
}

export function claimsOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new ClaimsRefused('The current office is not available; choose an office on the day book.');
  }
  return office;
}

function numbered(labels: readonly (readonly [string, string])[]): SelectOption[] {
  return labels.map(([id, label], index) => ({
    id,
    label,
    glyph: 'check',
    ...(index < OPTION_KEY_LIMIT ? { key: String(index + 1) } : {}),
  }));
}

function coverageOptions(data: PatientClaimsPayload): SelectOption[] {
  return numbered(
    data.coverages.map((coverage) => [
      coverage.coverage_id,
      [
        coverage.carrier,
        coverage.plan,
        ...(coverage.plan_kind === 'dhmo' && !coverage.plan.toUpperCase().includes('DHMO') ? ['DHMO'] : []),
        coverage.ordinal,
        coverage.member_id ?? 'no member id',
      ].join(SEPARATOR),
    ]),
  );
}

function totalCents(day: UnclaimedDayPayload): number {
  return day.procedures.reduce((sum, procedure) => sum + procedure.fee_cents, 0);
}

function dayLabel(day: UnclaimedDayPayload): string {
  const count = day.procedures.length;
  return [shortDate(day.service_date), `${count} ${count === 1 ? 'procedure' : 'procedures'}`, formatCents(totalCents(day))].join(SEPARATOR);
}

function confirmSentence(day: UnclaimedDayPayload, attachmentCount: number): string {
  const summary = `Create a claim for ${dayLabel(day)}`;
  if (attachmentCount === 0) return summary;
  const word = attachmentCount === 1 ? 'attachment' : 'attachments';
  return `${summary}${SEPARATOR}${attachmentCount} ${word}`;
}

function attachmentChoices(documents: readonly AttachableDocumentPayload[]): SelectOption[] {
  return [
    { id: NO_ATTACHMENT, label: NO_ATTACHMENT_LABEL, glyph: 'check' },
    ...numbered(documents.map((document) => [document.document_id, attachmentOption(document)])),
  ];
}

async function chosenDocuments(flow: NewClaimFlow, documents: readonly AttachableDocumentPayload[]): Promise<string[]> {
  const picked = await flow.menu.select(attachmentChoices(documents), { multiple: true, prompt: PROMPT_ATTACHMENTS });
  const marked = new Set(typeof picked === 'string' ? [picked] : picked);
  return documents.filter((document) => marked.has(document.document_id)).map((document) => document.document_id);
}

export async function runNewClaim(flow: NewClaimFlow): Promise<ClaimCreatedPayload> {
  await Promise.resolve();
  if (flow.data.unclaimed.length === 0) throw new ClaimsRefused(NOTHING_TO_CLAIM);
  if (flow.data.coverages.length === 0) throw new ClaimsRefused(NO_COVERAGE_IN_FORCE);
  const coverageId = await ask(flow, coverageOptions(flow.data), PROMPT_COVERAGE);
  const dayId = await ask(
    flow,
    numbered(flow.data.unclaimed.map((day) => [day.service_date, dayLabel(day)])),
    PROMPT_SERVICE_DATE,
  );
  const day = flow.data.unclaimed.find((entry) => entry.service_date === dayId);
  if (day === undefined) throw new ClaimsRefused(NOTHING_TO_CLAIM);
  const documents = await flow.menu.wait(flow.documents());
  const documentIds = documents.length === 0 ? [] : await chosenDocuments(flow, documents);
  const summary = confirmSentence(day, documentIds.length);
  await confirmWith(flow, { id: POST, label: 'Create claim', glyph: 'check' }, summary);
  return flow.create({
    idempotency_key: flow.newKey(),
    coverage_id: coverageId,
    procedure_ids: day.procedures.map((procedure) => procedure.procedure_id),
    document_ids: documentIds,
  });
}

function attachConfirmSentence(claim: ClaimPayload, count: number): string {
  const word = count === 1 ? 'document' : 'documents';
  return `Attach ${count} ${word} to ${claim.carrier}${SEPARATOR}${claim.plan}?`;
}

export async function runAttach(flow: AttachFlow): Promise<ClaimEventPayload> {
  await Promise.resolve();
  if (!flow.claim.allowed_actions.includes('attach')) throw new ClaimsRefused(NOT_ALLOWED_FOR_CLAIM);
  const documents = await flow.menu.wait(flow.documents());
  if (documents.length === 0) throw new ClaimsRefused(NO_DOCUMENTS_TO_ATTACH);
  const attached = new Set(flow.claim.attachments.map((attachment) => attachment.document_id));
  const available = documents.filter((document) => !attached.has(document.document_id));
  if (available.length === 0) throw new ClaimsRefused(ALL_DOCUMENTS_ATTACHED);
  const picked = await flow.menu.select(
    numbered(available.map((document) => [document.document_id, attachmentOption(document)])),
    { multiple: true, prompt: PROMPT_ATTACHMENTS },
  );
  const marked = new Set(typeof picked === 'string' ? [picked] : picked);
  const documentIds = available.filter((document) => marked.has(document.document_id)).map((document) => document.document_id);
  if (documentIds.length === 0) throw new MenuCancel();
  const summary = attachConfirmSentence(flow.claim, documentIds.length);
  await confirmWith(flow, { id: POST, label: 'Attach documents', glyph: 'check' }, summary);
  return flow.attach({ idempotency_key: flow.newKey(), document_ids: documentIds });
}

async function confirmSubmit(flow: SubmitFlow): Promise<void> {
  const prompt = `Submit to ${flow.claim.carrier}${SEPARATOR}${flow.claim.plan} on paper?`;
  await confirmWith(flow, { id: POST, label: 'Submit claim', glyph: 'check' }, prompt);
}

async function askReason(flow: Pick<SubmitFlow, 'menu'>, prompt: string, confirms = false): Promise<string> {
  const reason = (await (confirms ? flow.menu.input(prompt, { confirms }) : flow.menu.input(prompt))).trim();
  if (reason === '') throw new ClaimsRefused(REASON_REQUIRED);
  return reason;
}

async function requireOverrideReason(flow: SubmitFlow, draft: SubmitDraft): Promise<void> {
  draft.overrideReason = await askReason(flow, PROMPT_OVERRIDE_REASON);
}

export const SUBMIT_STEPS: readonly SubmitStep[] = [confirmSubmit];

export function hasWarning(claim: ClaimPayload): boolean {
  return claim.problems.some((problem) => problem.severity === WARNING);
}

export function submitSteps(claim: ClaimPayload): readonly SubmitStep[] {
  return hasWarning(claim) ? [requireOverrideReason, ...SUBMIT_STEPS] : SUBMIT_STEPS;
}

export async function runSubmit(flow: SubmitFlow, steps: readonly SubmitStep[] = submitSteps(flow.claim)): Promise<ClaimEventPayload> {
  await Promise.resolve();
  const draft: SubmitDraft = { overrideReason: null };
  for (const step of steps) await step(flow, draft);
  const override = draft.overrideReason === null ? {} : { override_reason: draft.overrideReason };
  return flow.submit({ idempotency_key: flow.newKey(), ...override });
}

function isFixField(field: string | null): field is FixField {
  return field === 'tooth' || field === 'surfaces' || field === 'quadrant' || field === 'code';
}

function isFixable(problem: ClaimProblemPayload): boolean {
  return problem.procedure_id !== null && isFixField(problem.field);
}

function problemLine(claim: ClaimPayload, problem: ClaimProblemPayload): ClaimLinePayload | undefined {
  return claim.lines.find((line) => line.procedure_id === problem.procedure_id);
}

function lineLabel(line: ClaimLinePayload): string {
  return `Line ${line.line_number} ${line.code}`;
}

function problemLabel(claim: ClaimPayload, problem: ClaimProblemPayload): string | null {
  if (problem.line_number === null) return null;
  const line = claim.lines.find((entry) => entry.line_number === problem.line_number);
  return [`Line ${problem.line_number}`, line?.code].filter((part) => part !== undefined).join(' ');
}

export function claimFixable(claim: ClaimPayload | null): boolean {
  if (claim === null) return false;
  return claim.problems.some(isFixable) || (claim.allowed_actions.includes('submit') && claim.lines.length > 0);
}

export function problemRows(claim: ClaimPayload): ProblemRowView[] {
  return claim.problems.map((problem, index) => {
    const label = problemLabel(claim, problem);
    const severity: ProblemSeverity = problem.severity === WARNING ? 'warning' : 'error';
    return {
      id: `${index}:${problem.code}`,
      severity,
      label: severity === 'warning' ? 'Warning' : 'Error',
      text: label === null ? problem.message : `${label}: ${problem.message}`,
      suggestion: problem.suggested_codes.length === 0 ? null : `Suggested: ${problem.suggested_codes.join(', ')}`,
      fixable: isFixable(problem),
    };
  });
}

type TargetParts = Pick<AnatomicalTargetPayload, 'tooth' | 'surfaces' | 'region_kind' | 'region'>;

function targetOf(parts: TargetParts): AnatomicalTargetPayload {
  const numbered = parts.tooth !== null || (parts.region_kind !== null && parts.region_kind !== WHOLE_MOUTH);
  return { numbering_system: numbered ? NUMBERING_SYSTEM : null, ...parts };
}

async function currentParts(flow: FixFlow, chartId: string, procedureId: string): Promise<TargetParts> {
  const entry = (await flow.menu.wait(flow.entries(chartId))).find((candidate) => candidate.stream === 'procedure' && candidate.id === procedureId);
  if (entry === undefined) throw new ClaimsRefused(PROCEDURE_NOT_ON_CHART);
  return { tooth: entry.tooth, surfaces: entry.surfaces, region_kind: entry.region_kind, region: entry.region };
}

async function chosenCode(flow: FixFlow, prompt: string, suggested: readonly string[]): Promise<string> {
  const options: SelectOption[] = suggested.map((code, index) => ({
    id: SUGGESTION_PREFIX + code,
    label: code,
    glyph: 'check',
    ...(index < OPTION_KEY_LIMIT ? { key: String(index + 1) } : {}),
  }));
  const picked = options.length === 0 ? TYPE_CODE : await ask(flow, [...options, { id: TYPE_CODE, label: 'Type another code', key: 't', glyph: 'search' }], prompt);
  if (picked.startsWith(SUGGESTION_PREFIX)) return picked.slice(SUGGESTION_PREFIX.length);
  const typed = (await flow.menu.input(`${prompt}${SEPARATOR}Type the code`)).trim();
  if (typed === '') throw new ClaimsRefused(CODE_REQUIRED);
  return typed;
}

type FixTarget = {
  procedureId: string;
  where: string;
  field: FixField;
  suggested: readonly string[];
};

async function chosenProblem(flow: FixFlow, fixable: readonly ClaimProblemPayload[]): Promise<ClaimProblemPayload> {
  if (fixable.length === 1) return fixable[0];
  const rows = problemRows(flow.claim).filter((row) => row.fixable);
  const id = await ask(flow, numbered(rows.map((row) => [row.id, row.text])), PROMPT_PROBLEM);
  const index = rows.findIndex((row) => row.id === id);
  const picked = fixable[index];
  if (picked === undefined) throw new MenuCancel();
  return picked;
}

async function chosenLine(flow: FixFlow): Promise<ClaimLinePayload> {
  if (flow.claim.lines.length === 0) throw new ClaimsRefused(NOTHING_TO_FIX);
  if (flow.claim.lines.length === 1) return flow.claim.lines[0];
  const options = numbered(flow.claim.lines.map((line) => [line.procedure_id, `Line ${line.line_number} ${lineTitle(line)}`]));
  const picked = await ask(flow, options, PROMPT_FIX_LINE);
  const line = flow.claim.lines.find((entry) => entry.procedure_id === picked);
  if (line === undefined) throw new MenuCancel();
  return line;
}

async function chosenFix(flow: FixFlow): Promise<FixTarget> {
  const fixable = flow.claim.problems.filter(isFixable);
  if (fixable.length > 0) {
    const problem = await chosenProblem(flow, fixable);
    const line = problemLine(flow.claim, problem);
    if (line === undefined || problem.procedure_id === null || !isFixField(problem.field)) throw new ClaimsRefused(NOTHING_TO_FIX);
    return {
      procedureId: problem.procedure_id,
      where: problemLabel(flow.claim, problem) ?? line.code,
      field: problem.field,
      suggested: problem.suggested_codes,
    };
  }
  if (!flow.claim.allowed_actions.includes('submit')) throw new ClaimsRefused(fixRefusal(flow.claim.allowed_actions));
  const line = await chosenLine(flow);
  const where = lineLabel(line);
  const picked = await ask(flow, FIX_FIELDS, `${where}${SEPARATOR}Field`);
  if (!isFixField(picked)) throw new MenuCancel();
  return { procedureId: line.procedure_id, where, field: picked, suggested: [] };
}

export async function runFix(flow: FixFlow): Promise<string> {
  await Promise.resolve();
  if (flow.chartId === null) throw new ClaimsRefused(NO_CHART_TO_FIX);
  const fix = await chosenFix(flow);
  const prompt = (field: string) => `${fix.where}${SEPARATOR}${field}`;
  const current = await currentParts(flow, flow.chartId, fix.procedureId);
  let target = targetOf(current);
  let code: string | null = null;
  if (fix.field === 'tooth') target = targetOf({ tooth: await flow.menu.typed(prompt('Tooth'), { kind: 'number' }), surfaces: current.surfaces, region_kind: null, region: null });
  else if (fix.field === 'surfaces') {
    const surfaces = (await flow.menu.input(prompt('Surfaces'))).trim().toUpperCase();
    if (surfaces === '') throw new ClaimsRefused(SURFACES_REQUIRED);
    target = targetOf({ ...current, surfaces });
  } else if (fix.field === 'quadrant') {
    const region = await ask(flow, QUADRANTS, prompt('Quadrant'));
    target = targetOf({ tooth: null, surfaces: null, region_kind: 'quadrant', region });
  } else code = await chosenCode(flow, prompt('Code'), fix.suggested);
  const reason = await askReason(flow, prompt(PROMPT_FIX_REASON), true);
  await flow.revise(flow.chartId, {
    command: 'revise_procedure',
    procedure_id: fix.procedureId,
    ...(code === null ? {} : { code }),
    target,
    reason,
  });
  return fix.where;
}

export function claimFixed(where: string, name: string): string {
  return `Corrected ${where} for ${name}.`;
}

function lineTitle(line: ClaimLinePayload): string {
  const site = line.tooth !== null && line.tooth !== '' ? line.tooth : line.region !== null && line.region !== '' ? (REGION_WORD[line.region] ?? line.region) : null;
  return [line.code, site, line.surfaces].filter((part): part is string => part !== null && part !== '').join(' ');
}

function owedOn(line: ClaimLinePayload): number {
  return line.eob === null ? line.fee_cents : line.open_cents;
}

function patientDefault(line: ClaimLinePayload, writeOff: number, paid: number): number {
  const expected = line.eob === null ? line.expected_cents : null;
  const reckoned = expected !== null && paid < expected ? expected : paid;
  return Math.max(0, owedOn(line) - writeOff - reckoned);
}

async function amount(flow: EobFlow, line: ClaimLinePayload, label: string, fallback: number | null): Promise<number> {
  const prompt = `${lineTitle(line)}${SEPARATOR}${label}`;
  if (fallback === null) return Number(await flow.menu.typed(prompt, { kind: 'money' }));
  const typed = await flow.menu.typed(prompt, { kind: 'money', optional: true, blankHint: `Press Enter for ${formatCents(fallback)}.` });
  return typed === null ? fallback : Number(typed);
}

function followFirstEob(claim: ClaimPayload, line: ClaimLinePayload): boolean {
  return claim.follows_claim_id != null && line.eob === null;
}

async function eobLine(flow: EobFlow, line: ClaimLinePayload): Promise<EobLineRequest> {
  if (line.eob !== null && line.open_cents === 0) {
    return { procedure_id: line.procedure_id, allowed_cents: line.eob.allowed, write_off_cents: 0, paid_cents: 0, patient_cents: 0, open_cents: 0 };
  }
  if (followFirstEob(flow.claim, line)) {
    const allowed = await amount(flow, line, 'Allowed', line.allowed_cents);
    const paid = await amount(flow, line, 'Paid', null);
    if (paid > line.fee_cents) {
      throw new ClaimsRefused(`${flow.claim.carrier} cannot pay more than ${formatCents(line.fee_cents)} on this line.`);
    }
    const patient = await amount(flow, line, 'Patient', Math.max(0, (line.billed_cents ?? 0) - paid));
    const writeOffDefault = line.fee_cents - paid - patient;
    const writeOff = await amount(flow, line, 'Write-off', writeOffDefault);
    if (writeOff > writeOffDefault) {
      throw new ClaimsRefused(
        `Write-off cannot exceed ${formatCents(writeOffDefault)} on this line: ${formatCents(line.fee_cents)} less ${formatCents(paid)} paid and ${formatCents(patient)} patient.`,
      );
    }
    return {
      procedure_id: line.procedure_id,
      allowed_cents: allowed,
      write_off_cents: writeOff,
      paid_cents: paid,
      patient_cents: patient,
      open_cents: Math.max(0, line.fee_cents - writeOff - paid - patient),
    };
  }
  const allowed = await amount(flow, line, 'Allowed', line.eob === null ? line.allowed_cents : line.eob.allowed);
  const writeOffDefault = line.eob === null ? (line.in_network ? Math.max(0, line.fee_cents - allowed) : 0) : 0;
  const writeOff = await amount(flow, line, 'Write-off', writeOffDefault);
  const paid = await amount(flow, line, 'Paid', null);
  const patient = await amount(flow, line, 'Patient', patientDefault(line, writeOff, paid));
  return {
    procedure_id: line.procedure_id,
    allowed_cents: allowed,
    write_off_cents: writeOff,
    paid_cents: paid,
    patient_cents: patient,
    open_cents: Math.max(0, owedOn(line) - writeOff - paid - patient),
  };
}

function summed(lines: readonly EobLineRequest[], pick: (line: EobLineRequest) => number): number {
  return lines.reduce((sum, line) => sum + pick(line), 0);
}

function heldWriteOff(claim: ClaimPayload | undefined): number {
  if (claim === undefined) return 0;
  return claim.lines.reduce((sum, line) => sum + (line.held_write_off_cents ?? 0), 0);
}

export function eobSummary(lines: readonly EobLineRequest[], method: string, claim?: ClaimPayload): string {
  const open = summed(lines, (line) => line.open_cents ?? 0);
  const writeOff = summed(lines, (line) => line.write_off_cents);
  const held = heldWriteOff(claim);
  const writeOffText =
    claim?.follows_claim_id != null && held !== writeOff
      ? `Write-off ${formatCents(writeOff)} (held ${formatCents(held)})`
      : `Write-off ${formatCents(writeOff)}`;
  const nextCarrier = claim?.next_carrier ?? null;
  return [
    'Post EOB',
    writeOffText,
    `Insurance ${formatCents(summed(lines, (line) => line.paid_cents))}`,
    `Patient ${formatCents(summed(lines, (line) => line.patient_cents))}`,
    ...(open > 0 ? [`Left open ${formatCents(open)}`] : []),
    method,
    ...(nextCarrier === null || nextCarrier === '' ? [] : [`Write-off held for ${nextCarrier}`]),
  ].join(SEPARATOR);
}

type EobPayment = { request: Pick<PostEobRequest, 'method' | 'from_receipt_id'>; label: string };

function heldMethod(held: HeldPaymentPayload): string {
  return METHODS.find((option) => option.id === held.method)?.label ?? held.method;
}

function heldOption(held: HeldPaymentPayload, index: number): SelectOption {
  return {
    id: held.receipt_id,
    label: `Held: ${heldMethod(held)}, ${monthAndDay(held.received_on)}, ${formatCents(held.remainder_cents)} left`,
    key: String(index + 1),
    glyph: 'check',
  };
}

function coveringPayment(held: readonly HeldPaymentPayload[], paidCents: number): string {
  const covering = held.filter((payment) => payment.remainder_cents >= paidCents);
  return covering.length === 1 ? covering[0].receipt_id : NEW_PAYMENT;
}

async function newPayment(flow: EobFlow): Promise<EobPayment> {
  const picked = await ask(flow, METHODS, PROMPT_METHOD);
  const method = METHODS.find((option) => option.id === picked);
  if (method === undefined) throw new MenuCancel();
  return { request: { method: method.id }, label: method.label };
}

async function eobPayment(flow: EobFlow, paidCents: number): Promise<EobPayment> {
  const held = flow.claim.held_payments.slice(0, HELD_KEY_LIMIT);
  if (held.length === 0 || paidCents <= 0) return newPayment(flow);
  const options = [...held.map(heldOption), { id: NEW_PAYMENT, label: 'New payment', key: 'n', glyph: 'check' }];
  const picked = await flow.menu.select(options, { prompt: PROMPT_PAYMENT, initial: coveringPayment(held, paidCents) });
  if (typeof picked !== 'string') throw new MenuCancel();
  const chosen = held.find((payment) => payment.receipt_id === picked);
  if (chosen === undefined) return newPayment(flow);
  return { request: { from_receipt_id: chosen.receipt_id }, label: `From the held ${heldMethod(chosen)} of ${monthAndDay(chosen.received_on)}` };
}

export async function runEob(flow: EobFlow): Promise<EobPostedPayload> {
  await Promise.resolve();
  const lines: EobLineRequest[] = [];
  for (const line of flow.claim.lines) lines.push(await eobLine(flow, line));
  const payment = await eobPayment(flow, summed(lines, (line) => line.paid_cents));
  const summary = eobSummary(lines, payment.label, flow.claim);
  await confirmWith(flow, { id: POST, label: 'Post EOB', glyph: 'check' }, summary);
  return postConfirmingDisplacement(flow, { office_id: flow.officeId, ...payment.request, lines });
}

type Displacement = { message: string; cents: number };

type BalanceBillingBlock = {
  message: string;
  code: string;
  contractedAllowedCents: number;
  attemptedCents: number;
  overridable: boolean;
};

function displacementOf(error: unknown): Displacement | null {
  if (!(error instanceof ApiError) || error.code !== EOB_DISPLACES) return null;
  const body = error.body;
  return 'displaced_cents' in body ? { message: body.message, cents: body.displaced_cents } : null;
}

function balanceBillingOf(error: unknown): BalanceBillingBlock | null {
  if (!(error instanceof ApiError) || error.code !== BALANCE_BILLING_BLOCKED) return null;
  const body = error.body;
  if (!('contracted_allowed_cents' in body)) return null;
  return {
    message: body.message,
    code: body.code,
    contractedAllowedCents: body.contracted_allowed_cents,
    attemptedCents: body.attempted_cents,
    overridable: body.overridable,
  };
}

export async function postConfirmingDisplacement(
  flow: Pick<EobFlow, 'menu' | 'post' | 'newKey' | 'patientName'>,
  request: Omit<PostEobRequest, 'idempotency_key' | 'confirmed_displaced_cents' | 'balance_billing_override'>,
): Promise<EobPostedPayload> {
  let confirmed: number | null = null;
  let overrideReason: string | null = null;
  for (;;) {
    try {
      const confirmation = confirmed === null ? {} : { confirmed_displaced_cents: confirmed };
      const override = overrideReason === null ? {} : { balance_billing_override: overrideReason };
      return await flow.post({ idempotency_key: flow.newKey(), ...request, ...confirmation, ...override });
    } catch (error) {
      const block = balanceBillingOf(error);
      if (block !== null) {
        if (!block.overridable) throw new ClaimsRefused(block.message);
        const reason = await askReason(flow, `${block.message} ${PROMPT_BALANCE_BILLING_OVERRIDE}`);
        const subject = flow.patientName ?? 'the patient';
        const prompt = `Bill above the ${formatCents(block.contractedAllowedCents)} contracted amount for ${subject}? Reason: ${reason}`;
        await confirmWith(flow, { id: POST, label: 'Override contracted amount', glyph: 'check' }, prompt);
        overrideReason = reason;
        continue;
      }
      const displacement = displacementOf(error);
      if (displacement === null) throw error;
      await confirmWith(flow, { id: POST, label: 'Post EOB and move patient payment', glyph: 'check' }, displacement.message);
      confirmed = displacement.cents;
    }
  }
}

export function eobPosted(posted: EobPostedPayload, name: string): string {
  const moved = posted.displaced_cents > 0 ? ` · ${formatCents(posted.displaced_cents)} moved to patient credit` : '';
  return `Posted EOB for ${name}: write-off ${formatCents(posted.write_off_cents)}, insurance ${formatCents(posted.paid_cents)}, patient ${formatCents(posted.patient_cents)}${moved}.`;
}

function summedLines(claim: ClaimPayload, pick: (line: ClaimLinePayload) => number): number {
  return claim.lines.reduce((sum, line) => sum + pick(line), 0);
}

export function closeConfirm(claim: ClaimPayload): string {
  const open = claimOpenCents(claim);
  const follow = claim.follows_claim_id != null;
  if (follow && claim.lines.every((line) => line.eob === null)) {
    const held = summedLines(claim, (line) => line.held_write_off_cents ?? 0);
    const billed = summedLines(claim, (line) => line.billed_cents ?? 0);
    return `Close without billing ${claim.carrier}? The ${formatCents(held)} write-off posts now and ${formatCents(billed)} becomes the patient's.`;
  }
  if (follow && open > 0) {
    const writeOff = summedLines(claim, (line) => line.eob?.write_off ?? 0);
    return `Close with ${formatCents(open)} unpaid by ${claim.carrier}? It becomes the patient's and the ${formatCents(writeOff)} write-off posts now.`;
  }
  if (claim.next_carrier != null && claim.next_carrier !== '' && open > 0) {
    const followsFor = summedLines(claim, (line) => (line.eob?.patient ?? 0) + line.open_cents);
    return `Close with ${formatCents(open)} unpaid by ${claim.carrier}? A claim to ${claim.next_carrier} follows for ${formatCents(followsFor)}.`;
  }
  return open > 0 ? `Close with ${formatCents(open)} unpaid by ${claim.carrier}? It becomes the patient's.` : CLAIM_CLOSE_CONFIRM;
}

export async function runClose(flow: CloseFlow): Promise<ClaimEventPayload> {
  await Promise.resolve();
  const prompt = closeConfirm(flow.claim);
  await confirmWith(flow, { id: POST, label: 'Close claim', glyph: 'check' }, prompt);
  return flow.close({ idempotency_key: flow.newKey() });
}

async function askRefusalCode(flow: RefuseFlow): Promise<string> {
  const code = (await flow.menu.input(PROMPT_REFUSAL_CODE)).trim();
  if (code === '') throw new ClaimsRefused(REFUSAL_CODE_REQUIRED);
  return code;
}

export function refusalKinds(actions: readonly string[], permissions: readonly string[], officePermissions: readonly string[]): RefusalKind[] {
  const kinds: RefusalKind[] = [];
  if (actions.includes('reject') && permissions.includes(REJECT_PERMISSION)) kinds.push('reject');
  if (actions.includes('deny') && officePermissions.includes(DENY_PERMISSION)) kinds.push('deny');
  return kinds;
}

export async function runRefuse(flow: RefuseFlow): Promise<RefusalKind> {
  await Promise.resolve();
  const allowed = refusalKinds(flow.claim.allowed_actions, flow.permissions, flow.officePermissions);
  const options = REFUSAL_KINDS.filter((option) => allowed.includes(option.id));
  if (options.length === 0) throw new ClaimsRefused(NOT_ALLOWED_FOR_CLAIM);
  const picked = await ask(flow, options, PROMPT_REFUSAL);
  const kind = options.find((option) => option.id === picked);
  if (kind === undefined) throw new MenuCancel();
  const code = await askRefusalCode(flow);
  const text = await askReason(flow, PROMPT_REFUSAL_TEXT);
  const appealDueOn = kind.id === 'deny' ? await flow.menu.typed(PROMPT_APPEAL, { kind: 'date', today: flow.today }) : null;
  const refusal: ClaimRefusalPayload = { kind: kind.id === 'deny' ? 'denied' : 'rejected', code, text, appeal_due_on: appealDueOn };
  const prompt = `${PROMPT_REFUSAL}${SEPARATOR}${refusalText(refusal)}`;
  await confirmWith(flow, { id: POST, label: kind.id === 'deny' ? 'Deny claim' : 'Reject claim', glyph: 'check' }, prompt);
  const body = { idempotency_key: flow.newKey(), code, text };
  if (appealDueOn === null) await flow.reject(body);
  else await flow.deny({ ...body, appeal_due_on: appealDueOn });
  return kind.id;
}

export function recoupableLines(claim: ClaimPayload): ClaimLinePayload[] {
  return claim.lines.filter((line) => line.recoupable_cents > 0);
}

export function claimRecoupable(claim: ClaimPayload | null): boolean {
  return claim !== null && recoupableLines(claim).length > 0;
}

function methodLabel(method: InsurerMethodPayload): string {
  return METHODS.find((option) => option.id === method)?.label ?? method;
}

export function recoupSummary(
  claim: ClaimPayload,
  line: ClaimLinePayload,
  amountCents: number,
  method: string,
  reason: string,
): string {
  return [`Recoup ${formatCents(amountCents)} from ${claim.carrier} on ${lineTitle(line)}`, method, reason].join(SEPARATOR);
}

async function chosenRecoupLine(flow: RecoupFlow, lines: readonly ClaimLinePayload[]): Promise<ClaimLinePayload> {
  if (lines.length === 1) return lines[0];
  const options = numbered(lines.map((line) => [line.procedure_id, `${lineTitle(line)}${SEPARATOR}${formatCents(line.recoupable_cents)} paid`]));
  const picked = await ask(flow, options, PROMPT_RECOUP_LINE);
  const line = lines.find((entry) => entry.procedure_id === picked);
  if (line === undefined) throw new MenuCancel();
  return line;
}

export async function runRecoup(flow: RecoupFlow): Promise<RecoupSent> {
  await Promise.resolve();
  const lines = recoupableLines(flow.claim);
  if (lines.length === 0) throw new ClaimsRefused(NOTHING_TO_RECOUP);
  const line = await chosenRecoupLine(flow, lines);
  const typed = await flow.menu.typed(`${lineTitle(line)}${SEPARATOR}Amount`, {
    kind: 'money',
    optional: true,
    blankHint: `Press Enter for ${formatCents(line.recoupable_cents)}.`,
  });
  const amountCents = typed === null ? line.recoupable_cents : Number(typed);
  if (amountCents <= 0) throw new ClaimsRefused(AMOUNT_ABOVE_ZERO);
  if (amountCents > line.recoupable_cents) {
    throw new ClaimsRefused(
      `Only ${formatCents(line.recoupable_cents)} paid on this claim line can be recouped, so ${formatCents(amountCents)} cannot be posted.`,
    );
  }
  const picked = await ask(flow, METHODS, PROMPT_METHOD);
  const method = METHODS.find((option) => option.id === picked);
  if (method === undefined) throw new MenuCancel();
  const reason = await askReason(flow, PROMPT_RECOUP_REASON);
  const summary = recoupSummary(flow.claim, line, amountCents, method.label, reason);
  await confirmWith(flow, { id: POST, label: 'Record recoupment', glyph: 'check' }, summary);
  const posted = await flow.post({
    idempotency_key: flow.newKey(),
    procedure_id: line.procedure_id,
    amount_cents: amountCents,
    method: method.id,
    reason,
  });
  return { ...posted, amount_cents: amountCents, method: method.id };
}

export function unpostableCents(claim: ClaimPayload): number {
  return claim.lines.reduce((sum, line) => sum + line.recoupable_cents, 0);
}

export function unpostSummary(claim: ClaimPayload, amountCents: number): string {
  return `Un-post ${formatCents(amountCents)} paid by ${claim.carrier} on this claim? It moves to Unapplied payer funds.`;
}

export async function runUnpost(flow: UnpostFlow): Promise<UnpostSent> {
  await Promise.resolve();
  const amountCents = unpostableCents(flow.claim);
  if (!flow.claim.allowed_actions.includes('unpost_payment')) throw new ClaimsRefused(NOT_ALLOWED_FOR_CLAIM);
  const reason = await askReason(flow, PROMPT_UNPOST_REASON);
  const summary = unpostSummary(flow.claim, amountCents);
  await confirmWith(flow, { id: POST, label: 'Unpost payment', glyph: 'check' }, summary);
  const posted = await flow.post({ idempotency_key: flow.newKey(), reason });
  return { entry_id: posted.entry_id, amount_cents: amountCents, carrier: flow.claim.carrier };
}

export function paymentUnposted(posted: UnpostSent, name: string): string {
  return `Un-posted ${formatCents(posted.amount_cents)} paid by ${posted.carrier} for ${name}. It is held in Unapplied payer funds.`;
}

export function recoupmentPosted(posted: RecoupSent, name: string): string {
  return `Posted ${formatCents(posted.amount_cents)} insurance recoupment by ${methodLabel(posted.method)} for ${name}.`;
}
