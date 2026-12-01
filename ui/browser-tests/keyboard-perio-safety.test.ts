import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload } from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openChartAsClinician, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { answer } from './notes.ts';

const DEMO_OFFICE_ID = '01JD0000000000000000000003';
const FORBID_SENTENCE =
  'Practice policy forbids deleting or entering a finalized periodontal exam in error.';

const page = new Browser('prakari-keyboard-perio-safety', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

async function apiTokenFor(userId: string): Promise<string> {
  const response = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: userId }),
  });
  assert.equal(response.status, 200);
  const cookie = response.headers.getSetCookie().find((line) => line.startsWith('session='));
  assert.ok(cookie);
  return cookie.slice('session='.length).split(';')[0];
}

async function resetPolicies(): Promise<void> {
  const token = await apiTokenFor(DEMO_USERS.manager);
  const response = await page.request('/api/practice/policies', {
    method: 'POST',
    headers: {
      cookie: `session=${token}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: randomUUID(),
      late_cancel_hours: 24,
      late_cancel_fee_cents: 0,
      late_cancel_fee_code: 'D9986',
      long_visit_threshold_minutes: 120,
      long_visit_deposit_cents: 0,
      forbid_delete_finalized_perio: false,
    }),
  });
  assert.equal(response.status, 200);
}

async function registerFreshPatient(tag: string): Promise<{ name: string; chartId: string }> {
  const token = await apiTokenFor(DEMO_USERS.frontDesk);
  const suffix = randomUUID().slice(0, 8);
  const first = `Perio${tag}`;
  const last = `Safety${suffix}`;
  const digits = String(Math.floor(1000000 + Math.random() * 8999999));
  const response = await page.request('/api/patients', {
    method: 'POST',
    headers: {
      cookie: `session=${token}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: randomUUID(),
      home_office_id: DEMO_OFFICE_ID,
      person: {
        first_name: first,
        last_name: last,
        birth_date: '1984-07-19',
        mobile_phone: `555${digits}`,
      },
      responsible_person_id: null,
    }),
  });
  const raw = await response.text();
  assert.equal(response.status, 201, raw);
  const body = JSON.parse(raw) as { chart_id: string };
  return { name: `${first} ${last}`, chartId: body.chart_id };
}

async function postCommandAs(
  userId: string,
  chartId: string,
  command: Record<string, unknown>,
): Promise<{ status: number; body: unknown }> {
  const token = await apiTokenFor(userId);
  const response = await page.request(`/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    headers: {
      cookie: `session=${token}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: randomUUID(),
      commands: [command],
    }),
  });
  const body = await response.json();
  return { status: response.status, body };
}

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function currentExam(chartId: string): Promise<PerioExamPayload> {
  const token = await apiTokenFor(DEMO_USERS.clinician);
  const response = await page.request(`/api/charts/${encodeURIComponent(chartId)}/perio`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(response.status, 200);
  return (await response.json()) as PerioExamPayload;
}

async function openPerioByKeyboard(patientName: string): Promise<void> {
  await openChartAsClinician(page, patientName);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await untilRequestsSettle(page);
}

async function selectSiteByKeyboard(tooth: number, site: string): Promise<void> {
  const cell = page.getByTestId(`perio-site-${tooth}-${site}`);
  await page.press('Enter');
  for (let guard = 0; guard < 120; guard += 1) {
    if ((await cell.evaluate((element) => element === document.activeElement)) === true) break;
    await page.press('ArrowRight');
  }
  await page.press('Enter');
  await expect(cell).toHaveAttribute('aria-pressed', 'true');
}

async function switchToExamByKeyboard(examId: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  const key = await page
    .getByTestId(`menu-row-${examId}`)
    .locator('kbd')
    .evaluate((node) => (node.textContent ?? '').trim());
  assert.match(key, /^[1-9]$/);
  await page.press(key);
  await untilRequestsSettle(page);
}

async function openQuickLineAndSubmit(line: string): Promise<void> {
  await untilRequestsSettle(page);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await page.press('Enter');
  await untilRequestsSettle(page);
}

it('W13b-28 and W13b-47: revising draft E1 keeps E0 intact and amending finalized E0 shows original finalized vs current amended in v v history card', () =>
  runKeyboardTest(page, 'perio amendment history view', async () => {
    const patient = await registerFreshPatient('Hist');
    await openDayBook(page, DEMO_USERS.clinician);
    const todayDay = await today();
    const earlierDay = shiftDate(todayDay, -2);

    const recE0 = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: earlierDay,
        entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: null }],
      },
    });
    assert.equal(recE0.status, 200, JSON.stringify(recE0.body));
    const e0Id = (await currentExam(patient.chartId)).id;

    const finE0 = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'finish_perio_exam',
      exam_id: e0Id,
      acknowledge_incomplete: true,
    });
    assert.equal(finE0.status, 200, JSON.stringify(finE0.body));

    const recE1 = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: todayDay,
        entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 5, bleeding: null }],
      },
    });
    assert.equal(recE1.status, 200, JSON.stringify(recE1.body));

    await openPerioByKeyboard(patient.name);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '5');

    await selectSiteByKeyboard(3, 'MB');
    await pressSequence(page, ['Control+Space', 'r', 'v']);
    await answer(page, 'Corrected values', '4');
    await answer(page, 'Reason', 're-measured site');
    await expect(page.getByTestId('menu-title')).toHaveText('Revise perio values');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toContainText('Revise #3 MB to 4');
    await page.press('y');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');

    await pressSequence(page, ['Control+Space', 'v', 'v']);
    await expect(page.getByTestId('perio-history-card')).toBeVisible();
    await expect(page.getByTestId('perio-history-current-site-3-MB')).toContainText('PD 4 mm');
    await expect(page.getByTestId('perio-history-revisions')).toContainText('re-measured site');
    await expect(page.getByTestId('perio-history-revisions')).toContainText('3/MB depth_mm: 5 mm -> 4 mm');
    await page.press('Escape');
    await expect(page.getByTestId('perio-history-card')).toHaveCount(0);

    await switchToExamByKeyboard(e0Id);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');

    await selectSiteByKeyboard(3, 'MB');
    await pressSequence(page, ['Control+Space', 'r', 'v']);
    await answer(page, 'Corrected values', '5');
    await answer(page, 'Reason', 'transcription correction');
    await expect(page.getByTestId('menu-title')).toHaveText('Revise perio values');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toContainText('Revise #3 MB to 5');
    await page.press('y');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '5');

    await pressSequence(page, ['Control+Space', 'v', 'v']);
    await expect(page.getByTestId('perio-history-card')).toBeVisible();
    await expect(page.getByTestId('perio-history-current-site-3-MB')).toContainText('PD 5 mm');
    await expect(page.getByTestId('perio-history-original')).toBeVisible();
    await expect(page.getByTestId('perio-history-original-site-3-MB')).toContainText('PD 4 mm');
    await expect(page.getByTestId('perio-history-revisions')).toContainText('transcription correction');
    await expect(page.getByTestId('perio-history-revisions')).toContainText('3/MB depth_mm: 4 mm -> 5 mm');
    await page.press('Escape');
    await expect(page.getByTestId('perio-history-card')).toHaveCount(0);
  }, () => []));

it('W13b-48: enabling forbid-delete-finalized-perio via s p blocks r x on finalized E0 with policy reason and preserves version history', () =>
  runKeyboardTest(
    page,
    'forbid delete finalized perio policy',
    async () => {
      const patient = await registerFreshPatient('Pol');
      await openDayBook(page, DEMO_USERS.manager);
      await page.startKeyboardOnly();

      await pressSequence(page, ['Control+Space', 's', 'p']);
      const input = page.getByTestId('menu-filter');
      const title = page.getByTestId('menu-title');
      await expect(title).toContainText('Late cancellation hours');
      await typeIntoFocused(page, input, '24');
      await page.press('Enter');
      await expect(title).toContainText('Late cancellation fee');
      await typeIntoFocused(page, input, '0');
      await page.press('Enter');
      await expect(title).toContainText('Late cancellation code');
      await typeIntoFocused(page, input, 'D9986');
      await page.press('Enter');
      await expect(title).toContainText('Long appointment threshold');
      await typeIntoFocused(page, input, '120');
      await page.press('Enter');
      await expect(title).toContainText('Long appointment deposit');
      await typeIntoFocused(page, input, '0');
      await page.press('Enter');
      await expect(title).toContainText('Forbid deleting finalized perio exams');
      await page.press('f');
      await expect(page.getByTestId('menu-row-save')).toBeVisible();
      const saveCursor = await page.fetchCursor();
      await page.press('Enter');
      const saved = await waitForFetch(page, saveCursor, '/api/practice/policies', 'POST');
      assert.equal(saved.status, 200, saved.responseBody);
      await untilRequestsSettle(page);

      const todayDay = await today();
      const recE0 = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
        command: 'record_perio_readings',
        input: {
          chart_id: patient.chartId,
          exam_on: todayDay,
          entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: null }],
        },
      });
      assert.equal(recE0.status, 200, JSON.stringify(recE0.body));
      const e0Id = (await currentExam(patient.chartId)).id;
      const finE0 = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
        command: 'finish_perio_exam',
        exam_id: e0Id,
        acknowledge_incomplete: true,
      });
      assert.equal(finE0.status, 200, JSON.stringify(finE0.body));

      await openPerioByKeyboard(patient.name);
      await pressSequence(page, ['Control+Space', 'r', 'x']);
      await expect(page.getByTestId('chart-status')).toHaveText(FORBID_SENTENCE);

      await pressSequence(page, ['Control+Space', 'v', 'v']);
      await expect(page.getByTestId('perio-history-card')).toBeVisible();
      await expect(page.getByTestId('perio-history-original-site-3-MB')).toContainText('PD 4 mm');
      await page.press('Escape');
    },
    () => [resetPolicies],
  ));

it('W13b-52: stale revision shows conflict prompt with committed vs attempted values, k keeps committed, o overwrites, and disjoint edit auto-merges', () =>
  runKeyboardTest(page, 'perio optimistic conflict resolution', async () => {
    const patient = await registerFreshPatient('Conf');
    await openDayBook(page, DEMO_USERS.clinician);
    const todayDay = await today();

    const seed = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: todayDay,
        entries: [{ teeth: { first: 14, last: 14 }, sites: ['B'], depth_mm: 3, bleeding: null }],
      },
    });
    assert.equal(seed.status, 200, JSON.stringify(seed.body));

    await openPerioByKeyboard(patient.name);
    await expect(page.getByTestId('perio-site-14-B')).toHaveAttribute('data-depth', '3');

    const concurrentA = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: todayDay,
        entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: null }],
      },
    });
    assert.equal(concurrentA.status, 200, JSON.stringify(concurrentA.body));

    await openQuickLineAndSubmit('3 b 5');
    await expect(page.getByTestId('perio-conflict-prompt')).toHaveCount(0);
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '5');
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');

    const concurrentAgain = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: todayDay,
        entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: null }],
      },
    });
    assert.equal(concurrentAgain.status, 200, JSON.stringify(concurrentAgain.body));

    await openQuickLineAndSubmit('3 mb 6');
    await expect(page.getByTestId('perio-conflict-prompt')).toBeVisible();
    await expect(page.getByTestId('perio-conflict-prompt')).toContainText('Conflict at #3 MB');
    await expect(page.getByTestId('perio-conflict-committed')).toContainText('Committed: 4 mm');
    await expect(page.getByTestId('perio-conflict-attempted')).toContainText('Attempted: 6 mm');

    await page.press('k');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-conflict-prompt')).toHaveCount(0);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');

    const concurrentThird = await postCommandAs(DEMO_USERS.clinician, patient.chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: patient.chartId,
        exam_on: todayDay,
        entries: [{ teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: null }],
      },
    });
    assert.equal(concurrentThird.status, 200, JSON.stringify(concurrentThird.body));

    await openQuickLineAndSubmit('3 mb 6');
    await expect(page.getByTestId('perio-conflict-prompt')).toBeVisible();
    await page.press('o');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-conflict-prompt')).toHaveCount(0);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '6');
  }, () => []));
