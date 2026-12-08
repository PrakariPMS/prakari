import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard, type FetchEntry, type FetchRule } from './browser.ts';
import { chartIdNamed, delay, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keys-held-while-loading', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const HOLD_MS = 3000;
const PERMISSIONS_ARRIVE_LATE: FetchRule = { method: 'GET', urlIncludes: '/api/permissions', holdFirst: true, holdMs: HOLD_MS };
const NEXT_DAY_ARRIVES_LATE: FetchRule = { method: 'GET', urlIncludes: '/api/day-book', holdFirst: true, holdMs: HOLD_MS };
const PERIO_EXAMS_ARRIVE_UNTIL_RELEASED: FetchRule = {
  method: 'GET',
  urlIncludes: '/perio/exams',
  holdFirst: true,
  holdUntilReleased: true,
};
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const CHART_PATIENT = 'Marisol Vega';
const OTHER_PATIENT = 'Leilani Kahale';
const HELD_401_OFFICE = 'office-401-guard';
const UNAUTHENTICATED = { status: 401, body: { error: 'unauthenticated', message: null } };

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

async function openChartWithPermissionsHeld(): Promise<void> {
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  const chartId = await chartIdNamed(page, CHART_PATIENT);
  await page.setFetchRules([PERMISSIONS_ARRIVE_LATE]);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await page.reload();
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveCount(0);
}

async function openDayBookWithPermissionsHeld(): Promise<void> {
  await page.signInAs(DEMO_USERS.frontDesk);
  await page.setFetchRules([PERMISSIONS_ARRIVE_LATE]);
  await page.open('/');
  await page.reload();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
}

async function untilReadIsHeld(cursor: number, fragment: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.url.includes(fragment) && !entry.done)) return;
    await delay(50);
  }
  throw new Error(`${fragment} was not held`);
}

test('keys typed while the chart loads open the claims card after the load', async () => {
  await openChartWithPermissionsHeld();
  const cursor = await page.fetchCursor();
  await page.press('Control+k');
  await page.press('p');
  await page.press('m');
  await expect(page.locator(WORKING_BAR)).toHaveCount(1);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  const log = (await page.fetchLog()).slice(cursor);
  const permissions = log.findIndex((entry) => entry.url.includes('/api/permissions'));
  const claims = log.findIndex((entry) => entry.url.includes('/claims'));
  assert.ok(permissions >= 0 && claims > permissions, `claims read at ${claims}, permissions at ${permissions}`);
  assert.equal(log[permissions].done, true);
});

test('cancel keys typed while the day book reads its permissions reach the confirmation after the read', async () => {
  await openDayBookWithPermissionsHeld();
  await page.press('j');
  await page.press('Control+Space');
  await page.press('a');
  await page.press('x');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByText('Needs appointment booking access.')).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toContainText('(schedule conflict)?');
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
});

test('Esc while the chart loads drops the held keys so no menu opens after the load', async () => {
  await openChartWithPermissionsHeld();
  await page.press('Control+k');
  await page.press('p');
  await expect(page.locator(WORKING_BAR)).toHaveCount(1);
  await page.press('Escape');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  await expect(page.getByTestId('chart-patient')).toContainText(CHART_PATIENT);
  await delay(500);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
});

test('keys typed while the day book reloads for a date step run only after the reload lands', async () => {
  await page.signInAs(DEMO_USERS.frontDesk);
  await page.open('/');
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.setFetchRules([NEXT_DAY_ARRIVES_LATE]);
  const cursor = await page.fetchCursor();
  await page.press(']');
  await untilReadIsHeld(cursor, '/api/day-book');
  await page.press('Control+Space');
  await page.press('v');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toBeVisible();
  const log = (await page.fetchLog()).slice(cursor);
  assert.equal(log.filter((entry) => entry.url.includes('/api/day-book')).every((entry) => entry.done), true);
});

const TODAY_BUTTON = page.getByRole('button', { name: 'Today' });

async function focusTodayWhileReloadIsHeld(): Promise<void> {
  await page.signInAs(DEMO_USERS.frontDesk);
  await page.open('/');
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.press(']');
  await TODAY_BUTTON.matches('result.found && !result.node.disabled');
  await TODAY_BUTTON.evaluate((element: { focus(): void }) => element.focus());
  await page.setFetchRules([NEXT_DAY_ARRIVES_LATE]);
  const cursor = await page.fetchCursor();
  await page.press(']');
  await untilReadIsHeld(cursor, '/api/day-book');
}

async function focusedLabel(): Promise<string> {
  return String((await page.evalScript('document.activeElement?.textContent?.trim() ?? ""')).result);
}

test('Enter on the focused Today button during a day-book reload returns to today', async () => {
  await focusTodayWhileReloadIsHeld();
  await page.press('Enter');
  await TODAY_BUTTON.matches('result.found && result.node.disabled');
});

test('Tab during a day-book reload moves focus off the Today button', async () => {
  await focusTodayWhileReloadIsHeld();
  assert.equal(await focusedLabel(), 'Today');
  await page.press('Tab');
  await delay(300);
  assert.notEqual(await focusedLabel(), 'Today');
});

async function markEveryPerioExamInError(chartId: string): Promise<void> {
  const base = `/api/charts/${encodeURIComponent(chartId)}`;
  const day = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const listed = await pageJson(page, `${base}/perio/exams?on=${day}`);
  for (const exam of listed.body as Array<{ id: string; status: string }>) {
    if (exam.status === 'entered_in_error') continue;
    const command = { command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' };
    await pageJson(page, `${base}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
  }
}

async function probeAt(tooth: number, site: string): Promise<void> {
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), `${tooth} ${site.toLowerCase()}`);
  await page.press('Enter');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

test('perio digits typed on a grid cell while the chart reloads after a reading post land in the grid after the reload', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, CHART_PATIENT);
  await openChartAsClinician(page, CHART_PATIENT);
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  try {
    await probeAt(3, 'DB');
    await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
    await page.setFetchRules([PERIO_EXAMS_ARRIVE_UNTIL_RELEASED]);
    const cursor = await page.fetchCursor();
    await page.press('3');
    await untilReadIsHeld(cursor, '/perio/exams');
    await page.press('4');
    await page.press('5');
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '3');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '4');
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '5');
  } finally {
    await page.releaseHold();
    await markEveryPerioExamInError(chartId);
  }
});

async function seedTodayPerioExam(chartId: string): Promise<void> {
  const day = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_perio_readings',
          input: {
            chart_id: chartId,
            exam_on: day,
            entries: [{ teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 3, bleeding: null }],
          },
        },
      ],
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function markTodayPerioExamsInError(chartId: string): Promise<void> {
  const base = `/api/charts/${encodeURIComponent(chartId)}`;
  const day = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const listed = await pageJson(page, `${base}/perio/exams?on=${day}`);
  for (const exam of listed.body as Array<{ id: string; exam_on: string; status: string }>) {
    if (exam.exam_on !== day || exam.status === 'entered_in_error') continue;
    const command = { command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' };
    await pageJson(page, `${base}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
  }
}

async function waitForLog(description: string, match: (log: FetchEntry[]) => boolean): Promise<FetchEntry[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    if (match(log)) return log;
    await delay(50);
  }
  throw new Error(`timed out waiting for ${description}`);
}

async function switchChartHash(chartId: string): Promise<void> {
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(chartId)}`)}`);
}

function heldOfficeVisitRules(chartId: string): FetchRule[] {
  return [
    {
      method: 'GET',
      urlIncludes: `/charts/${chartId}/today-visit`,
      respond: {
        status: 200,
        body: { appointment_id: 'visit-401', office_id: HELD_401_OFFICE, chart_id: chartId, provider_segments: [] },
      },
    },
    {
      method: 'GET',
      urlIncludes: `/api/permissions?office_id=${HELD_401_OFFICE}`,
      holdFirst: true,
      holdUntilReleased: true,
      respond: UNAUTHENTICATED,
    },
  ];
}

test('opening a chart runs its perio exam list and permissions reads alongside chart state without issuing the exam read early', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, CHART_PATIENT);
  await seedTodayPerioExam(chartId);
  try {
    await page.setFetchRules([{ method: 'GET', urlIncludes: `/charts/${chartId}/state`, holdFirst: true, holdUntilReleased: true }]);
    await page.open(`/#chart=${encodeURIComponent(chartId)}`);
    await page.reload();
    const log = await waitForLog('perio exams list and permissions reads after held /state', (entries) => {
      const stateIndex = entries.findIndex((entry) => entry.url.includes(`/charts/${chartId}/state`));
      if (stateIndex < 0 || entries[stateIndex].done) return false;
      const afterState = entries.slice(stateIndex + 1);
      const examListDone = afterState.some((entry) => entry.url.includes(`/charts/${chartId}/perio/exams?on=`) && entry.done);
      const permissions = afterState.filter((entry) => entry.url.includes('/api/permissions'));
      return examListDone && permissions.length >= 1;
    });
    const stateIndex = log.findIndex((entry) => entry.url.includes(`/charts/${chartId}/state`));
    assert.equal(log[stateIndex].done, false);
    assert.equal(
      log.some((entry) => entry.url.includes('/perio/exams/')),
      false,
      'perio exam read must not start before round 2 completes',
    );
    await expect(page.getByTestId('chart-patient')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('chart-patient')).toHaveText(CHART_PATIENT);
    const settled = await waitForLog('perio exam read after release', (entries) =>
      entries.some((entry) => entry.url.includes(`/charts/${chartId}/perio/exams/`) && entry.done),
    );
    assert.equal(
      settled.some((entry) => entry.url.includes(`/charts/${chartId}/perio/exams/`) && entry.done),
      true,
    );
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
    await markTodayPerioExamsInError(chartId);
  }
});

test('a 401 on a held chart permissions read after switching charts leaves the user signed in on the new chart', async () => {
  await signInClinician(page);
  const chartA = await chartIdNamed(page, CHART_PATIENT);
  const chartB = await chartIdNamed(page, OTHER_PATIENT);
  await page.evalScript('globalThis.__samePage = true');
  try {
    await page.setFetchRules(heldOfficeVisitRules(chartA));
    const cursor = await page.fetchCursor();
    await switchChartHash(chartA);
    await untilReadIsHeld(cursor, `/api/permissions?office_id=${HELD_401_OFFICE}`);
    await switchChartHash(chartB);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
    await page.releaseHold();
    await untilRequestsSettle(page);
    const failed = (await page.fetchLog())
      .slice(cursor)
      .find((entry) => entry.url.includes(`/api/permissions?office_id=${HELD_401_OFFICE}`));
    assert.ok(failed);
    assert.equal(failed.done, true);
    assert.equal(failed.status, 401);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
    await expect(demoRole(page, 'Front desk')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__samePage === true')).result, true);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a 401 on the chart office permissions read signs the user out', async () => {
  await signInClinician(page);
  const chartA = await chartIdNamed(page, CHART_PATIENT);
  try {
    await page.setFetchRules(heldOfficeVisitRules(chartA));
    const cursor = await page.fetchCursor();
    await switchChartHash(chartA);
    await waitForLog('held office permissions and settled sibling reads', (entries) => {
      const slice = entries.slice(cursor);
      const held = slice.some((entry) => entry.url.includes(`/api/permissions?office_id=${HELD_401_OFFICE}`) && !entry.done);
      const stateDone = slice.some((entry) => entry.url.includes(`/charts/${chartA}/state`) && entry.done);
      const examsDone = slice.some((entry) => entry.url.includes(`/charts/${chartA}/perio/exams?on=`) && entry.done);
      const otherPermissionsDone = slice.some(
        (entry) => entry.url.includes('/api/permissions') && !entry.url.includes(HELD_401_OFFICE) && entry.done,
      );
      return held && stateDone && examsDone && otherPermissionsDone;
    });
    await page.setFetchRules([{ method: 'GET', urlIncludes: '/api/session', respond: UNAUTHENTICATED }]);
    await page.releaseHold();
    await expect(demoRole(page, 'Front desk')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveCount(0);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('switching charts during round 1, round 2 or round 3 drops the earlier load before its next round or commit', async () => {
  await signInClinician(page);
  const chartA = await chartIdNamed(page, CHART_PATIENT);
  const chartB = await chartIdNamed(page, OTHER_PATIENT);
  await seedTodayPerioExam(chartA);
  try {
    await page.setFetchRules([{ method: 'GET', urlIncludes: `/charts/${chartA}/stops`, holdFirst: true, holdUntilReleased: true }]);
    let cursor = await page.fetchCursor();
    await switchChartHash(chartA);
    await untilReadIsHeld(cursor, `/charts/${chartA}/stops`);
    await switchChartHash(chartB);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
    await page.releaseHold();
    await untilRequestsSettle(page);
    assert.equal(
      (await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(`/charts/${chartA}/state`)),
      false,
      'stale round 1 must not start round 2',
    );
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);

    await page.setFetchRules([{ method: 'GET', urlIncludes: `/charts/${chartA}/state`, holdFirst: true, holdUntilReleased: true }]);
    cursor = await page.fetchCursor();
    await switchChartHash(chartA);
    await untilReadIsHeld(cursor, `/charts/${chartA}/state`);
    await switchChartHash(chartB);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
    await page.releaseHold();
    await untilRequestsSettle(page);
    assert.equal(
      (await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(`/charts/${chartA}/perio/exams/`)),
      false,
      'stale round 2 must not start round 3',
    );
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);

    await page.setFetchRules([
      { method: 'GET', urlIncludes: `/charts/${chartA}/perio/exams/`, holdFirst: true, holdUntilReleased: true },
    ]);
    cursor = await page.fetchCursor();
    await switchChartHash(chartA);
    await untilReadIsHeld(cursor, `/charts/${chartA}/perio/exams/`);
    await switchChartHash(chartB);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
    await page.releaseHold();
    await untilRequestsSettle(page);
    await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
    await markTodayPerioExamsInError(chartA);
  }
});
