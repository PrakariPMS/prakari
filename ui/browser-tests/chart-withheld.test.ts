import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

import type {
  ChartNotePayload,
  ChartSummaryPayload,
  ChartVisitPayload,
  OfficePayload,
  PermissionsPayload,
  SessionPayload,
} from '../src/lib/api/types.ts';
import { visitChip, visitText } from '../src/lib/chart/banner.ts';
import { PERIO_NOT_AVAILABLE } from '../src/lib/chart/perioSummary.ts';
import { PLAN_NOT_AVAILABLE } from '../src/lib/chart/planCard.ts';
import { Browser, expectLocator as expect, guard, PERMISSIONS_PROBE, type FetchEntry, type FetchRule } from './browser.ts';
import { commandIdsOf, differentId, officeLocal, pageJson, requestJson, resizeChartViewport, typeText } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, settledPostsTo, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { internalError } from './stubs.ts';

const WITHHELD_TOAST = 'This sign-in does not hold chart.view, so the chart was not opened.';
const BREAK_GLASS_TOAST = `${WITHHELD_TOAST} Break glass from the patient menu to open it.`;
const MARISOL = 'Marisol Vega';
const OTHER_PATIENT = 'Leilani Kahale';
const EMPTY_PATIENT = 'Noor Abdelrahman';
const BREAK_GLASS_NOTE = 'Patient called about today chart';
const ROUND1_NON_HEADER_SUFFIXES = [
  '/stops',
  '/plan-version',
  '/entries',
  '/procedure-codes',
  '/planned-items',
  '/today-visit',
  '/notes',
  '/history',
  '/summary',
] as const;
const ROUND1_SIBLINGS_AFTER_STOPS = ROUND1_NON_HEADER_SUFFIXES.filter((suffix) => suffix !== '/stops');

const page = new Browser('prakari-chart-withheld', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

type PatientTarget = { patientId: string; chartId: string };

async function lookupPatient(name: string): Promise<PatientTarget> {
  const token = await page.signInAs(DEMO_USERS.clinician);
  const response = await page.request(`/api/people?q=${encodeURIComponent(name)}`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(response.ok, true);
  const rows = (await response.json()) as Array<{ patient_id: string; chart_id: string | null; display_name: string }>;
  const match = rows.find((row) => row.display_name.startsWith(name) && row.chart_id !== null);
  assert.ok(match?.chart_id);
  return { patientId: match.patient_id, chartId: match.chart_id };
}

function chartRequests(log: FetchEntry[]): string[] {
  return log.filter((entry) => entry.url.includes('/api/charts/')).map((entry) => `${entry.status} ${entry.method} ${entry.url}`);
}

function forbiddenRequests(log: FetchEntry[]): string[] {
  return log.filter((entry) => entry.status === 403).map((entry) => `${entry.status} ${entry.method} ${entry.url}`);
}

async function waitForLog(description: string, match: (log: FetchEntry[]) => boolean): Promise<FetchEntry[]> {
  const deadline = Date.now() + 8_000;
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    if (match(log)) return log;
    await delay(50);
  }
  throw new Error(`timed out waiting for ${description}`);
}

for (const [roleName, userId] of [
  ['Outside accountant', DEMO_USERS.outsideAccountant],
  ['Technical support', DEMO_USERS.technicalSupport],
] as const) {
  test(`${roleName} opening a chart by URL hash or menu sends no chart read, shows the status toast, rewrites the hash and stays put on reload`, async () => {
    const target = await lookupPatient(MARISOL);
    await page.signInAs(userId);
    await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
    await expect(page.getByTestId('registration-toast')).toHaveText(WITHHELD_TOAST);
    await expect(page.getByTestId('registration-toast')).toHaveAttribute('role', 'status');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('schedule-view-notice')).toBeVisible();
    await untilRequestsSettle(page);
    assert.deepEqual(chartRequests(await page.fetchLog()), []);
    assert.deepEqual(forbiddenRequests(await page.fetchLog()), []);
    const hash = String(await page.evaluate(() => window.location.hash));
    assert.equal(hash.includes('chart='), false, `expected hash without chart=, got ${hash}`);

    await page.reload();
    await expect(page.getByTestId('schedule-view-notice')).toBeVisible();
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(chartRequests(await page.fetchLog()), []);
    assert.deepEqual(forbiddenRequests(await page.fetchLog()), []);

    await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(target.chartId)}`)}`);
    await expect(page.getByTestId('registration-toast')).toHaveText(WITHHELD_TOAST);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(chartRequests(await page.fetchLog()), []);
    const hashAfter = String(await page.evaluate(() => window.location.hash));
    assert.equal(hashAfter.includes('chart='), false, `expected hash without chart=, got ${hashAfter}`);

    if (userId !== DEMO_USERS.technicalSupport) {
      await page.waitUntilAll([PERMISSIONS_PROBE], 'permissions loaded');
      await page.press('/');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), MARISOL);
      await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(MARISOL) })).toBeVisible();
      await page.press('Enter');
      await expect(page.getByTestId('current-patient-name')).toHaveText(MARISOL);
      await pressSequence(page, ['Control+Space', 'p']);
      await expect(page.getByTestId('menu-row-patient.chart')).toHaveClass(/dimmed/);
      await page.press('c');
      await expect(page.getByTestId('chart')).toHaveCount(0);
      await expect(page.getByRole('alert')).toHaveCount(0);
      await untilRequestsSettle(page);
      assert.deepEqual(chartRequests(await page.fetchLog()), []);
    }
  });
}

test('Technical support without patient.view skips reading the patient on a patient hash and shows the unreadable patient chip', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.technicalSupport);
  await page.open(`/#patient=${encodeURIComponent(target.patientId)}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', target.patientId);
  await expect(page.getByTestId('current-patient-name')).toHaveText('Patient');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await untilRequestsSettle(page);
  const patientReads = (await page.fetchLog()).filter((entry) => entry.url.includes('/api/patients/'));
  assert.deepEqual(patientReads, []);
  assert.deepEqual(forbiddenRequests(await page.fetchLog()), []);
});

for (const [roleName, userId] of [
  ['Billing', DEMO_USERS.billing],
  ['Office manager', DEMO_USERS.manager],
] as const) {
  test(`${roleName} with breakglass.use and no chart.view probes only the header, bounces with the break-glass sentence and leaves no alert`, async () => {
    const target = await lookupPatient(MARISOL);
    await page.signInAs(userId);
    await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
    await expect(page.getByTestId('registration-toast')).toHaveText(BREAK_GLASS_TOAST);
    await expect(page.getByTestId('registration-toast')).toHaveAttribute('role', 'status');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await untilRequestsSettle(page);
    const reads = chartRequests(await page.fetchLog());
    assert.equal(reads.length, 1, `expected only header probe, got ${JSON.stringify(reads)}`);
    assert.match(reads[0], new RegExp(`^403 GET .*/api/charts/${target.chartId}/header$`));
    assert.deepEqual(forbiddenRequests(await page.fetchLog()), reads);
    const hash = String(await page.evaluate(() => window.location.hash));
    assert.equal(hash.includes('chart='), false, `expected hash without chart=, got ${hash}`);
  });
}

test('stock Front desk bounces after one refused header probe, then opens the full chart after breaking glass through the patient menu', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.stockFrontDesk);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await expect(page.getByTestId('registration-toast')).toHaveText(BREAK_GLASS_TOAST);
  await expect(page.getByTestId('registration-toast')).toHaveAttribute('role', 'status');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await untilRequestsSettle(page);
  const probeReads = chartRequests(await page.fetchLog());
  assert.equal(probeReads.length, 1, `expected only header probe, got ${JSON.stringify(probeReads)}`);
  assert.match(probeReads[0], new RegExp(`^403 GET .*/api/charts/${target.chartId}/header$`));
  assert.deepEqual(forbiddenRequests(await page.fetchLog()), probeReads);

  await page.reload();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  assert.deepEqual(chartRequests(await page.fetchLog()), []);

  const dayBookCursor = await page.fetchCursor();
  await page.getByRole('button', { name: new RegExp(`^${MARISOL},`) }).click();
  await page.getByTestId('open-chart').click();
  await expect(page.getByTestId('registration-toast')).toHaveText(BREAK_GLASS_TOAST);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await untilRequestsSettle(page);
  const buttonReads = chartRequests((await page.fetchLog()).slice(dayBookCursor));
  assert.equal(buttonReads.length, 1, `expected only header probe from open-chart button, got ${JSON.stringify(buttonReads)}`);
  assert.match(buttonReads[0], new RegExp(`^403 GET .*/api/charts/${target.chartId}/header$`));

  await page.press('/');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), MARISOL);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(MARISOL) })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('current-patient-name')).toHaveText(MARISOL);

  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-row-patient.chart')).toHaveClass(/dimmed/);
  await page.press('c');
  await expect(page.getByTestId('menu-row-break-glass')).toHaveCount(1);
  const glassKey = String(
    (await page.evalScript(`document.querySelector('[data-testid="menu-row-break-glass"] kbd')?.textContent?.trim().toLowerCase() ?? ''`)).result,
  );
  assert.notEqual(glassKey, '');
  await pressSequence(page, [glassKey, 'p']);
  await expect(page.getByTestId('menu-title')).toHaveText('Note');
  await page.pressText(BREAK_GLASS_NOTE);
  await page.press('Enter');
  await expect(page.getByTestId('appointment-toast')).toContainText('Break glass open until');

  await page.setFetchRules([
    { method: 'GET', urlIncludes: `/api/charts/${target.chartId}/header`, holdFirst: true, holdUntilReleased: true },
  ]);
  try {
    const openCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'c']);
    const heldProbe = await waitForLog('held header probe before round 1 for break-glass user', (entries) =>
      entries.slice(openCursor).some((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`) && !entry.done),
    );
    const heldChartReads = heldProbe.slice(openCursor).filter((entry) => entry.url.includes('/api/charts/'));
    assert.equal(
      heldChartReads.length,
      1,
      `expected only /header in flight before probe resolves, got ${JSON.stringify(chartRequests(heldChartReads))}`,
    );
    assert.match(heldChartReads[0].url, new RegExp(`/api/charts/${target.chartId}/header$`));
    assert.equal(heldChartReads[0].done, false);
    await expect(page.getByTestId('chart-patient')).toHaveCount(0);
    const stillHeldChartReads = (await page.fetchLog()).slice(openCursor).filter((entry) => entry.url.includes('/api/charts/'));
    assert.equal(
      stillHeldChartReads.length,
      1,
      `expected round 1 to wait for held /header probe, got ${JSON.stringify(chartRequests(stillHeldChartReads))}`,
    );
    assert.equal(stillHeldChartReads[0].done, false);

    await page.releaseHold();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
    await expect(page.getByTestId('notes-card')).toBeVisible();
    await expect(page.getByTestId('history-card')).toBeVisible();
    await expect(page.getByTestId('plan-card')).toBeVisible();
    await expect(page.getByTestId('glance-card')).toBeVisible();
    await expect(page.getByRole('alert')).toHaveCount(0);
    await untilRequestsSettle(page);
    const afterOpen = (await page.fetchLog()).slice(openCursor);
    const chartAfterOpen = afterOpen.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/`));
    assert.match(chartAfterOpen[0].url, new RegExp(`/api/charts/${target.chartId}/header$`));
    assert.equal(chartAfterOpen[0].done, true);
    assert.equal(chartAfterOpen[0].status, 200);
    assert.equal(chartAfterOpen.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`)).length, 1);
    for (const suffix of ROUND1_NON_HEADER_SUFFIXES) {
      assert.equal(
        chartAfterOpen.slice(1).some((entry) => entry.url.includes(`/api/charts/${target.chartId}${suffix}`) && entry.status === 200),
        true,
        `expected ${suffix} to run after the header probe`,
      );
    }
    assert.deepEqual(forbiddenRequests(afterOpen), []);
    assert.equal(afterOpen.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/notes`) && entry.status === 200), true);
    assert.equal(afterOpen.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`) && entry.status === 200), true);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('Treatment coordinator without note.view opens the chart without sending a notes read and keeps the notes card hidden', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.treatmentCoordinator);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await untilRequestsSettle(page);
  const log = await page.fetchLog();
  assert.equal(log.some((entry) => entry.url.includes('/notes')), false);
  assert.equal(log.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`) && entry.status === 200), true);
  assert.deepEqual(forbiddenRequests(log), []);
});

test('a clinician holding schedule.view sees a blank next-visit figure and no next-visit footer line when next_visit_withheld is true', async () => {
  const target = await lookupPatient(MARISOL);
  const token = await page.signInAs(DEMO_USERS.clinician);
  const summaryResponse = await page.request(`/api/charts/${encodeURIComponent(target.chartId)}/summary`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(summaryResponse.ok, true);
  const realSummary = (await summaryResponse.json()) as ChartSummaryPayload;
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/summary`,
      respond: { status: 200, body: { ...realSummary, next_visit: null, next_visit_withheld: true } },
    },
  ]);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('');
  await expect(page.getByTestId('glance-book')).toHaveCount(0);
  await expect(page.getByTestId('plan-footer')).toBeVisible();
  await expect(page.locator('[data-testid="plan-footer"] [data-key="next-visit"]')).toHaveCount(0);
  await expect(page.getByTestId('plan-footer')).not.toContainText('No next visit booked');
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('a clinician holding schedule.view sees no visit chip when visit_withheld is true and No visit today when it is false', async () => {
  const target = await lookupPatient(MARISOL);
  const token = await page.signInAs(DEMO_USERS.clinician);
  const summaryResponse = await page.request(`/api/charts/${encodeURIComponent(target.chartId)}/summary`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(summaryResponse.ok, true);
  const realSummary = (await summaryResponse.json()) as ChartSummaryPayload;
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/summary`,
      respond: { status: 200, body: { ...realSummary, visit: null, visit_withheld: true } },
    },
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/today-visit`,
      respond: { status: 200, body: null },
    },
  ]);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('banner-visit')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);

  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/summary`,
      respond: { status: 200, body: { ...realSummary, visit: null, visit_withheld: false } },
    },
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/today-visit`,
      respond: { status: 200, body: null },
    },
  ]);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('banner-visit')).toHaveText('No visit today');
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('a chart.view session without schedule.view sends no today-visit read and hides the visit lines', async () => {
  const target = await lookupPatient(EMPTY_PATIENT);
  const token = await page.signInAs(DEMO_USERS.clinician);
  const sessionResponse = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(sessionResponse.ok, true);
  const realSession = (await sessionResponse.json()) as SessionPayload;
  const summaryResponse = await page.request(`/api/charts/${encodeURIComponent(target.chartId)}/summary`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(summaryResponse.ok, true);
  const realSummary = (await summaryResponse.json()) as ChartSummaryPayload;
  const withoutSchedule: SessionPayload = {
    ...realSession,
    held_anywhere: realSession.held_anywhere.filter((permission) => permission !== 'schedule.view'),
  };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/session', respond: { status: 200, body: withoutSchedule } },
    { method: 'GET', urlIncludes: '/api/permissions', dropHeldPermission: 'schedule.view' },
    {
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/summary`,
      respond: { status: 200, body: { ...realSummary, visit: null, visit_withheld: true, next_visit: null, next_visit_withheld: true, recall: null } },
    },
  ]);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(EMPTY_PATIENT);
  await expect(page.getByTestId('banner-visit')).toHaveCount(0);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('');
  await expect(page.getByTestId('plan-footer')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await untilRequestsSettle(page);
  const log = await page.fetchLog();
  assert.equal(log.some((entry) => entry.url.includes('/today-visit')), false);
  assert.deepEqual(forbiddenRequests(log), []);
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
    await pageJson(page, `${base}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' }],
      },
    });
  }
}

test('Dentist opens the chart in three rounds with the same requests as main and no extra header probe', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  const officesResponse = await pageJson(page, '/api/offices');
  assert.equal(officesResponse.ok, true);
  const officeCount = (officesResponse.body as Array<{ id: string }>).length;
  assert.ok(officeCount >= 1);
  const expectedRound2Permissions = 1 + officeCount;
  await seedTodayPerioExam(target.chartId);
  await page.setFetchRules([
    { method: 'GET', urlIncludes: `/api/charts/${target.chartId}/stops`, holdFirst: true, holdUntilReleased: true },
  ]);
  try {
    await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
    await page.reload();
    const round1 = await waitForLog('round 1 sibling reads alongside held /stops', (entries) => {
      const stopsIndex = entries.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/stops`));
      if (stopsIndex < 0 || entries[stopsIndex].done) return false;
      const afterStops = entries.slice(stopsIndex + 1);
      return (
        entries.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`)) &&
        ROUND1_SIBLINGS_AFTER_STOPS.every((suffix) => afterStops.some((entry) => entry.url.includes(`/api/charts/${target.chartId}${suffix}`)))
      );
    });
    const stopsIndex = round1.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/stops`));
    const beforeStops = round1.slice(0, stopsIndex);
    const afterStops = round1.slice(stopsIndex + 1);
    assert.equal(round1[stopsIndex].done, false);
    assert.deepEqual(
      chartRequests(beforeStops),
      [],
      'no chart request may start or complete before the round-1 batch begins with /stops',
    );
    assert.equal(
      afterStops.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`)).length,
      1,
      'header read must start inside the round-1 batch alongside held /stops, not as a preceding probe',
    );
    assert.equal(round1.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`)).length, 1);
    assert.equal(round1.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/state`)), false);
    assert.equal(round1.some((entry) => entry.url.includes('/perio/exams')), false);
    assert.equal(round1.some((entry) => entry.url.includes('/api/permissions')), false);
    await page.releaseHold();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
    await expect(page.getByTestId('notes-card')).toBeVisible();
    await untilRequestsSettle(page);
    const full = await page.fetchLog();
    assert.equal(full.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`)).length, 1);
    assert.equal(full.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/perio/exams/`) && entry.status === 200), true);
    assert.deepEqual(forbiddenRequests(full), []);

    await page.setFetchRules([
      { method: 'GET', urlIncludes: `/api/charts/${target.chartId}/header`, holdFirst: true, holdUntilReleased: true },
    ]);
    await page.reload();
    const round1HeldHeader = await waitForLog('round 1 sibling reads completing while /header is held', (entries) => {
      const header = entries.find((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`));
      if (!header || header.done) return false;
      return ROUND1_NON_HEADER_SUFFIXES.every((suffix) =>
        entries.some((entry) => entry.url.includes(`/api/charts/${target.chartId}${suffix}`) && entry.done),
      );
    });
    const heldHeader = round1HeldHeader.find((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`));
    assert.ok(heldHeader);
    assert.equal(heldHeader.done, false);
    assert.equal(round1HeldHeader.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/state`)), false);
    assert.equal(round1HeldHeader.some((entry) => entry.url.includes('/perio/exams')), false);
    assert.equal(round1HeldHeader.some((entry) => entry.url.includes('/api/permissions')), false);
    await page.releaseHold();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);

    await page.setFetchRules([
      { method: 'GET', urlIncludes: `/api/charts/${target.chartId}/state`, holdFirst: true, holdUntilReleased: true },
    ]);
    await page.reload();
    const round2 = await waitForLog('round 2 sibling reads alongside held /state', (entries) => {
      const stateIndex = entries.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/state`));
      if (stateIndex < 0 || entries[stateIndex].done) return false;
      const afterState = entries.slice(stateIndex + 1);
      const examsDone = afterState.some((entry) => entry.url.includes('/perio/exams?on=') && entry.done);
      const permsDone = afterState.filter((entry) => entry.url.includes('/api/permissions') && entry.done).length;
      return examsDone && permsDone >= expectedRound2Permissions;
    });
    const stateIndex = round2.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/state`));
    assert.equal(
      round2.slice(stateIndex + 1).filter((entry) => entry.url.includes('/api/permissions')).length,
      expectedRound2Permissions,
      'round 2 should send the office permissions read and the any-office fan-out',
    );
    assert.equal(round2.some((entry) => entry.url.includes('/perio/exams/')), false);
    await page.releaseHold();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
    const settled = await waitForLog('round 3 perio exam read after release', (entries) =>
      entries.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/perio/exams/`) && entry.done),
    );
    assert.equal(settled.some((entry) => entry.url.includes(`/api/charts/${target.chartId}/perio/exams/`) && entry.status === 200), true);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
    await markTodayPerioExamsInError(target.chartId);
  }
});

test('a late header probe refusal after leaving the chart for the day book changes nothing on screen', async () => {
  const target = await lookupPatient(OTHER_PATIENT);
  await page.signInAs(DEMO_USERS.stockFrontDesk);
  await page.open('/');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.setFetchRules([
    { method: 'GET', urlIncludes: `/api/charts/${target.chartId}/header`, holdFirst: true, holdUntilReleased: true },
  ]);
  try {
    const cursor = await page.fetchCursor();
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(target.chartId)}`)}`);
    await waitForLog('held header probe', (entries) =>
      entries.slice(cursor).some((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`) && !entry.done),
    );
    await page.evalScript('window.location.hash = ""');
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await expect(page.getByTestId('chart')).toHaveCount(0);
    await page.releaseHold();
    await untilRequestsSettle(page);
    const probe = (await page.fetchLog())
      .slice(cursor)
      .find((entry) => entry.url.includes(`/api/charts/${target.chartId}/header`));
    assert.ok(probe);
    assert.equal(probe.done, true);
    assert.equal(probe.status, 403);
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByRole('alert')).toHaveCount(0);
    assert.equal(String(await page.evaluate(() => window.location.hash)), '');
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

async function openBreakGlassWindow(patientId: string): Promise<void> {
  const response = await pageJson(page, `/api/patients/${encodeURIComponent(patientId)}/break-glass`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      reason_code: 'patient_on_phone',
      reason_text: BREAK_GLASS_NOTE,
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

function chartApiPaths(log: FetchEntry[], chartId: string): string[] {
  const marker = `/api/charts/${chartId}/`;
  return log
    .filter((entry) => entry.url.includes(marker))
    .map((entry) => {
      const parsed = new URL(entry.url, 'http://localhost');
      return `${entry.method} ${parsed.pathname}`;
    });
}

function parsedPermissions(log: FetchEntry[]): PermissionsPayload[] {
  return log
    .filter((entry) => entry.url.includes('/api/permissions') && entry.done && entry.ok && entry.responseBody !== '')
    .map((entry) => JSON.parse(entry.responseBody) as PermissionsPayload);
}

test('Dentist holding every role permission sends the same chart load requests in the same order with and without a break-glass window', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.clinician);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toBeVisible();
  await untilRequestsSettle(page);

  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toBeVisible();
  await untilRequestsSettle(page);
  const withoutLog = await page.fetchLog();
  const withoutPerms = parsedPermissions(withoutLog);
  assert.ok(withoutPerms.length >= 1);
  assert.equal(
    withoutPerms.some((payload) => payload.break_glass_patients.includes(target.patientId)),
    false,
    'expected no break-glass window before opening one',
  );
  const withoutPaths = chartApiPaths(withoutLog, target.chartId);
  const prefix = `/api/charts/${target.chartId}`;
  assert.deepEqual(withoutPaths.slice(0, 13), [
    `GET ${prefix}/stops`,
    `GET ${prefix}/plan-version`,
    `GET ${prefix}/entries`,
    `GET ${prefix}/procedure-codes`,
    `GET ${prefix}/planned-items`,
    `GET ${prefix}/today-visit`,
    `GET ${prefix}/header`,
    `GET ${prefix}/notes`,
    `GET ${prefix}/history`,
    `GET ${prefix}/prescriptions`,
    `GET ${prefix}/summary`,
    `GET ${prefix}/state`,
    `GET ${prefix}/perio/exams`,
  ]);
  assert.deepEqual(forbiddenRequests(withoutLog), []);

  await openBreakGlassWindow(target.patientId);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toBeVisible();
  await expect(page.getByTestId('chart-banner')).not.toContainText('Break glass');
  await untilRequestsSettle(page);
  const withLog = await page.fetchLog();
  const withPerms = parsedPermissions(withLog);
  assert.ok(withPerms.length >= 1);
  assert.equal(
    withPerms.some((payload) => payload.break_glass_patients.includes(target.patientId)),
    true,
    'expected open break-glass window on permissions payload',
  );
  const withPaths = chartApiPaths(withLog, target.chartId);
  assert.deepEqual(withPaths, withoutPaths);
  assert.equal(
    withLog.filter((entry) => entry.url.includes('/api/permissions')).length,
    withoutLog.filter((entry) => entry.url.includes('/api/permissions')).length,
  );
  assert.deepEqual(forbiddenRequests(withLog), []);
});

test('Treatment coordinator sees a patient notes after opening a break-glass window, keeps keys held while the post-round-2 notes read is in flight, and sends no notes read for another patient', async () => {
  const marisol = await lookupPatient(MARISOL);
  const other = await lookupPatient(OTHER_PATIENT);
  const clinicianToken = await page.signInAs(DEMO_USERS.clinician);
  const notesResponse = await page.request(`/api/charts/${encodeURIComponent(marisol.chartId)}/notes`, {
    headers: { cookie: `session=${clinicianToken}` },
  });
  assert.equal(notesResponse.ok, true);
  const realNotes = (await notesResponse.json()) as ChartNotePayload[];
  assert.ok(realNotes.length >= 1, 'expected seeded note on Marisol Vega');
  const expectedNoteBody = realNotes[realNotes.length - 1].body;

  await page.signInAs(DEMO_USERS.treatmentCoordinator);
  await page.open(`/#chart=${encodeURIComponent(marisol.chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toHaveCount(0);
  await untilRequestsSettle(page);
  const beforeWindowLog = await page.fetchLog();
  assert.equal(beforeWindowLog.some((entry) => entry.url.includes('/notes')), false);
  assert.deepEqual(forbiddenRequests(beforeWindowLog), []);

  await openBreakGlassWindow(marisol.patientId);
  await page.setFetchRules([
    { method: 'GET', urlIncludes: `/api/charts/${marisol.chartId}/notes`, holdFirst: true, holdUntilReleased: true },
  ]);
  try {
    await page.reload();
    const whileHeld = await waitForLog('post-round-2 /notes read held in flight', (entries) =>
      entries.some((entry) => entry.url.includes(`/api/charts/${marisol.chartId}/notes`) && !entry.done),
    );
    const heldNotesIndex = whileHeld.findIndex((entry) => entry.url.includes(`/api/charts/${marisol.chartId}/notes`));
    const permsBeforeNotes = whileHeld.slice(0, heldNotesIndex).filter((entry) => entry.url.includes('/api/permissions'));
    assert.ok(permsBeforeNotes.length >= 1, 'expected permissions read before post-round-2 /notes');
    assert.equal(
      permsBeforeNotes.every((entry) => entry.done),
      true,
      'expected round-2 permissions reads to complete before post-round-2 /notes starts',
    );
    await expect(page.getByTestId('chart-patient')).toHaveCount(0);
    await page.press('Control+k');
    await page.press('p');
    await page.press('m');
    await expect(page.locator('[data-testid="command-bar"][data-working="true"]')).toHaveCount(1);
    await expect(page.getByTestId('claims-card')).toHaveCount(0);

    await page.releaseHold();
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
    await expect(page.getByTestId('notes-card')).toBeVisible();
    await expect(page.getByTestId('note-text').first()).toHaveText(expectedNoteBody);
    await expect(page.getByTestId('chart-banner')).not.toContainText('Break glass');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await untilRequestsSettle(page);
    const afterWindowLog = await page.fetchLog();
    const notesReads = afterWindowLog.filter((entry) => entry.url.includes(`/api/charts/${marisol.chartId}/notes`));
    assert.equal(notesReads.length, 1, `expected exactly one notes read, got ${JSON.stringify(notesReads)}`);
    assert.equal(notesReads[0].status, 200);
    assert.deepEqual(forbiddenRequests(afterWindowLog), []);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }

  await page.open(`/#chart=${encodeURIComponent(other.chartId)}`);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(OTHER_PATIENT);
  await expect(page.getByTestId('notes-card')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await untilRequestsSettle(page);
  const otherLog = await page.fetchLog();
  assert.equal(otherLog.some((entry) => entry.url.includes('/notes')), false);
  assert.deepEqual(forbiddenRequests(otherLog), []);
});

test('a chart.view reader without schedule.view inside a break-glass window sends today-visit once after permissions and shows the visit in the banner', async () => {
  const target = await lookupPatient(MARISOL);
  const token = await page.signInAs(DEMO_USERS.clinician);
  const sessionResponse = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(sessionResponse.ok, true);
  const realSession = (await sessionResponse.json()) as SessionPayload;
  const summaryResponse = await page.request(`/api/charts/${encodeURIComponent(target.chartId)}/summary`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(summaryResponse.ok, true);
  const realSummary = (await summaryResponse.json()) as ChartSummaryPayload;
  assert.ok(realSummary.visit?.provider, 'expected seeded visit with provider on Marisol Vega');
  await page.open('/');
  await openBreakGlassWindow(target.patientId);

  const withoutSchedule: SessionPayload = {
    ...realSession,
    held_anywhere: realSession.held_anywhere.filter((permission) => permission !== 'schedule.view'),
  };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/session', respond: { status: 200, body: withoutSchedule } },
    { method: 'GET', urlIncludes: '/api/permissions', dropHeldPermission: 'schedule.view' },
  ]);
  try {
    await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
    await page.reload();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
    await expect(page.getByTestId('banner-visit')).toBeVisible();
    await expect(page.getByTestId('banner-visit')).not.toContainText('No visit today');
    const visitLabel = String(await page.getByTestId('banner-visit').attribute('aria-label'));
    assert.ok(
      visitLabel.includes(realSummary.visit.provider),
      `expected banner-visit aria-label to include ${realSummary.visit.provider}, got ${JSON.stringify(visitLabel)}`,
    );
    await expect(page.getByRole('alert')).toHaveCount(0);
    await untilRequestsSettle(page);
    const log = await page.fetchLog();
    const visitReads = log.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`));
    assert.equal(visitReads.length, 1, `expected exactly one today-visit read, got ${JSON.stringify(visitReads)}`);
    assert.equal(visitReads[0].status, 200);
    const visitIndex = log.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`));
    const stateIndex = log.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/state`));
    const firstPermIndex = log.findIndex((entry) => entry.url.includes('/api/permissions'));
    assert.ok(stateIndex >= 0 && firstPermIndex >= 0);
    assert.ok(visitIndex > firstPermIndex && visitIndex > stateIndex, `expected today-visit (${visitIndex}) after round-2 permissions (${firstPermIndex}) and state (${stateIndex})`);
    assert.deepEqual(forbiddenRequests(log), []);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a break-glass reader without chart.view sees notes and visit and no break-glass badge or expiry line in the chart banner', async () => {
  const target = await lookupPatient(MARISOL);
  await page.signInAs(DEMO_USERS.billing);
  await page.open('/');
  await openBreakGlassWindow(target.patientId);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await expect(page.getByTestId('notes-card')).toBeVisible();
  await expect(page.getByTestId('banner-visit')).toBeVisible();
  await expect(page.getByTestId('banner-visit')).not.toContainText('No visit today');
  await expect(page.getByTestId('chart-banner')).not.toContainText('Break glass');
  await expect(page.getByTestId('chart-banner')).not.toContainText('expires');
  await expect(page.getByRole('alert')).toHaveCount(0);
  await untilRequestsSettle(page);
  const log = await page.fetchLog();
  assert.equal(log.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/notes`) && entry.status === 200).length, 1);
  assert.equal(log.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`) && entry.status === 200).length, 1);
  assert.deepEqual(forbiddenRequests(log), []);
});

type PostedCommandBody = {
  commands: Array<{
    command: string;
    input: {
      appointment_id?: string;
      office_id?: string;
      provider_id?: string;
    };
  }>;
};

async function undoChartCommands(token: string, chartId: string, commandIds: string[]): Promise<void> {
  for (const id of [...commandIds].reverse()) {
    const response = await page.request(`/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      headers: { cookie: `session=${token}`, 'content-type': 'application/json' },
      body: JSON.stringify({
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'undo', undone_command_id: id, reason: 'test cleanup' }],
      }),
    });
    assert.equal(response.ok, true, `undo ${id} returned ${response.status}`);
  }
}

type OpenWithoutScheduleOptions = {
  fallbackOffice?: boolean;
  failSummary?: boolean;
};

type OpenedWithoutSchedule = {
  token: string;
  session: SessionPayload;
  visit: ChartVisitPayload;
  office: OfficePayload;
  fallbackOffice: OfficePayload | null;
  today: string;
  loadLog: FetchEntry[];
};

async function openChartWithoutScheduleInWindow(
  userId: string,
  target: PatientTarget,
  options: OpenWithoutScheduleOptions = {},
): Promise<OpenedWithoutSchedule> {
  const token = await page.signInAs(userId);
  const sessionResponse = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(sessionResponse.ok, true);
  const session = (await sessionResponse.json()) as SessionPayload;
  const visitResponse = await page.request(`/api/charts/${encodeURIComponent(target.chartId)}/today-visit`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(visitResponse.ok, true);
  const visit = (await visitResponse.json()) as ChartVisitPayload | null;
  assert.ok(visit?.appointment_id, 'expected seeded today-visit with appointment_id');
  await page.open('/');
  const officesResponse = await pageJson(page, '/api/offices');
  assert.equal(officesResponse.ok, true);
  const offices = officesResponse.body as OfficePayload[];
  const office = offices[0];
  assert.ok(office, 'expected at least one seeded office');
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  await openBreakGlassWindow(target.patientId);
  const withoutSchedule: SessionPayload = {
    ...session,
    held_anywhere: session.held_anywhere.filter((permission) => permission !== 'schedule.view'),
  };
  const rules: FetchRule[] = [
    { method: 'GET', urlIncludes: '/api/session', respond: { status: 200, body: withoutSchedule } },
    { method: 'GET', urlIncludes: '/api/permissions', dropHeldPermission: 'schedule.view' },
  ];
  let fallbackOffice: OfficePayload | null = null;
  if (options.fallbackOffice) {
    fallbackOffice = { ...office, id: differentId(office.id), name: 'Fallback office' };
    rules.push({ method: 'GET', urlIncludes: '/api/offices', respond: { status: 200, body: [fallbackOffice, office] } });
  }
  if (options.failSummary) {
    rules.push({
      method: 'GET',
      urlIncludes: `/api/charts/${target.chartId}/summary`,
      respond: internalError(),
    });
  }
  await page.setFetchRules(rules);
  await page.open(`/#chart=${encodeURIComponent(target.chartId)}`);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(MARISOL);
  await untilRequestsSettle(page);
  const loadLog = await page.fetchLog();
  return { token, session, visit, office, fallbackOffice, today, loadLog };
}

test('a chart.view reader without schedule.view inside a break-glass window links a quick-line completion to the late today-visit', async () => {
  const target = await lookupPatient(MARISOL);
  const postedIds: string[] = [];
  let token = '';
  try {
    const opened = await openChartWithoutScheduleInWindow(DEMO_USERS.clinician, target);
    token = opened.token;
    assert.deepEqual(forbiddenRequests(opened.loadLog), []);
    const cursor = await page.fetchCursor();
    await typeText(page, page.getByTestId('quick-line'), 'd 5 x');
    await page.press('Enter');
    const posts = await settledPostsTo(page, cursor, /\/commands/, 1);
    assert.equal(posts.length, 1);
    postedIds.push(...commandIdsOf(posts[0]));
    const sent = requestJson<PostedCommandBody>(posts[0]).commands;
    assert.equal(sent[0].input.appointment_id, opened.visit.appointment_id, JSON.stringify(sent));
  } finally {
    await page.setFetchRules([]);
    if (token !== '' && postedIds.length > 0) await undoChartCommands(token, target.chartId, postedIds);
  }
});

test('a chart.view reader without schedule.view inside a break-glass window posts a quick-line completion with the late today-visit provider and office', async () => {
  const target = await lookupPatient(MARISOL);
  const postedIds: string[] = [];
  let token = '';
  try {
    const opened = await openChartWithoutScheduleInWindow(DEMO_USERS.hygienist, target, { fallbackOffice: true });
    token = opened.token;
    assert.ok(opened.fallbackOffice, 'expected stubbed fallback office');
    assert.notEqual(
      opened.fallbackOffice.id,
      opened.visit.office_id,
      'expected fallback office id to differ from the visit office id',
    );
    const fakeOfficeRequests = opened.loadLog.filter((entry) =>
      entry.url.includes(encodeURIComponent(opened.fallbackOffice?.id ?? '')),
    );
    assert.deepEqual(
      fakeOfficeRequests.map((entry) => `${entry.status} ${entry.method} ${new URL(entry.url, 'http://localhost').pathname}`),
      ['404 GET /api/permissions', '404 GET /api/permissions'],
    );
    const visitSegment =
      opened.visit.provider_segments.find((segment) => segment.role === 'dentist') ?? opened.visit.provider_segments[0];
    assert.ok(visitSegment?.provider_id, 'expected seeded today-visit provider segment');
    assert.notEqual(
      opened.session.provider_id,
      visitSegment.provider_id,
      'expected hygienist session provider to differ from the visit dentist',
    );
    assert.deepEqual(forbiddenRequests(opened.loadLog), []);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByTestId('chart-toast')).toHaveCount(0);
    const cursor = await page.fetchCursor();
    await typeText(page, page.getByTestId('quick-line'), 'd 5 x');
    await page.press('Enter');
    const posts = await settledPostsTo(page, cursor, /\/commands/, 1);
    assert.equal(posts.length, 1);
    postedIds.push(...commandIdsOf(posts[0]));
    const sent = requestJson<PostedCommandBody>(posts[0]).commands;
    assert.equal(sent[0].input.provider_id, visitSegment.provider_id, JSON.stringify(sent));
    assert.equal(sent[0].input.office_id, opened.visit.office_id, JSON.stringify(sent));
    await page.getByRole('button', { name: 'Back' }).click();
    await expect(page.getByTestId('daybook-bar')).toBeVisible();
    await expect(page.locator('#office-select')).toHaveValue(opened.visit.office_id);
    await expect(page.getByRole('alert')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
    if (token !== '' && postedIds.length > 0) await undoChartCommands(token, target.chartId, postedIds);
  }
});

test('a chart.view reader without schedule.view inside a break-glass window sets the shell office from the late today-visit', async () => {
  const target = await lookupPatient(MARISOL);
  try {
    const opened = await openChartWithoutScheduleInWindow(DEMO_USERS.clinician, target, { fallbackOffice: true });
    assert.ok(opened.fallbackOffice, 'expected stubbed fallback office');
    assert.notEqual(
      opened.fallbackOffice.id,
      opened.visit.office_id,
      'expected fallback office id to differ from the visit office id',
    );
    const fakeOfficeRequests = opened.loadLog.filter((entry) =>
      entry.url.includes(encodeURIComponent(opened.fallbackOffice?.id ?? '')),
    );
    assert.deepEqual(
      fakeOfficeRequests.map((entry) => `${entry.status} ${entry.method} ${new URL(entry.url, 'http://localhost').pathname}`),
      ['404 GET /api/permissions', '404 GET /api/permissions'],
    );
    assert.deepEqual(forbiddenRequests(opened.loadLog), []);
    await expect(page.getByRole('alert')).toHaveCount(0);
    const visitIndex = opened.loadLog.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`));
    assert.ok(visitIndex >= 0, 'expected late today-visit read in chart load log');
    const postVisitShellPerms = opened.loadLog
      .slice(visitIndex + 1)
      .filter((entry) => entry.url.includes(`/api/permissions?office_id=${encodeURIComponent(opened.visit.office_id)}`));
    assert.equal(
      postVisitShellPerms.length,
      1,
      `expected setting the shell office to trigger one GET /api/permissions read after today-visit, got ${JSON.stringify(postVisitShellPerms.map((entry) => entry.url))}`,
    );
    await page.getByRole('button', { name: 'Back' }).click();
    await expect(page.getByTestId('daybook-bar')).toBeVisible();
    await expect(page.locator('#office-select')).toHaveValue(opened.visit.office_id);
    await expect(page.getByRole('alert')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a chart.view reader without schedule.view inside a break-glass window shows the late today-visit in the banner when the summary read fails', async () => {
  const target = await lookupPatient(MARISOL);
  try {
    const opened = await openChartWithoutScheduleInWindow(DEMO_USERS.clinician, target, { failSummary: true });
    await resizeChartViewport(page, 1600, 900);
    assert.deepEqual(forbiddenRequests(opened.loadLog), []);
    const summaryReads = opened.loadLog.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/summary`));
    assert.equal(summaryReads.length, 1, `expected one failed summary read, got ${JSON.stringify(summaryReads)}`);
    assert.equal(summaryReads[0].status, 500);
    const visitReads = opened.loadLog.filter((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`));
    assert.equal(visitReads.length, 1, `expected one late today-visit read, got ${JSON.stringify(visitReads)}`);
    assert.equal(visitReads[0].status, 200);
    const visitIndex = opened.loadLog.findIndex((entry) => entry.url.includes(`/api/charts/${target.chartId}/today-visit`));
    const firstPermIndex = opened.loadLog.findIndex((entry) => entry.url.includes('/api/permissions'));
    assert.ok(firstPermIndex >= 0 && visitIndex > firstPermIndex);
    const expectedVisit = visitChip(null, opened.visit, false, opened.office.timezone, opened.today);
    assert.ok(expectedVisit !== null && expectedVisit !== 'No visit today');
    const expectedTitle = visitText(null, opened.visit, opened.office.timezone, opened.today);
    await expect(page.getByTestId('banner-visit')).toHaveText(expectedVisit);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', expectedVisit);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', expectedTitle);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.getByTestId('plan-empty')).toHaveText(PLAN_NOT_AVAILABLE);
    await expect(page.getByTestId('perio-card-empty')).toHaveText(PERIO_NOT_AVAILABLE);
    await expect(page.getByTestId('glance-balance-value')).toHaveText('');
    await expect(page.getByTestId('glance-annual-max-value')).toHaveText('');
    await expect(page.getByTestId('glance-unaccepted-value')).toHaveText('');
    await expect(page.getByTestId('glance-next-visit-value')).toHaveText('');
    await expect(page.getByTestId('glance-recall')).toHaveCount(0);
    await expect(page.getByTestId('glance-book')).toHaveCount(0);
    assert.deepEqual(
      opened.loadLog.filter((entry) => entry.method === 'POST' && entry.url.includes('/commands')),
      [],
    );
  } finally {
    await page.setFetchRules([]);
  }
});
