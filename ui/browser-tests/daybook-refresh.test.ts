import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { AppointmentPayload, DayBookPayload, PermissionsPayload } from '../src/lib/api/types.ts';
import { shiftDate, visitTimes } from '../src/lib/time.ts';
import { ageYears, alertPills, balanceText, identityLine, labText } from '../src/lib/visitDetail.ts';
import { Browser, expectLocator as expect, PERMISSIONS_PROBE, type BrowserElement, type FetchEntry } from './browser.ts';
import { delay, openDayBook, pageJson, signIn, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, selectVisitWithKeys, untilRequestsSettle, visitAllowing } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-daybook-refresh', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function activeTestId(): Promise<string> {
  const active = await page.evalScript('document.activeElement && document.activeElement.getAttribute("data-testid")');
  return String(active.result ?? '');
}

async function tabTo(testid: string): Promise<void> {
  for (let step = 0; step < 40; step += 1) {
    if ((await activeTestId()) === testid) return;
    await page.press('Tab');
  }
  assert.equal(await activeTestId(), testid);
}

async function panelText(testId: string): Promise<string> {
  return page.getByTestId(testId).evaluate((element: BrowserElement) => element.textContent ?? '');
}

async function untilPanelName(differentFrom?: string): Promise<string> {
  const deadline = Date.now() + waitDeadline();
  let last = '';
  while (Date.now() < deadline) {
    last = (await panelText('panel-name')).trim();
    if (last !== '' && last !== differentFrom) return last;
    await delay(50);
  }
  assert.notEqual(last, '');
  if (differentFrom !== undefined) assert.notEqual(last, differentFrom);
  return last;
}

function chartRead(url: string): boolean {
  return /\/api\/charts\/[^/]+\/summary(?:\?|$)/.test(url)
    || /\/api\/charts\/[^/]+\/header(?:\?|$)/.test(url)
    || /\/api\/charts\/[^/]+\/history(?:\?|$)/.test(url);
}

const FLOW_ACTIONS = ['arrive', 'seat', 'check_out'];

async function visitWhoseFooterConfirms(page: Browser): Promise<{ visit: AppointmentPayload; date: string; days: number }> {
  const shown = await liveBook(page);
  for (let days = 0; days < 8; days += 1) {
    const date = shiftDate(shown.date, days);
    const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(shown.office_id)}&date=${date}`);
    if (!response.ok) continue;
    const day = response.body as DayBookPayload;
    const visit = day.appointments.find((entry) =>
      entry.status !== 'cancelled'
      && entry.confirmation === 'unconfirmed'
      && entry.allowed_actions.includes('confirm')
      && entry.allowed_actions.every((action) => !FLOW_ACTIONS.includes(action)),
    );
    if (visit) return { visit, date, days };
  }
  throw new Error('no unconfirmed visit whose footer shows Confirm');
}

async function stepDays(page: Browser, from: string, days: number): Promise<void> {
  let shown = from;
  for (let step = 0; step < days; step += 1) {
    const next = shiftDate(shown, 1);
    await page.press(']');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', next);
    shown = next;
  }
  const deadline = Date.now() + waitDeadline();
  let last = '';
  while (Date.now() < deadline) {
    last = (await liveBook(page)).date;
    if (last === shown) return;
    await delay(50);
  }
  assert.equal(last, shown);
}

test('at 1600 by 900 the grid scroller shows 7 AM through 12 PM', async () => {
  await page.setViewport(1600, 900);
  await signIn(page);
  await page.startKeyboardOnly();
  const reading = await page.getByTestId('grid-scroller').evaluate((element: BrowserElement) => {
    const scroller = element.getBoundingClientRect();
    const head = element.querySelector('.head');
    const viewTop = head === null ? scroller.top : head.getBoundingClientRect().bottom;
    const hours = [...element.querySelectorAll('.hour')].map((node) => {
      const rect = node.getBoundingClientRect();
      return {
        text: (node.textContent ?? '').trim(),
        visible: rect.top >= viewTop - 0.5 && rect.bottom <= scroller.bottom + 0.5,
      };
    });
    return {
      scrollTop: element.scrollTop,
      clips: element.scrollHeight > element.clientHeight,
      hours,
    };
  });
  const pageBox = await page.evaluate(() => ({
    scrollHeight: document.documentElement.scrollHeight,
    innerHeight: window.innerHeight,
  }));
  assert.equal(reading.scrollTop, 0);
  assert.equal(reading.clips, true);
  assert.equal(pageBox.scrollHeight <= pageBox.innerHeight, true);
  const byText = new Map(reading.hours.map((hour) => [hour.text, hour.visible]));
  assert.equal(byText.get('7 AM'), true);
  assert.equal(byText.get('12 PM'), true);
});

test('the toolbar stays one row and the detail panel is 320px at 1280', async () => {
  await page.setViewport(1280, 800);
  await signIn(page);
  await page.startKeyboardOnly();
  const bar = await page.getByTestId('daybook-bar').evaluate((element: BrowserElement) => element.getBoundingClientRect().height);
  const panel = await page.getByTestId('side-panel').evaluate((element: BrowserElement) => element.getBoundingClientRect().width);
  assert.equal(Math.round(bar), 56);
  assert.equal(Math.round(panel), 320);
});

test('at 1280 by 800 the fourth operatory sits inside the grid and the grid does not scroll sideways', async () => {
  await page.setViewport(1280, 800);
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('panel-name')).toBeVisible();
  const fit = await page.getByTestId('grid-scroller').evaluate((element: BrowserElement) => {
    const scroller = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    const visibleLeft = scroller.left + parseFloat(style.borderLeftWidth);
    const visibleRight = scroller.right - parseFloat(style.borderRightWidth);
    const headers = [...element.querySelectorAll('[data-testid="operatory-header"]')];
    const fourth = headers[3]?.getBoundingClientRect();
    const shell = element.closest('.shell');
    const rail = shell?.querySelector('[aria-label="Day overview"]')?.getBoundingClientRect();
    const center = element.closest('.center-col')?.getBoundingClientRect();
    const panel = document.querySelector('[data-testid="side-panel"]')?.getBoundingClientRect();
    const pageBox = document.documentElement;
    return {
      headers: headers.length,
      fourthTitle: headers[3]?.querySelector('.title')?.textContent?.trim() ?? '',
      fourthLeft: fourth?.left ?? 0,
      fourthRight: fourth?.right ?? 0,
      visibleLeft,
      visibleRight,
      scrollWidth: element.scrollWidth,
      clientWidth: element.clientWidth,
      scrollLeft: element.scrollLeft,
      railWidth: rail?.width ?? 0,
      panelWidth: panel?.width ?? 0,
      gapBeforeGrid: center && rail ? center.left - rail.right : -1,
      gapBeforePanel: center && panel ? panel.left - center.right : -1,
      pageScrollWidth: pageBox.scrollWidth,
      pageClientWidth: pageBox.clientWidth,
    };
  });
  assert.equal(fit.headers, 4);
  assert.equal(fit.fourthTitle, 'Op 4');
  assert.equal(fit.scrollLeft, 0);
  assert.equal(fit.scrollWidth, fit.clientWidth);
  assert.equal(fit.pageScrollWidth, fit.pageClientWidth);
  assert.equal(Math.round(fit.railWidth), 264);
  assert.equal(Math.round(fit.panelWidth), 320);
  assert.equal(Math.round(fit.gapBeforeGrid), 16);
  assert.equal(Math.round(fit.gapBeforePanel), 16);
  assert.equal(
    Math.round(fit.fourthLeft) >= Math.round(fit.visibleLeft) && Math.round(fit.fourthRight) <= Math.round(fit.visibleRight),
    true,
    `Op 4 ${fit.fourthLeft}-${fit.fourthRight} visible ${fit.visibleLeft}-${fit.visibleRight}`,
  );
});

test('the account button shows the signed-in front desk initials FD', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const button = page.getByTestId('account-button');
  await expect(button).toHaveText('FD');
  await expect(button).toHaveAttribute('aria-label', 'Account');
  await expect(button).toHaveAttribute('title', 'Front Desk');
  const icon = await button.evaluate((element: BrowserElement) => element.querySelector('svg') !== null);
  assert.equal(icon, false);
});

test('the account button shows the signed-in clinician initials DA', async () => {
  await signInClinician(page);
  await page.startKeyboardOnly();
  const button = page.getByTestId('account-button');
  await expect(button).toHaveText('DA');
  await expect(button).toHaveAttribute('aria-label', 'Account');
  await expect(button).toHaveAttribute('title', 'Dr. Naomi Abernathy');
});

test('the account button takes its letters from the session user name', async () => {
  const token = await page.signInAs(DEMO_USERS.frontDesk);
  const read = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(read.status, 200);
  const real = (await read.json()) as { user_name: string; provider_name?: string | null };
  assert.equal(real.user_name, 'Front Desk');
  assert.equal(real.provider_name ?? null, null);
  await page.setFetchRules([
    { urlIncludes: '/api/session', method: 'GET', respond: { body: { ...real, user_name: 'Quinn Adler' } } },
  ]);
  await page.open('/');
  await page.reload();
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
  await page.startKeyboardOnly();
  const button = page.getByTestId('account-button');
  await expect(button).toHaveText('QA');
  await expect(button).toHaveAttribute('title', 'Quinn Adler');
  await expect(button).toHaveAttribute('aria-label', 'Account');
});

test('the account button shows no letters when the session user name is empty', async () => {
  const token = await page.signInAs(DEMO_USERS.frontDesk);
  const read = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(read.status, 200);
  const real = (await read.json()) as { user_name: string; server_now: string };
  assert.equal(real.user_name, 'Front Desk');
  const skewed = new Date(Date.parse(real.server_now) + 2 * 24 * 60 * 60 * 1000).toISOString();
  await page.setFetchRules([
    { urlIncludes: '/api/session', method: 'GET', respond: { body: { ...real, user_name: '', server_now: skewed } } },
  ]);
  await page.open('/');
  await page.reload();
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
  await page.startKeyboardOnly();
  await expect(page.getByTestId('clock-skew')).toContainText("This computer's clock is off by");
  const button = page.getByTestId('account-button');
  const shown = await button.evaluate((element: BrowserElement) => ({
    text: (element.textContent ?? '').trim(),
    icon: element.querySelector('svg') !== null,
  }));
  assert.equal(shown.text, '');
  assert.equal(shown.icon, true);
  await expect(button).toHaveAttribute('aria-label', 'Account');
  await expect(button).toHaveAttribute('title', 'Account');
});

test('arrow keys change the day from the mini month', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await tabTo('mini-month-day');
  const from = String((await page.evalScript('document.activeElement.getAttribute("data-date")')).result);
  const state = String((await page.evalScript('document.activeElement.getAttribute("data-state")')).result);
  assert.equal(state, 'selected');
  const next = shiftDate(from, 1);
  await page.press('ArrowRight');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', next);
  await expect(page.locator('[data-testid="mini-month-day"][data-state="selected"]')).toHaveAttribute('data-date', next);
  assert.equal(await activeTestId(), 'mini-month-day');
  assert.equal(String((await page.evalScript('document.activeElement.getAttribute("data-date")')).result), next);
});

test('the account menu asks to sign out of Prakari on q', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await tabTo('account-button');
  await page.press('Enter');
  await expect(page.getByTestId('account-sign-out')).toBeVisible();
  await page.press('q');
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Escape');
  await expect(page.getByTestId('menu-confirm')).toHaveCount(0);
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
});

test('the footer primary seats the arrived visit instead of checking it out', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'seat', 'arrived');
  assert.equal(visit.allowed_actions.includes('seat'), true);
  assert.equal(visit.allowed_actions.includes('check_out'), true);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('visit-primary')).toHaveAttribute('data-action', 'seat');
  await expect(page.locator('[data-step="waiting"]')).toHaveAttribute('data-state', 'current');
  await expect(page.locator('[data-step="booked"]')).toHaveAttribute('data-state', 'done');
  await expect(page.locator('[data-step="in-chair"]')).toHaveAttribute('data-state', 'later');
  await page.press('s');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Seated: ${visit.patient_name}`);
  await expect(page.locator('[data-step="in-chair"]')).toHaveAttribute('data-state', 'current');
  await expect(page.locator('[data-step="waiting"]')).toHaveAttribute('data-state', 'done');
});

test('the visit panel identity, chair and time keep a space on each side of the dot', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const visit = book.appointments.find(
    (entry) => entry.patient_name === 'Marisol Vega' && entry.appointment_type?.name === 'Crown / endo',
  );
  assert.ok(visit);
  assert.ok(visit.chart_number);
  assert.notEqual(visit.chart_number, visit.patient_name);
  const chairName = book.operatories.find((entry) => entry.id === visit.operatory_id)?.name ?? '';
  const typeName = visit.appointment_type?.name ?? '';
  assert.notEqual(chairName, '');
  assert.notEqual(typeName, '');
  assert.notEqual(chairName, typeName);
  const times = visitTimes(visit.starts_local, visit.ends_local, book.timezone);
  const chair = `${chairName} · ${typeName}`;
  const time = `${times.range} · ${times.minutes} min`;
  assert.equal(chair, 'Op 1 · Crown / endo');
  assert.notEqual(chair, chair.replaceAll(' · ', '·'));
  assert.notEqual(time, time.replaceAll(' · ', '·'));
  const laterClear = book.appointments.find((entry) =>
    entry.status !== 'cancelled'
    && entry.appointment_id !== visit.appointment_id
    && entry.medical_alert !== visit.medical_alert
    && entry.starts_local > visit.starts_local,
  );
  assert.ok(laterClear);
  assert.notEqual(laterClear.patient_name, visit.patient_name);
  assert.ok(visit.birth_date);
  assert.equal(visit.plan_name, 'PPO');
  assert.notEqual(visit.plan_name, 'Cigna');
  assert.equal(visit.balance_cents, 29500);
  assert.equal(visit.lab?.stage, 'received');
  assert.equal(visit.lab?.overdue, false);
  assert.equal(visit.lab?.due_on, null);
  assert.equal(visit.lab?.is_try_in, false);
  assert.deepEqual(visit.lab?.allowed_actions, []);
  assert.deepEqual(visit.alerts, [
    'Penicillin · Rash',
    'Premed · Amoxicillin 2 g, 1 hour before',
    'Anticoagulant · Warfarin',
    'ASA II',
  ]);
  if (visit.birth_date.slice(5, 10) === book.date.slice(5, 10)) {
    assert.equal(ageYears(visit.birth_date, book.date), 38);
  }
  const line = identityLine(visit, book.date);
  assert.equal(line, `38 y · DOB ${visit.birth_date} · C-1001 · PPO`);
  assert.notEqual(line, line.replaceAll(' · ', '·'));
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  assert.equal((await panelText('panel-identity')).trim(), line);
  assert.equal(await panelText('panel-chart'), visit.chart_number);
  assert.equal((await page.getByTestId('open-chart').text()).replace(/\s+/g, ' ').trim(), 'Chart Enter');
  await expect(page.getByTestId('open-chart')).toHaveAttribute('aria-keyshortcuts', 'Enter');
  assert.equal(await panelText('panel-chair'), chair);
  assert.equal(await panelText('panel-time'), time);
  assert.equal((await panelText('panel-balance')).trim(), 'Balance $295.00');
  assert.equal((await panelText('panel-balance')).trim(), balanceText(visit.balance_cents));
  assert.equal((await panelText('panel-lab')).trim(), 'Lab received');
  assert.ok(visit.lab);
  assert.equal((await panelText('panel-lab')).trim(), labText(visit.lab, book.date));
  assert.deepEqual(await page.getByTestId('panel-alert').allTextContents(), visit.alerts);
  const steps = await page.getByTestId('visit-track').evaluate((element: BrowserElement) =>
    [...element.querySelectorAll('.step-label')].map((node) => node.textContent ?? ''),
  );
  assert.deepEqual(steps, ['Booked', 'Confirmed', 'Waiting', 'In chair', 'Out']);
  await selectVisitWithKeys(page, laterClear);
  assert.equal(await panelText('panel-name'), laterClear.patient_name);
  assert.equal((await panelText('panel-identity')).trim(), identityLine(laterClear, book.date));
  if (laterClear.balance_cents === null) {
    assert.equal(await page.getByTestId('panel-balance').count(), 0);
  } else {
    assert.equal((await panelText('panel-balance')).trim(), balanceText(laterClear.balance_cents));
  }
  if (laterClear.lab === null) {
    assert.equal(await page.getByTestId('panel-lab').count(), 0);
  } else {
    assert.equal((await panelText('panel-lab')).trim(), labText(laterClear.lab, book.date));
  }
  const laterPills = alertPills(laterClear.alerts, laterClear.medical_alert);
  if (laterPills.length === 0) {
    assert.equal(await page.getByTestId('panel-alert').count(), 0);
  } else {
    assert.deepEqual(await page.getByTestId('panel-alert').allTextContents(), laterPills);
  }
});

test('the clinician panel shows Marisol age, plan, balance, received lab and allergy pills', async () => {
  await signInClinician(page);
  const book = await liveBook(page);
  const visit = book.appointments.find(
    (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001',
  );
  assert.ok(visit);
  assert.ok(visit.birth_date);
  assert.equal(visit.plan_name, 'PPO');
  assert.equal(visit.balance_cents, 29500);
  assert.equal(visit.lab?.stage, 'received');
  assert.equal(visit.lab?.overdue, false);
  assert.equal(visit.lab?.due_on, null);
  assert.equal(visit.lab?.is_try_in, false);
  assert.deepEqual(visit.lab?.allowed_actions, []);
  assert.deepEqual(visit.alerts, [
    'Penicillin · Rash',
    'Premed · Amoxicillin 2 g, 1 hour before',
    'Anticoagulant · Warfarin',
    'ASA II',
  ]);
  const line = identityLine(visit, book.date);
  assert.equal(line, `38 y · DOB ${visit.birth_date} · C-1001 · PPO`);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  assert.equal((await panelText('panel-identity')).trim(), line);
  assert.equal((await panelText('panel-balance')).trim(), 'Balance $295.00');
  assert.equal((await panelText('panel-lab')).trim(), 'Lab received');
  assert.deepEqual(await page.getByTestId('panel-alert').allTextContents(), [
    'Penicillin · Rash',
    'Premed · Amoxicillin 2 g, 1 hour before',
    'Anticoagulant · Warfarin',
    'ASA II',
  ]);
});

test('a reader without chart.view keeps the generic medical alert pill and still sees identity, balance and lab', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const book = await liveBook(page);
  const visit = book.appointments.find(
    (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001',
  );
  assert.ok(visit);
  assert.ok(visit.birth_date);
  assert.equal(visit.plan_name, 'PPO');
  assert.equal(visit.balance_cents, 29500);
  assert.equal(visit.lab?.stage, 'received');
  assert.equal(visit.lab?.overdue, false);
  assert.equal(visit.lab?.due_on, null);
  assert.equal(visit.lab?.is_try_in, false);
  assert.deepEqual(visit.lab?.allowed_actions, []);
  assert.deepEqual(visit.alerts, []);
  assert.equal(visit.medical_alert, true);
  const line = identityLine(visit, book.date);
  assert.equal(line, `38 y · DOB ${visit.birth_date} · C-1001 · PPO`);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  assert.equal((await panelText('panel-identity')).trim(), line);
  assert.equal((await panelText('panel-balance')).trim(), 'Balance $295.00');
  assert.equal((await panelText('panel-lab')).trim(), 'Lab received');
  assert.deepEqual(await page.getByTestId('panel-alert').allTextContents(), ['Medical alert']);
});

test('enter on the selected visit opens that patient chart', async () => {
  await signInClinician(page);
  const visit = (await liveBook(page)).appointments.find(
    (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001',
  );
  assert.ok(visit);
  assert.notEqual(visit.patient_name, visit.chart_number);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await page.press('Enter');
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
});

const CHART_VIEW_REFUSAL =
  'Needs chart access. Dental assistant, Dentist, Expanded-function hygienist or EFDA, Hygienist or Owner can do this.';

test('enter on the selected visit shows the chart.view refusal when the user lacks chart.view', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const book = await liveBook(page);
  const permissions = await pageJson(page, `/api/permissions?office_id=${encodeURIComponent(book.office_id)}`);
  assert.equal(permissions.ok, true);
  const payload = permissions.body as PermissionsPayload;
  assert.equal(payload.held.includes('chart.view'), false);
  assert.deepEqual(payload.holders['chart.view'], [
    'Dental assistant',
    'Dentist',
    'Expanded-function hygienist or EFDA',
    'Hygienist',
  ]);
  const visit = (await liveBook(page)).appointments.find(
    (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001',
  );
  assert.ok(visit);
  assert.notEqual(visit.patient_name, visit.chart_number);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  assert.equal((await page.getByTestId('open-chart').text()).replace(/\s+/g, ' ').trim(), 'Chart Enter');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu.getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
  await expect(page.getByTestId('menu-row-goto.chart')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-break-glass')).toBeVisible();
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await untilRequestsSettle(page);
  const reads = (await page.fetchLog())
    .slice(cursor)
    .filter((entry: FetchEntry) => chartRead(entry.url))
    .map((entry) => entry.url);
  assert.deepEqual(reads, []);
});

test('c on an unconfirmed visit confirms it', async () => {
  await signIn(page);
  const shown = await liveBook(page);
  const found = await visitWhoseFooterConfirms(page);
  assert.equal(found.visit.confirmation, 'unconfirmed');
  assert.equal(found.visit.allowed_actions.includes('confirm'), true);
  await page.startKeyboardOnly();
  await stepDays(page, shown.date, found.days);
  await selectVisitWithKeys(page, found.visit);
  assert.equal((await page.getByTestId('visit-primary').text()).replace(/\s+/g, ' ').trim(), 'Confirm C');
  await expect(page.getByTestId('visit-primary')).toHaveAttribute('data-action', 'confirm');
  await page.press('c');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: ${found.visit.patient_name}`);
  const deadline = Date.now() + waitDeadline();
  let confirmation = '';
  while (Date.now() < deadline) {
    confirmation = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === found.visit.appointment_id)?.confirmation ?? '';
    if (confirmation === 'confirmed') break;
    await delay(50);
  }
  assert.equal(confirmation, 'confirmed');
});

test('j and k select visits without reading the chart summary, header or history', async () => {
  await signIn(page);
  const visits = (await liveBook(page)).appointments.filter((entry) => entry.status !== 'cancelled');
  assert.ok(visits.length >= 2);
  await page.startKeyboardOnly();
  await untilRequestsSettle(page);
  const cursor = await page.fetchCursor();
  await page.press('j');
  const first = await untilPanelName();
  await page.press('j');
  const second = await untilPanelName(first);
  assert.notEqual(second, first);
  await page.press('k');
  const deadline = Date.now() + waitDeadline();
  let back = '';
  while (Date.now() < deadline) {
    back = (await panelText('panel-name')).trim();
    if (back === first) break;
    await delay(50);
  }
  assert.equal(back, first);
  await untilRequestsSettle(page);
  const after = (await page.fetchLog()).slice(cursor);
  const reads = after
    .filter((entry: FetchEntry) => chartRead(entry.url))
    .map((entry) => entry.url);
  assert.deepEqual(reads, []);
  const api = after
    .filter((entry: FetchEntry) => entry.url.startsWith('/api/'))
    .map((entry) => entry.url);
  assert.deepEqual(api, []);
});

test('the visit panel leaves out planned items when a procedure code matches one plan item', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const visit = book.appointments.find((entry) => entry.patient_name === 'Marisol Vega');
  assert.ok(visit);
  const read = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(book.office_id)}&date=${book.date}`);
  assert.equal(read.ok, true);
  const payload = read.body as DayBookPayload;
  const stamped = {
    ...payload,
    appointments: payload.appointments.map((entry) =>
      entry.appointment_id === visit.appointment_id ? { ...entry, procedure_codes: ['PANEL-PLAN'] } : entry,
    ),
  };
  await page.setFetchRules([
    {
      urlIncludes: `/api/day-book?office_id=${book.office_id}&date=${book.date}`,
      method: 'GET',
      respond: { body: stamped },
    },
  ]);
  await page.reload();
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
  const shown = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
  assert.ok(shown);
  assert.deepEqual(shown.procedure_codes, ['PANEL-PLAN']);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, shown);
  await expect(page.getByTestId('panel-name')).toHaveText('Marisol Vega');
  const panel = await page.getByTestId('side-panel').evaluate((element: BrowserElement) => element.textContent ?? '');
  assert.equal(panel.includes('Planned for this visit'), false);
  assert.equal(panel.includes('PANEL-PLAN'), false);
  assert.equal(panel.includes('est.'), false);
  assert.equal(await page.getByTestId('plan-line').count(), 0);
});
