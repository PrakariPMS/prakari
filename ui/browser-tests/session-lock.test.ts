import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, it } from 'node:test';

import type { OfficePayload, RegisteredPatientPayload, SessionPayload } from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { pageJson } from './chart.ts';
import { HYGIENIST_LOGIN, OWNER_LOGIN, TEST_LOGIN, TEST_PASSWORD } from './credentials.ts';
import { pressSequence, runKeyboardTest, settledPostsTo, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-session-lock', process.env.PRAKARI_DATABASE_URL ?? '');
const MINUTE_MS = 60_000;
const RANGE_REFUSAL = 'The idle lock must be between 1 and 30 minutes.';
const LOCKED_MESSAGE = 'This session is locked. Enter your password to unlock.';
const DRAFT_TEXT = 'Mild cold sensitivity on upper right';

let sharedChartId: string | null = null;

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

async function signInWithPassword(login: string, password = TEST_PASSWORD): Promise<void> {
  await page.open('/');
  await expect(page.getByLabel('Login')).toBeVisible();
  await page.getByLabel('Login').fill(login);
  await page.getByLabel('Password').fill(password);
  await page.getByLabel('Password').press('Enter');
}

async function waitForDayBook(): Promise<void> {
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 2'), PERMISSIONS_PROBE],
    'two operatory headers and loaded permissions',
  );
}

async function waitForOwnerHome(): Promise<void> {
  await page.waitUntilAll(
    [page.getByTestId('daybook-bar').probe('result.count === 1'), PERMISSIONS_PROBE],
    'owner home bar and loaded permissions',
  );
}

async function ensurePatientChart(): Promise<string> {
  if (sharedChartId !== null) return sharedChartId;
  const signIn = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ login: TEST_LOGIN, password: TEST_PASSWORD }),
  });
  assert.equal(signIn.status, 200);
  const cookie = (signIn.headers.get('set-cookie') ?? '').split(';')[0] ?? '';
  assert.ok(cookie.startsWith('session='));
  const officesRes = await page.request('/api/offices', { headers: { cookie } });
  assert.equal(officesRes.status, 200);
  const offices = (await officesRes.json()) as OfficePayload[];
  const officeId = offices[0]?.id ?? '';
  assert.ok(officeId);
  const registeredRes = await page.request('/api/patients', {
    method: 'POST',
    headers: { 'content-type': 'application/json', cookie },
    body: JSON.stringify({
      idempotency_key: randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: 'Ana',
        last_name: 'Ortiz',
        birth_date: '1988-04-12',
        mobile_phone: '5550192834',
      },
    }),
  });
  const registeredText = await registeredRes.text();
  assert.equal(registeredRes.status, 201, registeredText);
  const registered = JSON.parse(registeredText) as RegisteredPatientPayload;
  sharedChartId = registered.chart_id;
  await page.request('/api/session', { method: 'DELETE', headers: { cookie } });
  return sharedChartId;
}

async function waitForLockPost(cursor: number): Promise<void> {
  const posts = await settledPostsTo(page, cursor, /\/api\/session\/lock$/, 1);
  assert.equal(posts[0]?.status, 204);
}

test('the owner configures idle lock via Control+Space s i and invalid values are refused', async () => {
  await signInWithPassword(OWNER_LOGIN);
  await waitForOwnerHome();
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 's', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Idle lock minutes (1\u201330)');
  await page.pressText('0');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(RANGE_REFUSAL);

  await pressSequence(page, ['Control+Space', 's', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Idle lock minutes (1\u201330)');
  await page.pressText('31');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(RANGE_REFUSAL);

  await pressSequence(page, ['Control+Space', 's', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Idle lock minutes (1\u201330)');
  await page.pressText('5');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Lock idle workstations after 5 minutes?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Idle lock set to 5 minutes.');
  const five = await pageJson(page, '/api/session');
  assert.equal((five.body as SessionPayload).idle_lock_minutes, 5);

  await pressSequence(page, ['Control+Space', 's', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Idle lock minutes (1\u201330)');
  await page.pressText('10');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Lock idle workstations after 10 minutes?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Idle lock set to 10 minutes.');
  const ten = await pageJson(page, '/api/session');
  assert.equal((ten.body as SessionPayload).idle_lock_minutes, 10);
});

test('a front desk workstation stays open at 9:59, locks at 10:00, and rejects direct API reads with session_locked', async () => {
  await signInWithPassword(TEST_LOGIN);
  await waitForDayBook();
  const token = await page.sessionCookie();
  const headers = { cookie: `session=${token}` };
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 's']);
  const idleRow = page.getByTestId('menu-row-setup.idle_lock');
  await expect(idleRow).toHaveClass(/dimmed/);
  await expect(idleRow).toContainText('Needs security administration access');
  await page.press('Escape');
  await page.press('Escape');

  await page.timecop.installBrowser({ freeze: true });
  const initialDay = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(initialDay);
  const nextDay = shiftDate(initialDay, 1);
  await page.press(']');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextDay);
  const dayBefore = nextDay;

  await page.timecop.advanceBrowser(9 * MINUTE_MS + 59_000);
  await expect(page.getByTestId('lock-screen')).toHaveCount(0);
  assert.equal((await page.request('/api/offices', { headers })).status, 200);

  const lockCursor = await page.fetchCursor();
  await page.timecop.advanceBrowser(1_000);
  await expect(page.getByTestId('lock-screen')).toBeVisible();
  await expect(page.getByTestId('lock-user')).toHaveText('Dana Front');
  await waitForLockPost(lockCursor);

  const lockedOffices = await page.request('/api/offices', { headers });
  assert.equal(lockedOffices.status, 401);
  assert.deepEqual(await lockedOffices.json(), { error: 'session_locked', message: LOCKED_MESSAGE });

  const afterLockCursor = await page.fetchCursor();
  await page.press('Escape');
  await page.press(']');
  assert.equal(await page.getByTestId('date-label').attribute('data-date'), dayBefore);
  assert.deepEqual(
    (await page.fetchLog()).slice(afterLockCursor).filter((entry) => entry.url.includes('/api/day-book')),
    [],
  );
});

test('a hygienist note draft survives an idle lock and password unlock, and s warns before discarding on sign-out', async () => {
  const chartId = await ensurePatientChart();
  await signInWithPassword(HYGIENIST_LOGIN);
  await waitForDayBook();
  await page.open(`/#chart=${chartId}`);
  await expect(page.getByTestId('chart-patient')).toContainText('Ana Ortiz');
  const token = await page.sessionCookie();
  const headers = { cookie: `session=${token}` };
  await page.startKeyboardOnly();

  await page.timecop.installBrowser({ freeze: true });
  await pressSequence(page, ['Control+Space', 'r', 'n', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Subjective');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), DRAFT_TEXT);
  await expect(page.getByTestId('menu-filter')).toHaveValue(DRAFT_TEXT);

  const firstLockCursor = await page.fetchCursor();
  await page.timecop.advanceBrowser(10 * MINUTE_MS);
  await expect(page.getByTestId('lock-screen')).toBeVisible();
  await expect(page.getByTestId('lock-user')).toHaveText('Hannah Hyg');
  await waitForLockPost(firstLockCursor);

  await typeIntoFocused(page, page.getByTestId('lock-password'), 'wrong password');
  await page.press('Enter');
  await expect(page.getByTestId('lock-failure')).toHaveText('Password is incorrect.');
  await expect(page.getByTestId('lock-screen')).toBeVisible();

  await typeIntoFocused(page, page.getByTestId('lock-password'), TEST_PASSWORD);
  await page.press('Enter');
  await expect(page.getByTestId('lock-screen')).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText('Subjective');
  await expect(page.getByTestId('menu-filter')).toHaveValue(DRAFT_TEXT);

  const secondLockCursor = await page.fetchCursor();
  await page.timecop.advanceBrowser(10 * MINUTE_MS);
  await expect(page.getByTestId('lock-screen')).toBeVisible();
  await waitForLockPost(secondLockCursor);

  await page.press('Escape');
  await page.press('s');
  await expect(page.getByTestId('lock-discard-confirm')).toBeVisible();
  await expect(page.getByTestId('lock-discard-message')).toHaveText('Discard: a note draft?');

  await page.press('Escape');
  await expect(page.getByTestId('lock-discard-confirm')).toHaveCount(0);
  await expect(page.getByTestId('lock-screen')).toBeVisible();
  const stillLocked = await page.request('/api/offices', { headers });
  assert.equal(stillLocked.status, 401);
  assert.equal(((await stillLocked.json()) as { error: string }).error, 'session_locked');

  await page.press('Escape');
  await page.press('s');
  await expect(page.getByTestId('lock-discard-message')).toHaveText('Discard: a note draft?');
  await page.press('Enter');
  await expect(page.getByLabel('Login')).toBeVisible();
  await expect(page.getByTestId('lock-screen')).toHaveCount(0);

  const afterSignOut = await page.request('/api/offices', { headers });
  assert.equal(afterSignOut.status, 401);
  assert.equal(((await afterSignOut.json()) as { error: string }).error, 'unauthenticated');
});
