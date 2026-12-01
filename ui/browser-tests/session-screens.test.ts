import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { signIn } from './chart.ts';
import { demoRole } from './demo-users.ts';
import { liveBook, pressSequence, runKeyboardTest, selectVisitWithKeys, visitCard } from './keyboard.ts';

const page = new Browser('prakari-session-screens', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

async function expectSignIn(): Promise<void> {
  await expect(demoRole(page, 'Front desk')).toBeVisible();
}

test('an expired session returns to sign-in on day navigation and removes patient names and cards', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const visit = book.appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await expect(visitCard(page, visit)).toBeVisible();
  const token = await page.sessionCookie();
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const deleted = await page.request('/api/session', {
    method: 'DELETE',
    headers: { cookie: `session=${token}` },
  });
  assert.equal(deleted.status, 204);
  await page.evalScript('globalThis.__oldPage = true');
  await page.press(']');
  await expectSignIn();
  assert.equal((await page.evalScript('globalThis.__oldPage === true')).result, false);
  const requests = (await page.fetchLog()).filter(
    (entry) => entry.method === 'GET' && entry.url.endsWith('/api/session') && entry.done,
  );
  assert.equal(requests.length, 1);
  assert.equal(requests[0].status, 401);
  await expect(page.getByTestId('appointment-card')).toHaveCount(0);
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveCount(0);
  for (const name of new Set(book.appointments.map((entry) => entry.patient_name))) {
    assert.ok(name.length > 0);
    await expect(page.locator('body')).not.toContainText(name);
  }
});

test('confirmed sign-out ends the server session and shows sign-in', async () => {
  await signIn(page);
  const token = await page.sessionCookie();
  const headers = { cookie: `session=${token}` };
  assert.equal((await page.request('/api/session', { headers })).status, 200);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
  await expectSignIn();
  assert.equal((await page.request('/api/session', { headers })).status, 401);
});

test('a failed day book request shows the day book load failure message', async () => {
  await signIn(page);
  const cursor = await page.fetchCursor();
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: { status: 500, body: { error: 'load_failed' } } },
  ]);
  try {
    await page.startKeyboardOnly();
    await page.press(']');
    await expect(page.getByRole('alert')).toHaveText('The day book could not be loaded. Retry');
    const requests = (await page.fetchLog()).slice(cursor).filter(
      (entry) => entry.method === 'GET' && entry.url.includes('/api/day-book?') && entry.done,
    );
    assert.equal(requests.length, 1);
    assert.equal(requests[0].status, 500);
    await expect(page.getByRole('button', { name: 'Retry', exact: true })).toBeVisible();
    await expect(demoRole(page, 'Front desk')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
  }
});

it('sign-out clears the current office before the next sign-in', () => guard(page, 'sign-out clears the current office', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const secondId = `${book.office_id.slice(0, -1)}${book.office_id.endsWith('Z') ? 'Y' : 'Z'}`;
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { body: [
      { id: book.office_id, name: 'First office', timezone: 'America/Chicago' },
      { id: secondId, name: 'Second office', timezone: 'America/Chicago' },
    ] } },
    { urlIncludes: `/api/day-book?office_id=${secondId}`, method: 'GET', respond: { body: { ...book, office_id: secondId } } },
  ]);
  try {
    await page.reload();
    await expect(page.locator('#office-select')).toHaveValue(book.office_id);
    await pressSequence(page, ['Control+Space', 'g', 'o', 's']);
    await expect(page.locator('#office-select')).toHaveValue(secondId);
    await pressSequence(page, ['Control+Space', 'q']);
    await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
    await page.press('Enter');
    await expectSignIn();
    await demoRole(page, 'Front desk').click();
    await expect(page.locator('#office-select')).toHaveValue(book.office_id);
  } finally {
    await page.setFetchRules([]);
  }
}));
