import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, guard, type FetchEntry, type FetchRule } from './browser.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const NOTICE =
  'This sign-in does not hold schedule.view, so there is no day book. Open the menu for what it can do.';
const HOME_HEADING = 'This sign-in can open';
const TECH_SUPPORT_NOTE = 'This sign-in holds setup.office. Office setup has no screen yet.';

const SCHEDULE_URLS = [
  '/api/day-book',
  '/api/schedule/month-openings',
  '/api/schedule/gap-candidates',
  '/api/cancelled-visits',
  '/api/short-notice',
  '/api/appointment-types',
  '/api/openings',
  '/api/recall',
] as const;

const HOLD_PERMISSIONS: FetchRule = {
  method: 'GET',
  urlIncludes: '/api/permissions',
  holdFirst: true,
  holdUntilReleased: true,
};

const page = new Browser('prakari-schedule-view-notice', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

function permissionsEntry(log: FetchEntry[]): FetchEntry | undefined {
  return log.find((entry) => entry.method === 'GET' && entry.url.includes('/api/permissions'));
}

function dayBookEntry(log: FetchEntry[]): FetchEntry | undefined {
  return log.find((entry) => entry.method === 'GET' && entry.url.includes('/api/day-book'));
}

function scheduleRequests(log: FetchEntry[]): string[] {
  return log
    .filter((entry) => SCHEDULE_URLS.some((prefix) => entry.url.includes(prefix)))
    .map((entry) => `${entry.method} ${entry.url}`);
}

function denied(log: FetchEntry[]): string[] {
  return log.filter((entry) => entry.status === 403).map((entry) => `${entry.status} ${entry.method} ${entry.url}`);
}

const LOADED_READS = [
  '/api/day-book',
  '/api/cancelled-visits',
  '/api/short-notice',
  '/api/appointment-types',
] as const;

function pathnameOf(url: string): string {
  return new URL(url, 'http://localhost').pathname;
}

function finishedGetRow(log: FetchEntry[], path: string): string {
  const entry = log.find((item) => item.method === 'GET' && item.done && pathnameOf(item.url) === path);
  if (entry === undefined) return `missing ${path}`;
  return `${entry.status} ${entry.method} ${pathnameOf(entry.url)}`;
}

async function untilFinishedGets(paths: readonly string[]): Promise<void> {
  const expected = paths.map((path) => `200 GET ${path}`);
  const deadline = Date.now() + 8_000;
  let rows = paths.map((path) => `missing ${path}`);
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    rows = paths.map((path) => finishedGetRow(log, path));
    if (rows.every((row, index) => row === expected[index])) break;
    if (rows.some((row, index) => row !== `missing ${paths[index]}` && row !== expected[index])) break;
    await delay(50);
  }
  const failures: unknown[] = [];
  for (const [index, path] of paths.entries()) {
    try {
      assert.equal(rows[index], `200 GET ${path}`, path);
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length === 1) throw failures[0];
  if (failures.length > 1) {
    throw new Error(
      failures
        .map((error) => {
          if (error instanceof assert.AssertionError) {
            return `${error.message}\nactual: ${String(error.actual)}\nexpected: ${String(error.expected)}`;
          }
          return error instanceof Error ? error.message : String(error);
        })
        .join('\n'),
    );
  }
}

async function untilFinishedGet(path: string): Promise<void> {
  await untilFinishedGets([path]);
}

async function untilDayBookWhilePermissionsHeld(): Promise<void> {
  const deadline = Date.now() + 8_000;
  let last = 'no log';
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    const permissions = permissionsEntry(log);
    const dayBook = dayBookEntry(log);
    if (dayBook !== undefined && permissions !== undefined && permissions.done === false) return;
    if (dayBook !== undefined && permissions !== undefined && permissions.done === true) {
      throw new Error('the day book read started only after the permissions read finished');
    }
    last = `permissions=${permissions === undefined ? 'absent' : permissions.done ? 'done' : 'held'} dayBook=${dayBook === undefined ? 'absent' : 'present'}`;
    await delay(50);
  }
  throw new Error(`the day book read did not start while permissions was held (${last})`);
}

test('a day book read starts while the permissions read is still held for a sign-in that holds schedule.view', async () => {
  await page.signInAs(DEMO_USERS.stockFrontDesk);
  await page.setFetchRules([HOLD_PERMISSIONS]);
  await page.open('/');
  await page.reload();
  await untilDayBookWhilePermissionsHeld();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('schedule-view-notice')).toHaveCount(0);
  const held = permissionsEntry(await page.fetchLog());
  assert.ok(held);
  assert.equal(held.done, false);
  await page.releaseHold();
  await untilRequestsSettle(page);
  const finished = permissionsEntry(await page.fetchLog());
  assert.ok(finished);
  assert.equal(finished.done, true);
  assert.equal(finished.status, 200);
  await expect(page.getByTestId('schedule-view-notice')).toHaveCount(0);
  await untilFinishedGets(LOADED_READS);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.getByTestId('find-opening-button').click();
  await page.getByTestId('menu-row-opening.60').click();
  await untilFinishedGet('/api/openings');
  await page.getByTestId('recall-open').click();
  await untilFinishedGet('/api/recall/due');
});

test('a sign-in without schedule.view shows the plain notice and sends no schedule read', async () => {
  await page.signInAs(DEMO_USERS.outsideAccountant);
  await page.setFetchRules([HOLD_PERMISSIONS]);
  await page.open('/');
  await page.reload();
  const notice = page.getByTestId('schedule-view-notice');
  await expect(notice).toHaveText(NOTICE);
  assert.equal(await notice.attribute('role'), null);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Retry' })).toHaveCount(0);
  const deadline = Date.now() + 8_000;
  let held: FetchEntry | undefined;
  while (Date.now() < deadline) {
    held = permissionsEntry(await page.fetchLog());
    if (held !== undefined) break;
    await delay(50);
  }
  assert.ok(held, 'permissions read never started');
  assert.equal(held.done, false);
  await expect(notice).toHaveText(NOTICE);
  await page.releaseHold();
  await untilRequestsSettle(page);
  assert.deepEqual(scheduleRequests(await page.fetchLog()), []);
  assert.deepEqual(denied(await page.fetchLog()), []);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await assertScheduleControlsHidden();
  const keyCursor = await page.fetchCursor();
  for (const key of ['[', ']', 'j', 'k', 'w']) {
    await page.press(key);
  }
  await pressSequence(page, ['Control+Space', 'v', 'w']);
  await expect(page.getByTestId('menu-row-view.week')).toHaveCount(0);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('week-view')).toHaveCount(0);
  await expect(notice).toHaveText(NOTICE);
  await untilRequestsSettle(page);
  assert.deepEqual(apiRequestsAfter(await page.fetchLog(), keyCursor), []);
  assert.deepEqual(scheduleRequests(await page.fetchLog()), []);
  assert.deepEqual(denied(await page.fetchLog()), []);
});

test('the schedule flag follows the sign-in payload and the session a reload reads', async () => {
  await page.open('/');
  await demoRole(page, 'Front desk').click();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.getByTestId('schedule-view-notice')).toHaveCount(0);
  await page.reload();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.getByTestId('schedule-view-notice')).toHaveCount(0);

  await page.signInAs(DEMO_USERS.outsideAccountant);
  await page.open('/');
  const notice = page.getByTestId('schedule-view-notice');
  await expect(notice).toHaveText(NOTICE);
  assert.equal(await notice.attribute('role'), null);
  await expect(page.getByTestId('appointment-card')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(scheduleRequests(await page.fetchLog()), []);

  await page.reload();
  await expect(notice).toHaveText(NOTICE);
  assert.equal(await notice.attribute('role'), null);
  await expect(page.getByTestId('appointment-card')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(scheduleRequests(await page.fetchLog()), []);
});

function apiRequestsAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

function nonGetApiRequestsAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/') && entry.method !== 'GET')
    .map((entry) => `${entry.method} ${entry.url}`);
}

async function assertScheduleControlsHidden(): Promise<void> {
  await expect(page.getByRole('button', { name: 'Previous day', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Today', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Next day', exact: true })).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Day', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Week', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Operatory', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Provider/ })).toHaveCount(0);
  await expect(page.getByTestId('find-opening-button')).toHaveCount(0);
  await expect(page.getByRole('button', { name: /density$/ })).toHaveCount(0);
}

async function assertKeptBarControlsPresent(): Promise<void> {
  const bar = page.getByTestId('daybook-bar');
  await expect(bar).toContainText('Prakari');
  await expect(page.locator('#office-select')).toBeVisible();
  await expect(bar.getByRole('button', { name: /^Menu/ })).toBeVisible();
  await expect(page.getByTestId('account-button')).toBeVisible();
  await expect(page.locator('[data-testid="daybook-bar"] .primary')).toHaveCount(0);
}

type DomMenuRow = {
  id: string;
  key: string;
  dimmed: boolean;
  disabled: boolean;
};

async function readVisibleMenuRows(): Promise<DomMenuRow[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid^="menu-row-"]')).map((node) => ({
      id: (node.getAttribute('data-testid') ?? '').replace('menu-row-', ''),
      key: (node.querySelector('kbd.key')?.textContent ?? '').trim(),
      dimmed: node.classList.contains('dimmed'),
      disabled: node.disabled || node.classList.contains('disabled'),
    })),
  );
}

const STATIC_SUBMENU_IDS = new Set(['patient', 'goto', 'view', 'dayend', 'setup']);

async function collectOfferedMenuIds(): Promise<string[]> {
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  const rootRows = await readVisibleMenuRows();
  const found: string[] = [];
  for (const row of rootRows) {
    if (row.dimmed || row.disabled) continue;
    if (STATIC_SUBMENU_IDS.has(row.id)) {
      await page.press(row.key);
      const subRows = await readVisibleMenuRows();
      for (const sub of subRows) {
        if (!sub.dimmed && !sub.disabled) found.push(sub.id);
      }
      await page.press('Escape');
      await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
      continue;
    }
    found.push(row.id);
  }
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  return found;
}

async function assertRowResultAndClose(route: string): Promise<void> {
  if (route === 'find') {
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await expect(page.getByTestId('menu-filter')).toBeVisible();
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'goto.reviews') {
    await expect(page.getByTestId('reviews-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    return;
  }
  if (route === 'goto.worklists') {
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('command-menu')).toContainText('Worklist');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'view.privacy') {
    const privacy = page.getByRole('button', { name: 'Privacy view', exact: true });
    const pressed = await privacy.attribute('aria-pressed');
    assert.ok(pressed === 'true' || pressed === 'false');
    return;
  }
  if (route === 'dayend.sheet') {
    await expect(page.getByTestId('daysheet-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
    return;
  }
  if (route === 'dayend.close') {
    await expect(page.getByTestId('menu-row-continue')).toContainText('Close the books');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'dayend.reopen') {
    await expect(page.getByTestId('menu-title')).toHaveText('Reopen back to');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'dayend.close_history') {
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Close history');
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    return;
  }
  if (route === 'dayend.month_close') {
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Month close');
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    return;
  }
  if (route === 'reports') {
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.users') {
    await expect(page.getByTestId('menu-title')).toHaveText('Users');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.sessions') {
    await expect(page.getByTestId('menu-title')).toHaveText('Sessions');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.second_factor') {
    await expect(page.getByTestId('menu-title')).toHaveText('Set up a second factor?');
    await expect(page.getByTestId('menu-row-start')).toContainText('Generate authenticator key');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.fees') {
    await expect(page.getByTestId('menu-title')).toHaveText('Fee schedule');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.dhmo_plan') {
    await expect(page.getByTestId('menu-title')).toHaveText('DHMO carrier name');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.provider_network') {
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.idle_lock') {
    await expect(page.getByTestId('menu-title')).toHaveText('Idle lock minutes (1\u201330)');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.referral_sources') {
    await expect(page.getByTestId('menu-title')).toHaveText('Referral sources');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.labs') {
    await expect(page.getByTestId('menu-title')).toHaveText('Labs');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.referral_providers') {
    await expect(page.getByTestId('menu-title')).toHaveText('Referral providers');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.policies') {
    await expect(page.getByTestId('menu-title')).toHaveText('Late cancellation hours (Enter for 24)');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.export') {
    await expect(page.getByTestId('menu-confirm')).toContainText('Export complete practice record set');
    for (let step = 0; step < 4; step += 1) {
      if ((await page.getByTestId('command-menu').count()) === 0) break;
      await page.press('Escape');
    }
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  if (route === 'setup.api_clients') {
    await expect(page.getByTestId('api-clients-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('api-clients-card')).toHaveCount(0);
    return;
  }
  if (route === 'setup.integrations') {
    await expect(page.getByTestId('integrations-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('integrations-card')).toHaveCount(0);
    return;
  }
  if (route === 'help') {
    await expect(page.getByTestId('key-list')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('key-list')).toHaveCount(0);
    return;
  }
  if (route === 'signout') {
    await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return;
  }
  throw new Error(`unexpected home list route ${route}`);
}

type NoScheduleCase = {
  name: string;
  userId: string;
  hasPatientView: boolean;
  expectsNoScreenNote: boolean;
  expectedRoutes: readonly string[];
};

const NO_SCHEDULE_ROLES: readonly NoScheduleCase[] = [
  {
    name: 'Outside accountant',
    userId: DEMO_USERS.outsideAccountant,
    hasPatientView: true,
    expectsNoScreenNote: false,
    expectedRoutes: ['find', 'view.privacy', 'dayend.sheet', 'dayend.close_history', 'dayend.month_close', 'reports', 'setup.second_factor', 'help', 'signout'],
  },
  {
    name: 'Technical support',
    userId: DEMO_USERS.technicalSupport,
    hasPatientView: false,
    expectsNoScreenNote: false,
    expectedRoutes: ['setup.second_factor', 'setup.integrations', 'help', 'signout'],
  },
];

for (const role of NO_SCHEDULE_ROLES) {
  test(`${role.name} sees only working top-bar controls and an offered list matching the menu with every row acting by click and keys`, async () => {
    await page.signInAs(role.userId);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('schedule-view-notice')).toHaveText(NOTICE);
    await expect(page.getByTestId('home-offered-heading')).toHaveText(HOME_HEADING);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await untilRequestsSettle(page);

    await assertScheduleControlsHidden();
    await assertKeptBarControlsPresent();

    if (role.hasPatientView) {
      await expect(page.getByTestId('find-patient-button')).toBeVisible();
      await expect(page.getByRole('button', { name: 'Privacy view', exact: true })).toBeVisible();
    } else {
      await expect(page.getByTestId('find-patient-button')).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Privacy view', exact: true })).toHaveCount(0);
    }

    if (role.expectsNoScreenNote) {
      await expect(page.getByTestId('no-screen-note')).toHaveText(TECH_SUPPORT_NOTE);
      const order = await page.evaluate(() => {
        const notice = document.querySelector('[data-testid="schedule-view-notice"]');
        const note = document.querySelector('[data-testid="no-screen-note"]');
        const heading = document.querySelector('[data-testid="home-offered-heading"]');
        if (!notice || !note || !heading) return null;
        return {
          noticeBeforeNote: Boolean(notice.compareDocumentPosition(note) & Node.DOCUMENT_POSITION_FOLLOWING),
          noteBeforeHeading: Boolean(note.compareDocumentPosition(heading) & Node.DOCUMENT_POSITION_FOLLOWING),
        };
      });
      assert.deepEqual(order, { noticeBeforeNote: true, noteBeforeHeading: true });
    } else {
      await expect(page.getByTestId('no-screen-note')).toHaveCount(0);
    }

    const listRows = await page.evaluate(() =>
      Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="home-offered-row"]')).map((node) => ({
        route: node.dataset.route ?? '',
        path: (node.dataset.path ?? '').split(' ').filter(Boolean),
      })),
    );
    const listIds = listRows.map((entry) => entry.route);
    assert.deepEqual(listIds, [...role.expectedRoutes]);
    const menuIds = await collectOfferedMenuIds();
    assert.deepEqual(listIds, menuIds);

    const noOpCursor = await page.fetchCursor();
    for (const key of ['j', 'k', '[', ']']) {
      await page.press(key);
    }
    await untilRequestsSettle(page);
    assert.deepEqual(apiRequestsAfter(await page.fetchLog(), noOpCursor), []);

    const actCursor = await page.fetchCursor();
    for (const entry of listRows) {
      if (entry.route === 'view.privacy') {
        const privacy = page.getByRole('button', { name: 'Privacy view', exact: true });
        await expect(privacy).toHaveAttribute('aria-pressed', 'false');
        await page.locator(`[data-testid="home-offered-row"][data-route="${entry.route}"]`).click();
        await expect(privacy).toHaveAttribute('aria-pressed', 'true');
        await pressSequence(page, ['Control+Space', ...entry.path]);
        await expect(privacy).toHaveAttribute('aria-pressed', 'false');
        continue;
      }
      await page.locator(`[data-testid="home-offered-row"][data-route="${entry.route}"]`).click();
      await assertRowResultAndClose(entry.route);
      await pressSequence(page, ['Control+Space', ...entry.path]);
      await assertRowResultAndClose(entry.route);
    }

    await untilRequestsSettle(page);
    const log = await page.fetchLog();
    assert.deepEqual(nonGetApiRequestsAfter(log, actCursor), []);
    assert.deepEqual(scheduleRequests(log), []);
    assert.deepEqual(denied(log), []);
    await expect(page.getByRole('alert')).toHaveCount(0);
  });
}

test('Privacy view masks the current patient name on the home screen for Outside accountant', async () => {
  await page.signInAs(DEMO_USERS.outsideAccountant);
  await page.open('/');
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.getByTestId('find-patient-button').click();
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'Owen Mbeki');
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  for (let step = 0; step < 4; step += 1) {
    if ((await page.getByTestId('command-menu').count()) === 0) break;
    await page.press('Escape');
  }
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('current-patient-name')).toHaveText('Owen Mbeki');
  await page.getByRole('button', { name: 'Privacy view', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Privacy view', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('current-patient-name')).toHaveText('O. Mbeki');
});

for (const role of [
  { name: 'stock front desk', userId: DEMO_USERS.stockFrontDesk },
  { name: 'dentist', userId: DEMO_USERS.clinician },
  { name: 'owner', userId: DEMO_USERS.owner },
]) {
  test(`${role.name} with schedule.view keeps every top-bar control, hides the notice and home list, and keeps schedule keys working`, async () => {
    await page.signInAs(role.userId);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('appointment-card').first()).toBeVisible();

    const bar = page.getByTestId('daybook-bar');
    await expect(bar).toContainText('Prakari');
    await expect(page.locator('#office-select')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Previous day', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Today', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Next day', exact: true })).toBeVisible();
    await expect(page.getByTestId('date-label')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Day', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Week', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Operatory', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: /^Provider/ })).toBeVisible();
    await expect(page.getByTestId('find-patient-button')).toBeVisible();
    await expect(page.getByTestId('find-opening-button')).toBeVisible();
    await expect(page.getByTestId('find-opening-button')).toHaveClass(/primary/);
    await expect(page.getByRole('button', { name: 'Switch to compact density', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Privacy view', exact: true })).toBeVisible();
    await expect(bar.getByRole('button', { name: /^Menu/ })).toBeVisible();
    await expect(page.getByTestId('account-button')).toBeVisible();

    await expect(page.getByTestId('schedule-view-notice')).toHaveCount(0);
    await expect(page.getByTestId('no-screen-note')).toHaveCount(0);
    await expect(page.getByTestId('home-offered-list')).toHaveCount(0);

    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    await page.press(']');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', shiftDate(shown, 1));
    await page.press('[');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', shown);
    await expect(page.getByTestId('appointment-card').first()).toBeVisible();
    await page.press('j');
    await expect(page.getByTestId('panel-name')).toBeVisible();
  });
}

async function openOwnerHome(): Promise<void> {
  await page.signInAs(DEMO_USERS.outsideAccountant);
  await page.open('/');
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await expect(page.getByTestId('schedule-view-notice')).toHaveText(NOTICE);
  await expect(page.getByTestId('home-offered-row').first()).toBeVisible();
  await untilRequestsSettle(page);
}

async function focusBody(): Promise<void> {
  await page.evaluate(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
  const isBody = await page.evaluate(() => document.activeElement === document.body);
  assert.equal(isBody, true);
}

async function tabToFirstHomeRow(): Promise<{
  route: string;
  path: string[];
  outlineStyle: string;
  outlineWidth: string;
  outlineOffset: string;
  outlineColor: string;
  accentColor: string;
}> {
  await focusBody();
  for (let step = 0; step < 25; step += 1) {
    await page.press('Tab');
    const info = await page.evaluate(() => {
      const first = document.querySelector<HTMLButtonElement>('[data-testid="home-offered-row"]');
      if (!first || document.activeElement !== first) return null;
      const style = getComputedStyle(first);
      const probe = document.createElement('span');
      probe.style.color = 'var(--accent)';
      document.body.appendChild(probe);
      const accentColor = getComputedStyle(probe).color;
      probe.remove();
      return {
        route: first.dataset.route ?? '',
        path: (first.dataset.path ?? '').split(' ').filter(Boolean),
        outlineStyle: style.outlineStyle,
        outlineWidth: style.outlineWidth,
        outlineOffset: style.outlineOffset,
        outlineColor: style.outlineColor,
        accentColor,
      };
    });
    if (info !== null) return info;
  }
  throw new Error('Tab never reached the first home-offered-row');
}

test('home list has no highlighted row and Enter, ArrowDown, Enter with body focus do nothing', async () => {
  await openOwnerHome();
  await focusBody();

  const keyCursor = await page.fetchCursor();
  await pressSequence(page, ['Enter', 'ArrowDown', 'Enter']);

  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.locator('.toast')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByTestId('schedule-view-notice')).toHaveText(NOTICE);

  const rowStates = await page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="home-offered-row"]')).map((node) => ({
      route: node.dataset.route ?? '',
      hasHi: node.classList.contains('hi'),
      ariaSelected: node.getAttribute('aria-selected'),
    })),
  );
  assert.ok(rowStates.length > 0);
  for (const row of rowStates) {
    assert.equal(row.hasHi, false, `${row.route} must not carry .hi`);
    assert.notEqual(row.ariaSelected, 'true', `${row.route} must not carry aria-selected="true"`);
  }

  await untilRequestsSettle(page);
  assert.deepEqual(apiRequestsAfter(await page.fetchLog(), keyCursor), []);
});

test('Tab to the first home row shows a visible focus ring and Enter opens the same overlay as its data-path', async () => {
  await openOwnerHome();
  const first = await tabToFirstHomeRow();
  assert.ok(first.route !== '');
  assert.ok(first.path.length > 0);

  assert.deepEqual(
    {
      outlineStyle: first.outlineStyle,
      outlineWidth: first.outlineWidth,
      outlineOffset: first.outlineOffset,
      outlineColor: first.outlineColor,
    },
    {
      outlineStyle: 'solid',
      outlineWidth: '2px',
      outlineOffset: '2px',
      outlineColor: first.accentColor,
    },
  );

  await page.press('Enter');
  await assertRowResultAndClose(first.route);

  await focusBody();
  await pressSequence(page, ['Control+Space', ...first.path]);
  await assertRowResultAndClose(first.route);
});

test('typing another row key path while a home row is focused still summons that row', async () => {
  await openOwnerHome();
  const other = await page.evaluate(() => {
    const help = document.querySelector<HTMLButtonElement>('[data-testid="home-offered-row"][data-route="help"]');
    if (!help) return null;
    return {
      route: help.dataset.route ?? '',
      path: (help.dataset.path ?? '').split(' ').filter(Boolean),
    };
  });
  assert.ok(other && other.route === 'help' && other.path.length > 0);

  await focusBody();
  await pressSequence(page, ['Control+Space', ...other.path]);
  await assertRowResultAndClose(other.route);

  const first = await tabToFirstHomeRow();
  assert.notEqual(first.route, other.route);
  await pressSequence(page, ['Control+Space', ...other.path]);
  await assertRowResultAndClose(other.route);
});
