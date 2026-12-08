import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { DemoUserPayload, ModePayload, SessionPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay, pageJson } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { pressSequence, runKeyboardTest, untilRequestsSettle } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const FAILURE_SENTENCE = 'Sign-in is unavailable right now. Try again in a moment.';
const PROMPT_SENTENCE = 'Demo practice. Pick a role to sign in as.';
const SCHEDULE_NOTICE =
  'Your account does not have schedule access, so no schedule is shown. Open the menu to see what is available.';

const EXPECTED_ROLE_NAMES = [
  'Front desk',
  'Dentist',
  'Hygienist',
  'Expanded-function hygienist or EFDA',
  'Dental assistant',
  'Billing',
  'Treatment coordinator',
  'Office manager',
  'Owner',
  'Outside accountant',
  'Technical support',
] as const;

const page = new Browser('prakari-demo-roles', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

async function serverDemoUsers(): Promise<DemoUserPayload[]> {
  const response = await page.request('/api/mode');
  assert.equal(response.status, 200);
  const payload = (await response.json()) as ModePayload;
  assert.equal(payload.mode, 'demo');
  return payload.demo_users;
}

async function currentSession(): Promise<SessionPayload> {
  const response = await pageJson(page, '/api/session');
  assert.equal(response.status, 200);
  return response.body as SessionPayload;
}

async function waitForPicker(firstRoleName: string): Promise<void> {
  await expect(page.getByTestId('demo-role')).toHaveCount(EXPECTED_ROLE_NAMES.length);
  await expect(demoRole(page, firstRoleName)).toBeFocused();
}

async function signOutByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
}

async function moveFocusTo(users: readonly DemoUserPayload[], targetIndex: number): Promise<void> {
  for (let step = 1; step <= targetIndex; step += 1) {
    await page.press('ArrowDown');
    await expect(demoRole(page, users[step].role_name)).toBeFocused();
  }
}

function sessionPosts(log: readonly FetchEntry[], cursor: number): FetchEntry[] {
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/api/session'));
}

test('the demo sign-in card lists the eleven roles in server order with key caps on rows 1 to 9, no primary button and movement stopping at the ends', async () => {
  const users = await serverDemoUsers();
  assert.equal(users.length, EXPECTED_ROLE_NAMES.length);
  assert.deepEqual(
    users.map((entry) => entry.role_name),
    [...EXPECTED_ROLE_NAMES],
  );

  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker(users[0].role_name);

  await expect(page.getByText(PROMPT_SENTENCE, { exact: true })).toBeVisible();
  await expect(page.locator('.primary')).toHaveCount(0);

  const rendered = await page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="demo-role"]')).map((button) => {
      const kbd = button.querySelector('kbd');
      return {
        user_id: button.dataset.userId ?? '',
        role_name: (button.querySelector('.role-name')?.textContent ?? '').trim(),
        purpose: (button.querySelector('.role-purpose')?.textContent ?? '').trim(),
        cap: kbd ? (kbd.textContent ?? '').trim() : null,
        capHidden: kbd ? kbd.getAttribute('aria-hidden') : null,
      };
    }),
  );

  assert.deepEqual(
    rendered.map((row) => row.role_name),
    users.map((entry) => entry.role_name),
  );
  assert.deepEqual(
    rendered.map((row) => row.role_name),
    [...EXPECTED_ROLE_NAMES],
  );
  assert.deepEqual(
    rendered.map((row) => row.user_id),
    users.map((entry) => entry.user_id),
  );
  assert.deepEqual(
    rendered.map((row) => row.purpose),
    users.map((entry) => entry.purpose),
  );
  assert.deepEqual(
    rendered.map((row) => row.cap),
    ['1', '2', '3', '4', '5', '6', '7', '8', '9', null, null],
  );
  assert.deepEqual(
    rendered.map((row) => row.capHidden),
    ['true', 'true', 'true', 'true', 'true', 'true', 'true', 'true', 'true', null, null],
  );

  await page.press('ArrowUp');
  await expect(demoRole(page, users[0].role_name)).toBeFocused();
  await page.press('k');
  await expect(demoRole(page, users[0].role_name)).toBeFocused();

  await page.press('j');
  await expect(demoRole(page, users[1].role_name)).toBeFocused();
  await page.press('k');
  await expect(demoRole(page, users[0].role_name)).toBeFocused();

  await moveFocusTo(users, users.length - 1);
  await page.press('ArrowDown');
  await expect(demoRole(page, users[users.length - 1].role_name)).toBeFocused();
  await page.press('j');
  await expect(demoRole(page, users[users.length - 1].role_name)).toBeFocused();
  await page.press('ArrowUp');
  await expect(demoRole(page, users[users.length - 2].role_name)).toBeFocused();
});

test('row 1 is focused on arrival and Enter signs in as the stock front desk', async () => {
  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker('Front desk');

  await page.press('Enter');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await expect(page.getByRole('alert')).toHaveCount(0);

  const session = await currentSession();
  assert.equal(session.user_id, DEMO_USERS.stockFrontDesk);
});

test('pressing 2 signs in as the dentist and signing out by keys returns to the picker with row 1 focused', async () => {
  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker('Front desk');

  await page.press('2');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');

  const session = await currentSession();
  assert.equal(session.user_id, DEMO_USERS.clinician);

  await signOutByKeys();
  await waitForPicker('Front desk');
});

test('ArrowDown nine times then Enter signs in as Outside accountant with the schedule notice, no alert, no day-book read and no 403', async () => {
  const users = await serverDemoUsers();
  const accountant = users[9];
  assert.equal(accountant.role_name, 'Outside accountant');

  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker(users[0].role_name);

  await moveFocusTo(users, 9);
  await page.press('Enter');

  const notice = page.getByTestId('schedule-view-notice');
  await expect(notice).toHaveText(SCHEDULE_NOTICE);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await untilRequestsSettle(page);

  await expect(page.getByRole('alert')).toHaveCount(0);
  const session = await currentSession();
  assert.equal(session.user_id, accountant.user_id);

  const log = await page.fetchLog();
  assert.deepEqual(
    log.filter((entry) => entry.url.includes('/api/day-book')).map((entry) => `${entry.method} ${entry.url}`),
    [],
  );
  assert.deepEqual(
    log.filter((entry) => entry.status === 403).map((entry) => `${entry.status} ${entry.method} ${entry.url}`),
    [],
  );
});

test('choosing each of the eleven roles signs in as that user with no alert and signing out returns to the picker', async () => {
  const users = await serverDemoUsers();
  await page.open('/');
  await page.startKeyboardOnly();

  for (let index = 0; index < users.length; index += 1) {
    const expected = users[index];
    await waitForPicker(users[0].role_name);
    if (index < 9) {
      await page.press(String(index + 1));
    } else {
      await moveFocusTo(users, index);
      await page.press('Enter');
    }
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByRole('alert')).toHaveCount(0);
    const session = await currentSession();
    assert.equal(session.user_id, expected.user_id, expected.role_name);
    await signOutByKeys();
  }
  await waitForPicker(users[0].role_name);
});

test('a digit pressed while a sign-in is held disables rows, marks the list busy and starts no second sign-in', async () => {
  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker('Front desk');

  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/api/session', holdFirst: true, holdUntilReleased: true },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('1');
    const deadline = Date.now() + waitDeadline();
    while (!(await page.holdUsed())) {
      if (Date.now() >= deadline) throw new Error('POST /api/session was not held');
      await delay(25);
    }

    await expect(page.getByTestId('demo-roles')).toHaveAttribute('aria-busy', 'true');
    const disabledCount = await page.evaluate(
      () =>
        Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="demo-role"]')).filter(
          (button) => button.disabled,
        ).length,
    );
    assert.equal(disabledCount, EXPECTED_ROLE_NAMES.length);

    await page.press('2');
    await delay(100);
    assert.equal(sessionPosts(await page.fetchLog(), cursor).length, 1);

    await page.releaseHold();
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const session = await currentSession();
    assert.equal(session.user_id, DEMO_USERS.stockFrontDesk);
    assert.equal(sessionPosts(await page.fetchLog(), cursor).length, 1);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]).catch(() => undefined);
  }
});

test('a failed sign-in shows the failure sentence and returns focus to the chosen row', async () => {
  const users = await serverDemoUsers();
  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker(users[0].role_name);

  await page.setFetchRules([
    {
      method: 'POST',
      urlIncludes: '/api/session',
      respond: { status: 403, body: { error: 'sign_in_disabled', message: null } },
    },
  ]);
  try {
    await moveFocusTo(users, 2);
    await page.press('Enter');
    await expect(page.getByRole('alert')).toHaveText(FAILURE_SENTENCE);
    await expect(page.getByTestId('demo-roles')).toHaveAttribute('aria-busy', 'false');
    await expect(demoRole(page, users[2].role_name)).toBeFocused();

    await page.press('5');
    await expect(page.getByRole('alert')).toHaveText(FAILURE_SENTENCE);
    await expect(page.getByTestId('demo-roles')).toHaveAttribute('aria-busy', 'false');
    await expect(demoRole(page, users[4].role_name)).toBeFocused();
  } finally {
    await page.setFetchRules([]).catch(() => undefined);
  }
});

test('an empty demo_users list from the mode read shows the failure sentence and no role row', async () => {
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/mode', respond: { status: 200, body: { mode: 'demo', demo_users: [] } } },
  ]);
  try {
    await page.open('/');
    await page.reload();
    await page.startKeyboardOnly();
    await expect(page.getByRole('alert')).toHaveText(FAILURE_SENTENCE);
    await expect(page.getByTestId('demo-role')).toHaveCount(0);
    await expect(page.getByTestId('demo-roles')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]).catch(() => undefined);
  }
});

test('at 320px wide the card fits the viewport width, the purpose wraps and no row is clipped', async () => {
  await page.open('/');
  await page.startKeyboardOnly();
  await waitForPicker('Front desk');
  try {
    await page.setViewport(320, 720);
    const metrics = await page.evaluate(() => {
      const card = document.querySelector<HTMLElement>('.card');
      const cardBox = card?.getBoundingClientRect();
      const rows = Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="demo-role"]')).map((row) => {
        const box = row.getBoundingClientRect();
        const name = row.querySelector<HTMLElement>('.role-name');
        const purpose = row.querySelector<HTMLElement>('.role-purpose');
        const nameBox = name?.getBoundingClientRect();
        const purposeBox = purpose?.getBoundingClientRect();
        return {
          left: box.left,
          right: box.right,
          height: box.height,
          scrollWidth: row.scrollWidth,
          clientWidth: row.clientWidth,
          nameRight: nameBox?.right ?? 0,
          nameScrollWidth: name?.scrollWidth ?? 0,
          nameClientWidth: name?.clientWidth ?? 0,
          purposeRight: purposeBox?.right ?? 0,
          purposeHeight: purposeBox?.height ?? 0,
          purposeScrollWidth: purpose?.scrollWidth ?? 0,
          purposeClientWidth: purpose?.clientWidth ?? 0,
        };
      });
      return {
        innerWidth: window.innerWidth,
        docScrollWidth: document.documentElement.scrollWidth,
        docScrollHeight: document.documentElement.scrollHeight,
        cardLeft: cardBox?.left ?? 0,
        cardRight: cardBox?.right ?? 0,
        cardWidth: cardBox?.width ?? 0,
        cardHeight: cardBox?.height ?? 0,
        rows,
      };
    });

    assert.equal(metrics.innerWidth, 320);
    assert.ok(metrics.cardWidth <= metrics.innerWidth, JSON.stringify(metrics));
    assert.ok(metrics.docScrollWidth <= metrics.innerWidth, JSON.stringify(metrics));
    assert.equal(metrics.rows.length, EXPECTED_ROLE_NAMES.length);
    for (const row of metrics.rows) {
      assert.ok(row.height >= 44, JSON.stringify(row));
      assert.ok(row.left >= metrics.cardLeft - 0.5, JSON.stringify({ row, cardLeft: metrics.cardLeft }));
      assert.ok(row.right <= metrics.cardRight + 0.5, JSON.stringify({ row, cardRight: metrics.cardRight }));
      assert.ok(row.scrollWidth <= row.clientWidth + 1, JSON.stringify(row));
      assert.ok(row.nameRight <= row.right + 0.5, JSON.stringify(row));
      assert.ok(row.nameScrollWidth <= row.nameClientWidth + 1, JSON.stringify(row));
      assert.ok(row.purposeRight <= row.right + 0.5, JSON.stringify(row));
      assert.ok(row.purposeScrollWidth <= row.purposeClientWidth + 1, JSON.stringify(row));
    }
    assert.ok(
      metrics.rows.some((row) => row.purposeHeight > 20),
      'expected at least one purpose line to wrap at 320px',
    );
    assert.ok(metrics.docScrollHeight >= metrics.cardHeight, JSON.stringify(metrics));
  } finally {
    await page.setViewport(1280, 720);
  }
});
