import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { delay, openChartAsClinician, openDayBook, signIn, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, untilRequestsSettle } from './keyboard.ts';
import { NO_PROCEDURES, ledgerKit } from './ledger.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const CHARGEABLE = [{ tooth: '30', surfaces: null }];

const page = new Browser('prakari-fast-input', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { patientWithCompleted, makeCurrent, openLedger, postsTo, requested } = ledgerKit(page);

const DAY_SHEET = '/api/day-sheet';
const BAR = '[data-testid="command-bar"]';
const WORKING_BAR = `${BAR}[data-working="true"]`;
const INDICATOR_FADE_MS = 400;
const DAY_SHEET_FAILURE = 'The day sheet is unavailable right now.';

async function holdDaySheet(failWith?: { status: number; body: unknown }): Promise<void> {
  await page.setFetchRules([
    { method: 'GET', urlIncludes: DAY_SHEET, holdFirst: true, holdUntilReleased: true, ...(failWith === undefined ? {} : { respond: failWith }) },
  ]);
}

async function startCloseHeld(): Promise<number> {
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await requested(cursor, DAY_SHEET);
  await expect(page.locator(WORKING_BAR)).toHaveCount(1);
  return cursor;
}

async function number(script: string): Promise<number> {
  const result = await page.evalScript(script);
  assert.equal(typeof result.result, 'number');
  return result.result as number;
}

async function barOffset(): Promise<{ height: number; offset: string }> {
  const height = await number(`document.querySelector('${BAR}').offsetHeight`);
  const offset = await page.evalScript(`document.querySelector('${BAR}').parentElement.style.getPropertyValue('--command-bar-offset')`);
  return { height, offset: String(offset.result) };
}

async function closePosts(cursor: number): Promise<number> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/api/close-period')).length;
}

test('while the day sheet read is held the bar shows working, a schedule hotkey is swallowed, and the close step shows after release', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await holdDaySheet();
  try {
    await startCloseHeld();
    await page.press('/');
    await delay(200);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText('Office day');
    await expect(page.getByTestId('command-menu')).toContainText('Close the books');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('Escape while the day sheet read is held ends the working state, shows no step after release, sends no close, and hotkeys work again', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await holdDaySheet();
  const cursor = await page.fetchCursor();
  try {
    await startCloseHeld();
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await delay(300);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal(await closePosts(cursor), 0);
    await page.press('/');
    await expect(page.getByTestId('command-menu')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('Escape while the ledger read is held leaves the ledger card open and the next Escape closes it', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ method: 'GET', urlIncludes: ledgerPath, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await requested(cursor, ledgerPath);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('the indicator does not change the bar height or the command bar offset', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const before = await barOffset();
  const echoBefore = await page.getByTestId('menu-echo').boundingBox();
  await expect(page.getByTestId('menu-working')).toHaveCount(0);
  await holdDaySheet();
  try {
    await startCloseHeld();
    await expect(page.getByTestId('menu-working')).toHaveText('Loading…');
    await delay(INDICATOR_FADE_MS);
    assert.equal(await number(`Number(getComputedStyle(document.querySelector('[data-testid="menu-working"]')).opacity)`), 1);
    assert.deepEqual(await barOffset(), before);
    assert.deepEqual(await page.getByTestId('menu-echo').boundingBox(), echoBefore);
  } finally {
    await page.releaseHold();
  }
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Escape');
});

test('Control and Alt keys pass the working state untouched while a plain key is prevented', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await page.evalScript(
    `(() => {
      globalThis.__keySeen = [];
      window.addEventListener('keydown', (event) => globalThis.__keySeen.push('window ' + event.key + ' prevented ' + event.defaultPrevented), true);
      document.addEventListener('keydown', (event) => globalThis.__keySeen.push('document ' + event.key));
      return true;
    })()`,
  );
  await holdDaySheet();
  try {
    await startCloseHeld();
    await page.press('Control+x');
    await page.press('Alt+x');
    await page.press('x');
    const seen = await page.evalScript(`globalThis.__keySeen.filter((entry) => entry.includes(' x'))`);
    assert.deepEqual(seen.result, [
      'window x prevented false',
      'document x',
      'window x prevented false',
      'document x',
      'window x prevented true',
    ]);
  } finally {
    await page.releaseHold();
  }
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Escape');
});

test('a read that fails while working closes the overlay, reports the failure, and keys work again', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await holdDaySheet(internalError(DAY_SHEET_FAILURE));
  try {
    await startCloseHeld();
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(DAY_SHEET_FAILURE);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.setFetchRules([]);
    await page.press('/');
    await expect(page.getByTestId('command-menu')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('Escape while the ledger read behind a charge is held posts no charge and leaves the ledger card open', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const patient = await patientWithCompleted(CHARGEABLE);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ method: 'GET', urlIncludes: ledgerPath, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, ledgerPath);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    assert.equal((await postsTo(cursor, /\/charges$/)).length, 0);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

const OFFICES = '/api/offices';
const NOTHING_TO_CLAIM = 'Nothing to claim.';

async function holdRead(path: string): Promise<void> {
  await page.setFetchRules([{ method: 'GET', urlIncludes: path, holdFirst: true, holdUntilReleased: true }]);
}

async function startDepositHeld(path: string): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await holdRead(path);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd', 'd']);
  await requested(cursor, path);
  await expect(page.locator(WORKING_BAR)).toHaveCount(1);
}

for (const [name, path] of [
  ['offices', OFFICES],
  ['day sheet', DAY_SHEET],
] as const) {
  test(`while the ${name} read behind Deposit is held the bar shows working, and the collected step shows after release`, async () => {
    try {
      await startDepositHeld(path);
      await page.releaseHold();
      await expect(page.getByTestId('menu-title')).toContainText('Undeposited');
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    } finally {
      await page.releaseHold();
    }
    await page.press('Escape');
  });
}

test('while the claims read behind New claim is held the bar shows working, and the refusal for a patient with nothing to claim shows after release', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await holdRead(claimsPath);
  const cursor = await page.fetchCursor();
  try {
    await page.press('n');
    await requested(cursor, claimsPath);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(NOTHING_TO_CLAIM);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

const INSURANCE_PLANS = '/api/insurance-plans';

test('while the insurance plan list read behind Insurance is held the bar shows working, and the plan step shows after release', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await holdRead(INSURANCE_PLANS);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'i']);
    await requested(cursor, INSURANCE_PLANS);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Insurance plan');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

const SUMMARY = '/summary';
const MARISOL = 'Marisol Vega';

async function startAcceptHeld(): Promise<void> {
  await signInClinician(page);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await page.setFetchRules([{ method: 'GET', urlIncludes: SUMMARY, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await requested(cursor, SUMMARY);
  await expect(page.locator(WORKING_BAR)).toHaveCount(1);
}

function commandPosts(log: Awaited<ReturnType<typeof page.fetchLog>>): number {
  return log.filter((entry) => entry.method === 'POST' && entry.url.includes('/commands')).length;
}

test('keys typed while the plan summary read behind Accept is held pick the first item after release and stop at the confirm sentence, so p reaches neither the quick line nor the perio view', async () => {
  try {
    await startAcceptHeld();
    await page.press('1');
    await page.press('p');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Accept');
    await expect(page.getByTestId('quick-line')).toHaveValue('');
    await expect(page.locator('[data-surface="chart"]')).toHaveCount(1);
    await expect(page.getByTestId('perio-grid')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('a y typed after the digit while the plan summary read behind Accept is held does not answer the confirm sentence, sends no commands request, and a later y accepts', async () => {
  const start = await page.fetchCursor();
  try {
    await startAcceptHeld();
    await page.press('1');
    await page.press('y');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Accept');
    await expect(page.getByTestId('command-menu')).toContainText('Accept #20 DEMO-RET Bridge retainer');
    assert.equal(commandPosts((await page.fetchLog()).slice(start)), 0);
    await page.press('y');
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted #20 DEMO-RET Bridge retainer for ${MARISOL}`);
    assert.equal(commandPosts((await page.fetchLog()).slice(start)), 1);
  } finally {
    await page.releaseHold();
  }
});

test('two Enters typed while the day sheet read behind Close the books is held stop at the overview step, send no close request, and show the balances', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await holdDaySheet();
  const cursor = await page.fetchCursor();
  try {
    await startCloseHeld();
    await page.press('Enter');
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText('Office day');
    await expect(page.getByTestId('menu-title')).toContainText('Undeposited');
    await expect(page.getByTestId('command-menu')).toContainText('Close the books');
    assert.equal(await closePosts(cursor), 0);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
  assert.equal(await closePosts(cursor), 0);
});

test('Escape while the plan summary read behind Accept is held stays on the chart and ends the working state', async () => {
  try {
    await startAcceptHeld();
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await page.releaseHold();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

const PEOPLE = '/api/people?';
const SURNAME = 'Ashdown';
const PATIENT_MENU_TITLE = 'Wren Ashdown';
const FIND_ROW = /Wren Ashdown/;
const FIND_TITLE = 'Find patient';
const NO_PATIENT = '';

type Person = { patient_id: string; display_name: string };

async function peopleFor(query: string): Promise<Person[]> {
  const response = await page.request(`/api/people?q=${query}`, { headers: { cookie: `session=${await page.sessionCookie()}` } });
  assert.equal(response.ok, true);
  return (await response.json()) as Person[];
}

async function wrenAshdown(): Promise<Person[]> {
  const people = await peopleFor(SURNAME);
  assert.equal(people.length, 1);
  assert.equal(people[0]?.display_name.startsWith(PATIENT_MENU_TITLE), true);
  return people;
}

async function openFindHeld(heldQuery: string, respond?: { status: number; body: unknown }): Promise<number> {
  await page.startKeyboardOnly();
  await page.setFetchRules([
    { method: 'GET', urlIncludes: `${PEOPLE}q=${heldQuery}`, holdFirst: true, holdUntilReleased: true, ...(respond === undefined ? {} : { respond }) },
  ]);
  const cursor = await page.fetchCursor();
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
  return cursor;
}

async function noPosts(cursor: number): Promise<void> {
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST').map((entry) => entry.url),
    [],
  );
}

const currentPatientId = () => page.getByTestId('current-patient');
const matchRow = () => page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: FIND_ROW });

test('an Enter typed while the people search is held with no match showing opens the first match as the current patient with the Patient menu after release', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const cursor = await openFindHeld(SURNAME);
  try {
    await page.pressText(SURNAME);
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=${SURNAME}`);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await page.releaseHold();
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText(PATIENT_MENU_TITLE);
    await expect(page.getByTestId('command-menu')).toContainText('Book appointment');
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('an Enter typed with older matches still showing opens the highlighted match at once, and the matches arriving later open nobody else', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const first = (await peopleFor('Ash'))[0];
  assert.notEqual(first?.patient_id, wren?.patient_id);
  const cursor = await openFindHeld('Ash');
  try {
    await page.pressText('As');
    await expect(matchRow()).toBeVisible();
    await page.press('h');
    await requested(cursor, `${PEOPLE}q=Ash`);
    await page.press('ArrowDown');
    await expect(page.locator('.hi')).toContainText(PATIENT_MENU_TITLE);
    await page.press('Enter');
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText(PATIENT_MENU_TITLE);
    await page.releaseHold();
    await untilRequestsSettle(page);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText(PATIENT_MENU_TITLE);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('an Enter typed after older matches were filtered down to none is held and opens the first match that arrives', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const arriving = [{ ...wren, display_name: 'Ashbz Arriving' }];
  const cursor = await openFindHeld('Ashbz', { status: 200, body: arriving });
  try {
    await page.pressText('Ashb');
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: /Ashby-Lund/ })).toBeVisible();
    await page.press('z');
    await requested(cursor, `${PEOPLE}q=Ashbz`);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: /Ashby-Lund/ })).toHaveCount(0);
    await page.press('Enter');
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await page.releaseHold();
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText('Ashbz Arriving');
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('a key that leaves the query unchanged after the held Enter drops it, so nothing opens until a fresh Enter', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const cursor = await openFindHeld(SURNAME);
  try {
    await page.pressText(SURNAME);
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=${SURNAME}`);
    await page.press('ArrowDown');
    await page.releaseHold();
    await expect(matchRow()).toBeVisible();
    await expect(page.getByTestId('menu-filter')).toHaveValue(SURNAME);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await page.press('Enter');
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText(PATIENT_MENU_TITLE);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('a character typed after the held Enter changes the query and drops it, so nothing opens until a fresh Enter', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const cursor = await openFindHeld('Ashdow');
  try {
    await page.pressText('Ashdow');
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=Ashdow`);
    await page.press('n');
    await page.releaseHold();
    await expect(matchRow()).toBeVisible();
    await expect(page.getByTestId('menu-filter')).toHaveValue(SURNAME);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await page.press('Enter');
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await expect(page.getByTestId('menu-title')).toHaveText(PATIENT_MENU_TITLE);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('Escape that clears the query after the held Enter, then the same name typed again, opens nothing until a fresh Enter', async () => {
  await signIn(page);
  const [wren] = await wrenAshdown();
  const cursor = await openFindHeld(SURNAME);
  try {
    await page.pressText(SURNAME);
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=${SURNAME}`);
    await page.press('Escape');
    await expect(page.getByTestId('menu-filter')).toHaveValue('');
    await page.pressText(SURNAME);
    await page.releaseHold();
    await expect(matchRow()).toBeVisible();
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await page.press('Enter');
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', wren?.patient_id ?? '');
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

it('a menu change made with the mouse after the held Enter drops it, so the matches that arrive open nobody', () => guard(page, 'mouse pick after a held Enter', async () => {
  await signIn(page);
  await page.setFetchRules([{ method: 'GET', urlIncludes: `${PEOPLE}q=${SURNAME}`, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
  try {
    await page.pressText(SURNAME);
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=${SURNAME}`);
    await page.press('Control+Space');
    await page.getByTestId('menu-row-find').click();
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await page.releaseHold();
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
}));

test('an Enter typed while the people search is held and then fails opens nothing and the failure row shows', async () => {
  await signIn(page);
  const cursor = await openFindHeld(SURNAME, internalError('The search is unavailable.'));
  try {
    await page.pressText(SURNAME);
    await page.press('Enter');
    await requested(cursor, `${PEOPLE}q=${SURNAME}`);
    await page.releaseHold();
    await expect(page.getByTestId('command-menu')).toContainText(`Could not load ${SURNAME}.`);
    await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('an Enter typed after Backspace while the failure row of the earlier search is still shown is not held and closes the menu without opening anyone', async () => {
  await signIn(page);
  const cursor = await openFindHeld('Ashd', internalError('The search is unavailable.'));
  try {
    await page.pressText('Ashd');
    await requested(cursor, `${PEOPLE}q=Ashd`);
    await page.releaseHold();
    await expect(page.getByTestId('command-menu')).toContainText('Could not load Ashd.');
    await page.press('Backspace');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    await expect(currentPatientId()).toHaveAttribute('data-patient-id', NO_PATIENT);
    await noPosts(cursor);
  } finally {
    await page.releaseHold();
  }
});

const DAY_BOOK = '/api/day-book';
const SELECTED_CARD = '[data-testid="appointment-card"][aria-pressed="true"]';
const CONFIRM_FAILURE = 'Could not confirm the visit.';
const DAY_BOOK_FAILURE = 'The day book could not be loaded.';

async function orderedVisits(): Promise<AppointmentPayload[]> {
  return (await liveBook(page)).appointments
    .filter((visit) => visit.status !== 'cancelled')
    .sort((left, right) => left.starts_local.localeCompare(right.starts_local) || left.appointment_id.localeCompare(right.appointment_id));
}

async function selectedAppointmentId(): Promise<string | null> {
  const read = await page.evalScript(`document.querySelector('${SELECTED_CARD}')?.dataset.appointmentId ?? null`);
  return read.result as string | null;
}

async function untilHeld(cursor: number, method: string, fragment: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.method === method && entry.url.includes(fragment) && !entry.done)) return;
    await delay(50);
  }
  throw new Error(`${method} ${fragment} was not held`);
}

async function openFrontDeskDayBook(): Promise<AppointmentPayload[]> {
  await openDayBook(page, DEMO_USERS.frontDesk);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.startKeyboardOnly();
  return orderedVisits();
}

test('a key typed while the day book re-reads after a cancel is held and acts on the re-read book', async () => {
  const visits = await openFrontDeskDayBook();
  const secondIndex = visits.findIndex((visit, index) => index >= 1 && index + 1 < visits.length && visit.allowed_actions.includes('cancel'));
  assert.ok(secondIndex >= 1, 'expected a cancellable visit with visits before and after it');
  const first = visits[0];
  const second = visits[secondIndex];
  const third = visits[secondIndex + 1];
  assert.notEqual(first.appointment_id, second.appointment_id);
  assert.notEqual(first.appointment_id, third.appointment_id);
  await selectVisitWithKeys(page, second);
  await page.setFetchRules([{ method: 'GET', urlIncludes: DAY_BOOK, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'a', 'x']);
    await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${second.patient_name} at`);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.press('Enter');
    await untilHeld(cursor, 'GET', DAY_BOOK);
    await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
    await page.press('n');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    assert.equal(await selectedAppointmentId(), second.appointment_id);
    await expect(page.getByTestId('panel-name')).toHaveText(second.patient_name);
    await page.releaseHold();
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.locator(`[data-appointment-id="${second.appointment_id}"]`)).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.press('j');
    await expect(page.getByTestId('panel-name')).toHaveText(first.patient_name);
    assert.equal(await selectedAppointmentId(), first.appointment_id);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a second visit action typed while the first is being sent is held and runs on the re-read visit', async () => {
  const visits = await openFrontDeskDayBook();
  const visit = visits.find((entry) => entry.allowed_actions.includes('confirm') && entry.allowed_actions.includes('arrive'));
  assert.ok(visit, 'expected a visit allowing both confirm and arrive');
  await selectVisitWithKeys(page, visit);
  const confirmPath = `/api/appointments/${visit.appointment_id}/confirm`;
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([{ method: 'POST', urlIncludes: confirmPath, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'a', 'c']);
    await untilHeld(cursor, 'POST', confirmPath);
    await pressSequence(page, ['Control+Space', 'a', 'r']);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal(
      (await page.fetchLog()).slice(cursor).some((entry) => entry.method === 'POST' && entry.url.includes(arrivePath)),
      false,
    );
    await page.releaseHold();
    await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await untilRequestsSettle(page);
    const log = (await page.fetchLog()).slice(cursor);
    const visitPosts = log
      .filter((entry) => entry.method === 'POST' && entry.url.includes(`/api/appointments/${visit.appointment_id}/`))
      .map((entry) => entry.url.split('/').pop());
    assert.deepEqual(visitPosts, ['confirm', 'arrive']);
    const confirmIndex = log.findIndex((entry) => entry.method === 'POST' && entry.url.includes(confirmPath));
    const rereadIndex = log.findIndex((entry, index) => index > confirmIndex && entry.method === 'GET' && entry.url.includes(DAY_BOOK) && entry.done);
    const arriveIndex = log.findIndex((entry) => entry.method === 'POST' && entry.url.includes(arrivePath));
    assert.ok(confirmIndex >= 0 && rereadIndex > confirmIndex && arriveIndex > rereadIndex, `expected confirm (${confirmIndex}) < reread (${rereadIndex}) < arrive (${arriveIndex})`);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a key typed while the day book re-reads after an undo is held', async () => {
  const visits = await openFrontDeskDayBook();
  const targetIndex = visits.findIndex((visit, index) => index + 1 < visits.length && visit.allowed_actions.includes('confirm'));
  assert.ok(targetIndex >= 0, 'expected a confirmable visit with another visit after it');
  const target = visits[targetIndex];
  const next = visits[targetIndex + 1];
  await selectVisitWithKeys(page, target);
  await pressSequence(page, ['Control+Space', 'a', 'c']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: ${target.patient_name}`);
  await untilRequestsSettle(page);
  await page.setFetchRules([{ method: 'GET', urlIncludes: DAY_BOOK, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'u']);
    await untilHeld(cursor, 'GET', DAY_BOOK);
    await page.press('j');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    assert.equal(await selectedAppointmentId(), target.appointment_id);
    await expect(page.getByTestId('panel-name')).toHaveText(target.patient_name);
    await page.releaseHold();
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('panel-name')).toHaveText(next.patient_name);
    assert.equal(await selectedAppointmentId(), next.appointment_id);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a failed visit action post releases the hold, replays held keys, and lets a later key act at once', async () => {
  const visits = await openFrontDeskDayBook();
  const targetIndex = visits.findIndex((visit, index) => index + 2 < visits.length && visit.allowed_actions.includes('confirm'));
  assert.ok(targetIndex >= 0, 'expected a confirmable visit with two visits after it');
  const target = visits[targetIndex];
  const next = visits[targetIndex + 1];
  const afterNext = visits[targetIndex + 2];
  await selectVisitWithKeys(page, target);
  const confirmPath = `/api/appointments/${target.appointment_id}/confirm`;
  await page.setFetchRules([
    {
      method: 'POST',
      urlIncludes: confirmPath,
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(CONFIRM_FAILURE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'a', 'c']);
    await untilHeld(cursor, 'POST', confirmPath);
    await page.press('j');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    assert.equal(await selectedAppointmentId(), target.appointment_id);
    await page.releaseHold();
    await expect(page.getByTestId('appointment-toast')).toHaveText(CONFIRM_FAILURE);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('panel-name')).toHaveText(next.patient_name);
    assert.equal(await selectedAppointmentId(), next.appointment_id);
    await page.setFetchRules([]);
    await page.press('j');
    await expect(page.getByTestId('panel-name')).toHaveText(afterNext.patient_name);
    assert.equal(await selectedAppointmentId(), afterNext.appointment_id);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a failed day book re-read after a visit action releases the hold, replays held keys, and lets a later key act at once', async () => {
  const visits = await openFrontDeskDayBook();
  const targetIndex = visits.findIndex((visit, index) => index + 2 < visits.length && visit.allowed_actions.includes('confirm'));
  assert.ok(targetIndex >= 0, 'expected a confirmable visit with two visits after it');
  const target = visits[targetIndex];
  const next = visits[targetIndex + 1];
  const afterNext = visits[targetIndex + 2];
  await selectVisitWithKeys(page, target);
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: DAY_BOOK,
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(DAY_BOOK_FAILURE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'a', 'c']);
    await untilHeld(cursor, 'GET', DAY_BOOK);
    await page.press('j');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    assert.equal(await selectedAppointmentId(), target.appointment_id);
    await page.releaseHold();
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('panel-name')).toHaveText(next.patient_name);
    assert.equal(await selectedAppointmentId(), next.appointment_id);
    await page.setFetchRules([]);
    await page.press('j');
    await expect(page.getByTestId('panel-name')).toHaveText(afterNext.patient_name);
    assert.equal(await selectedAppointmentId(), afterNext.appointment_id);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});
