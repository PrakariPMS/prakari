import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { pressSequence, untilRequestsSettle } from './keyboard.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';

const page = new Browser('prakari-perio-patient-view', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Marisol Vega';
let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function daysBefore(days: number): Promise<string> {
  const date = new Date(`${await today()}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() - days);
  return date.toISOString().slice(0, 10);
}

async function postCommand(command: Record<string, unknown>): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function examsOnToday(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function cleanupExams(): Promise<void> {
  if (chartId === '') return;
  const rows = await examsOnToday();
  for (const row of rows) {
    if (row.status === 'entered_in_error') continue;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

it('shows Patient View with Gum Health Bar, visual pocket key, auto-grouped focus areas, and plain-English tooth explainer', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await cleanupExams();

    const examOn = await today();
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: examOn,
        entries: [
          { teeth: { first: 8, last: 9 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 2, bleeding: false },
          { teeth: { first: 14, last: 14 }, sites: ['DB', 'B', 'MB'], depth_mm: 4, bleeding: true, plaque: true },
          { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB'], depth_mm: 5, recession_mm: 2, bleeding: true, plaque: true },
          { teeth: { first: 3, last: 3 }, sites: ['DL', 'L', 'ML'], depth_mm: 7, recession_mm: 3, bleeding: true, calculus: true, mobility: 1 },
        ],
      },
    });
    const created = (await examsOnToday()).find((row) => row.exam_on === examOn && row.status !== 'entered_in_error');
    assert.ok(created, 'expected created perio exam');
    await postCommand({ command: 'stage_perio_exam', exam_id: created.id, stage: 3, grade: 'B' });

    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);

    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-patient-view', 'false');
    await expect(page.getByTestId('perio-probe-bar')).toBeVisible();
    await expect(page.getByTestId('perio-rec-3-B')).toBeVisible();

    await page.getByTestId('perio-patient-view-toggle').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-patient-view', 'true');
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay', 'true');
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay-side', 'deepest');
    await expect(page.getByTestId('perio-probe-bar')).toHaveCount(0);
    await expect(page.getByTestId('perio-rec-3-B')).toHaveCount(0);
    await expect(page.getByTestId('perio-patient-orientation')).toContainText('Your Right');
    await expect(page.getByTestId('perio-patient-orientation')).toContainText('Your Left');
    await expect(page.getByTestId('perio-arch-upper')).toContainText('Upper · Cheek side');
    await expect(page.getByTestId('perio-arch-lower')).toContainText('Lower · Tongue side');

    await expect(page.getByTestId('perio-gum-health-bar')).toBeVisible();
    await expect(page.getByTestId('perio-count-healthy')).toContainText('12 healthy');
    await expect(page.getByTestId('perio-count-watch')).toContainText('6 watch');
    await expect(page.getByTestId('perio-count-deep')).toContainText('3 deep');
    await expect(page.getByTestId('perio-patient-bleeding')).toContainText('Bleeding in 9 spots');
    await expect(page.getByTestId('perio-patient-buildup')).toContainText('soft plaque at 6 spots');
    await expect(page.getByTestId('perio-patient-buildup')).toContainText('hardened tartar at 3 spots');
    await expect(page.getByTestId('perio-patient-stage')).toContainText('Stage III, Grade B');
    await expect(page.getByTestId('perio-pocket-guide')).toBeVisible();

    await page.getByTestId('perio-focus-area-upper-right-back').click();
    await expect(page.getByTestId('perio-explainer')).toBeVisible();
    await expect(page.getByTestId('perio-explainer-title')).toContainText('Upper right first molar (#3)');
    await expect(page.getByTestId('perio-explainer-status')).toContainText('Deep gum pocket (7 mm)');
    await expect(page.getByTestId('perio-explainer-gauge')).toContainText('7 mm');
    await expect(page.getByTestId('perio-explainer-findings')).toContainText('tongue side');
    await expect(page.getByTestId('perio-explainer-findings')).toContainText('Gumline has pulled back up to 3 mm');
    await expect(page.getByTestId('perio-explainer-findings')).toContainText('Slight tooth movement');

    await page.getByTestId('perio-patient-tooth-8').click();
    await expect(page.getByTestId('perio-explainer-title')).toContainText('Upper right front incisor (#8)');
    await expect(page.getByTestId('perio-explainer-status')).toContainText('Healthy gum measurements');
    await expect(page.getByTestId('perio-explainer-findings')).toContainText('healthy 1–3 mm range');

    await page.getByTestId('perio-explainer-close').click();
    await expect(page.getByTestId('perio-explainer')).toHaveCount(0);

    await page.getByTestId('perio-patient-view-toggle').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-patient-view', 'false');
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay', 'false');
    await expect(page.getByTestId('perio-probe-bar')).toBeVisible();
    await expect(page.getByTestId('perio-rec-3-B')).toBeVisible();
  } finally {
    await cleanupExams();
  }
});

it('shows healthy-zone shading, plain-English progress headline with bleeding delta, and Patient View tooth change highlights when comparing', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await cleanupExams();

    const priorDate = await daysBefore(60);
    const currentDate = await today();
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: priorDate,
        entries: [
          { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 6, bleeding: true },
          { teeth: { first: 14, last: 14 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 3, bleeding: false },
        ],
      },
    });
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: currentDate,
        entries: [
          { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 3, bleeding: false },
          { teeth: { first: 14, last: 14 }, sites: ['DB', 'B', 'MB'], depth_mm: 5, bleeding: true },
          { teeth: { first: 14, last: 14 }, sites: ['DL', 'L', 'ML'], depth_mm: 3, bleeding: false },
        ],
      },
    });

    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);

    await pressSequence(page, ['Control+Space', 'v', 'm']);
    await untilRequestsSettle(page);
    await pressSequence(page, ['Control+Space', 'v', 'l']);
    await expect(page.getByTestId('perio-compare-graph')).toBeVisible();
    await expect(page.getByTestId('perio-compare-healthy-zone')).toBeVisible();
    await expect(page.getByTestId('perio-compare-healthy-zone')).toHaveAttribute('data-max-mm', '3');
    await expect(page.getByTestId('perio-compare-progress')).toContainText('6 pockets shrank');
    await expect(page.getByTestId('perio-compare-progress')).toContainText('3 deepened');
    await expect(page.getByTestId('perio-compare-progress')).toContainText('bleeding dropped from 50% to 25%');

    await page.getByTestId('perio-compare-metric-cal').click();
    await expect(page.getByTestId('perio-compare-healthy-zone')).toHaveCount(0);
    await page.getByTestId('perio-compare-metric-pd').click();
    await expect(page.getByTestId('perio-compare-healthy-zone')).toBeVisible();

    await page.getByTestId('perio-patient-view-toggle').click();
    await expect(page.getByTestId('perio-patient-progress')).toContainText('6 pockets shrank');
    await expect(page.getByTestId('perio-patient-progress')).toContainText('bleeding dropped from 50% to 25%');
    await expect(page.getByTestId('perio-patient-compare-key')).toContainText('↓ Improved');
    await expect(page.getByTestId('perio-patient-change-3')).toHaveAttribute('data-change-direction', 'improved');
    await expect(page.getByTestId('perio-patient-change-14')).toHaveAttribute('data-change-direction', 'worsened');
  } finally {
    await cleanupExams();
  }
});

it('prints a dedicated 1-page Patient Take-Home Summary in Patient View without altering the Clinical Report print layout', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await cleanupExams();

    const priorDate = await daysBefore(60);
    const currentDate = await today();
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: priorDate,
        entries: [
          { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 6, bleeding: true },
        ],
      },
    });
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: currentDate,
        entries: [
          { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB'], depth_mm: 4, bleeding: true, plaque: true },
          { teeth: { first: 3, last: 3 }, sites: ['DL', 'L', 'ML'], depth_mm: 3, bleeding: false },
          { teeth: { first: 8, last: 9 }, sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'], depth_mm: 2, bleeding: false },
        ],
      },
    });

    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);
    await page.evalScript(COUNT_PRINTS);

    await expect(page.getByTestId('perio-patient-report')).toHaveCount(0);
    const clinicalPrint = (
      await page.evalScript(
        underPrintRules(`(() => {
          const vis = (sel) => {
            const el = document.querySelector(sel);
            return el !== null && getComputedStyle(el).display !== 'none';
          };
          return {
            clinicalHead: vis('[data-testid="perio-report"]'),
            grid: vis('[data-testid="perio-grid"]'),
            patientReport: vis('[data-testid="perio-patient-report"]'),
          };
        })()`),
      )
    ).result as { clinicalHead: boolean; grid: boolean; patientReport: boolean };
    assert.deepEqual(clinicalPrint, { clinicalHead: true, grid: true, patientReport: false });

    await pressSequence(page, ['Control+Space', 'v', 'm']);
    await untilRequestsSettle(page);

    await page.getByTestId('perio-patient-view-toggle').click();
    await expect(page.getByTestId('perio-patient-report')).toHaveCount(1);

    await page.getByTestId('perio-print-patient-btn').click();
    await untilRequestsSettle(page);
    const printed = (await page.evalScript('globalThis.__printed')).result as number;
    assert.equal(printed, 1);

    const patientPrint = (
      await page.evalScript(
        underPrintRules(`(() => {
          const vis = (sel) => {
            const el = document.querySelector(sel);
            return el !== null && getComputedStyle(el).display !== 'none';
          };
          const text = (sel) => document.querySelector(sel)?.textContent?.trim() ?? '';
          return {
            clinicalHead: vis('[data-testid="perio-report"]'),
            grid: vis('[data-testid="perio-grid"]'),
            patientReport: vis('[data-testid="perio-patient-report"]'),
            head: text('[data-testid="perio-patient-report-head"]'),
            progress: text('[data-testid="perio-patient-report-progress"]'),
            overview: text('[data-testid="perio-patient-report-overview"]'),
            arches: text('[data-testid="perio-patient-report-arches"]'),
            focus: text('[data-testid="perio-patient-report-focus"]'),
            tips: text('[data-testid="perio-patient-report-tips"]'),
          };
        })()`),
      )
    ).result as {
      clinicalHead: boolean;
      grid: boolean;
      patientReport: boolean;
      head: string;
      progress: string;
      overview: string;
      arches: string;
      focus: string;
      tips: string;
    };
    assert.equal(patientPrint.clinicalHead, false);
    assert.equal(patientPrint.grid, false);
    assert.equal(patientPrint.patientReport, true);
    assert.ok(patientPrint.head.includes('Your Gum Health Summary'));
    assert.ok(patientPrint.head.includes(PATIENT));
    assert.ok(patientPrint.progress.includes('6 pockets shrank'));
    assert.ok(patientPrint.overview.includes('15 healthy'));
    assert.ok(patientPrint.overview.includes('3 watch'));
    assert.ok(patientPrint.arches.includes('Your Right'));
    assert.ok(patientPrint.arches.includes('Your Left'));
    assert.ok(patientPrint.focus.includes('Upper back right'));
    assert.ok(patientPrint.tips.includes('Home Care'));
  } finally {
    await cleanupExams();
  }
});
