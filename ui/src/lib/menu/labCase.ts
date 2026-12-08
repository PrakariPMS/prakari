import type {
  CoreCommandPayload,
  ImpressionMethodPayload,
  LabCaseActionPayload,
  LabCaseContactOutcomePayload,
  LabPayload,
  NextVisitPayload,
  OfficeProviderPayload,
  ProviderOfRecordPayload,
  SummaryLabCasePayload,
  SummaryPlanItemPayload,
} from '../api/types.ts';
import { entryDateOf } from '../chart/entryDate.ts';
import { dueDay, labMoney } from '../chart/labCase.ts';
import { itemName } from '../chart/planCard.ts';
import { shortDate } from '../time.ts';
import { MenuCancel, type MenuController } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class LabRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'LabRefused';
  }
}

export type LabRead = {
  items: readonly SummaryPlanItemPayload[];
  cases: readonly SummaryLabCasePayload[];
  providerOfRecord: ProviderOfRecordPayload | null;
  nextVisit: NextVisitPayload | null;
  nextVisitWithheld: boolean;
};

export type LabFlow = {
  menu: Omit<NoteFlow['menu'], 'select'> & Pick<MenuController, 'select' | 'typed'>;
  read(): Promise<LabRead>;
  readLabs: () => Promise<readonly LabPayload[]>;
  readProviders: () => Promise<readonly OfficeProviderPayload[]>;
  today(): string;
  post(commands: CoreCommandPayload[], notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_PICK_TO_SEND = 'Items to send';
export const PROMPT_PICK_AT_LAB = 'Case at lab';
export const PROMPT_PICK_SHIPPED = 'Case shipped';
export const PROMPT_PICK_TO_RECEIVE = 'Case received';
export const PROMPT_PICK_INVOICE = 'Case to invoice';
export const PROMPT_PICK_SEAT_CASE = 'Case to link';
export const PROMPT_TRY_IN = 'Try-in';
export const PROMPT_PATIENT_TOLD = 'Patient told';
export const PROMPT_LAB = 'Lab';
export const PROMPT_DUE = 'Due date';
export const PROMPT_DENTIST = 'Dentist';
export const PROMPT_MATERIAL = 'Material';
export const PROMPT_SHADE = 'Shade';
export const PROMPT_METHOD = 'Taken by';
export const PROMPT_TAKEN_ON = 'Taken on';
export const PROMPT_SEAT = 'Seat visit';
export const PROMPT_LAB_AMOUNT = 'Lab amount';
export const PROMPT_INVOICE_NUMBER = 'Invoice number';
export const SEAT_LINK = 'y';
export const SEAT_NONE = 'n';
export const NO_SEAT_VISIT = 'No seat visit';
export const METHOD_IMPRESSION = 'i';
export const METHOD_SCAN = 's';

export function seatLinkLabel(visitDay: string, dueText: string, early: boolean): string {
  if (!early) return `Link the visit on ${visitDay}`;
  return `Link the visit on ${visitDay} · before the lab is due ${dueText}`;
}

export type SendSentence = {
  items: readonly string[];
  lab: string;
  dueText: string;
  dentist: string;
  material: string;
  shade: string;
  method: ImpressionMethodPayload;
  takenText: string;
  patient: string;
  seat: { day: string; early: boolean } | null;
};

export function sendConfirmSentence(send: SendSentence): string {
  const made = send.shade === '' ? send.material : `${send.material} ${send.shade}`;
  const seat = send.seat;
  const linked = seat === null ? '' : seat.early ? `, seat visit ${seat.day} (before the due date)` : `, seat visit ${seat.day}`;
  const taken = `${send.method} ${send.takenText}`;
  return `Send ${send.items.join(', ')} to ${send.lab}, due ${send.dueText}, ${send.dentist}, ${made}, ${taken}${linked}, for ${send.patient}?`;
}

export const PROMPT_SEND = 'Send';
export const PROMPT_AT_LAB = 'At lab';
export const PROMPT_SHIPPED = 'Shipped';
export const PROMPT_RECEIVED = 'Received';
export const PROMPT_INVOICE = 'Lab invoice';
export const NOTHING_TO_SEND = 'No open plan item to send to a lab.';
export const NOTHING_TO_ACKNOWLEDGE = 'No lab case can be marked at lab.';
export const NOTHING_TO_SHIP = 'No lab case can be marked shipped.';
export const NOTHING_OUT = 'No lab case is out.';
export const NOTHING_TO_INVOICE = 'No lab case to invoice.';
export const NOTHING_TO_LINK = 'No lab case to link.';
export const NO_UPCOMING_SEAT_VISIT = 'No upcoming visit to link as the seat visit.';
export const SEAT_VISIT_WITHHELD = 'Schedule view is needed to link a seat visit.';
export const NO_LAB_SET_UP = 'No lab is set up. The office manager adds labs under Setup.';
export const NO_DENTIST = 'No dentist is available at this office to prescribe the case.';
const DENTIST_ROLE = 'dentist';
const STATUS_ACCEPTED = 'accepted';
const STATUS_DECLINED = 'declined';
const ACTION_SEND = 'send';
const ACTION_INVOICE: LabCaseActionPayload = 'invoice';
const ACTION_LINK_VISIT: LabCaseActionPayload = 'link_visit';
const REMAKE_NOTE = 'remake';
export const DUE_REFUSAL = 'Enter the due date as YYYY-MM-DD.';
export const REMAKE_MIX_REFUSAL = 'A remake sends every item of the case again together.';
const TAKEN_AFTER_TODAY = 'The impression day cannot be after today.';

const OPTION_KEYS = 9;

type Offer = { id: string; label: string; names: string[]; planItemIds: string[]; remake: boolean };

function singleOffer(item: SummaryPlanItemPayload): Offer {
  const name = itemName(item);
  return { id: item.plan_item_id, label: name, names: [name], planItemIds: [item.plan_item_id], remake: false };
}

function remakeOffer(back: SummaryLabCasePayload): Offer {
  const names = back.items.map((entry) => entry.item_text);
  return {
    id: back.id,
    label: `${names.join(', ')} · ${REMAKE_NOTE}`,
    names,
    planItemIds: back.items.map((entry) => entry.plan_item_id),
    remake: true,
  };
}

function inOptionGroup(item: SummaryPlanItemPayload, items: readonly SummaryPlanItemPayload[]): boolean {
  return item.alternative_to !== null || items.some((other) => other.alternative_to === item.plan_item_id);
}

function sendable(item: SummaryPlanItemPayload, items: readonly SummaryPlanItemPayload[]): boolean {
  if (item.completed_on !== null || item.status === STATUS_DECLINED) return false;
  return item.status === STATUS_ACCEPTED || !inOptionGroup(item, items);
}

function offeredItems(read: LabRead): Offer[] {
  const open = read.items.filter((item) => sendable(item, read.items));
  const openIds = new Set(open.map((item) => item.plan_item_id));
  const offers: Offer[] = [];
  const remade = new Set<string>();
  for (const item of open) {
    const held = read.cases.find((entry) => entry.items.some((member) => member.plan_item_id === item.plan_item_id));
    if (held === undefined) {
      offers.push(singleOffer(item));
      continue;
    }
    const together = held.items.every((member) => openIds.has(member.plan_item_id));
    if (held.allowed_actions.includes(ACTION_SEND) && together && !remade.has(held.id)) {
      remade.add(held.id);
      offers.push(remakeOffer(held));
    }
  }
  return offers;
}

function offerOptions(offers: readonly Offer[]): SelectOption[] {
  return offers.map((offer, index) => ({
    id: offer.id,
    label: offer.label,
    key: index < OPTION_KEYS ? String(index + 1) : undefined,
    glyph: 'rows',
  }));
}

async function chooseItems(flow: LabFlow, offers: readonly Offer[]): Promise<Offer[]> {
  let note: string | undefined;
  for (;;) {
    const picked = await flow.menu.select(offerOptions(offers), { multiple: true, prompt: PROMPT_PICK_TO_SEND, note });
    const ids = typeof picked === 'string' ? [picked] : picked;
    const chosen = offers.filter((offer) => ids.includes(offer.id));
    if (chosen.length < 2 || !chosen.some((offer) => offer.remake)) return chosen;
    note = REMAKE_MIX_REFUSAL;
  }
}

function caseOptions(out: readonly SummaryLabCasePayload[], today: string): SelectOption[] {
  return out.map((item, index) => ({
    id: item.id,
    label: `${itemsText(item)} · ${item.lab_name} · due ${dueDay(item.due_on, today)}`,
    key: index < OPTION_KEYS ? String(index + 1) : undefined,
    glyph: 'rows',
  }));
}

function itemsText(item: SummaryLabCasePayload): string {
  return item.items.map((entry) => entry.item_text).join(', ');
}

function offeredVisit(read: LabRead): NextVisitPayload | null {
  if (read.nextVisitWithheld) return null;
  return read.nextVisit;
}

function turnaroundText(days: number): string {
  return `${days} ${days === 1 ? 'business day' : 'business days'}`;
}

function labOptions(labs: readonly LabPayload[], today: string): SelectOption[] {
  return labs.map((lab, index) => ({
    id: lab.id,
    label: lab.name,
    description: `${turnaroundText(lab.turnaround_business_days)} · due ${dueDay(lab.due_on, today)}`,
    key: index < OPTION_KEYS ? String(index + 1) : undefined,
    glyph: 'rows',
  }));
}

const METHOD_OPTIONS: SelectOption[] = [
  { id: 'impression', label: 'Impression', key: METHOD_IMPRESSION, glyph: 'rows' },
  { id: 'scan', label: 'Scan', key: METHOD_SCAN, glyph: 'rows' },
];

async function chooseLab(flow: LabFlow, labs: readonly LabPayload[], today: string): Promise<LabPayload> {
  const picked = await ask(flow, labOptions(labs, today), PROMPT_LAB);
  const found = labs.find((candidate) => candidate.id === picked);
  if (found === undefined) throw new MenuCancel();
  return found;
}

function dentistOptions(dentists: readonly OfficeProviderPayload[]): SelectOption[] {
  return dentists.map((dentist, index) => ({
    id: dentist.id,
    label: dentist.name,
    key: index < OPTION_KEYS ? String(index + 1) : undefined,
    glyph: 'rows',
  }));
}

async function chooseDentist(
  flow: LabFlow,
  dentists: readonly OfficeProviderPayload[],
  providerOfRecord: ProviderOfRecordPayload | null,
): Promise<OfficeProviderPayload> {
  const picked = await flow.menu.select(dentistOptions(dentists), { prompt: PROMPT_DENTIST, initial: providerOfRecord?.id });
  const found = dentists.find((candidate) => candidate.id === picked);
  if (found === undefined) throw new MenuCancel();
  return found;
}

async function chooseMethod(flow: LabFlow): Promise<ImpressionMethodPayload> {
  const picked = await ask(flow, METHOD_OPTIONS, PROMPT_METHOD);
  if (picked !== 'impression' && picked !== 'scan') throw new MenuCancel();
  return picked;
}

type Seat = { day: string; early: boolean; appointmentId: string };

async function chooseSeat(flow: LabFlow, read: LabRead, due: string, today: string): Promise<Seat | null> {
  const visit = offeredVisit(read);
  if (visit === null) return null;
  const day = dueDay(visit.date, today);
  const early = visit.date < due;
  const picked = await ask(
    flow,
    [
      { id: SEAT_LINK, label: seatLinkLabel(day, dueDay(due, today), early), key: SEAT_LINK, glyph: 'check' },
      { id: SEAT_NONE, label: NO_SEAT_VISIT, key: SEAT_NONE, glyph: 'rows' },
    ],
    PROMPT_SEAT,
  );
  if (picked !== SEAT_LINK && picked !== SEAT_NONE) throw new MenuCancel();
  return picked === SEAT_LINK ? { day, early, appointmentId: visit.appointment_id } : null;
}

async function askTakenOn(flow: LabFlow, today: string): Promise<string> {
  const enterHint = `Press Enter for ${shortDate(today)}.`;
  let blankHint = enterHint;
  for (;;) {
    const typedDay = await flow.menu.typed(PROMPT_TAKEN_ON, { kind: 'date', today, optional: true, blankHint });
    const day = typedDay || today;
    if (day <= today) return day;
    blankHint = `${TAKEN_AFTER_TODAY} ${enterHint}`;
  }
}

export async function runSendLabCase(flow: LabFlow): Promise<void> {
  const [read, labs, providers] = await flow.menu.wait(Promise.all([flow.read(), flow.readLabs(), flow.readProviders()]));
  const offers = offeredItems(read);
  if (offers.length === 0) throw new LabRefused(NOTHING_TO_SEND);
  const dentists = providers.filter((provider) => provider.provider_role === DENTIST_ROLE);
  if (dentists.length === 0) throw new LabRefused(NO_DENTIST);
  if (labs.length === 0) throw new LabRefused(NO_LAB_SET_UP);
  const chosen = await chooseItems(flow, offers);
  if (chosen.length === 0) throw new MenuCancel();
  const today = flow.today();
  const lab = await chooseLab(flow, labs, today);
  const dueText = (await flow.menu.input(PROMPT_DUE, { initial: lab.due_on })).trim();
  const due = entryDateOf(dueText);
  if (due === null) throw new LabRefused(DUE_REFUSAL);
  const dentist = await chooseDentist(flow, dentists, read.providerOfRecord);
  const material = (await flow.menu.input(PROMPT_MATERIAL)).trim();
  const shade = (await flow.menu.input(PROMPT_SHADE)).trim();
  const method = await chooseMethod(flow);
  const takenOn = await askTakenOn(flow, today);
  const seat = await chooseSeat(flow, read, due, today);
  const names = chosen.flatMap((offer) => offer.names);
  await confirm(
    flow,
    PROMPT_SEND,
    sendConfirmSentence({
      items: names,
      lab: lab.name,
      dueText: dueDay(due, today),
      dentist: dentist.name,
      material,
      shade,
      method,
      takenText: dueDay(takenOn, today),
      patient: flow.patientName,
      seat,
    }),
  );
  const command: CoreCommandPayload = {
    command: 'send_lab_case',
    plan_item_ids: chosen.flatMap((offer) => offer.planItemIds),
    lab_id: lab.id,
    provider_id: dentist.id,
    material,
    ...(shade === '' ? {} : { shade }),
    impression_on: takenOn,
    impression_method: method,
    due_on: due,
    ...(seat === null ? {} : { appointment_id: seat.appointmentId }),
  };
  await flow.post([command], `Sent ${names.join(', ')} to ${lab.name} for ${flow.patientName}`);
}

type CaseStep = {
  action: LabCaseActionPayload;
  empty: string;
  pickPrompt: string;
  confirmPrompt: string;
  confirmSentence: (items: string, lab: string, patient: string) => string;
  notice: (items: string, lab: string, patient: string) => string;
  command: (id: string) => CoreCommandPayload;
};

const AT_LAB_STEP: CaseStep = {
  action: 'acknowledge',
  empty: NOTHING_TO_ACKNOWLEDGE,
  pickPrompt: PROMPT_PICK_AT_LAB,
  confirmPrompt: PROMPT_AT_LAB,
  confirmSentence: (items, lab, patient) => `Mark ${items} at lab with ${lab} for ${patient}?`,
  notice: (items, lab, patient) => `Marked ${items} at lab with ${lab} for ${patient}`,
  command: (lab_case_id) => ({ command: 'advance_lab_case', lab_case_id, stage: 'at_lab' }),
};

const SHIPPED_STEP: CaseStep = {
  action: 'ship',
  empty: NOTHING_TO_SHIP,
  pickPrompt: PROMPT_PICK_SHIPPED,
  confirmPrompt: PROMPT_SHIPPED,
  confirmSentence: (items, lab, patient) => `Mark ${items} shipped by ${lab} for ${patient}?`,
  notice: (items, lab, patient) => `Marked ${items} shipped by ${lab} for ${patient}`,
  command: (lab_case_id) => ({ command: 'advance_lab_case', lab_case_id, stage: 'shipped' }),
};

const RECEIVE_STEP: CaseStep = {
  action: 'receive',
  empty: NOTHING_OUT,
  pickPrompt: PROMPT_PICK_TO_RECEIVE,
  confirmPrompt: PROMPT_RECEIVED,
  confirmSentence: (items, lab, patient) => `Mark ${items} from ${lab} received for ${patient}?`,
  notice: (items, lab, patient) => `Received ${items} from ${lab} for ${patient}`,
  command: (lab_case_id) => ({ command: 'receive_lab_case', lab_case_id }),
};

async function runCaseStep(flow: LabFlow, step: CaseStep): Promise<void> {
  const offered = (await flow.menu.wait(flow.read())).cases.filter((item) => item.allowed_actions.includes(step.action));
  if (offered.length === 0) throw new LabRefused(step.empty);
  const chosen = offered.length === 1 ? offered[0].id : await ask(flow, caseOptions(offered, flow.today()), step.pickPrompt);
  const found = offered.find((item) => item.id === chosen);
  if (found === undefined) throw new MenuCancel();
  const items = itemsText(found);
  await confirm(flow, step.confirmPrompt, step.confirmSentence(items, found.lab_name, flow.patientName));
  await flow.post([step.command(found.id)], step.notice(items, found.lab_name, flow.patientName));
}

export async function runAtLabCase(flow: LabFlow): Promise<void> {
  await runCaseStep(flow, AT_LAB_STEP);
}

export async function runShippedLabCase(flow: LabFlow): Promise<void> {
  await runCaseStep(flow, SHIPPED_STEP);
}

export async function runReceiveLabCase(flow: LabFlow): Promise<void> {
  await runCaseStep(flow, RECEIVE_STEP);
}

function invoiceConfirmSentence(
  lab: string,
  invoiceNumber: string,
  amountCents: number,
  items: string,
  patient: string,
): string {
  const numbered = invoiceNumber === '' ? 'invoice' : `invoice ${invoiceNumber}`;
  return `Record ${lab} ${numbered} for ${labMoney(amountCents)} on ${items} for ${patient}?`;
}

function invoiceNotice(
  lab: string,
  invoiceNumber: string,
  amountCents: number,
  items: string,
  patient: string,
): string {
  const numbered = invoiceNumber === '' ? 'invoice' : `invoice ${invoiceNumber}`;
  return `Recorded ${lab} ${numbered} for ${labMoney(amountCents)} on ${items} for ${patient}`;
}

export async function runLabInvoice(flow: LabFlow): Promise<void> {
  const offered = (await flow.menu.wait(flow.read())).cases.filter((item) => item.allowed_actions.includes(ACTION_INVOICE));
  if (offered.length === 0) throw new LabRefused(NOTHING_TO_INVOICE);
  const chosen = offered.length === 1 ? offered[0].id : await ask(flow, caseOptions(offered, flow.today()), PROMPT_PICK_INVOICE);
  const found = offered.find((item) => item.id === chosen);
  if (found === undefined) throw new MenuCancel();
  const amountCents = Number(await flow.menu.typed(PROMPT_LAB_AMOUNT, { kind: 'money' }));
  const invoiceNumber = (await flow.menu.input(PROMPT_INVOICE_NUMBER)).trim();
  const items = itemsText(found);
  await confirm(flow, PROMPT_INVOICE, invoiceConfirmSentence(found.lab_name, invoiceNumber, amountCents, items, flow.patientName));
  const command: CoreCommandPayload = {
    command: 'record_lab_invoice',
    lab_case_id: found.id,
    amount_cents: amountCents,
    ...(invoiceNumber === '' ? {} : { invoice_number: invoiceNumber }),
  };
  await flow.post([command], invoiceNotice(found.lab_name, invoiceNumber, amountCents, items, flow.patientName));
}

export async function runLabSeatVisit(flow: LabFlow): Promise<void> {
  const read = await flow.menu.wait(flow.read());
  const offered = read.cases.filter((item) => item.allowed_actions.includes(ACTION_LINK_VISIT));
  if (offered.length === 0) throw new LabRefused(NOTHING_TO_LINK);
  const today = flow.today();
  const chosenId = offered.length === 1 ? offered[0].id : await ask(flow, caseOptions(offered, today), PROMPT_PICK_SEAT_CASE);
  const found = offered.find((item) => item.id === chosenId);
  if (found === undefined) throw new MenuCancel();
  const visits = found.seat_visits;
  if (visits.length === 0 && found.visit_date === null) {
    throw new LabRefused(read.nextVisitWithheld ? SEAT_VISIT_WITHHELD : NO_UPCOMING_SEAT_VISIT);
  }
  const dueText = dueDay(found.due_on, today);
  const options: SelectOption[] = visits.map((visit, index) => {
    const day = dueDay(visit.date, today);
    const early = visit.date < found.due_on;
    return {
      id: visit.appointment_id,
      label: seatLinkLabel(day, dueText, early),
      key: index < OPTION_KEYS ? String(index + 1) : undefined,
      glyph: 'check',
    };
  });
  if (found.visit_date !== null) {
    options.push({ id: SEAT_NONE, label: NO_SEAT_VISIT, key: SEAT_NONE, glyph: 'rows' });
  }
  const picked = await ask(flow, options, PROMPT_SEAT);
  const items = itemsText(found);
  if (picked === SEAT_NONE) {
    await confirm(flow, PROMPT_SEAT, `Remove the seat visit from ${items} for ${flow.patientName}?`);
    const command: CoreCommandPayload = {
      command: 'link_lab_case_visit',
      lab_case_id: found.id,
      appointment_id: null,
    };
    await flow.post([command], `Removed the seat visit from ${items} for ${flow.patientName}`);
    return;
  }
  const chosenVisit = visits.find((visit) => visit.appointment_id === picked);
  if (chosenVisit === undefined) throw new MenuCancel();
  const day = dueDay(chosenVisit.date, today);
  const early = chosenVisit.date < found.due_on;
  const earlyNote = early ? ' (before the due date)' : '';
  await confirm(flow, PROMPT_SEAT, `Link ${items} to the seat visit on ${day}${earlyNote} for ${flow.patientName}?`);
  const command: CoreCommandPayload = {
    command: 'link_lab_case_visit',
    lab_case_id: found.id,
    appointment_id: chosenVisit.appointment_id,
  };
  await flow.post([command], `Linked ${items} to the seat visit on ${day} for ${flow.patientName}`);
}

export type TryInFlow = {
  menu: Pick<NoteFlow['menu'], 'select' | 'input'>;
  visitTime: string;
  itemsText: string;
  convert(): Promise<void>;
};

export async function runLabTryIn(flow: TryInFlow): Promise<string> {
  await confirm(
    flow,
    PROMPT_TRY_IN,
    `Make the ${flow.visitTime} visit a try-in for ${flow.itemsText}? The case needs a new seat visit.`,
  );
  await flow.convert();
  return `Made the ${flow.visitTime} visit a try-in for ${flow.itemsText}.`;
}

export const LAB_CONTACT_LABELS: Readonly<Record<LabCaseContactOutcomePayload, string>> = {
  told: 'Told',
  left_message: 'Left message',
  no_answer: 'No answer',
};

const LAB_CONTACT_OPTIONS: readonly SelectOption[] = [
  { id: 'told', label: LAB_CONTACT_LABELS.told, key: 't', glyph: 'check' },
  { id: 'left_message', label: LAB_CONTACT_LABELS.left_message, key: 'm', glyph: 'clock' },
  { id: 'no_answer', label: LAB_CONTACT_LABELS.no_answer, key: 'n', glyph: 'x' },
];

export type LabContactFlow = {
  menu: Pick<NoteFlow['menu'], 'select'>;
  patientName: string;
  record(outcome: LabCaseContactOutcomePayload): Promise<void>;
};

const LAB_CONTACT_OUTCOME_TEXT: Readonly<Record<LabCaseContactOutcomePayload, string>> = {
  told: 'notified of lab delay',
  left_message: 'left message about lab delay',
  no_answer: 'no answer about lab delay',
};

export async function runLabPatientContact(flow: LabContactFlow): Promise<string> {
  const picked = await flow.menu.select(LAB_CONTACT_OPTIONS, {
    prompt: PROMPT_PATIENT_TOLD,
    confirms: true,
  });
  if (typeof picked !== 'string' || !(picked in LAB_CONTACT_LABELS)) throw new MenuCancel();
  const outcome = picked as LabCaseContactOutcomePayload;
  await flow.record(outcome);
  return `Recorded for ${flow.patientName}: ${LAB_CONTACT_OUTCOME_TEXT[outcome]}.`;
}
