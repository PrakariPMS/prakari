import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AppointmentPayload,
  ChartSummaryPayload,
  ChartVisitPayload,
  DayBookPayload,
  LabPayload,
  LedgerPayload,
  NextVisitPayload,
  OfficeProviderPayload,
  ProcedureCodeCatalogPayload,
  SummaryLabCasePayload,
  SummaryPlanItemPayload,
} from '../src/lib/api/types.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertHeaderRule,
  chartIdNamed,
  dropChartRecord,
  firstOfficeId,
  headerRows,
  officeLocal,
  openChartAsClinician,
  openDayBook,
  openMarisolAsClinician,
  pageJson,
  PROCEDURE_PROVIDER,
  requestJson,
  signInClinician,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID, findPatientByKeys } from './emergency.ts';
import { bindKeyboardTests, highlightedOpening, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-lab', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Marisol Vega';
const LAB = 'Dental Arts';
const MATERIAL = 'Zirconia';
const ALREADY_BACK = 'That lab case is already back. Send it again to record a remake.';
const FAR_DUE = '2099-01-15';
const FAR_DUE_TEXT = 'Jan 15, 2099';
const SECOND_PATIENT = 'Theo Lindqvist';
const BRIDGE_PATIENT = 'Priya Nandakumar';
const ASSISTANT_PATIENT = 'Owen Mbeki';
const INVOICE_PATIENT = 'Yuki Fernsby';
const INVOICE_NUMBER = 'DA-5531';
const INVOICE_AMOUNT = '780.00';
const INVOICE_CENTS = 78000;
const ASSISTANT_SHADE = 'A2';
const IMPRESSION_DAYS_BEFORE = 4;
const BRIDGE_TEETH = ['12', '13', '14'];
const EMERGENCY_MINUTES = 30;
const SEAT_START = '10:00';
const OVERRIDE_REASON = 'Emergency while the doctor is with another patient';
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

async function officeToday(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function chartId(): Promise<string> {
  return chartIdNamed(page, PATIENT);
}

async function liveSummary(): Promise<ChartSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${await chartId()}/summary`);
  assert.equal(response.ok, true);
  return response.body as ChartSummaryPayload;
}

async function itemOn(tooth: string): Promise<SummaryPlanItemPayload> {
  const found = (await liveSummary()).plan?.items.find((item) => item.target === tooth);
  assert.ok(found, `no plan item on ${tooth}`);
  return found;
}

function nameOf(item: SummaryPlanItemPayload): string {
  return `#${item.target} ${item.code} ${item.label}`;
}

async function caseOn(tooth: string): Promise<SummaryLabCasePayload | undefined> {
  return (await liveSummary()).lab_cases.find((entry) => entry.items.some((item) => item.item_text.startsWith(`#${tooth} `)));
}

async function postCommand(command: Record<string, unknown>): Promise<{ ok: boolean; status: number; body: unknown }> {
  return pageJson(page, `/api/charts/${await chartId()}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
}

async function demoLab(): Promise<LabPayload> {
  const response = await pageJson(page, '/api/labs');
  assert.equal(response.ok, true);
  const found = (response.body as LabPayload[]).find((entry) => entry.name === LAB);
  assert.ok(found, 'the demo lab is not in the directory');
  return found;
}

async function sendBySideDoor(tooth: string, due: string, appointmentId?: string): Promise<void> {
  const item = await itemOn(tooth);
  const dentist = (await liveSummary()).identity.provider_of_record;
  assert.ok(dentist, 'the demo patient has no provider of record');
  const command: Record<string, unknown> = {
    command: 'send_lab_case',
    plan_item_ids: [item.plan_item_id],
    lab_id: (await demoLab()).id,
    provider_id: dentist.id,
    material: MATERIAL,
    impression_on: (await officeLocal(page, new Date().toISOString())).slice(0, 10),
    impression_method: 'impression',
    due_on: due,
  };
  if (appointmentId !== undefined) command.appointment_id = appointmentId;
  assert.equal((await postCommand(command)).ok, true);
}

async function receiveBySideDoor(tooth: string): Promise<void> {
  const found = await caseOn(tooth);
  assert.ok(found, `no lab case on ${tooth}`);
  if (found.stage === 'received') return;
  assert.equal((await postCommand({ command: 'receive_lab_case', lab_case_id: found.id })).ok, true);
}

function printedDay(date: string, today: string): string {
  const [year, month, day] = date.split('-');
  const text = `${MONTHS[Number(month) - 1]} ${Number(day)}`;
  return year === today.slice(0, 4) ? text : `${text}, ${year}`;
}

async function answerDueDate(due: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Due date');
  const prefilled = await page.getByTestId('menu-filter').value();
  for (let index = 0; index < prefilled.length; index += 1) await page.press('Backspace');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  await answer(page, 'Due date', due);
}

async function pickItemsByKeys(items: readonly SummaryPlanItemPayload[]): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Items to send');
  const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  for (const item of items) {
    const position = labels.findIndex((label) => label.startsWith(nameOf(item)));
    assert.notEqual(position, -1, `${nameOf(item)} is not offered`);
    await page.press(String(position + 1));
  }
  await page.press('Enter');
}

type SentenceParts = {
  items: readonly SummaryPlanItemPayload[];
  dueText: string;
  method?: 'impression' | 'scan';
  takenText?: string;
  seat?: string;
  shade?: string;
  dentist?: string;
  patient?: string;
};

async function sendSentence(parts: SentenceParts): Promise<string> {
  const dentist = parts.dentist ?? (await liveSummary()).identity.provider_of_record?.name;
  assert.ok(dentist, 'no dentist to name in the sentence');
  const today = await officeToday();
  const taken = `${parts.method ?? 'impression'} ${parts.takenText ?? printedDay(today, today)}`;
  const seat = parts.seat === undefined ? '' : `, seat visit ${parts.seat}`;
  const names = parts.items.map(nameOf).join(', ');
  const made = parts.shade === undefined ? MATERIAL : `${MATERIAL} ${parts.shade}`;
  return `Send ${names} to ${LAB}, due ${parts.dueText}, ${dentist}, ${made}, ${taken}${seat}, for ${parts.patient ?? PATIENT}?`;
}

async function answerAfterDentist(method: 'i' | 's', shade = ''): Promise<void> {
  await answer(page, 'Material', MATERIAL);
  await answer(page, 'Shade', shade);
  await expect(page.getByTestId('menu-title')).toHaveText('Taken by');
  await page.press(method);
  await answer(page, 'Taken on', '');
}

async function reachSeatVisit(tooth: string, due: string): Promise<SummaryPlanItemPayload> {
  const item = await itemOn(tooth);
  await pressSequence(page, ['Control+k', 'r', 'k', 's']);
  await pickItemsByKeys([item]);
  await expect(page.getByTestId('menu-title')).toHaveText('Lab');
  await expect(page.getByTestId('command-menu')).toHaveAttribute('data-mode', 'select');
  await page.press('1');
  await answerDueDate(due);
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist');
  const dentist = (await liveSummary()).identity.provider_of_record;
  assert.ok(dentist);
  await expect(page.getByTestId(`menu-row-${dentist.id}`)).toHaveClass(/hi/);
  await page.press('Enter');
  await answerAfterDentist('i');
  return item;
}

async function sendWithKeys(tooth: string, due: string, dueText: string): Promise<void> {
  const item = await reachSeatVisit(tooth, due);
  await expect(page.getByTestId('menu-title')).toHaveText(/^(Seat visit|Send)$/);
  if ((await page.getByTestId('menu-title').text()) === 'Seat visit') await page.press('n');
  await confirmWithY(page, 'Send', await sendSentence({ items: [item], dueText }));
}

async function patientIdNamed(name: string): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
  assert.equal(response.ok, true);
  const found = (response.body as Array<{ display_name: string; patient_id: string }>).find((person) => person.display_name === name);
  assert.ok(found);
  return found.patient_id;
}

async function marisolPatientId(): Promise<string> {
  return patientIdNamed(PATIENT);
}

async function bookOn(patientId: string, officeId: string, day: string): Promise<boolean> {
  const book = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${day}`);
  if (!book.ok) return false;
  const chairs = (book.body as DayBookPayload).operatories;
  const providers = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
  if (!providers.ok) return false;
  const send = (operatoryId: string, providerId: string, override: string | null) =>
    pageJson(page, '/api/appointments', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        patient_id: patientId,
        office_id: officeId,
        appointment_type_id: EMERGENCY_TYPE_ID,
        starts_local: `${day}T${SEAT_START}:00`,
        minutes: EMERGENCY_MINUTES,
        operatory_id: operatoryId,
        provider_id: providerId,
        exam_dentist_id: null,
        ...(override === null ? {} : { double_booking_override: override }),
      },
    });
  for (const provider of providers.body as Array<{ id: string }>) {
    for (const chair of chairs) {
      if ((await send(chair.id, provider.id, null)).ok) return true;
    }
  }
  const first = (providers.body as Array<{ id: string }>)[0];
  if (first === undefined) return false;
  for (const chair of chairs) {
    if ((await send(chair.id, first.id, OVERRIDE_REASON)).ok) return true;
  }
  return false;
}

async function cardLab(visit: NextVisitPayload): Promise<AppointmentPayload['lab']> {
  const book = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(visit.office_id)}&date=${visit.date}`);
  assert.equal(book.ok, true);
  const card = (book.body as DayBookPayload).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
  assert.ok(card, `no day-book card for ${visit.appointment_id}`);
  return card.lab;
}

async function ensureSeatVisit(): Promise<NextVisitPayload> {
  let summary = await liveSummary();
  while (summary.next_visit !== null && summary.next_visit_withheld === false) {
    const existing = summary.next_visit;
    if ((await cardLab(existing)) === null) return existing;
    const cancelled = await pageJson(page, `/api/appointments/${existing.appointment_id}/cancel`, { method: 'POST' });
    assert.equal(cancelled.ok, true);
    summary = await liveSummary();
  }
  const patientId = await marisolPatientId();
  const officeId = await firstOfficeId(page);
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  for (let offset = 14; offset <= 21; offset += 1) {
    if (await bookOn(patientId, officeId, shiftDate(today, offset))) {
      const after = await liveSummary();
      assert.equal(after.next_visit_withheld, false);
      assert.notEqual(after.next_visit, null);
      return after.next_visit as NextVisitPayload;
    }
  }
  throw new Error('no day accepted a seat visit');
}

async function toothReadyToSend(): Promise<string> {
  for (const tooth of ['21', '22', '32']) {
    const found = await caseOn(tooth);
    if (found === undefined || found.stage !== 'sent') return tooth;
  }
  throw new Error('no plan item whose lab case is not already out');
}

async function chartToday(): Promise<string> {
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  return today;
}

async function receiveWithKeys(sentence: string): Promise<void> {
  await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
  await confirmWithY(page, 'Received', sentence);
}

function footer() {
  return page.getByTestId('plan-footer');
}

function monthAndDay(date: string): string {
  return shortDate(date).replace(/, \d{4}$/, '');
}

test('chairside staff send a case to the lab and the card shows it sent with its due date, then mark it received and the card shows it back', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const item = await itemOn('21');
  assert.equal(await caseOn('21'), undefined);
  await sendWithKeys('21', FAR_DUE, FAR_DUE_TEXT);
  await expect(page.getByTestId('chart-toast')).toContainText(`Sent ${nameOf(item)} to Dental Arts for ${PATIENT}`);
  await expect(footer()).toContainText(`Lab · ${nameOf(item)} · Dental Arts · due ${FAR_DUE_TEXT} · Sent`);
  const sent = await caseOn('21');
  assert.deepEqual([sent?.stage, sent?.lab_name, sent?.due_on], ['sent', 'Dental Arts', FAR_DUE]);
  await expect(page.getByTestId('banner-lab')).toHaveCount(0);
  await receiveWithKeys(`Mark ${nameOf(item)} from Dental Arts received for ${PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Received ${nameOf(item)} from Dental Arts for ${PATIENT}`);
  const back = await caseOn('21');
  assert.equal(back?.stage, 'received');
  await expect(footer()).toContainText(`Lab back ${monthAndDay(back?.received_on ?? '')} · ${nameOf(item)}`);
  await expect(footer()).not.toContainText(`Lab · ${nameOf(item)}`);
});

test('a case that came back can be sent again as a remake, and the card shows it sent instead of back', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const item = await itemOn('20');
  const before = await caseOn('20');
  assert.equal(before?.stage, 'received');
  await expect(footer()).toContainText(`Lab back ${monthAndDay(before?.received_on ?? '')} · ${nameOf(item)}`);
  try {
    await sendWithKeys('20', '2099-02-03', 'Feb 3, 2099');
    await expect(footer()).toContainText(`Lab · ${nameOf(item)} · ${LAB} · due Feb 3, 2099 · Sent`);
    await expect(footer()).not.toContainText(`Lab back ${monthAndDay(before?.received_on ?? '')}`);
    const after = await caseOn('20');
    assert.deepEqual([after?.id, after?.stage, after?.received_on], [before?.id, 'sent', null]);
  } finally {
    await receiveBySideDoor('20');
  }
});

test('an overdue case shows the warning line and one Lab not back chip that stays inside the one-row header rule, and receiving it clears both', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const item = await itemOn('22');
  try {
    const due = await officeToday();
    const dueText = printedDay(due, due);
    await sendWithKeys('22', due, dueText);
    await expect(page.getByTestId('banner-lab')).toHaveText('Lab not back');
    await expect(page.getByTestId('banner-lab')).toHaveAttribute('data-kind', 'warning');
    await expect(page.getByTestId('banner-lab')).toHaveCount(1);
    await expect(footer().locator('li[data-warning="true"]')).toHaveText(`Lab not back · ${nameOf(item)} · due ${dueText}`);
    assert.equal((await caseOn('22'))?.overdue, true);
    assertHeaderRule(await headerRows(page));
    await receiveWithKeys(`Mark ${nameOf(item)} from Dental Arts received for ${PATIENT}?`);
    await expect(page.getByTestId('banner-lab')).toHaveCount(0);
    await expect(footer().locator('li[data-warning="true"]')).toHaveCount(0);
  } finally {
    await receiveBySideDoor('22');
  }
});

test('receiving a case that came back elsewhere after the sentence was shown shows the server sentence and the card catches up', async () => {
  await signInClinician(page);
  const item = await itemOn('22');
  await sendBySideDoor('22', FAR_DUE);
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await expect(footer()).toContainText(`Lab · ${nameOf(item)} · ${LAB} · due ${FAR_DUE_TEXT} · Sent`);
  await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
  await expect(page.getByTestId('menu-title')).toHaveText('Received');
  await receiveBySideDoor('22');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(`Mark ${nameOf(item)} from ${LAB} received for ${PATIENT}?`);
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText(ALREADY_BACK);
  await expect(footer()).toContainText(`Lab back ${monthAndDay((await caseOn('22'))?.received_on ?? '')} · ${nameOf(item)}`);
});

test('a user without chart.record sees the lab rows dimmed naming the permission, and nothing posts', async () => {
  await signInClinician(page);
  await dropChartRecord(page);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r']);
  await expect(page.getByTestId('menu-row-record.lab')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.lab')).toContainText('Needs clinical charting access');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

test('a case whose visit was cancelled still shows on the card, without a visit date and without the word null', async () => {
  await signInClinician(page);
  const id = await chartId();
  const visit = (await pageJson(page, `/api/charts/${id}/today-visit`)).body as ChartVisitPayload;
  const item = await itemOn('32');
  await sendBySideDoor('32', FAR_DUE, visit.appointment_id);
  try {
    assert.notEqual((await caseOn('32'))?.visit_date, null);
    assert.equal((await pageJson(page, `/api/appointments/${visit.appointment_id}/cancel`, { method: 'POST' })).ok, true);
    assert.equal((await caseOn('32'))?.visit_date, null);
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await expect(footer()).toContainText(`Lab · ${nameOf(item)} · Dental Arts · due ${FAR_DUE_TEXT} · Sent`);
    await expect(footer()).not.toContainText('null');
  } finally {
    await receiveBySideDoor('32');
  }
});

test('answering no at the seat visit step posts no appointment id and leaves lab null on the day book card', async () => {
  await signInClinician(page);
  const visit = await ensureSeatVisit();
  const tooth = await toothReadyToSend();
  let sent = false;
  try {
    const beforeBook = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(visit.office_id)}&date=${visit.date}`);
    assert.equal(beforeBook.ok, true);
    const beforeCard = (beforeBook.body as DayBookPayload).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
    assert.equal(beforeCard?.appointment_id, visit.appointment_id);
    assert.equal(beforeCard?.lab, null);
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    const today = await chartToday();
    const dueText = printedDay(visit.date, today);
    const cursor = await page.fetchCursor();
    const item = await reachSeatVisit(tooth, visit.date);
    await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
    await page.press('n');
    await confirmWithY(page, 'Send', await sendSentence({ items: [item], dueText }));
    const posted = await waitForFetch(page, cursor, '/commands', 'POST');
    const body = requestJson<{ commands: Array<Record<string, unknown>> }>(posted);
    assert.equal(body.commands[0]?.command, 'send_lab_case');
    assert.equal('appointment_id' in (body.commands[0] ?? {}), false);
    sent = true;
    const afterBook = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(visit.office_id)}&date=${visit.date}`);
    assert.equal(afterBook.ok, true);
    const afterCard = (afterBook.body as DayBookPayload).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
    assert.equal(afterCard?.appointment_id, visit.appointment_id);
    assert.equal(afterCard?.lab, null);
  } finally {
    if (sent) await receiveBySideDoor(tooth);
  }
});

test('chairside staff send a case and link the next visit, and the day book shows the lab line on that visit', async () => {
  await signInClinician(page);
  const visit = await ensureSeatVisit();
  const tooth = await toothReadyToSend();
  let sent = false;
  try {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    const today = await chartToday();
    const dueText = printedDay(visit.date, today);
    const visitText = printedDay(visit.date, today);
    const cursor = await page.fetchCursor();
    const item = await reachSeatVisit(tooth, visit.date);
    await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
    await expect(page.getByTestId('menu-row-y').locator('.label')).toHaveText(`Link the visit on ${visitText}`);
    await page.press('y');
    await confirmWithY(page, 'Send', await sendSentence({ items: [item], dueText, seat: visitText }));
    const posted = await waitForFetch(page, cursor, '/commands', 'POST');
    const body = requestJson<{ commands: Array<{ command: string; appointment_id?: string }> }>(posted);
    assert.equal(body.commands[0]?.command, 'send_lab_case');
    assert.equal(body.commands[0]?.appointment_id, visit.appointment_id);
    sent = true;
    const book = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(visit.office_id)}&date=${visit.date}`);
    assert.equal(book.ok, true);
    const card = (book.body as DayBookPayload).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
    assert.equal(card?.appointment_id, visit.appointment_id);
    assert.equal(card?.lab?.stage, 'sent');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveCount(1);
  } finally {
    if (sent) await receiveBySideDoor(tooth);
  }
});

test('a seat visit before the due date shows the warning on the row and in the confirm, and Esc sends nothing', async () => {
  await signInClinician(page);
  const visit = await ensureSeatVisit();
  const tooth = await toothReadyToSend();
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const today = await chartToday();
  const due = shiftDate(visit.date, 1);
  const dueText = printedDay(due, today);
  const visitText = printedDay(visit.date, today);
  const cursor = await page.fetchCursor();
  const item = await reachSeatVisit(tooth, due);
  await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
  await expect(page.getByTestId('menu-row-y').locator('.label')).toHaveText(`Link the visit on ${visitText} · before the lab is due ${dueText}`);
  await page.press('y');
  await expect(page.getByTestId('menu-title')).toHaveText('Send');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
    await sendSentence({ items: [item], dueText, seat: `${visitText} (before the due date)` }),
  );
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

async function liveLabs(): Promise<LabPayload[]> {
  const response = await pageJson(page, '/api/labs');
  assert.equal(response.ok, true);
  return response.body as LabPayload[];
}

async function cancelNextVisits(): Promise<void> {
  let summary = await liveSummary();
  while (summary.next_visit !== null && summary.next_visit_withheld === false) {
    const cancelled = await pageJson(page, `/api/appointments/${summary.next_visit.appointment_id}/cancel`, { method: 'POST' });
    assert.equal(cancelled.ok, true);
    summary = await liveSummary();
  }
}

async function ensureSeatVisitOnOrAfter(startDay: string): Promise<NextVisitPayload> {
  await cancelNextVisits();
  const patientId = await marisolPatientId();
  const officeId = await firstOfficeId(page);
  for (let offset = 0; offset <= 7; offset += 1) {
    if (await bookOn(patientId, officeId, shiftDate(startDay, offset))) {
      const after = await liveSummary();
      assert.equal(after.next_visit_withheld, false);
      assert.notEqual(after.next_visit, null);
      return after.next_visit as NextVisitPayload;
    }
  }
  throw new Error(`no day accepted a seat visit on or after ${startDay}`);
}

test('W15-02: picking Dental Arts in r k s uses the server business-day due date on the plan card and day-book seat visit', async () => {
  await signInClinician(page);
  const labs = await liveLabs();
  const dentalArts = labs.find((entry) => entry.name === 'Dental Arts');
  assert.ok(dentalArts, 'demo Dental Arts lab should be returned by GET /api/labs');
  assert.equal(dentalArts.turnaround_business_days, 10);
  const visit = await ensureSeatVisitOnOrAfter(dentalArts.due_on);
  const tooth = await toothReadyToSend();
  let sent = false;
  try {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    const today = await chartToday();
    const dueText = printedDay(dentalArts.due_on, today);
    const visitText = printedDay(visit.date, today);
    const item = await itemOn(tooth);
    await pressSequence(page, ['Control+k', 'r', 'k', 's']);
    await pickItemsByKeys([item]);
    await expect(page.getByTestId('menu-title')).toHaveText('Lab');
    await expect(page.getByTestId(`menu-row-${dentalArts.id}`).locator('.label')).toHaveText('Dental Arts');
    await expect(page.getByTestId(`menu-row-${dentalArts.id}`).locator('.hint')).toHaveText(`10 business days · due ${dueText}`);
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Due date');
    await expect(page.getByTestId('menu-filter')).toHaveValue(dentalArts.due_on);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Dentist');
    await page.press('Enter');
    await answer(page, 'Material', MATERIAL);
    await answer(page, 'Shade', '');
    await expect(page.getByTestId('menu-title')).toHaveText('Taken by');
    await expect(page.getByTestId('menu-row-impression').locator('.label')).toHaveText('Impression');
    await expect(page.getByTestId('menu-row-scan').locator('.label')).toHaveText('Scan');
    await page.press('s');
    await answer(page, 'Taken on', '');
    await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
    await expect(page.getByTestId('menu-row-y').locator('.label')).toHaveText(`Link the visit on ${visitText}`);
    await page.press('y');
    await confirmWithY(page, 'Send', await sendSentence({ items: [item], dueText, method: 'scan', seat: visitText }));
    sent = true;
    await expect(footer()).toContainText(`Lab · ${nameOf(item)} · Dental Arts · due ${dueText} · Sent`);
    const stored = await caseOn(tooth);
    assert.deepEqual([stored?.lab_name, stored?.due_on, stored?.stage], ['Dental Arts', dentalArts.due_on, 'sent']);
    const dentist = (await liveSummary()).identity.provider_of_record;
    assert.deepEqual(
      [stored?.provider_name, stored?.material, stored?.shade, stored?.impression_method, stored?.impression_on],
      [dentist?.name, MATERIAL, null, 'scan', today],
    );
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveText(`Lab sent · due ${dueText}`);
  } finally {
    if (sent) await receiveBySideDoor(tooth);
    await pageJson(page, `/api/appointments/${visit.appointment_id}/cancel`, { method: 'POST' });
  }
});

test('W15-02: rescheduling a seat visit before the lab due date warns on confirm while Esc posts nothing, and on or after due date moves without warning', async () => {
  await signInClinician(page);
  const labs = await liveLabs();
  const dentalArts = labs.find((entry) => entry.name === 'Dental Arts');
  assert.ok(dentalArts);
  const visit = await ensureSeatVisitOnOrAfter(dentalArts.due_on);
  const tooth = await toothReadyToSend();
  await sendBySideDoor(tooth, dentalArts.due_on, visit.appointment_id);
  try {
    await page.startKeyboardOnly();
    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    const dueText = printedDay(dentalArts.due_on, visit.date);
    const earlyDate = shiftDate(dentalArts.due_on, -2);
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Date');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), earlyDate);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Time');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '11:00');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Reschedule');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
      new RegExp(`^Reschedule ${PATIENT} to ${earlyDate} 11:00 · .+\\? Before lab due ${dueText}\\.$`),
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    const earlyPosts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes('/reschedule'));
    assert.deepEqual(earlyPosts, []);

    const moveCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('Enter');
    const moved = await waitForFetch(page, moveCursor, '/reschedule', 'POST');
    assert.equal(moved.status, 200);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${PATIENT}.`);
  } finally {
    await receiveBySideDoor(tooth);
    await pageJson(page, `/api/appointments/${visit.appointment_id}/cancel`, { method: 'POST' });
  }
});

test('W15-02: booking an accepted item with a sent lab case before the lab due date warns on confirm and Esc posts nothing', async () => {
  await signInClinician(page);
  const labs = await liveLabs();
  const dentalArts = labs.find((entry) => entry.name === 'Dental Arts');
  assert.ok(dentalArts);
  const tooth = await toothReadyToSend();
  const target = await itemOn(tooth);
  if (target.status !== 'accepted') {
    const accepted = await postCommand({
      command: 'accept_plan_item',
      plan_item_id: target.plan_item_id,
      ...(target.fee_cents === null ? {} : { expected_fee_cents: target.fee_cents }),
      ...(target.estimate === null ? {} : { expected_patient_cents: target.estimate.patient_cents }),
    });
    assert.equal(accepted.ok, true);
  }
  await sendBySideDoor(tooth, dentalArts.due_on);
  try {
    await page.startKeyboardOnly();
    const bookDate = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
    assert.match(bookDate, /^\d{4}-\d{2}-\d{2}$/);
    const dueText = printedDay(dentalArts.due_on, bookDate);
    await findPatientByKeys(page, PATIENT);
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('r');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
    await page.press('a');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const opening = await highlightedOpening(page);
    assert.ok(opening.date < dentalArts.due_on, `expected opening ${opening.date} before lab due ${dentalArts.due_on}`);
    const slotText = (await page.locator('[data-testid^="menu-row-slot:"].hi .label').text()).trim();
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Book');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
      `Book ${PATIENT} at ${slotText}? Before lab due ${dueText}.`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    const posted = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && entry.url.endsWith('/api/appointments'));
    assert.deepEqual(posted, []);
  } finally {
    await receiveBySideDoor(tooth);
  }
});

async function untracked(path: string, body?: unknown): Promise<Response> {
  return fetch(new URL(path, page.baseURL), {
    method: body === undefined ? 'GET' : 'POST',
    headers: { 'content-type': 'application/json', cookie: `session=${await page.sessionCookie()}` },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
}

async function summaryOf(chart: string): Promise<ChartSummaryPayload> {
  const response = await untracked(`/api/charts/${chart}/summary`);
  assert.equal(response.ok, true);
  return (await response.json()) as ChartSummaryPayload;
}

async function planUnits(chart: string, teeth: string[]): Promise<void> {
  const catalog = await untracked(`/api/charts/${chart}/procedure-codes`);
  assert.equal(catalog.ok, true);
  const codes = ((await catalog.json()) as ProcedureCodeCatalogPayload).codes;
  const retainer = codes.find((entry) => entry.code === 'DEMO-RET');
  const pontic = codes.find((entry) => entry.code === 'DEMO-PON');
  assert.ok(retainer && pontic, 'the demo has no bridge codes');
  const items = teeth.map((tooth, index) => ({
    procedure_code_id: (index === 1 ? pontic : retainer).id,
    phase: 1,
    target: { numbering_system: 'universal', tooth, surfaces: null, region_kind: null, region: null },
    material: null,
    alloy: null,
  }));
  const planned = await untracked(`/api/charts/${chart}/commands`, {
    idempotency_key: crypto.randomUUID(),
    commands: [{ command: 'plan_items', items }],
  });
  assert.equal(planned.ok, true, await planned.text());
}

async function activeDentists(): Promise<Array<{ id: string; name: string }>> {
  const response = await untracked(`/api/providers?office_id=${encodeURIComponent(await firstOfficeId(page))}`);
  assert.equal(response.ok, true);
  return ((await response.json()) as OfficeProviderPayload[]).filter((provider) => provider.provider_role === 'dentist');
}

test('r k s on a patient with no provider of record asks for the dentist among the office dentists and posts the one picked', async () => {
  await signInClinician(page);
  const chart = await chartIdNamed(page, SECOND_PATIENT);
  await planUnits(chart, ['12']);
  const summary = await summaryOf(chart);
  assert.equal(summary.identity.provider_of_record, null);
  const item = summary.plan?.items.find((candidate) => candidate.target === '12');
  assert.ok(item);
  const dentists = await activeDentists();
  assert.ok(dentists.length > 0);
  await openChartAsClinician(page, SECOND_PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'k', 's']);
  await pickItemsByKeys([item]);
  await expect(page.getByTestId('menu-title')).toHaveText('Lab');
  await page.press('1');
  await answerDueDate(FAR_DUE);
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist');
  for (const [index, dentist] of dentists.entries()) {
    await expect(page.getByTestId(`menu-row-${dentist.id}`).locator('.label')).toHaveText(dentist.name);
    await expect(page.getByTestId(`menu-row-${dentist.id}`).locator('.key')).toHaveText(String(index + 1));
  }
  await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(dentists.length);
  await page.press('1');
  await answerAfterDentist('s');
  await expect(page.getByTestId('menu-title')).toHaveText(/^(Seat visit|Send)$/);
  if ((await page.getByTestId('menu-title').text()) === 'Seat visit') await page.press('n');
  await confirmWithY(
    page,
    'Send',
    await sendSentence({ items: [item], dueText: FAR_DUE_TEXT, method: 'scan', dentist: dentists[0]?.name, patient: SECOND_PATIENT }),
  );
  const posted = requestJson<{ commands: Array<Record<string, unknown>> }>(await waitForFetch(page, cursor, '/commands', 'POST'));
  assert.equal(posted.commands[0]?.provider_id, dentists[0]?.id);
  assert.equal(posted.commands[0]?.impression_method, 'scan');
  const stored = (await summaryOf(chart)).lab_cases[0];
  assert.deepEqual([stored?.provider_name, stored?.material, stored?.stage], [dentists[0]?.name, MATERIAL, 'sent']);
});

test('a three-unit bridge sent as one case shows as one overdue line naming all three items, and receiving it by keys receives the whole case with one toast', async () => {
  await signInClinician(page);
  const chart = await chartIdNamed(page, BRIDGE_PATIENT);
  await planUnits(chart, BRIDGE_TEETH);
  const planned = await summaryOf(chart);
  const units = BRIDGE_TEETH.map((tooth) => planned.plan?.items.find((candidate) => candidate.target === tooth));
  assert.ok(units.every((unit) => unit !== undefined));
  const [dentist] = await activeDentists();
  assert.ok(dentist);
  const due = await officeToday();
  const sent = await untracked(`/api/charts/${chart}/commands`, {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'send_lab_case',
        plan_item_ids: units.map((unit) => unit?.plan_item_id),
        lab_id: (await demoLab()).id,
        provider_id: dentist.id,
        material: MATERIAL,
        impression_on: due,
        impression_method: 'scan',
        due_on: due,
      },
    ],
  });
  assert.equal(sent.ok, true, await sent.text());
  await openChartAsClinician(page, BRIDGE_PATIENT);
  await page.startKeyboardOnly();
  const all = units.map((unit) => (unit === undefined ? '' : nameOf(unit))).join(', ');
  await expect(footer().locator('li[data-warning="true"]')).toHaveCount(1);
  await expect(footer().locator('li[data-warning="true"]')).toHaveText(`Lab not back · ${all} · due ${printedDay(due, due)}`);
  const bridge = (await summaryOf(chart)).lab_cases;
  assert.equal(bridge.length, 1);
  assert.deepEqual(
    bridge[0]?.items.map((entry) => entry.plan_item_id),
    units.map((unit) => unit?.plan_item_id),
  );
  await expect(page.getByTestId('banner-lab')).toHaveCount(1);
  await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
  await confirmWithY(page, 'Received', `Mark ${all} from ${LAB} received for ${BRIDGE_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Received ${all} from ${LAB} for ${BRIDGE_PATIENT}`);
  assert.equal((await summaryOf(chart)).lab_cases[0]?.stage, 'received');
  await expect(page.getByTestId('banner-lab')).toHaveCount(0);
});

async function clearNextVisits(chart: string): Promise<void> {
  let summary = await summaryOf(chart);
  while (summary.next_visit !== null && summary.next_visit_withheld === false) {
    const cancelled = await pageJson(page, `/api/appointments/${summary.next_visit.appointment_id}/cancel`, { method: 'POST' });
    assert.equal(cancelled.ok, true);
    summary = await summaryOf(chart);
  }
}

async function bookSeatVisitOnOrAfter(chart: string, patientId: string, startDay: string): Promise<NextVisitPayload> {
  const officeId = await firstOfficeId(page);
  for (let offset = 0; offset <= 7; offset += 1) {
    if (await bookOn(patientId, officeId, shiftDate(startDay, offset))) {
      const booked = (await summaryOf(chart)).next_visit;
      assert.ok(booked, 'the booked visit is not the next visit');
      return booked;
    }
  }
  throw new Error(`no day accepted a seat visit on or after ${startDay}`);
}

async function keyOf(testId: string): Promise<string> {
  return page.getByTestId(testId).locator('.key').text();
}

test('the assistant sends one lab case for a three-unit bridge with a typed shade and impression date, linked to the seat visit, and the plan card and day book show one case with its items', async () => {
  await signInClinician(page);
  const chart = await chartIdNamed(page, ASSISTANT_PATIENT);
  await planUnits(chart, BRIDGE_TEETH);
  const planned = await summaryOf(chart);
  const units = BRIDGE_TEETH.map((tooth) => planned.plan?.items.find((candidate) => candidate.target === tooth));
  assert.ok(units.every((unit) => unit !== undefined));
  const bridge = units as SummaryPlanItemPayload[];
  const lab = await demoLab();
  const labs = (await pageJson(page, '/api/labs')).body as LabPayload[];
  const dentist = (await activeDentists()).find((entry) => entry.name === PROCEDURE_PROVIDER);
  assert.ok(dentist);
  await clearNextVisits(chart);
  const visit = await bookSeatVisitOnOrAfter(chart, await patientIdNamed(ASSISTANT_PATIENT), lab.due_on);
  await openDayBook(page, DEMO_USERS.dentalAssistant);
  await page.open(`/#chart=${encodeURIComponent(chart)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.startKeyboardOnly();
  try {
    const today = await chartToday();
    const takenOn = shiftDate(today, -IMPRESSION_DAYS_BEFORE);
    const dueText = printedDay(lab.due_on, today);
    const visitText = printedDay(visit.date, today);
    const all = bridge.map(nameOf).join(', ');
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'k', 's']);
    await pickItemsByKeys(bridge);
    await expect(page.getByTestId('menu-title')).toHaveText('Lab');
    await page.press(String(labs.findIndex((entry) => entry.id === lab.id) + 1));
    await expect(page.getByTestId('menu-title')).toHaveText('Due date');
    await expect(page.getByTestId('menu-filter')).toHaveValue(lab.due_on);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Dentist');
    await page.press(await keyOf(`menu-row-${dentist.id}`));
    await answer(page, 'Material', MATERIAL);
    await answer(page, 'Shade', ASSISTANT_SHADE);
    await expect(page.getByTestId('menu-title')).toHaveText('Taken by');
    await page.press('s');
    await answer(page, 'Taken on', takenOn);
    await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
    await expect(page.getByTestId('menu-row-y').locator('.label')).toHaveText(`Link the visit on ${visitText}`);
    await page.press('y');
    await confirmWithY(
      page,
      'Send',
      await sendSentence({
        items: bridge,
        dueText,
        method: 'scan',
        takenText: printedDay(takenOn, today),
        seat: visitText,
        shade: ASSISTANT_SHADE,
        dentist: dentist.name,
        patient: ASSISTANT_PATIENT,
      }),
    );
    const posted = requestJson<{ commands: Array<Record<string, unknown>> }>(await waitForFetch(page, cursor, '/commands', 'POST'));
    assert.deepEqual(posted.commands, [
      {
        command: 'send_lab_case',
        plan_item_ids: bridge.map((unit) => unit.plan_item_id),
        lab_id: lab.id,
        provider_id: dentist.id,
        material: MATERIAL,
        shade: ASSISTANT_SHADE,
        impression_on: takenOn,
        impression_method: 'scan',
        due_on: lab.due_on,
        appointment_id: visit.appointment_id,
      },
    ]);
    await expect(page.getByTestId('chart-toast')).toContainText(`Sent ${all} to ${LAB} for ${ASSISTANT_PATIENT}`);
    const stored = (await summaryOf(chart)).lab_cases;
    assert.equal(stored.length, 1);
    assert.deepEqual(
      [
        stored[0]?.items.map((entry) => entry.plan_item_id),
        stored[0]?.lab_name,
        stored[0]?.provider_name,
        stored[0]?.material,
        stored[0]?.shade,
        stored[0]?.impression_on,
        stored[0]?.impression_method,
        stored[0]?.due_on,
        stored[0]?.stage,
        stored[0]?.visit_date,
      ],
      [bridge.map((unit) => unit.plan_item_id), LAB, dentist.name, MATERIAL, ASSISTANT_SHADE, takenOn, 'scan', lab.due_on, 'sent', visit.date],
    );
    await expect(footer()).toContainText(`Lab · ${all} · ${LAB} · due ${dueText} · Sent`);
    const labLines = (await footer().locator('li').allTextContents()).map((text) => text.trim()).filter((text) => text.startsWith('Lab'));
    assert.deepEqual(labLines, [`Lab · ${all} · ${LAB} · due ${dueText} · Sent`]);
    const book = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(visit.office_id)}&date=${visit.date}`);
    assert.equal(book.ok, true);
    const labelled = (book.body as DayBookPayload).appointments.filter((entry) => entry.chart_id === chart && entry.lab !== null);
    assert.deepEqual(
      labelled.map((entry) => [
        entry.appointment_id,
        entry.lab?.stage,
        entry.lab?.overdue,
        entry.lab?.due_on,
        entry.lab?.items_text,
        entry.lab?.is_try_in,
      ]),
      [[visit.appointment_id, 'sent', false, lab.due_on, '#12 #13 #14', false]],
    );
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await findPatientByKeys(page, ASSISTANT_PATIENT);
    await page.press('n');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveText(`Lab sent · due ${dueText}`);
  } finally {
    const case_ = (await summaryOf(chart)).lab_cases[0];
    if (case_ !== undefined && case_.stage !== 'received') {
      await untracked(`/api/charts/${chart}/commands`, {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'receive_lab_case', lab_case_id: case_.id }],
      });
    }
  }
});

test('W15-03: chairside staff advance a sent case to At lab and Shipped by keys, the day book shows each stage, and receiving keeps both dates', async () => {
  await signInClinician(page);
  const dentalArts = await demoLab();
  const visit = await ensureSeatVisitOnOrAfter(dentalArts.due_on);
  const tooth = await toothReadyToSend();
  const item = await itemOn(tooth);
  await sendBySideDoor(tooth, dentalArts.due_on, visit.appointment_id);
  try {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    const today = await chartToday();
    const dueText = printedDay(dentalArts.due_on, today);
    const name = nameOf(item);
    await expect(footer()).toContainText(`Lab · ${name} · ${LAB} · due ${dueText} · Sent`);

    await pressSequence(page, ['Control+k', 'r', 'k', 'a']);
    await confirmWithY(page, 'At lab', `Mark ${name} at lab with ${LAB} for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Marked ${name} at lab with ${LAB} for ${PATIENT}`);
    await expect(footer()).toContainText(`Lab · ${name} · ${LAB} · due ${dueText} · At lab`);
    const atLab = await caseOn(tooth);
    assert.equal(atLab?.stage, 'at_lab');
    assert.equal(atLab?.at_lab_on, today);
    assert.deepEqual(atLab?.allowed_actions, ['ship', 'receive', 'invoice', 'link_visit']);

    const repeatCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'k', 'a']);
    await expect(page.getByTestId('chart-status')).toHaveText('No lab case can be marked at lab.');
    const repeatPosts = (await page.fetchLog())
      .slice(repeatCursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
    assert.deepEqual(repeatPosts, []);

    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveText(`Lab at lab · due ${dueText}`);

    await findPatientByKeys(page, PATIENT);
    await page.press('c');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(PATIENT);
    await expect(footer()).toContainText(`Lab · ${name} · ${LAB} · due ${dueText} · At lab`);

    await pressSequence(page, ['Control+k', 'r', 'k', 'h']);
    await confirmWithY(page, 'Shipped', `Mark ${name} shipped by ${LAB} for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Marked ${name} shipped by ${LAB} for ${PATIENT}`);
    await expect(footer()).toContainText(`Lab · ${name} · ${LAB} · due ${dueText} · Shipped`);
    const shipped = await caseOn(tooth);
    assert.equal(shipped?.stage, 'shipped');
    assert.equal(shipped?.at_lab_on, today);
    assert.equal(shipped?.shipped_on, today);
    assert.deepEqual(shipped?.allowed_actions, ['receive', 'invoice', 'link_visit']);

    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveText(`Lab shipped · due ${dueText}`);

    await findPatientByKeys(page, PATIENT);
    await page.press('c');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(PATIENT);
    await receiveWithKeys(`Mark ${name} from ${LAB} received for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Received ${name} from ${LAB} for ${PATIENT}`);
    const back = await caseOn(tooth);
    assert.equal(back?.stage, 'received');
    assert.equal(back?.at_lab_on, today);
    assert.equal(back?.shipped_on, today);
    assert.equal(back?.received_on, today);
    await expect(footer()).toContainText(`Lab back ${monthAndDay(today)} · ${name}`);

    await findPatientByKeys(page, PATIENT);
    await page.press('n');
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', visit.date);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute('data-appointment-id', visit.appointment_id);
    await expect(page.getByTestId('panel-lab')).toHaveText('Lab received');
  } finally {
    await receiveBySideDoor(tooth);
    await pageJson(page, `/api/appointments/${visit.appointment_id}/cancel`, { method: 'POST' });
  }
});

function labMoneyText(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const amount = (Math.abs(cents) / 100).toLocaleString('en-US', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
  return `${sign}$${amount}`;
}

test('W15-05: the assistant records a lab invoice by keys, the plan card shows cost and margin, and nothing posts to the ledger', async () => {
  await signInClinician(page);
  const chart = await chartIdNamed(page, INVOICE_PATIENT);
  const patientId = await patientIdNamed(INVOICE_PATIENT);
  await planUnits(chart, BRIDGE_TEETH);
  const planned = await summaryOf(chart);
  const units = BRIDGE_TEETH.map((tooth) => planned.plan?.items.find((candidate) => candidate.target === tooth));
  assert.ok(units.every((unit) => unit !== undefined));
  const bridge = units as SummaryPlanItemPayload[];
  const expectedFee = bridge.reduce((sum, unit) => {
    assert.notEqual(unit.fee_cents, null);
    return sum + (unit.fee_cents ?? 0);
  }, 0);
  const [dentist] = await activeDentists();
  assert.ok(dentist);
  const lab = await demoLab();
  const today = await officeToday();
  const sent = await untracked(`/api/charts/${chart}/commands`, {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'send_lab_case',
        plan_item_ids: bridge.map((unit) => unit.plan_item_id),
        lab_id: lab.id,
        provider_id: dentist.id,
        material: MATERIAL,
        impression_on: today,
        impression_method: 'scan',
        due_on: lab.due_on,
      },
    ],
  });
  assert.equal(sent.ok, true, await sent.text());

  const ledgerBeforeResponse = await untracked(`/api/patients/${encodeURIComponent(patientId)}/ledger`);
  assert.equal(ledgerBeforeResponse.ok, true);
  const ledgerBefore = (await ledgerBeforeResponse.json()) as LedgerPayload;

  await openDayBook(page, DEMO_USERS.dentalAssistant);
  await page.open(`/#chart=${encodeURIComponent(chart)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.startKeyboardOnly();

  const dueText = printedDay(lab.due_on, today);
  const all = bridge.map(nameOf).join(', ');
  const expectedMargin = expectedFee - INVOICE_CENTS;
  const expectedMarginText = labMoneyText(expectedMargin);

  await expect(footer()).toContainText(`Lab · ${all} · ${LAB} · due ${dueText} · Sent`);
  await expect(footer()).not.toContainText('margin');

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'k', 'i']);
  await answer(page, 'Lab amount', INVOICE_AMOUNT);
  await answer(page, 'Invoice number', INVOICE_NUMBER);
  await confirmWithY(
    page,
    'Lab invoice',
    `Record ${LAB} invoice ${INVOICE_NUMBER} for $780.00 on ${all} for ${INVOICE_PATIENT}?`,
  );

  const posted = requestJson<{ commands: Array<Record<string, unknown>> }>(await waitForFetch(page, cursor, '/commands', 'POST'));
  const stored = (await summaryOf(chart)).lab_cases;
  assert.equal(stored.length, 1);
  assert.deepEqual(posted.commands, [
    {
      command: 'record_lab_invoice',
      lab_case_id: stored[0]?.id,
      amount_cents: INVOICE_CENTS,
      invoice_number: INVOICE_NUMBER,
    },
  ]);
  await expect(page.getByTestId('chart-toast')).toContainText(
    `Recorded ${LAB} invoice ${INVOICE_NUMBER} for $780.00 on ${all} for ${INVOICE_PATIENT}`,
  );
  assert.deepEqual(
    [stored[0]?.cost_cents, stored[0]?.invoice_number, stored[0]?.invoiced_on, stored[0]?.fee_cents, stored[0]?.margin_cents],
    [INVOICE_CENTS, INVOICE_NUMBER, today, expectedFee, expectedMargin],
  );
  await expect(footer()).toContainText(
    `Lab · ${all} · ${LAB} · due ${dueText} · Sent · Lab $780.00 · margin ${expectedMarginText}`,
  );

  await page.signInAs(DEMO_USERS.clinician);
  const ledgerAfterResponse = await untracked(`/api/patients/${encodeURIComponent(patientId)}/ledger`);
  assert.equal(ledgerAfterResponse.ok, true);
  const ledgerAfter = (await ledgerAfterResponse.json()) as LedgerPayload;
  assert.deepEqual(ledgerAfter.rows, ledgerBefore.rows);
});
