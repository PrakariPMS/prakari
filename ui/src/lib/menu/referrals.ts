import { documentKindLabel } from '../labels.ts';
import type {
  ChartNotePayload,
  ChartSummaryPayload,
  CreateOutgoingReferralRequest,
  DocumentPayload,
  FileSpecialistReportRequest,
  IncomingReferralPayload,
  OfficeProviderPayload,
  OutgoingReferralPayload,
  ReferralDirectionPayload,
  ReferralProviderPayload,
  ReferralStatusUpdatePayload,
  ReferralUrgencyPayload,
  SendConsultReportRequest,
  SetReferralProviderRequest,
  SummaryPlanItemPayload,
  UpdateOutgoingReferralStatusRequest,
} from '../api/types.ts';
import { itemName, perioDiagnosisText } from '../chart/planCard.ts';
import { MenuCancel, type MenuController, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class ReferralFlowRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'ReferralFlowRefused';
  }
}

export const PROMPT_REFERRAL_PROVIDERS = 'Referral providers';
export const PROMPT_PROVIDER_NAME = 'Provider name';
export const PROMPT_PROVIDER_SPECIALTY = 'Specialty';
export const PROMPT_PROVIDER_PRACTICE = 'Practice name (optional)';
export const PROMPT_PROVIDER_PHONE = 'Phone (optional)';
export const PROMPT_PROVIDER_EMAIL = 'Email (optional)';
export const PROMPT_PROVIDER_DIRECTION = 'Direction';
export const PROMPT_RECIPIENT = 'Recipient specialist';
export const PROMPT_REFERRING_DENTIST = 'Referring dentist';
export const PROMPT_PLAN_ITEM = 'Treatment plan item';
export const PROMPT_TOOTH = 'Tooth (optional)';
export const PROMPT_REASON = 'Reason for referral';
export const PROMPT_URGENCY = 'Urgency';
export const PROMPT_DOCUMENTS = 'Attach radiographs or documents';
export const PROMPT_NOTE = 'Attach clinical note';
export const PROMPT_INSURANCE = 'Share insurance details';
export const PROMPT_CONFIRM_SEND = 'Send referral';
export const PROMPT_PICK_REFERRAL = 'Outgoing referral';
export const PROMPT_STATUS_ACTION = 'Update status';
export const PROMPT_SCHEDULED_ON = 'Scheduled date (optional)';
export const PROMPT_COMPLETED_ON = 'Completion date';
export const PROMPT_REPORT_SUMMARY = 'Specialist report summary';
export const PROMPT_REPORT_DOCUMENT = 'Attach specialist report document';
export const PROMPT_CONFIRM_REPORT = 'File specialist report';
export const PROMPT_PICK_INCOMING = 'Incoming referral';
export const PROMPT_CONSULT_SUMMARY = 'Consult report summary';
export const PROMPT_CONFIRM_CONSULT = 'Send consult report';

export const NO_SPECIALISTS = 'No outgoing specialist is set up. The office manager adds referral providers under Setup.';
export const NO_DENTIST = 'No dentist is available at this office.';
export const NO_UPDATABLE_REFERRAL = 'No open outgoing referral can be updated.';
export const NO_COMPLETABLE_REFERRAL = 'No open outgoing referral to close.';
export const NO_PENDING_INCOMING = 'No incoming referral is awaiting a consult report.';
export const PROVIDER_NAME_REQUIRED = 'Name the referral provider.';
export const PROVIDER_SPECIALTY_REQUIRED = 'Enter the provider specialty.';
export const REASON_REQUIRED = 'Enter the reason for the referral.';
export const REPORT_SUMMARY_REQUIRED = 'Enter the specialist report summary.';
export const CONSULT_SUMMARY_REQUIRED = 'Enter the consult report summary.';

const ADD = 'add';
const UPDATE = 'update';
const RETIRE = 'retire';
const RESTORE = 'restore';
const NONE = 'none';
const NO_ATTACHMENT = 'no_attachment';
const YES = 'yes';
const OPTION_KEYS = 9;
const DENTIST_ROLE = 'dentist';
const SEPARATOR = ' \u00B7 ';

function numbered(index: number): string | undefined {
  return index < OPTION_KEYS ? String(index + 1) : undefined;
}

function optionalText(raw: string): string | null {
  const trimmed = raw.trim();
  return trimmed === '' ? null : trimmed;
}

const DIRECTION_OPTIONS: readonly SelectOption[] = [
  { id: 'outgoing', label: 'Outgoing specialist', key: 'o', glyph: 'user' },
  { id: 'incoming', label: 'Incoming referring provider', key: 'i', glyph: 'user' },
  { id: 'both', label: 'Both directions', key: 'b', glyph: 'user' },
];

const URGENCY_OPTIONS: readonly SelectOption[] = [
  { id: 'routine', label: 'Routine', key: 'r', glyph: 'rows' },
  { id: 'soon', label: 'Soon', key: 's', glyph: 'clock' },
  { id: 'urgent', label: 'Urgent', key: 'u', glyph: 'clock' },
];

export type ProviderBody = Omit<SetReferralProviderRequest, 'idempotency_key'>;

export type SetupReferralProvidersFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'wait'>;
  read(): Promise<readonly ReferralProviderPayload[]>;
  save(body: ProviderBody): Promise<void>;
};

export type ChartReferralFlow = {
  menu: Omit<NoteFlow['menu'], 'select'> & Pick<MenuController, 'select' | 'typed'>;
  patientName: string;
  today(): string;
  canViewNotes: boolean;
  canViewPatient: boolean;
  readSummary(): Promise<ChartSummaryPayload>;
  readProviders(): Promise<readonly ReferralProviderPayload[]>;
  readDentists(): Promise<readonly OfficeProviderPayload[]>;
  readDocuments(): Promise<readonly DocumentPayload[]>;
  readNotes(): Promise<readonly ChartNotePayload[]>;
  readOutgoing(): Promise<readonly OutgoingReferralPayload[]>;
  readIncoming(): Promise<readonly IncomingReferralPayload[]>;
  createOutgoing(body: Omit<CreateOutgoingReferralRequest, 'idempotency_key'>): Promise<void>;
  updateStatus(referralId: string, body: Omit<UpdateOutgoingReferralStatusRequest, 'idempotency_key'>): Promise<void>;
  fileReport(referralId: string, body: Omit<FileSpecialistReportRequest, 'idempotency_key'>): Promise<void>;
  sendConsult(incomingId: string, body: Omit<SendConsultReportRequest, 'idempotency_key'>): Promise<void>;
};

function directionLabel(direction: ReferralDirectionPayload): string {
  if (direction === 'outgoing') return 'Outgoing';
  if (direction === 'incoming') return 'Incoming';
  return 'Both';
}

function providerDescription(provider: ReferralProviderPayload): string {
  const parts = [provider.specialty, directionLabel(provider.direction)];
  if (provider.practice_name !== null) parts.push(provider.practice_name);
  if (provider.retired) parts.push('Retired');
  return parts.join(SEPARATOR);
}

function providerListOptions(providers: readonly ReferralProviderPayload[]): SelectOption[] {
  const rows = providers.map((provider, index): SelectOption => ({
    id: provider.id,
    label: provider.name,
    description: providerDescription(provider),
    key: numbered(index),
    glyph: 'user',
  }));
  return [{ id: ADD, label: 'Add referral provider\u2026', key: 'a', glyph: 'user' }, ...rows];
}

function providerChangeOptions(provider: ReferralProviderPayload): SelectOption[] {
  const edit: SelectOption = { id: UPDATE, label: 'Update details\u2026', key: 'u', glyph: 'rows' };
  if (provider.retired) return [edit, { id: RESTORE, label: 'Restore', key: 'r', glyph: 'undo' }];
  return [edit, { id: RETIRE, label: 'Retire', key: 't', glyph: 'x' }];
}

async function chooseDirection(
  flow: Pick<SetupReferralProvidersFlow, 'menu'>,
  initial?: ReferralDirectionPayload,
): Promise<ReferralDirectionPayload> {
  const picked = await flow.menu.select(DIRECTION_OPTIONS, { prompt: PROMPT_PROVIDER_DIRECTION, initial });
  if (picked !== 'outgoing' && picked !== 'incoming' && picked !== 'both') throw new MenuCancel();
  return picked;
}

async function addProvider(flow: SetupReferralProvidersFlow): Promise<string> {
  const name = (await flow.menu.input(PROMPT_PROVIDER_NAME)).trim();
  if (name === '') throw new ReferralFlowRefused(PROVIDER_NAME_REQUIRED);
  const specialty = (await flow.menu.input(PROMPT_PROVIDER_SPECIALTY)).trim();
  if (specialty === '') throw new ReferralFlowRefused(PROVIDER_SPECIALTY_REQUIRED);
  const practice_name = optionalText(await flow.menu.input(PROMPT_PROVIDER_PRACTICE));
  const phone = optionalText(await flow.menu.input(PROMPT_PROVIDER_PHONE));
  const email = optionalText(await flow.menu.input(PROMPT_PROVIDER_EMAIL));
  const direction = await chooseDirection(flow);
  await confirm(
    flow,
    'Add referral provider',
    `Add ${name} (${specialty}, ${directionLabel(direction).toLowerCase()})?`,
  );
  await flow.save({ name, specialty, practice_name, phone, email, direction, retired: false });
  return `Added ${name} (${specialty}).`;
}

async function updateProvider(
  flow: SetupReferralProvidersFlow,
  provider: ReferralProviderPayload,
): Promise<string> {
  const specialty = (await flow.menu.input(PROMPT_PROVIDER_SPECIALTY, { initial: provider.specialty })).trim();
  if (specialty === '') throw new ReferralFlowRefused(PROVIDER_SPECIALTY_REQUIRED);
  const practice_name = optionalText(
    await flow.menu.input(PROMPT_PROVIDER_PRACTICE, { initial: provider.practice_name ?? '' }),
  );
  const phone = optionalText(await flow.menu.input(PROMPT_PROVIDER_PHONE, { initial: provider.phone ?? '' }));
  const email = optionalText(await flow.menu.input(PROMPT_PROVIDER_EMAIL, { initial: provider.email ?? '' }));
  const direction = await chooseDirection(flow, provider.direction);
  await confirm(flow, 'Update referral provider', `Update ${provider.name} (${specialty})?`);
  await flow.save({
    id: provider.id,
    name: provider.name,
    specialty,
    practice_name,
    phone,
    email,
    direction,
    retired: provider.retired,
  });
  return `Updated ${provider.name}.`;
}

async function toggleProviderRetired(
  flow: SetupReferralProvidersFlow,
  provider: ReferralProviderPayload,
  retired: boolean,
): Promise<string> {
  const verb = retired ? 'Retire' : 'Restore';
  await confirm(flow, `${verb} referral provider`, `${verb} ${provider.name}?`);
  await flow.save({
    id: provider.id,
    name: provider.name,
    specialty: provider.specialty,
    practice_name: provider.practice_name,
    phone: provider.phone,
    email: provider.email,
    direction: provider.direction,
    retired,
  });
  return `${retired ? 'Retired' : 'Restored'} ${provider.name}.`;
}

export async function runSetupReferralProviders(flow: SetupReferralProvidersFlow): Promise<string> {
  const providers = await flow.menu.wait(flow.read());
  const chosen = await ask(flow, providerListOptions(providers), PROMPT_REFERRAL_PROVIDERS);
  if (chosen === ADD) return addProvider(flow);
  const provider = providers.find((entry) => entry.id === chosen);
  if (provider === undefined) throw new MenuCancel();
  const action = await ask(flow, providerChangeOptions(provider), provider.name);
  if (action === UPDATE) return updateProvider(flow, provider);
  return toggleProviderRetired(flow, provider, action === RETIRE);
}

function openPlanItems(summary: ChartSummaryPayload): SummaryPlanItemPayload[] {
  if (summary.plan === null) return [];
  return summary.plan.items.filter(
    (item) =>
      item.completed_on === null &&
      item.specialist_completed_on === null &&
      item.decision?.decision !== 'declined',
  );
}

function docLabel(doc: DocumentPayload): string {
  const parts = [documentKindLabel(doc.kind)];
  if (doc.teeth.length > 0) parts.push(`#${doc.teeth.join(', #')}`);
  if (doc.acquired_on !== null) parts.push(doc.acquired_on);
  else parts.push(doc.registered_at.slice(0, 10));
  return parts.join(SEPARATOR);
}

function noteLabel(note: ChartNotePayload): string {
  const firstLine = note.body.split('\n')[0]?.trim() ?? '';
  const excerpt = firstLine.length > 48 ? `${firstLine.slice(0, 48)}\u2026` : firstLine;
  return excerpt === '' ? note.recorded_at.slice(0, 10) : `${note.recorded_at.slice(0, 10)}${SEPARATOR}${excerpt}`;
}

function referralOptionLabel(referral: OutgoingReferralPayload): string {
  const parts = [referral.recipient_name, referral.recipient_specialty];
  if (referral.tooth !== null) parts.push(`#${referral.tooth}`);
  parts.push(referral.reason);
  parts.push(`sent ${referral.sent_on}`);
  return parts.join(SEPARATOR);
}

export async function runSendReferral(flow: ChartReferralFlow): Promise<string> {
  const [summary, providers, allStaff, docs, notes] = await flow.menu.wait(
    Promise.all([
      flow.readSummary(),
      flow.readProviders(),
      flow.readDentists(),
      flow.readDocuments(),
      flow.canViewNotes ? flow.readNotes() : Promise.resolve<readonly ChartNotePayload[]>([]),
    ]),
  );
  const specialists = providers.filter((entry) => !entry.retired && entry.direction !== 'incoming');
  if (specialists.length === 0) throw new ReferralFlowRefused(NO_SPECIALISTS);
  const dentists = allStaff.filter((entry) => entry.provider_role === DENTIST_ROLE);
  if (dentists.length === 0) throw new ReferralFlowRefused(NO_DENTIST);

  const recipientId = await ask(
    flow,
    specialists.map((entry, index): SelectOption => ({
      id: entry.id,
      label: entry.name,
      description: [entry.specialty, entry.practice_name].filter((part) => part !== null).join(SEPARATOR),
      key: numbered(index),
      glyph: 'user',
    })),
    PROMPT_RECIPIENT,
  );
  const recipient = specialists.find((entry) => entry.id === recipientId);
  if (recipient === undefined) throw new MenuCancel();

  const dentistId = await flow.menu.select(
    dentists.map((entry, index): SelectOption => ({
      id: entry.id,
      label: entry.name,
      key: numbered(index),
      glyph: 'user',
    })),
    { prompt: PROMPT_REFERRING_DENTIST, initial: summary.identity.provider_of_record?.id },
  );
  if (typeof dentistId !== 'string') throw new MenuCancel();

  const items = openPlanItems(summary);
  let planItemId: string | null = null;
  let tooth: string | null = null;
  if (items.length > 0) {
    const pickedItem = await ask(
      flow,
      [
        ...items.map((item, index): SelectOption => ({
          id: item.plan_item_id,
          label: itemName(item),
          key: numbered(index),
          glyph: 'rows',
        })),
        { id: NONE, label: 'None — enter tooth manually', key: 'n', glyph: 'x' },
      ],
      PROMPT_PLAN_ITEM,
    );
    if (pickedItem !== NONE) {
      const found = items.find((item) => item.plan_item_id === pickedItem);
      if (found === undefined) throw new MenuCancel();
      planItemId = found.plan_item_id;
      tooth = found.target !== null && /^\d+$/.test(found.target) ? found.target : null;
    }
  }
  if (planItemId === null) {
    tooth = optionalText(await flow.menu.input(PROMPT_TOOTH));
  }

  const reason = (await flow.menu.input(PROMPT_REASON)).trim();
  if (reason === '') throw new ReferralFlowRefused(REASON_REQUIRED);

  const urgency = await ask(flow, URGENCY_OPTIONS, PROMPT_URGENCY);
  if (urgency !== 'routine' && urgency !== 'soon' && urgency !== 'urgent') throw new MenuCancel();

  let documentIds: string[] = [];
  if (docs.length > 0) {
    const docOptions: SelectOption[] = [
      { id: NO_ATTACHMENT, label: 'No attachment', glyph: 'x' },
      ...docs.map((doc, index): SelectOption => ({
        id: doc.id,
        label: docLabel(doc),
        key: numbered(index),
        glyph: 'rows',
      })),
    ];
    const picked = await flow.menu.select(docOptions, { multiple: true, prompt: PROMPT_DOCUMENTS });
    const raw = typeof picked === 'string' ? [picked] : picked;
    const chosenSet = new Set(raw.filter((id) => id !== NO_ATTACHMENT));
    documentIds = docs.filter((doc) => chosenSet.has(doc.id)).map((doc) => doc.id);
  }

  let noteId: string | null = null;
  if (notes.length > 0) {
    const pickedNote = await ask(
      flow,
      [
        { id: NONE, label: 'No note', key: 'n', glyph: 'x' },
        ...notes.map((note, index): SelectOption => ({
          id: note.id,
          label: noteLabel(note),
          key: numbered(index),
          glyph: 'rows',
        })),
      ],
      PROMPT_NOTE,
    );
    if (pickedNote !== NONE) noteId = pickedNote;
  }

  let attachActiveCoverage = false;
  if (flow.canViewPatient && summary.coverage.length > 0) {
    const primary = summary.coverage[0];
    const shareInsurance = await ask(
      flow,
      [
        {
          id: YES,
          label: `Attach ${primary.carrier} ${primary.plan_name}`,
          key: 'y',
          glyph: 'check',
        },
        { id: NONE, label: 'Do not attach insurance', key: 'n', glyph: 'x' },
      ],
      PROMPT_INSURANCE,
    );
    attachActiveCoverage = shareInsurance === YES;
  }

  const extras: string[] = [];
  if (tooth !== null) extras.push(`#${tooth}`);
  const perioDiagnosis = perioDiagnosisText(summary);
  if (perioDiagnosis !== null) extras.push(perioDiagnosis);
  extras.push(urgency);
  if (documentIds.length > 0) {
    extras.push(`${documentIds.length} ${documentIds.length === 1 ? 'attachment' : 'attachments'}`);
  }
  if (noteId !== null) extras.push('clinical note');
  if (attachActiveCoverage) extras.push('insurance details');
  await confirm(
    flow,
    PROMPT_CONFIRM_SEND,
    `Refer ${flow.patientName} to ${recipient.name} (${recipient.specialty}) — ${extras.join(', ')}?`,
  );
  await flow.createOutgoing({
    recipient_provider_id: recipient.id,
    referring_provider_id: dentistId,
    plan_item_id: planItemId,
    tooth,
    reason,
    urgency,
    document_ids: documentIds,
    note_id: noteId,
    attach_active_coverage: attachActiveCoverage,
  });
  return `Referred ${flow.patientName} to ${recipient.name}.`;
}

export async function runUpdateReferralStatus(flow: ChartReferralFlow): Promise<string> {
  const referrals = await flow.menu.wait(flow.readOutgoing());
  const updatable = referrals.filter(
    (entry) => entry.allowed_actions.includes('schedule') || entry.allowed_actions.includes('mark_lost'),
  );
  if (updatable.length === 0) throw new ReferralFlowRefused(NO_UPDATABLE_REFERRAL);
  const pickedId = await ask(
    flow,
    updatable.map((entry, index): SelectOption => ({
      id: entry.id,
      label: referralOptionLabel(entry),
      key: numbered(index),
      glyph: 'rows',
    })),
    PROMPT_PICK_REFERRAL,
  );
  const referral = updatable.find((entry) => entry.id === pickedId);
  if (referral === undefined) throw new MenuCancel();

  const statusOptions: SelectOption[] = [];
  if (referral.allowed_actions.includes('schedule')) {
    statusOptions.push({ id: 'scheduled', label: 'Scheduled with specialist', key: 's', glyph: 'calendar' });
  }
  if (referral.allowed_actions.includes('mark_lost')) {
    statusOptions.push({ id: 'lost', label: 'Mark lost', key: 'l', glyph: 'x' });
  }
  const pickedStatus = await ask(flow, statusOptions, PROMPT_STATUS_ACTION);
  if (pickedStatus !== 'scheduled' && pickedStatus !== 'lost') throw new MenuCancel();
  const nextStatus: ReferralStatusUpdatePayload = pickedStatus;

  let scheduledOn: string | null = null;
  if (nextStatus === 'scheduled') {
    scheduledOn = await flow.menu.typed(PROMPT_SCHEDULED_ON, {
      kind: 'date',
      today: flow.today(),
      optional: true,
    });
  }
  const verb = nextStatus === 'scheduled' ? 'Mark scheduled' : 'Mark lost';
  await confirm(
    flow,
    PROMPT_STATUS_ACTION,
    `${verb}: ${referral.recipient_name} for ${flow.patientName}?`,
  );
  await flow.updateStatus(referral.id, { status: nextStatus, scheduled_on: scheduledOn });
  return nextStatus === 'scheduled'
    ? `Marked referral to ${referral.recipient_name} as scheduled.`
    : `Marked referral to ${referral.recipient_name} as lost.`;
}

export async function runFileSpecialistReport(flow: ChartReferralFlow): Promise<string> {
  const [referrals, docs] = await flow.menu.wait(Promise.all([flow.readOutgoing(), flow.readDocuments()]));
  const completable = referrals.filter((entry) => entry.allowed_actions.includes('complete'));
  if (completable.length === 0) throw new ReferralFlowRefused(NO_COMPLETABLE_REFERRAL);
  const pickedId = await ask(
    flow,
    completable.map((entry, index): SelectOption => ({
      id: entry.id,
      label: referralOptionLabel(entry),
      key: numbered(index),
      glyph: 'rows',
    })),
    PROMPT_PICK_REFERRAL,
  );
  const referral = completable.find((entry) => entry.id === pickedId);
  if (referral === undefined) throw new MenuCancel();

  const completedOn = await flow.menu.typed(PROMPT_COMPLETED_ON, {
    kind: 'date',
    today: flow.today(),
  });
  if (completedOn === null) throw new MenuCancel();

  const summary = (await flow.menu.input(PROMPT_REPORT_SUMMARY)).trim();
  if (summary === '') throw new ReferralFlowRefused(REPORT_SUMMARY_REQUIRED);

  let reportDocumentId: string | null = null;
  if (docs.length > 0) {
    const pickedDoc = await ask(
      flow,
      [
        { id: NONE, label: 'No document', key: 'n', glyph: 'x' },
        ...docs.map((doc, index): SelectOption => ({
          id: doc.id,
          label: docLabel(doc),
          key: numbered(index),
          glyph: 'rows',
        })),
      ],
      PROMPT_REPORT_DOCUMENT,
    );
    if (pickedDoc !== NONE) reportDocumentId = pickedDoc;
  }

  await confirm(
    flow,
    PROMPT_CONFIRM_REPORT,
    `File specialist report from ${referral.recipient_name} completed ${completedOn} for ${flow.patientName}?`,
  );
  await flow.fileReport(referral.id, {
    completed_on: completedOn,
    report_summary: summary,
    report_document_id: reportDocumentId,
  });
  return `Filed specialist report from ${referral.recipient_name}.`;
}

export async function runSendConsultReport(flow: ChartReferralFlow): Promise<string> {
  const incoming = await flow.menu.wait(flow.readIncoming());
  const pending = incoming.filter((entry) => entry.consult_report_sent_on === null);
  if (pending.length === 0) throw new ReferralFlowRefused(NO_PENDING_INCOMING);

  const pickedId = await ask(
    flow,
    pending.map((entry, index): SelectOption => ({
      id: entry.id,
      label: [entry.referring_provider_name, entry.referring_provider_specialty, entry.reason]
        .filter((part) => part !== null && part !== '')
        .join(SEPARATOR),
      description: `Received ${entry.received_on}`,
      key: numbered(index),
      glyph: 'user',
    })),
    PROMPT_PICK_INCOMING,
  );
  const chosen = pending.find((entry) => entry.id === pickedId);
  if (chosen === undefined) throw new MenuCancel();

  const summary = (await flow.menu.input(PROMPT_CONSULT_SUMMARY)).trim();
  if (summary === '') throw new ReferralFlowRefused(CONSULT_SUMMARY_REQUIRED);

  await confirm(
    flow,
    PROMPT_CONFIRM_CONSULT,
    `Send consult report for ${flow.patientName} back to ${chosen.referring_provider_name}?`,
  );
  await flow.sendConsult(chosen.id, { summary });
  return `Sent consult report to ${chosen.referring_provider_name}.`;
}
