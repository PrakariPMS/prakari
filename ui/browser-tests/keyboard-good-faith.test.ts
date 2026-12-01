import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { GoodFaithReadPayload, PeopleMatchPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { COUNT_PRINTS } from './print.ts';

const page = new Browser('prakari-keyboard-good-faith', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Dara Pellegrin';
const PATIENT_QUERY = 'Pellegrin';
const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const ROOT_CANAL = 'DEMO-RCT';
const TOTAL = '$1800.00';
const TOTAL_CENTS = 180_000;
const DISPUTE_THRESHOLD =
  'If this happens, and your bill is $400 or more for any provider or facility than your Good Faith Estimate for that provider or facility, federal law allows you to dispute the bill.';
const DISPUTE_WINDOW = 'you must start the dispute process within 120 calendar days (about 4 months) of the date on the original bill.';
const DISPUTE_FEE = 'There is a $25 fee to use the dispute process.';
const DISPUTE_CONTACT = 'To learn more and get a form to start the process, go to www.cms.gov/nosurprises/consumers or call 1-800-985-3059.';
const KEEP_A_COPY = 'Keep a copy of this Good Faith Estimate in a safe place or take pictures of it. You may need it if you are billed a higher amount.';
const SEPARATE_ESTIMATES =
  'DISCLAIMER: For health care items/services listed below, separate good faith estimates will be issued upon scheduling or upon request. Specific information such as the names and identifiers for the providers or facilities that may furnish the services, diagnosis codes (if required for the calculation of the GFE), service codes, and expected charges will be provided in separate good faith estimates once these items or services are scheduled (or upon request).';

function dayLabel(date: string, weekday: boolean): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC',
    ...(weekday ? { weekday: 'short' } : {}),
    month: 'short',
    day: 'numeric',
  }).format(new Date(Date.UTC(year, month - 1, day)));
}

async function estimateRead(appointmentId: string): Promise<GoodFaithReadPayload> {
  const response = await pageJson(page, `/api/appointments/${appointmentId}/good-faith-estimate`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as GoodFaithReadPayload;
}

async function printed(): Promise<number> {
  return Number((await page.evalScript('globalThis.__printed')).result);
}

test('a g n gives and prints the estimate with codes, the total, the due date and the CMS dispute disclaimer, and the card then shows it given today', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const book = await liveBook(page);
  const people = await pageJson(page, `/api/people?q=${PATIENT_QUERY}`);
  const person = (people.body as PeopleMatchPayload[]).find((entry) => entry.display_name === PATIENT);
  assert.ok(person?.next_visit, 'the demo patient has a visit booked');
  const appointmentId = person.next_visit.appointment_id;
  const before = await estimateRead(appointmentId);
  assert.equal(before.latest, null);
  assert.deepEqual(before.allowed_actions, ['give']);
  assert.equal(before.coverage_in_force, false);
  assert.ok(before.due_on, 'the server sends a due date for a visit 3 to 9 business days out');
  await page.evalScript(COUNT_PRINTS);
  await page.startKeyboardOnly();

  await page.press('/');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), PATIENT);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(PATIENT) })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.next')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('panel-name')).toHaveText(PATIENT);
  await pressSequence(page, ['Control+Space', 'a', 'g']);
  await expect(page.getByTestId('gfe-card')).toBeVisible();
  await expect(page.getByTestId('gfe-patient')).toHaveText(PATIENT);
  await expect(page.getByTestId('gfe-status')).toHaveText(`None given · Due by ${dayLabel(before.due_on, true)}`);
  await expect(page.getByTestId('gfe-empty')).toHaveText('No estimate has been given for this visit.');
  await expect(page.getByTestId('gfe-coverage')).toHaveCount(0);

  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toHaveText('No estimate has been given for this visit.');
  assert.equal(await printed(), 0);

  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Give good faith estimate');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
    `Give ${PATIENT} a good faith estimate for ${dayLabel(before.service_on, false)}: 2 items, ${TOTAL}? It prints now.`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('gfe-copy')).toBeVisible();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Gave a good faith estimate of ${TOTAL} to ${PATIENT}.`);
  assert.equal(await printed(), 1);

  const after = await estimateRead(appointmentId);
  assert.ok(after.latest, 'the copy is kept');
  assert.equal(after.latest.total_cents, TOTAL_CENTS);
  assert.equal(after.latest.due_on, before.due_on);
  assert.equal(after.latest.provided_on, book.date);
  assert.equal(after.changed, false);
  await expect(page.getByTestId('gfe-status')).toHaveText(`Given ${dayLabel(book.date, false)}`);
  await expect(page.getByTestId('gfe-copy-patient')).toHaveText(PATIENT);
  await expect(page.getByTestId('gfe-copy-practice')).toHaveText(after.latest.practice_name);
  await expect(page.getByTestId('gfe-copy-npi')).toHaveText(after.latest.billing_npi);
  await expect(page.getByTestId('gfe-copy-tax-id')).toHaveText(after.latest.tax_id);
  await expect(page.getByTestId('gfe-copy-address')).toHaveText(after.latest.office_address);
  await expect(page.getByTestId('gfe-copy-service')).toHaveText('Crown / endo');
  await expect(page.getByTestId('gfe-copy-given')).toHaveText(
    new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' }).format(new Date(`${book.date}T00:00:00Z`)),
  );
  const lines = (
    await page.evalScript(
      `Array.from(document.querySelectorAll('[data-testid="gfe-line"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    )
  ).result;
  assert.deepEqual(lines, [
    ['Crown · #18', 'Not required', CROWN, '1', '$1450.00'],
    ['Core buildup · #18', 'Not required', BUILDUP, '1', '$350.00'],
  ]);
  await expect(page.getByTestId('gfe-total')).toContainText(TOTAL);
  await expect(page.getByTestId('gfe-separate-disclaimer')).toHaveText(SEPARATE_ESTIMATES);
  assert.deepEqual(await page.getByTestId('gfe-separate-line').allTextContents(), [`${ROOT_CANAL} · Root canal · #30`]);
  const disclaimer = await page.getByTestId('gfe-disclaimer').locator('p').allTextContents();
  assert.equal(disclaimer.length, 11);
  for (const sentence of [DISPUTE_THRESHOLD, DISPUTE_WINDOW, DISPUTE_FEE, DISPUTE_CONTACT, KEEP_A_COPY]) {
    assert.ok(
      disclaimer.some((paragraph) => paragraph.includes(sentence)),
      sentence,
    );
  }

  await page.press('p');
  assert.equal(await printed(), 2);
  await page.press('Escape');
  await expect(page.getByTestId('gfe-card')).toHaveCount(0);
});
