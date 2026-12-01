import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AppointmentPayload,
  ChartHeaderPayload,
  DayBookPayload,
  PeopleMatchPayload,
  SessionPayload,
} from '../src/lib/api/types.ts';
import { shiftDate, todayIn } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { chartIdNamed, delay, openMarisolAsClinician, openNamedChart, pageJson, signIn, signInClinician } from './chart.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
} from './keyboard.ts';

const page = new Browser('prakari-current-patient', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const FIND_FIRST = 'Find a patient first';
const PATIENT_ROWS = ['patient.chart', 'patient.book', 'patient.next', 'patient.schedule', 'patient.clear'];
const MARKED_CARDS = '[data-testid="appointment-card"][data-current-patient="true"]';
const UNMARKED_CARDS = '[data-testid="appointment-card"][data-current-patient="false"]';

const chip = () => page.getByTestId('current-patient');
const chipName = () => page.getByTestId('current-patient-name');

async function hashIs(expected: string): Promise<void> {
  await page.run(['wait', '--fn', `window.location.hash === ${JSON.stringify(expected)}`]);
}

async function currentHash(): Promise<string> {
  return String(await page.evaluate(() => window.location.hash));
}

async function visitors(): Promise<AppointmentPayload[]> {
  const seen = new Set<string>();
  const listed: AppointmentPayload[] = [];
  for (const visit of (await liveBook(page)).appointments) {
    if (visit.status === 'cancelled' || seen.has(visit.patient_id)) continue;
    seen.add(visit.patient_id);
    listed.push(visit);
  }
  assert.ok(listed.length >= 2, 'the day book needs two patients with visits');
  return listed;
}

async function closeMenu(): Promise<void> {
  for (let step = 0; step < 6 && (await page.getByTestId('command-menu').count()) > 0; step += 1) {
    await page.press('Escape');
  }
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

async function findAndChoose(name: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

async function findPatient(visit: AppointmentPayload): Promise<void> {
  await page.press('/');
  await findAndChoose(visit.patient_name);
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await expectCurrent(visit);
}

async function expectCurrent(patient: Pick<AppointmentPayload, 'patient_id' | 'patient_name'>): Promise<void> {
  await expect(chip()).toHaveAttribute('data-patient-id', patient.patient_id);
  await expect(chipName()).toHaveText(patient.patient_name);
}

async function expectNoPatient(): Promise<void> {
  await expect(chip()).toHaveAttribute('data-patient-id', '');
  await expect(chipName()).toHaveText('No patient');
}

async function cardLabels(selector: string): Promise<string[]> {
  const data = await page.evalScript(
    `[...document.querySelectorAll(${JSON.stringify(selector)})].map((node) => node.getAttribute('aria-label') || '')`,
  );
  return data.result as string[];
}

async function expectVisitsMarkedFor(patientName: string): Promise<void> {
  await expect(page.getByTestId('date-label')).toBeVisible();
  await page.waitUntilAll(
    [`document.querySelectorAll(${JSON.stringify(MARKED_CARDS)}).length >= 1`],
    `visit cards marked for ${patientName}`,
  );
  const marked = await cardLabels(MARKED_CARDS);
  assert.ok(marked.length >= 1, 'no visit is marked');
  assert.deepEqual(
    marked.filter((label) => !label.startsWith(`${patientName},`)),
    [],
  );
  const unmarked = await cardLabels(UNMARKED_CARDS);
  assert.deepEqual(
    unmarked.filter((label) => label.startsWith(`${patientName},`)),
    [],
  );
}

async function personWithNextVisit(excludeName: string): Promise<PeopleMatchPayload> {
  const book = await liveBook(page);
  const date = shiftDate(todayIn(book.timezone), 1);
  const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(book.office_id)}&date=${date}`);
  assert.equal(response.status, 200);
  for (const visit of (response.body as DayBookPayload).appointments) {
    if (visit.patient_name === excludeName || visit.status === 'cancelled' || visit.status === 'no_show') continue;
    const response = await pageJson(page, `/api/people?q=${encodeURIComponent(visit.patient_name)}`);
    const match = (response.body as PeopleMatchPayload[]).find((person) => person.patient_id === visit.patient_id);
    if (match?.next_visit?.date === date && match.next_visit.office_id === book.office_id) return match;
  }
  throw new Error('no patient with a next visit in the demo day book');
}

test('a found patient stays current through the chart, the schedule and the chart again', async () => {
  await signInClinician(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  await expectCurrent(visit);
  await hashIs(`#chart=${visit.chart_id}&patient=${visit.patient_id}`);
  await pressSequence(page, ['Control+k', 'p', 's']);
  await expectVisitsMarkedFor(visit.patient_name);
  await expectCurrent(visit);
  await hashIs(`#patient=${visit.patient_id}`);
  await pressSequence(page, ['Control+Space', 'g', 'c']);
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  await expectCurrent(visit);
  await hashIs(`#chart=${visit.chart_id}&patient=${visit.patient_id}`);
  const patientReads = (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/patients/'));
  assert.deepEqual(patientReads, []);
});

test('the chip shows the chart number beside the name', async () => {
  await signInClinician(page);
  const [visit] = await visitors();
  assert.ok(visit.chart_number);
  await page.startKeyboardOnly();
  await findPatient(visit);
  await expect(page.getByTestId('current-patient-chart')).toHaveText(visit.chart_number);
});

test('opening a chart makes its patient current', async () => {
  await openMarisolAsClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const header = (await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/header`)).body as ChartHeaderPayload;
  await page.startKeyboardOnly();
  await expect(chip()).toHaveAttribute('data-patient-id', header.patient_id);
  await expect(chipName()).toHaveText(header.patient_name);
  await hashIs(`#chart=${chartId}&patient=${header.patient_id}`);
});

test('a reload on the schedule keeps the current patient', async () => {
  await signInClinician(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  await hashIs(`#patient=${visit.patient_id}`);
  await page.reload();
  await expectCurrent(visit);
  await expect(page.getByTestId('current-patient-chart')).toHaveText(visit.chart_number ?? '');
  await hashIs(`#patient=${visit.patient_id}`);
});

test('a reload on the chart keeps the current patient', async () => {
  await signInClinician(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  await page.reload();
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  await expectCurrent(visit);
  await hashIs(`#chart=${visit.chart_id}&patient=${visit.patient_id}`);
});

test('selecting another visit makes that visit patient current', async () => {
  await signIn(page);
  const [first, second] = await visitors();
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, first);
  await expectCurrent(first);
  await selectVisitWithKeys(page, second);
  await expectCurrent(second);
  await hashIs(`#patient=${second.patient_id}`);
});

test('a found patient stays current when another visit was selected before', async () => {
  await signIn(page);
  const [first, second] = await visitors();
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, first);
  await findPatient(second);
  await pressSequence(page, ['p', 's']);
  await expectCurrent(second);
  await expectVisitsMarkedFor(second.patient_name);
});

test('p x clears the current patient and the schedule marks', async () => {
  await signIn(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  await expectVisitsMarkedFor(visit.patient_name);
  await closeMenu();
  await pressSequence(page, ['Control+Space', 'p', 'x']);
  await expectNoPatient();
  await hashIs('');
  assert.deepEqual(await cardLabels(MARKED_CARDS), []);
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-reason-patient.chart')).toHaveText(FIND_FIRST);
  await closeMenu();
  await page.reload();
  await expectNoPatient();
});

test('a hash change to another patient makes that patient current', async () => {
  await signIn(page);
  const [first, second] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(first);
  await closeMenu();
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await expectCurrent(second);
  await hashIs(`#patient=${second.patient_id}`);
});

async function holdReadOf(patientId: string): Promise<number> {
  await page.setFetchRules([
    { urlIncludes: `/api/patients/${patientId}`, method: 'GET', holdFirst: true, holdUntilReleased: true },
  ]);
  return page.fetchCursor();
}

async function releaseReadOf(patientId: string, cursor: number): Promise<void> {
  await page.releaseHold();
  await waitForFetch(page, cursor, `/api/patients/${patientId}`);
  await delay(400);
}

test('a read for another patient that returns after the hash went back is dropped', async () => {
  await signIn(page);
  const [first, second] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(first);
  await closeMenu();
  const cursor = await holdReadOf(second.patient_id);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${first.patient_id}`)}`);
  await releaseReadOf(second.patient_id, cursor);
  await expectCurrent(first);
  await hashIs(`#patient=${first.patient_id}`);
});

test('a read for another patient that returns after the hash dropped the patient is dropped', async () => {
  await signIn(page);
  const [first, second] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(first);
  await closeMenu();
  const cursor = await holdReadOf(second.patient_id);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await page.evalScript(`window.location.hash = ''`);
  await releaseReadOf(second.patient_id, cursor);
  await expectCurrent(first);
});

test('closing the menu with Escape keeps the current patient', async () => {
  await signIn(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  await closeMenu();
  await expectCurrent(visit);
});

test('signing out clears the current patient for the next sign in', async () => {
  await signIn(page);
  const [visit] = await visitors();
  await page.startKeyboardOnly();
  await findPatient(visit);
  await closeMenu();
  await pressSequence(page, ['Control+Space', 'v', 'h']);
  await expect(page.getByRole('button', { name: 'Privacy view' })).toHaveAttribute('aria-pressed', 'true');
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  await hashIs('');
  await page.press('Enter');
  await expect(page.getByTestId('date-label')).toBeVisible();
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  assert.equal((session.body as SessionPayload).user_id, DEMO_USERS.stockFrontDesk);
  await expectNoPatient();
  await hashIs('');
  await expect(page.getByRole('button', { name: 'Privacy view' })).toHaveAttribute('aria-pressed', 'false');
});

test('the patient rows are disabled with the reason when no patient is current', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await expectNoPatient();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  for (const id of PATIENT_ROWS) {
    await expect(page.getByTestId(`menu-row-${id}`)).toHaveAttribute('disabled', '');
    await expect(page.getByTestId(`menu-reason-${id}`)).toHaveText(FIND_FIRST);
  }
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  await expectNoPatient();
});

test('a patient the user may not read shows only the word Patient', async () => {
  await signIn(page);
  const [visit] = await visitors();
  await page.setFetchRules([
    { urlIncludes: `/api/patients/${visit.patient_id}`, method: 'GET', respond: { status: 403, body: { error: 'forbidden' } } },
  ]);
  await page.open(`/#patient=${visit.patient_id}`);
  await page.startKeyboardOnly();
  await expect(chip()).toHaveAttribute('data-patient-id', visit.patient_id);
  await expect(chipName()).toHaveText('Patient');
  await expect(page.getByTestId('current-patient-chart')).toHaveCount(0);
  await page.setFetchRules([]);
  await page.reload();
  await expectCurrent(visit);
});

test('privacy masks the chip name and stays on when the screen changes', async () => {
  await signInClinician(page);
  const [visit] = await visitors();
  const masked = visit.patient_name.replace(/^(\S)\S*/, '$1.');
  await page.startKeyboardOnly();
  await findPatient(visit);
  await closeMenu();
  await pressSequence(page, ['Control+Space', 'v', 'h']);
  await expect(chipName()).toHaveText(masked);
  await pressSequence(page, ['Control+Space', 'p', 'c']);
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(chipName()).toHaveText(masked);
  await pressSequence(page, ['Control+k', 'p', 's']);
  await expect(page.getByRole('button', { name: 'Privacy view' })).toHaveAttribute('aria-pressed', 'true');
  await expect(chipName()).toHaveText(masked);
});

test('p n jumps to the next visit of the current patient from the schedule', async () => {
  await signIn(page);
  const person = await personWithNextVisit('');
  await page.startKeyboardOnly();
  await page.press('/');
  await findAndChoose(person.display_name);
  await page.press('n');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', person.next_visit?.date ?? '');
  await expect(page.getByTestId('panel-name')).toHaveText(person.display_name);
});

test('p n from the chart returns to the schedule at the next visit', async () => {
  await signInClinician(page);
  const person = await personWithNextVisit('Marisol Vega');
  await openNamedChart(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await page.press('/');
  await findAndChoose(person.display_name);
  await page.press('n');
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', person.next_visit?.date ?? '');
  await expect(page.getByTestId('panel-name')).toHaveText(person.display_name);
});

test('p b from the chart starts booking for the current patient on the schedule', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('/');
  await findAndChoose('Ashdown');
  await page.press('b');
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(chipName()).toHaveText(/Ashdown/);
});
