import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { shiftDate, shortDate } from '../src/lib/time.ts';
import { dollars, identityParts, visitChipText } from '../src/lib/chart/banner.ts';
import type { ChartEntryPayload, ChartNotePayload, ChartStatePayload, ChartSummaryPayload, MedicalHistoryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type Locator } from './browser.ts';
import { OFFICE_TIMEZONE } from './environment.ts';
import {
  PROCEDURE_PROVIDER,
  assertBannerFitted,
  assertHeaderRule,
  chartIdNamed,
  chartIdOf,
  differentId,
  headerRows,
  resizeChartViewport,
  officeLocal,
  openChartAsClinician,
  openMarisolAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, answerSections, chooseNote, confirmWithY, liveNoteWith, marker, noteCard, openNoteMenu } from './notes.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-chart-screen', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const SELECT_A_TOOTH = 'Select a tooth (arrows, or a digit) to see what is behind each symbol.';

async function liveEntries(): Promise<ChartEntryPayload[]> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/entries`);
  assert.equal(response.ok, true);
  return response.body as ChartEntryPayload[];
}

async function liveHistory(): Promise<MedicalHistoryPayload> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/history`);
  assert.equal(response.ok, true);
  return response.body as MedicalHistoryPayload;
}

async function arrowToTooth(tooth: number): Promise<void> {
  for (let step = 0; step < tooth; step += 1) await page.press('ArrowRight');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', String(tooth));
}

async function enterLine(line: string, preview: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: ${preview}`);
}

const EMPTY_PATIENT = 'Owen Mbeki';
const ALLERGY_WIDE_ENOUGH_TO_PUSH_THE_NEXT_CHIP_DOWN = 'Penicillin V potassium tablets';

async function officeToday(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function recallBannerText(dueDate: string): Promise<string> {
  const day = shortDate(dueDate);
  const sameYear = dueDate.slice(0, 4) === (await officeToday()).slice(0, 4);
  return `Recall ${sameYear ? day.slice(0, day.lastIndexOf(',')) : day}`;
}

function nextVisitText(date: string, startsLocal: string, today: string): string {
  const day = shortDate(date);
  const shown = date.slice(0, 4) === today.slice(0, 4) ? day.slice(0, day.lastIndexOf(',')) : day;
  const hours = Number(startsLocal.slice(11, 13));
  return `${shown} · ${((hours + 11) % 12) + 1}:${startsLocal.slice(14, 16)} ${hours >= 12 ? 'PM' : 'AM'}`;
}

function unacceptedItemCount(
  items: ReadonlyArray<{ completed_on: string | null; decision: { decision: string } | null; status: string }>,
): string {
  const count = items.filter((item) => {
    if (item.completed_on !== null) return false;
    if (item.decision?.decision === 'declined') return true;
    if (item.decision?.decision === 'accepted' || item.status === 'accepted') return false;
    return true;
  }).length;
  return count === 1 ? '1 plan item' : `${count} plan items`;
}

async function liveSummary(chartId: string): Promise<ChartSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${chartId}/summary`);
  assert.equal(response.ok, true);
  return response.body as ChartSummaryPayload;
}

async function liveState(chartId: string): Promise<ChartStatePayload> {
  const response = await pageJson(page, `/api/charts/${chartId}/state`);
  assert.equal(response.ok, true);
  return response.body as ChartStatePayload;
}

async function chartNumberOf(query: string): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(query)}`);
  assert.equal(response.ok, true);
  const people = response.body as Array<{ display_name: string; chart_number: string | null }>;
  const match = people.find((person) => person.display_name === query);
  assert.ok(match?.chart_number);
  return match.chart_number;
}

function panelRows(column: string) {
  return page.locator(`[data-testid="tooth-panel-${column}"] [data-testid="tooth-panel-row"]`);
}

test('a chart whose summary is genuinely empty shows its absences on the cards, not as banner chips, and names no guarantor for a patient who answers for themselves', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, EMPTY_PATIENT);
  const summary = await liveSummary(chartId);
  assert.deepEqual(summary.coverage, []);
  assert.equal(summary.recall, null);
  assert.equal(summary.plan, null);
  assert.deepEqual(summary.perio_exams, []);
  assert.deepEqual(summary.conditions, []);
  assert.deepEqual(summary.lab_cases, []);
  assert.deepEqual(summary.money, {
    balance_cents: 0,
    patient_due_cents: 0,
    insurance_pending_cents: 0,
    write_off_pending_cents: 0,
    insurance_estimate_cents: 0,
    write_off_estimate_cents: 0,
  });
  assert.equal(summary.identity.responsible_party?.relationship, 'self');
  const chartNumber = await chartNumberOf(EMPTY_PATIENT);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  const notes = (await pageJson(page, `/api/charts/${chartId}/notes`)).body as ChartNotePayload[];
  assert.deepEqual(notes, []);
  assert.deepEqual((await liveState(chartId)).history_dates, []);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth');
  await expect(page.getByTestId('tooth-panel-empty')).toHaveText(SELECT_A_TOOTH);
  await expect(page.getByTestId('notes-empty')).toHaveText('No notes recorded.');
  await expect(page.getByTestId('notes-more')).toHaveCount(0);
  await expect(page.getByTestId('perio-card-empty')).toHaveText('No perio exam recorded.');
  await expect(page.getByTestId('plan-empty')).toHaveText('No treatment plan.');
  await expect(page.getByTestId('banner-coverage')).toHaveCount(0);
  await expect(page.getByTestId('banner-recall')).toHaveCount(0);
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
  const next = summary.next_visit;
  assert.ok(next);
  await expect(page.getByTestId('glance-balance-value')).toHaveText('$0');
  await expect(page.getByTestId('glance-balance-detail')).toHaveCount(0);
  await expect(page.getByTestId('glance-balance-value')).toHaveAttribute('title', 'Balance $0 · due $0 · ins. pending $0');
  await expect(page.getByTestId('glance-annual-max-value')).toHaveText('');
  await expect(page.getByTestId('glance-annual-max-detail')).toHaveCount(0);
  await expect(page.getByTestId('glance-unaccepted-value')).toHaveText('');
  await expect(page.getByTestId('glance-unaccepted-detail')).toHaveCount(0);
  await expect(page.getByTestId('glance-recall')).toHaveCount(0);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText(nextVisitText(next.date, next.starts_local, await officeToday()));
  await expect(page.getByTestId('glance-book')).toHaveCount(0);
  await expect(page.getByTestId('plan-footer')).toHaveText(`Next visit ${summary.next_visit?.date ?? ''} ${summary.next_visit?.starts_local.slice(11, 16) ?? ''}`);
  await expect(page.getByTestId('history-conditions-none')).toHaveText('Not recorded');
  await expect(page.getByTestId('banner-allergy-unknown')).toHaveText('Allergies not asked');
  await expect(page.getByTestId('banner-allergy-unknown')).toHaveAttribute('data-kind', 'alert-unknown');
  await expect(page.getByTestId('chart-alert')).toHaveCount(0);
  await expect(page.getByTestId('banner-review')).toHaveText('History not reviewed');
  await expect(page.getByTestId('banner-review')).toHaveAttribute('data-kind', 'warning');
  await expect(page.getByTestId('history-review')).toHaveText('Not reviewed');
  await expect(page.getByTestId('banner-identity')).toHaveText(`DOB — · ${chartNumber}`);
  await expect(page.getByTestId('history-allergy-status')).toHaveText('Allergies not asked');
  await expect(page.getByTestId('history-vitals')).toHaveText('Not recorded');
  await expect(page.getByTestId('history-risk-none')).toHaveText('None');
  await expect(page.getByTestId('history-not-in-model')).toHaveCount(0);
});

test('a reader without schedule.view is not told there is no next visit, because the server withheld it', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, EMPTY_PATIENT);
  const summary = await liveSummary(chartId);
  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, next_visit: null } } },
  ]);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await expect(page.getByTestId('plan-footer')).toHaveText('No next visit booked');
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await expect(page.getByTestId('glance-book')).toHaveText('Book B');
  await expect(page.locator('[data-testid="glance-book"] kbd')).toHaveText('B');
  await page.setFetchRules([
    { urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'schedule.view' },
    {
      urlIncludes: `/charts/${chartId}/summary`,
      method: 'GET',
      respond: { status: 200, body: { ...summary, next_visit: null, next_visit_withheld: true } },
    },
  ]);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await expect(page.getByTestId('plan-card')).toBeVisible();
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-empty')).toHaveText('No treatment plan.');
  await expect(page.getByTestId('plan-footer')).toHaveCount(0);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('');
  await expect(page.getByTestId('glance-book')).toHaveCount(0);
});

test('a refused visit read with no summary visit shows no visit chip, not a claim that there is no visit', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const summary = await liveSummary(chartId);
  assert.notEqual(summary.visit, null);
  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, visit: null } } },
    { urlIncludes: '/today-visit', method: 'GET', respond: { status: 403, body: { error: 'forbidden', message: 'Needs schedule.view' } } },
  ]);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
  await expect(page.getByTestId('banner-visit')).toHaveCount(0);
});

test('a failed visit read still tells a reader who holds schedule.view that no next visit is booked', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, EMPTY_PATIENT);
  const summary = await liveSummary(chartId);
  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, next_visit: null } } },
    { urlIncludes: '/today-visit', method: 'GET', respond: { status: 500, body: { error: 'schedule_unavailable', message: 'The schedule could not be read.' } } },
  ]);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-footer')).toHaveText('No next visit booked');
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await expect(page.getByTestId('glance-book')).toHaveCount(1);
});

test('the glance card shows a balance owed and the plan maximum, and warns in the card head once the recall is due', async () => {
  await signInClinician(page);
  const owing = await liveSummary(await chartIdNamed(page, 'Calla Pemberton'));
  assert.equal(owing.money?.balance_cents, 180000);
  assert.equal(owing.money?.patient_due_cents, 180000);
  assert.equal(owing.money?.insurance_pending_cents, 0);
  assert.equal(owing.money?.write_off_pending_cents, 0);
  const primary = owing.coverage.find((row) => row.ordinal === 'primary') ?? owing.coverage[0];
  assert.ok(primary);
  assert.equal(primary.carrier, 'Delta');
  assert.equal(primary.plan_name, 'PPO');
  assert.equal(primary.ordinal, 'primary');
  assert.equal(primary.annual_max_kind, 'unknown');
  assert.equal(primary.annual_max_cents, null);
  await openChartAsClinician(page, 'Calla Pemberton');
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
  await expect(page.getByTestId('banner-coverage')).toHaveCount(0);
  await expect(page.getByTestId('glance-balance-value')).toHaveText('$1,800');
  await expect(page.getByTestId('glance-balance-detail')).toHaveText('due $1,800');
  await expect(page.getByTestId('glance-balance-value')).toHaveAttribute('title', 'Balance $1,800 · due $1,800 · ins. pending $0');
  await expect(page.getByTestId('glance-annual-max-value')).toHaveText('');
  await expect(page.getByTestId('glance-annual-max-detail')).toHaveText('Delta PPO');
  await expect(page.getByTestId('glance-annual-max-value')).toHaveAttribute('title', 'Delta PPO');
  const due = await liveSummary(await chartIdNamed(page, 'Odette Brandvold'));
  const dueDate = due.recall?.due_date ?? '';
  assert.equal(dueDate !== '' && dueDate < (await officeToday()), true);
  const dueText = await recallBannerText(dueDate);
  await openChartAsClinician(page, 'Odette Brandvold');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('banner-recall')).toHaveCount(0);
  await expect(page.getByTestId('glance-recall')).toHaveText(dueText);
  await expect(page.getByTestId('glance-recall')).toHaveAttribute('title', `Recall due ${dueDate}`);
  await expect(page.getByTestId('glance-recall')).toHaveAttribute('data-warning', 'true');
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
});

async function marisolAt1600(withSeededRisk = false): Promise<void> {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const summary = await liveSummary(chartId);
  const seeded = await historyOf(chartId);
  assert.equal(seeded.risk_flags.some((entry) => entry.status === 'active'), true);
  if (!withSeededRisk) {
    await stubHistory(chartId, (history) => {
      history.risk_flags = [];
      history.vitals = [];
      history.premed_taken_today = null;
    });
  }
  assert.deepEqual(summary.money, {
    balance_cents: 29500,
    patient_due_cents: 9900,
    insurance_pending_cents: 19600,
    write_off_pending_cents: 0,
    insurance_estimate_cents: 0,
    write_off_estimate_cents: 0,
  });
  assert.equal(summary.coverage.length, 1);
  assert.equal(summary.recall !== null && summary.recall.due_date > (await officeToday()), true);
  assert.equal(summary.perio_exams.length >= 2, true);
  await resizeChartViewport(page, 1600, 950);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('glance-recall')).toBeVisible();
  await expect(page.getByTestId('banner-recall')).toHaveCount(0);
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
  await expect(page.getByTestId('banner-coverage')).toHaveCount(0);
}

test('a patient with an allergy, a balance, one coverage and a recall fits the header on one row at 1600 and the coverage chip names the carrier and plan', async () => {
  await marisolAt1600();
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.overflowChips, []);
  assert.deepEqual(rows.rowOneChips, ['banner-allergy', 'banner-forms-missing']);
  const summary = await liveSummary(await chartIdOf(page));
  const primary = summary.coverage.find((row) => row.ordinal === 'primary') ?? summary.coverage[0];
  assert.ok(primary);
  assert.equal(primary.carrier, 'Cigna');
  assert.equal(primary.plan_name, 'PPO');
  assert.equal(primary.annual_max_cents, 452000);
  const due = summary.recall?.due_date ?? '';
  assert.notEqual(due, '');
  await expect(page.getByTestId('glance-balance-value')).toHaveText('$295');
  await expect(page.getByTestId('glance-balance-detail')).toHaveText('due $99 · awaiting ins. $196');
  await expect(page.getByTestId('glance-balance-value')).toHaveAttribute('title', 'Balance $295 · due $99 · ins. pending $196');
  await expect(page.getByTestId('glance-annual-max-value')).toHaveText('$4,520');
  await expect(page.getByTestId('glance-annual-max-detail')).toHaveText('Cigna PPO');
  await expect(page.getByTestId('glance-recall')).toHaveText(await recallBannerText(due));
  await expect(page.getByTestId('glance-recall')).toHaveAttribute('title', `Recall due ${due}`);
  await expect(page.locator('[data-testid="glance-recall"][data-warning]')).toHaveCount(0);
  const plan = summary.plan;
  assert.ok(plan);
  await expect(page.getByTestId('glance-unaccepted-value')).toHaveText(dollars(plan.unaccepted_cents));
  await expect(page.getByTestId('glance-unaccepted-detail')).toHaveText(unacceptedItemCount(plan.items));
  const next = summary.next_visit;
  if (next === null) {
    await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
    await expect(page.getByTestId('glance-book')).toHaveText('Book B');
    await expect(page.locator('[data-testid="glance-book"] kbd')).toHaveText('B');
  } else {
    await expect(page.getByTestId('glance-next-visit-value')).toHaveText(nextVisitText(next.date, next.starts_local, await officeToday()));
    await expect(page.getByTestId('glance-book')).toHaveCount(0);
  }
});

test('the seeded received lab case shows as a Lab back line on the Plan card and adds no chip to the one-row header', async () => {
  await marisolAt1600();
  const [seeded] = (await liveSummary(await chartIdOf(page))).lab_cases;
  assert.deepEqual(
    [seeded?.stage, seeded?.overdue, seeded?.items.map((item) => item.item_text), seeded?.lab_name, seeded?.provider_name, seeded?.material],
    ['received', false, ['#20 DEMO-RET Bridge retainer'], 'Dental Arts', 'Dr. Naomi Abernathy', 'Zirconia'],
  );
  const day = shortDate(seeded?.received_on ?? '').replace(/, \d{4}$/, '');
  await expect(page.getByTestId('plan-footer')).toContainText(`Lab back ${day} · #20 DEMO-RET Bridge retainer`);
  await expect(page.getByTestId('banner-lab')).toHaveCount(0);
  assert.deepEqual((await headerRows(page)).overflowChips, []);
});

const MARISOL_ALERTS = [
  ['banner-allergy', 'Penicillin · Rash'],
  ['banner-premed', 'Premed · Amoxicillin 2 g, 1 hour before'],
  ['banner-flag-anticoagulant', 'Anticoagulant · Warfarin'],
] as const;

const FIXED_BANNER_IDS = ['chart-back', 'chart-patient', 'banner-identity', 'chart-tab', 'perio-tab', 'chart-history', 'banner-visit', 'chart-menu'] as const;

type AlertPillFit = {
  testid: string;
  text: string;
  title: string | null;
  accessibleName: string;
  top: number;
  right: number;
  natural: number;
  display: number;
};

type AlertRowFit = {
  bannerHeight: number;
  oneRowHeight: number;
  bannerRight: number;
  rowBottom: number;
  overflowCount: number;
  plusChip: string | null;
  pills: AlertPillFit[];
  fixed: Array<{ testid: string; scrollWidth: number; clientWidth: number }>;
};

function alertRowFit(): Promise<AlertRowFit> {
  return page.evaluate(() => {
    const banner = document.querySelector('[data-testid="chart-banner"]');
    if (!(banner instanceof HTMLElement)) return null;
    const box = banner.getBoundingClientRect();
    const style = getComputedStyle(banner);
    const anchors = ['chart-back', 'chart-patient', 'banner-identity', 'chart-tab', 'perio-tab', 'chart-history', 'banner-visit', 'chart-menu']
      .map((testid) => document.querySelector(`[data-testid="${testid}"]`))
      .filter((element) => element instanceof HTMLElement);
    const rowBottom = Math.max(...anchors.map((element) => element.getBoundingClientRect().bottom));
    const accessibleName = (element) => {
      const labelledby = element.getAttribute('aria-labelledby');
      if (labelledby) {
        return labelledby
          .split(/\s+/)
          .filter(Boolean)
          .map((id) => document.getElementById(id)?.textContent ?? '')
          .join(' ');
      }
      return element.getAttribute('aria-label') || element.innerText || element.textContent || '';
    };
    const pills = [...banner.querySelectorAll('.chip-pill')].map((pill) => {
      const label = pill.querySelector('.pill-label');
      const textNode = label instanceof HTMLElement ? label : pill;
      return {
        testid: pill.getAttribute('data-testid') ?? '',
        text: (pill.textContent ?? '').replace(/\s+/g, ' ').trim(),
        title: pill.getAttribute('title'),
        accessibleName: accessibleName(pill).replace(/\s+/g, ' ').trim(),
        top: pill.getBoundingClientRect().top,
        right: pill.getBoundingClientRect().right,
        natural: textNode.scrollWidth,
        display: textNode.clientWidth,
      };
    });
    const plusChip = pills.map((pill) => pill.text).find((text) => /^\+\d+$/.test(text)) ?? null;
    const contentRow = rowBottom - box.top + Number.parseFloat(style.paddingBottom) + Number.parseFloat(style.borderBottomWidth);
    const minHeight = Number.parseFloat(style.minHeight) || 0;
    return {
      bannerHeight: box.height,
      oneRowHeight: Math.max(contentRow, minHeight),
      bannerRight: box.right,
      rowBottom,
      overflowCount: document.querySelectorAll('[data-testid="banner-overflow"] .chip-pill').length,
      plusChip,
      pills,
      fixed: anchors.map((element) => ({
        testid: element.getAttribute('data-testid') ?? '',
        scrollWidth: element.scrollWidth,
        clientWidth: element.clientWidth,
      })),
    };
  }) as Promise<AlertRowFit>;
}

function assertAlertsShareOneRow(
  fit: AlertRowFit,
  titles: Readonly<Record<string, string>>,
  visible: Readonly<Record<string, string>>,
): void {
  assert.equal(
    Math.abs(fit.bannerHeight - fit.oneRowHeight) <= 1,
    true,
    `banner is ${fit.bannerHeight}px and one row is ${fit.oneRowHeight}px`,
  );
  assert.equal(fit.overflowCount, 0);
  assert.equal(fit.plusChip, null);
  assert.deepEqual(
    fit.pills.map((pill) => pill.testid),
    MARISOL_ALERTS.map(([testid]) => testid),
  );
  for (const [testid, text] of MARISOL_ALERTS) {
    const pill = fit.pills.find((item) => item.testid === testid);
    assert.ok(pill);
    assert.equal(pill.text, visible[testid]);
    assert.equal(pill.accessibleName, text);
    assert.equal(pill.title, titles[testid]);
    assert.equal(pill.top < fit.rowBottom, true, `${testid} top ${pill.top} is below the first row at ${fit.rowBottom}`);
    assert.equal(pill.right <= fit.bannerRight + 1, true, `${testid} ends at ${pill.right}, the banner at ${fit.bannerRight}`);
    assert.equal(pill.display + 1 >= pill.natural, true, `${testid} shows ${pill.display}px of ${pill.natural}px`);
  }
}

test('marisol allergy premed and anticoagulant stay on one banner row and the longest alert shows Premed at 1600x900 and at 1280x800', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const summary = await liveSummary(chartId);
  const history = await historyOf(chartId);
  assert.equal(history.premed_taken_today, null);
  const recordedBy = (flag: string) => history.risk_flags.find((entry) => entry.name === flag && entry.status === 'active')?.recorded_by ?? '';
  const premedBy = recordedBy('premedication');
  const anticoagulantBy = recordedBy('anticoagulant');
  assert.notEqual(premedBy, '');
  assert.notEqual(anticoagulantBy, '');
  const today = await officeToday();
  const identity = identityParts({
    birthDate: summary.identity?.birth_date ?? null,
    today,
    preferredName: summary.identity?.preferred_name ?? null,
    chartNumber: await chartNumberOf('Marisol Vega'),
    responsible: summary.identity?.responsible_party ?? null,
  }).join(' · ');
  const visit = summary.visit;
  assert.ok(visit);
  const visitLine = visitChipText(visit, null, OFFICE_TIMEZONE, today);
  const titles: Record<string, string> = {
    'banner-allergy': 'Penicillin · Rash',
    'banner-premed': `Premed · Amoxicillin 2 g, 1 hour before · Recorded by ${premedBy}`,
    'banner-flag-anticoagulant': `Anticoagulant · Warfarin · Recorded by ${anticoagulantBy}`,
  };
  const fullAlerts: Record<string, string> = Object.fromEntries(MARISOL_ALERTS);
  const shortAlerts: Record<string, string> = { ...fullAlerts, 'banner-premed': 'Premed' };
  await page.setFetchRules([
    {
      urlIncludes: `/charts/${chartId}/summary`,
      method: 'GET',
      respond: {
        status: 200,
        body: { ...summary, missing_forms_count: 0 },
      },
    },
  ]);
  await resizeChartViewport(page, 1600, 900);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
  await expect(page.getByTestId('banner-identity')).toHaveText(identity);
  await expect(page.getByTestId('chart-back')).toHaveText('BackEsc');
  await expect(page.locator('[data-testid="chart-back"] kbd')).toHaveText('Esc');
  await expect(page.getByTestId('chart-tab')).toHaveText('Chart');
  await expect(page.getByTestId('perio-tab')).toHaveText('Perio P');
  await expect(page.locator('[data-testid="perio-tab"] kbd')).toHaveText('P');
  await expect(page.getByTestId('chart-history')).toHaveText('Viewing: Today');
  await expect(page.getByTestId('banner-visit')).toHaveText(visitLine);
  await expect(page.getByTestId('chart-menu')).toHaveText('Menu^Space');
  await expect(page.locator('[data-testid="chart-menu"] kbd')).toHaveText('^Space');
  await expect(page.getByTestId('history-risk')).toHaveText('ASA II; Premed · Amoxicillin 2 g, 1 hour before; Anticoagulant · Warfarin');
  for (const [testid, text] of Object.entries(shortAlerts)) await expect(page.getByTestId(testid)).toHaveText(text);
  for (const [testid, text] of MARISOL_ALERTS) await expect(page.getByTestId(testid)).toHaveAttribute('aria-label', text);
  await assertBannerFitted(page);
  const wide = await alertRowFit();
  assert.deepEqual(
    wide.fixed.map((item) => item.testid),
    [...FIXED_BANNER_IDS],
  );
  for (const item of wide.fixed) {
    assert.equal(item.scrollWidth <= item.clientWidth + 1, true, `${item.testid} is ${item.scrollWidth}px in a ${item.clientWidth}px box`);
  }
  assertAlertsShareOneRow(wide, titles, shortAlerts);
  await resizeChartViewport(page, 1280, 800);
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
  await expect(page.getByTestId('banner-identity')).toHaveText(identity);
  const visitMark = visitLine.lastIndexOf(' · ');
  await expect(page.getByTestId('banner-visit')).toHaveText(visitMark < 0 ? visitLine : visitLine.slice(0, visitMark));
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', visitLine);
  await expect(page.getByTestId('banner-premed')).toHaveText('Premed');
  await expect(page.getByTestId('banner-allergy')).toHaveText('Penicillin · Rash');
  await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveText('Anticoagulant · Warfarin');
  const narrow = await alertRowFit();
  for (const item of narrow.fixed) {
    assert.equal(item.scrollWidth <= item.clientWidth + 1, true, `${item.testid} is ${item.scrollWidth}px in a ${item.clientWidth}px box`);
  }
  assertAlertsShareOneRow(narrow, titles, shortAlerts);
  const widePremed = wide.pills.find((pill) => pill.testid === 'banner-premed');
  const narrowPremed = narrow.pills.find((pill) => pill.testid === 'banner-premed');
  assert.ok(widePremed);
  assert.ok(narrowPremed);
  assert.equal(narrowPremed.text, 'Premed');
  assert.equal(widePremed.text, 'Premed');
  assert.equal(narrowPremed.accessibleName, 'Premed · Amoxicillin 2 g, 1 hour before');
  assert.equal(widePremed.accessibleName, 'Premed · Amoxicillin 2 g, 1 hour before');
  const wideAnticoagulant = wide.pills.find((pill) => pill.testid === 'banner-flag-anticoagulant');
  const narrowAnticoagulant = narrow.pills.find((pill) => pill.testid === 'banner-flag-anticoagulant');
  assert.ok(wideAnticoagulant);
  assert.ok(narrowAnticoagulant);
  assert.equal(wideAnticoagulant.text, 'Anticoagulant · Warfarin');
  assert.equal(narrowAnticoagulant.text, 'Anticoagulant · Warfarin');
});

test('a patient with the seeded premed, anticoagulant, ASA and blood pressure keeps the alerts on the banner and the ASA and vitals on the Medical card', async () => {
  await marisolAt1600(true);
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.overflowChips, []);
  assert.deepEqual(rows.rowOneChips, ['banner-allergy', 'banner-premed', 'banner-flag-anticoagulant', 'banner-forms-missing']);
  for (const chip of ['banner-asa', 'banner-bp', 'banner-money', 'banner-coverage', 'banner-recall', 'banner-premed-taken']) {
    assert.equal(rows.rowOneChips.includes(chip), false, chip);
  }
  await expect(page.getByTestId('banner-allergy')).toHaveText('Penicillin · Rash');
  await expect(page.getByTestId('banner-allergy')).toHaveAttribute('aria-label', 'Penicillin · Rash');
  await expect(page.getByTestId('banner-premed')).toHaveText('Premed');
  await expect(page.getByTestId('banner-premed')).toHaveAttribute('aria-label', 'Premed · Amoxicillin 2 g, 1 hour before');
  await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveText('Anticoagulant · Warfarin');
  await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveAttribute('aria-label', 'Anticoagulant · Warfarin');
  await expect(page.getByTestId('history-risk')).toHaveText('ASA II; Premed · Amoxicillin 2 g, 1 hour before; Anticoagulant · Warfarin');
  await expect(page.getByTestId('history-vitals')).toHaveText('128/82 · pulse 72 · today 8:00 AM');
  await expect(page.getByTestId('banner-asa')).toHaveCount(0);
  await expect(page.getByTestId('banner-bp')).toHaveCount(0);
});

test('the perio card of a patient with seeded risk flags and vitals is reached by scrolling the rail', async () => {
  await marisolAt1600(true);
  await expect(page.getByTestId('history-risk')).toBeVisible();
  const reach = await page.evaluate(() => {
    const rail = document.querySelector('[data-testid="chart-rail"]');
    const card = document.querySelector('[data-testid="perio-card"]');
    if (!rail || !card) return null;
    rail.scrollTop = rail.scrollHeight;
    const box = card.getBoundingClientRect();
    const frame = rail.getBoundingClientRect();
    return { top: box.top, bottom: box.bottom, railTop: frame.top, railBottom: frame.bottom };
  });
  assert.ok(reach);
  assert.equal(reach.top >= reach.railTop - 1 && reach.bottom <= reach.railBottom + 1, true, JSON.stringify(reach));
});

test('the balance figure shows the insurance estimate and keeps the full balance, including a held write-off, where the money appears', async () => {
  await marisolAt1600();
  await expect(page.getByTestId('glance-balance-value')).toHaveText('$295');
  await expect(page.getByTestId('glance-balance-detail')).toHaveText('due $99 · awaiting ins. $196');
  await expect(page.getByTestId('glance-balance-value')).toHaveAttribute('title', 'Balance $295 · due $99 · ins. pending $196');
  const chartId = await chartIdOf(page);
  const summary = await liveSummary(chartId);
  await page.setFetchRules([
    {
      urlIncludes: `/charts/${chartId}/summary`,
      method: 'GET',
      respond: {
        status: 200,
        body: {
          ...summary,
          money: {
            balance_cents: 106750,
            patient_due_cents: 0,
            insurance_pending_cents: 73250,
            write_off_pending_cents: 33500,
            insurance_estimate_cents: 0,
            write_off_estimate_cents: 0,
          },
        },
      },
    },
  ]);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
  await expect(page.getByTestId('glance-balance-value')).toHaveText('$1,067.50');
  await expect(page.getByTestId('glance-balance-detail')).toHaveText('awaiting ins. $732.50 · write-off pending $335');
  await expect(page.getByTestId('glance-balance-value')).toHaveAttribute(
    'title',
    'Balance $1,067.50 · due $0 · ins. pending $732.50 · write-off pending $335',
  );
});

test('a withheld money section leaves the balance figure blank and leaves the other figures', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const summary = await liveSummary(chartId);
  assert.equal(summary.coverage[0]?.annual_max_cents, 452000);
  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, money: null } } },
  ]);
  await resizeChartViewport(page, 1600, 950);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('glance-balance-value')).toHaveText('');
  await expect(page.getByTestId('glance-balance-detail')).toHaveCount(0);
  await expect(page.getByTestId('glance-annual-max-value')).toHaveText('$4,520');
  await expect(page.getByTestId('glance-annual-max-detail')).toHaveText('Cigna PPO');
  await expect(page.getByTestId('banner-money')).toHaveCount(0);
});

test('B books the open patient when nothing is booked and does nothing when a next visit exists', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, EMPTY_PATIENT);
  const summary = await liveSummary(chartId);
  const next = summary.next_visit;
  assert.ok(next);
  const today = await officeToday();
  const booked = nextVisitText(next.date, next.starts_local, today);
  assert.notEqual(booked, 'None booked');
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText(booked);
  await expect(page.getByTestId('glance-book')).toHaveCount(0);
  await expect(page.getByTestId('current-patient-name')).toHaveText(EMPTY_PATIENT);
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText(booked);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'chart');

  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, next_visit: null } } },
  ]);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await expect(page.getByTestId('glance-book')).toHaveText('Book B');
  await expect(page.locator('[data-testid="glance-book"] kbd')).toHaveText('B');
  await page.press('Control+b');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'chart');
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-title')).toHaveText('Chart');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Chart');
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await expect(page.getByTestId('current-patient-name')).toHaveText(EMPTY_PATIENT);
});

test('b types into the quick line and does not book from the perio surface', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, EMPTY_PATIENT);
  const summary = await liveSummary(chartId);
  await page.setFetchRules([
    { urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, next_visit: null } } },
  ]);
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('glance-next-visit-value')).toHaveText('None booked');
  await expect(page.getByTestId('glance-book')).toHaveCount(1);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await page.press('b');
  await expect(page.getByTestId('quick-line')).toHaveValue('b');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('chart')).toBeFocused();
  await page.press('p');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'perio');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'perio');
  await expect(page.getByTestId('glance-book')).toHaveCount(0);
});

test('the whole perio card, trend included, sits inside the rail and the viewport at 1600x950', async () => {
  await marisolAt1600();
  await page.evaluate(() => {
    const rail = document.querySelector('[data-testid="chart-rail"]');
    const card = document.querySelector('[data-testid="perio-card"]');
    if (!(rail instanceof HTMLElement) || !(card instanceof HTMLElement)) return;
    const frame = rail.getBoundingClientRect();
    const box = card.getBoundingClientRect();
    rail.scrollTop += box.top - frame.top;
  });
  await expect(page.getByTestId('perio-trend')).toBeVisible();
  await expect(page.getByTestId('perio-card-facts')).toHaveText('Mobility 1 · #3 · Furcation 2 · #3 B · Stage III · Grade B');
  const edges = await page.evaluate(() => {
    const box = (selector: string) => document.querySelector(selector)?.getBoundingClientRect();
    const byId = (testid: string) => box(`[data-testid="${testid}"]`);
    return {
      factsBottom: byId('perio-card-facts')?.bottom ?? Number.NaN,
      trendTop: byId('perio-trend')?.top ?? Number.NaN,
      trendBottom: byId('perio-trend')?.bottom ?? Number.NaN,
      sparkHeight: box('[data-testid="perio-trend"] svg')?.height ?? Number.NaN,
      figureLine: getComputedStyle(document.querySelector('[data-testid="perio-worst"] .value') as Element).lineHeight,
      card: byId('perio-card')?.bottom ?? Number.NaN,
      rail: byId('chart-rail')?.bottom ?? Number.NaN,
      viewport: window.innerHeight,
    };
  });
  assert.equal(edges.factsBottom <= edges.trendTop, true, `the facts line ends at ${edges.factsBottom}, the trend starts at ${edges.trendTop}`);
  assert.equal(edges.sparkHeight, 28);
  assert.equal(edges.figureLine, '28px');
  assert.equal(edges.trendBottom <= edges.card, true, `the trend ends at ${edges.trendBottom}, the card at ${edges.card}`);
  assert.equal(edges.card <= edges.rail, true, `the perio card ends at ${edges.card}, the rail at ${edges.rail}`);
  assert.equal(edges.card <= edges.viewport, true, `the perio card ends at ${edges.card}, the viewport at ${edges.viewport}`);
});

const STRIP_HEIGHT = 104;

async function mouthPanelFit(): Promise<{ heightOverflow: number; widthOverflow: number; panelHeight: number; stripHeight: number }> {
  return page.evaluate(() => {
    const panel = document.querySelector('[data-testid="tooth-panel"]');
    const strip = document.querySelector('[data-testid="chart-strip"]');
    const columns = panel?.querySelector('.columns');
    if (!panel || !strip || !columns) throw new Error('no tooth panel in the strip');
    return {
      heightOverflow: columns.scrollHeight - columns.clientHeight,
      widthOverflow: columns.scrollWidth - columns.clientWidth,
      panelHeight: panel.getBoundingClientRect().height,
      stripHeight: strip.getBoundingClientRect().height,
    };
  });
}

test('with nothing selected the tooth panel shows the mouth history, one dated column per kind the patient has, and selecting a tooth and pressing Esc swaps it back and forth', async () => {
  await marisolAt1600();
  const dates = (await liveState(await chartIdOf(page))).history_dates;
  const prophy = dates.find((item) => item.kind === 'prophy');
  assert.ok(prophy);
  assert.deepEqual(dates.map((item) => item.kind), ['prophy', 'exam', 'bitewings', 'full_mouth']);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  for (const [kind, title] of [['prophy', 'Prophy'], ['exam', 'Exam'], ['bitewings', 'BWX'], ['full_mouth', 'FMX']]) {
    await expect(page.locator(`[data-testid="tooth-panel-${kind}"] .column-title`)).toHaveText(title);
  }
  await expect(page.getByTestId('tooth-panel-srp')).toHaveCount(0);
  await expect(panelRows('prophy')).toHaveText(`${prophy.service_date} · DEMO-PROPHY Prophylaxis`);
  await expect(panelRows('prophy').locator('.swatch.k-completed')).toHaveCount(1);
  await expect(page.locator('[data-testid="tooth-panel-prophy"] button')).toHaveCount(0);
  const fit = await mouthPanelFit();
  assert.deepEqual(fit, { heightOverflow: 0, widthOverflow: 0, panelHeight: STRIP_HEIGHT, stripHeight: STRIP_HEIGHT });
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.rowOneChips, ['banner-allergy', 'banner-forms-missing']);
  assert.deepEqual(rows.overflowChips, []);
  await arrowToTooth(14);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth 14');
  await expect(page.getByTestId('tooth-panel-prophy')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  await expect(panelRows('prophy')).toHaveText(`${prophy.service_date} · DEMO-PROPHY Prophylaxis`);
});

test('the mouth history fits the strip at 1280x800', async () => {
  await marisolAt1600();
  await resizeChartViewport(page, 1280, 800);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  const fit = await mouthPanelFit();
  assert.deepEqual(fit, { heightOverflow: 0, widthOverflow: 0, panelHeight: STRIP_HEIGHT, stripHeight: STRIP_HEIGHT });
});

test('arrowing to tooth 14 lists its existing, completed and planned entries with dates and the planned label', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await arrowToTooth(14);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth 14');
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await enterLine('d 14 rc', 'Done root canal #14');
  await enterLine('14 x', 'Plan extraction #14');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '14');

  const onTooth = (await liveEntries()).filter((entry) => entry.tooth === '14');
  const existing = onTooth.find((entry) => entry.kind === 'existing_restoration');
  const completed = onTooth.find((entry) => entry.stream === 'procedure' && entry.label === 'DEMO-RCT');
  assert.ok(existing);
  assert.ok(completed);
  await expect(panelRows('existing')).toHaveCount(1);
  assert.equal(existing.material, 'amalgam');
  await expect(panelRows('existing')).toHaveText(`${existing.date} · Amalgam · O`);
  await expect(panelRows('existing').locator('.swatch.k-existing')).toHaveCount(1);
  await expect(panelRows('completed')).toHaveCount(1);
  await expect(panelRows('completed')).toHaveText(`${completed.date} · DEMO-RCT Root canal · ${PROCEDURE_PROVIDER}`);
  await expect(panelRows('completed').locator('.swatch.k-completed')).toHaveCount(1);
  await expect(panelRows('planned')).toHaveCount(1);
  await expect(panelRows('planned')).toHaveText('PLANNED · DEMO-EXT Extraction');
  await expect(panelRows('planned').locator('.swatch.k-planned')).toHaveCount(1);
  await expect(panelRows('condition')).toHaveCount(0);
  await expect(page.locator('[data-testid="tooth-panel-condition"]')).toContainText('None');

  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('chart')).toBeFocused();
  await page.press('ArrowRight');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth 15');
  const fracture = (await liveEntries()).find((entry) => entry.tooth === '15' && entry.kind === 'fracture');
  assert.ok(fracture);
  await expect(panelRows('condition')).toHaveText(`${fracture.date} · Fracture`);
  await expect(panelRows('completed')).toHaveCount(0);
});

async function redsOutsideAlertChips(): Promise<{ found: string[]; alertChips: number }> {
  return page.evaluate(() => {
    const root = document.querySelector('[data-testid="chart"]');
    const resolve = (token: string) => {
      const probe = document.createElement('span');
      probe.style.color = `var(${token})`;
      root?.appendChild(probe);
      const value = getComputedStyle(probe).color;
      probe.remove();
      return value;
    };
    const tokens = new Set(['--alert', '--alert-border', '--alert-bg'].map(resolve));
    const reddish = (paint: string) => {
      const match = /rgba?\((\d+), (\d+), (\d+)/.exec(paint);
      if (!match) return false;
      const [red, green, blue] = [Number(match[1]), Number(match[2]), Number(match[3])];
      return red >= 150 && green <= 90 && blue <= 90;
    };
    const found: string[] = [];
    let alertChips = 0;
    for (const element of document.querySelectorAll('[data-testid="chart"] *')) {
      const style = getComputedStyle(element);
      const paints = [
        style.color,
        style.backgroundColor,
        style.borderTopColor,
        style.borderRightColor,
        style.borderBottomColor,
        style.borderLeftColor,
        style.outlineColor,
        style.fill,
        style.stroke,
      ];
      if (!paints.some((paint) => tokens.has(paint) || reddish(paint))) continue;
      const pill = element.closest('.pill[data-kind^="alert"]');
      if (pill) {
        if (element === pill) alertChips += 1;
        continue;
      }
      found.push(element.getAttribute('data-testid') ?? element.tagName);
    }
    return { found, alertChips };
  });
}

test('an allergy recorded with its reaction shows on the banner as an alert chip naming the reaction', async () => {
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  const allergen = ALLERGY_WIDE_ENOUGH_TO_PUSH_THE_NEXT_CHIP_DOWN;
  await pressSequence(page, ['Control+k', 'r', 'h', 'a']);
  await answer(page, 'Allergen', allergen);
  await answer(page, 'Reaction', 'Hives');
  await confirmWithY(page, 'Record allergy', `Record allergy ${allergen} for Owen Mbeki?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');
  const recorded = (await liveHistory()).allergies.find((entry) => entry.name === allergen);
  assert.ok(recorded);
  const text = `${allergen} · Hives`;
  const chip = page.locator('[data-testid="chart-alert"] [data-testid="banner-allergy"]');
  await expect(chip).toHaveCount(1);
  await expect(chip).toHaveText(text);
  await expect(chip).toHaveAttribute('aria-label', text);
  await expect(chip).toHaveAttribute('title', text);
  await expect(chip).toHaveAttribute('data-kind', 'alert');
  await expect(page.getByTestId('banner-allergy-unknown')).toHaveCount(0);
  await expect(page.getByTestId('history-allergy-status')).toHaveCount(0);
  await assertBannerFitted(page);
  await resizeChartViewport(page, 1600, 950);
  const wide = await headerRows(page);
  assertHeaderRule(wide);
  assert.deepEqual(wide.overflowChips, []);
  assert.deepEqual(wide.rowOneChips, ['banner-allergy', 'banner-review', 'banner-forms-missing']);
  await expect(page.getByTestId('banner-allergy')).toHaveText(text);
  await resizeChartViewport(page, 1280, 800);
  const narrow = await headerRows(page);
  assertHeaderRule(narrow);
  assert.deepEqual(narrow.overflowChips, []);
  assert.deepEqual(narrow.rowOneChips, ['banner-allergy', 'banner-review', 'banner-forms-missing']);
  await expect(page.getByTestId('banner-allergy')).toHaveText(text);
  await expect(page.getByTestId('banner-allergy')).toHaveAttribute('aria-label', text);
  await expect(page.getByTestId('banner-allergy')).toHaveAttribute('title', text);
  await expect(page.getByTestId('banner-review')).toHaveText('History not reviewed');
  const widths = await page.evaluate(() => {
    const measure = (testid: string) => {
      const pill = document.querySelector(`[data-testid="${testid}"]`);
      if (!(pill instanceof HTMLElement)) return null;
      const label = pill.querySelector('.pill-label');
      const node = label instanceof HTMLElement ? label : pill;
      return {
        natural: node.scrollWidth,
        display: node.clientWidth,
        text: (pill.textContent ?? '').replace(/\s+/g, ' ').trim(),
        name: pill.getAttribute('aria-label') ?? '',
      };
    };
    return { allergy: measure('banner-allergy'), review: measure('banner-review') };
  });
  assert.ok(widths.allergy);
  assert.ok(widths.review);
  assert.equal(widths.allergy.text, text);
  assert.equal(widths.allergy.name, text);
  assert.equal(widths.allergy.display + 1 >= widths.allergy.natural, true, `allergy shows ${widths.allergy.display}px of ${widths.allergy.natural}px`);
  assert.equal(widths.review.text, 'History not reviewed');
  assert.equal(widths.review.display + 1 >= widths.review.natural, true, `review shows ${widths.review.display}px of ${widths.review.natural}px`);
  const reds = await redsOutsideAlertChips();
  assert.deepEqual(reds.found, []);
  assert.equal(reds.alertChips > 0, true);
});

test('the notes strip flags an unsigned note and then names who signed it, and the tooth panel lists the note on its tooth', async () => {
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await arrowToTooth(3);
  const tag = marker();
  await openNoteMenu(page, 'w');
  await answerSections(page, { S: `Sensitive upper right ${tag}`, O: 'Cold test positive' });
  await confirmWithY(page, 'Save note', 'Save note for Owen Mbeki, Dr. Naomi Abernathy?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note saved');

  const written = await liveNoteWith(page, tag);
  const strip = noteCard(page, written.id);
  await expect(strip.getByTestId('note-signed')).toHaveText('Not signed');
  await expect(strip.getByTestId('note-signed')).toHaveAttribute('data-kind', 'warning');
  await expect(page.getByTestId('notes-more')).toHaveText('1 note');
  await expect(strip.getByTestId('note-author')).toHaveText(`${await officeLocal(page, written.recorded_at)} · ${written.author_name}`);
  const writtenOn = (await officeLocal(page, written.recorded_at)).slice(0, 10);
  await expect(panelRows('note')).toHaveText(`${writtenOn} · S: Sensitive upper right ${tag}`);

  await openNoteMenu(page, 's');
  await chooseNote(page, 'Note to sign', tag);
  await confirmWithY(page, 'Sign note', `Sign the note by ${written.author_name} of ${written.recorded_at}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note signed');
  const signed = await liveNoteWith(page, tag);
  assert.ok(signed.signed);
  await expect(strip.getByTestId('note-signed')).toHaveText(`Signed by ${signed.signed.signer_name} · ${await officeLocal(page, signed.signed.signed_at)}`);
  await expect(strip.getByTestId('note-signed')).toHaveAttribute('data-kind', 'status');
  await expect(strip.locator('.pill[data-kind="warning"]')).toHaveCount(0);
});

test('the perio card shows the worst site, bleeding share, worst attachment loss and sites measured from the demo exam', async () => {
  await openChartAsClinician(page, 'Leilani Kahale');
  const served = (await liveSummary(await chartIdOf(page))).perio_exams;
  assert.equal(served.length, 1);
  assert.deepEqual(served[0].worst_cal_site, { tooth: 3, site: 'B' });
  await page.startKeyboardOnly();
  await expect(page.getByTestId('perio-card-exam')).toHaveText(`Latest exam ${served[0].exam_on}`);
  await expect(page.getByTestId('perio-worst-value')).toHaveText('5');
  await expect(page.getByTestId('perio-worst-site')).toHaveText('#3 B');
  await expect(page.getByTestId('perio-bop-value')).toHaveText('11.1%');
  await expect(page.getByTestId('perio-bop-sites')).toHaveText('1/9 probed sites · partial');
  await expect(page.getByTestId('perio-cal-value')).toHaveText('7');
  await expect(page.getByTestId('perio-cal-site')).toHaveText('#3 B');
  await expect(page.getByTestId('perio-sites-value')).toHaveText('9');
  await expect(page.locator('[data-testid="perio-sites"] .unit')).toHaveText(`/${served[0].sites_eligible}`);
  await expect(page.getByTestId('perio-trend-empty')).toHaveText('A trend needs two or more exams.');
  await expect(page.getByTestId('perio-card-empty')).toHaveCount(0);
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
});

test('the perio card shows the figures and trend the summary sends, not figures of its own', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Leilani Kahale');
  const summary = await liveSummary(chartId);
  const newerExam = shiftDate(summary.perio_exams[0].exam_on, 1);
  const sent: ChartSummaryPayload = {
    ...summary,
    perio_exams: [
      {
        id: 'newer',
        exam_on: newerExam,
        worst_depth_mm: 8,
        worst_site: { tooth: 14, site: 'DL' },
        worst_cal_mm: 9,
        worst_cal_site: { tooth: 2, site: 'MB' },
        bleeding_pct_tenths: 375,
        bleeding_sites: 3,
        sites_assessed: 8,
        sites_eligible: 12,
        coverage: 'partial',
        worst_mobility: null,
        mobility_teeth: [],
        worst_furcation: null,
        furcation_sites: [],
        stage: null,
        grade: null,
      },
      { ...summary.perio_exams[0] },
    ],
  };
  await page.setFetchRules([{ urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: sent } }]);
  await openChartAsClinician(page, 'Leilani Kahale');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('perio-card-exam')).toHaveText(`Latest exam ${newerExam}`);
  await expect(page.getByTestId('perio-worst-value')).toHaveText('8');
  await expect(page.getByTestId('perio-worst-site')).toHaveText('#14 DL');
  await expect(page.getByTestId('perio-bop-value')).toHaveText('37.5%');
  await expect(page.getByTestId('perio-bop-sites')).toHaveText('3/8 probed sites · partial');
  await expect(page.getByTestId('perio-cal-value')).toHaveText('9');
  await expect(page.getByTestId('perio-cal-site')).toHaveText('#2 MB');
  await expect(page.getByTestId('perio-sites-value')).toHaveText('8');
  await expect(page.locator('[data-testid="perio-sites"] .unit')).toHaveText('/12');
  await expect(page.locator('[data-testid="perio-trend"] .dates li')).toHaveCount(2);
});

const SAFETY_PATIENT = 'Priya Nandakumar';
const FLAGS: Array<[string, string]> = [
  ['immunosuppression', 'prednisone'],
  ['prosthetic_joint', 'L knee 2021'],
  ['bisphosphonate', 'alendronate'],
  ['pregnancy', 'due Mar 2027'],
  ['anticoagulant', 'warfarin'],
  ['premedication', 'amoxicillin 2 g'],
  ['asa', 'II'],
];

async function postCommand(chartId: string, command: Record<string, unknown>): Promise<void> {
  const response = await fetch(new URL(`/api/charts/${encodeURIComponent(chartId)}/commands`, page.baseURL), {
    method: 'POST',
    headers: { 'content-type': 'application/json', cookie: `session=${await page.sessionCookie()}` },
    body: JSON.stringify({ idempotency_key: crypto.randomUUID(), commands: [command] }),
    signal: AbortSignal.timeout(waitDeadline()),
  });
  assert.equal(response.ok, true, await response.text());
}

async function historyOf(chartId: string): Promise<MedicalHistoryPayload> {
  const response = await pageJson(page, `/api/charts/${chartId}/history`);
  assert.equal(response.ok, true);
  return response.body as MedicalHistoryPayload;
}

async function endSafetyRecords(chartId: string): Promise<void> {
  const history = await historyOf(chartId);
  const open = [
    ...history.risk_flags.map((entry) => ({ kind: 'risk_flag', entry })),
    ...history.vitals.map((entry) => ({ kind: 'vital_sign', entry })),
  ].filter((item) => item.entry.allowed_actions.includes('inactivate'));
  for (const item of open) {
    await postCommand(chartId, { command: 'history_inactivated', kind: item.kind, id: item.entry.id, reason: 'Test cleanup' });
  }
}

async function withSafetyRecords(body: (chartId: string) => Promise<void>): Promise<void> {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, SAFETY_PATIENT);
  await endSafetyRecords(chartId);
  try {
    for (const [name, detail] of FLAGS) {
      await postCommand(chartId, { command: 'record_history', kind: 'risk_flag', name, detail });
    }
    await postCommand(chartId, { command: 'record_history', kind: 'vital_sign', name: '120/80', detail: '72' });
    await body(chartId);
  } finally {
    await page.setFetchRules([]);
    await endSafetyRecords(chartId);
  }
}

async function stubHistory(chartId: string, change: (history: MedicalHistoryPayload) => void): Promise<void> {
  const history = await historyOf(chartId);
  change(history);
  await page.setFetchRules([{ urlIncludes: `/charts/${chartId}/history`, method: 'GET', respond: { status: 200, body: history } }]);
}

function activeVital(history: MedicalHistoryPayload): MedicalHistoryPayload['vitals'][number] {
  const vital = history.vitals.find((entry) => entry.status === 'active');
  assert.ok(vital);
  return vital;
}

async function expectTexts(locator: Locator, texts: string[]): Promise<void> {
  await expect(locator).toHaveCount(texts.length);
  for (const [index, text] of texts.entries()) await expect(locator.nth(index)).toHaveText(text);
}

function twelveHour(local: string): string {
  const hours = Number(local.slice(11, 13));
  return `${((hours + 11) % 12) + 1}:${local.slice(14, 16)} ${hours >= 12 ? 'PM' : 'AM'}`;
}

async function openSafetyChart(): Promise<void> {
  await openChartAsClinician(page, SAFETY_PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('history-card')).toBeVisible();
}

const PRIYA_ALERTS: Array<[string, string, string]> = [
  ['banner-premed', 'Premed', 'Premed · amoxicillin 2 g'],
  ['banner-flag-pregnancy', 'Pregnant', 'Pregnant · due Mar 2027'],
  ['banner-flag-anticoagulant', 'Anticoagulant', 'Anticoagulant · warfarin'],
  ['banner-flag-bisphosphonate', 'Bisphosphonate', 'Bisphosphonate · alendronate'],
  ['banner-flag-immunosuppression', 'Immunosuppressed · prednisone', 'Immunosuppressed · prednisone'],
  ['banner-flag-prosthetic-joint', 'Prosthetic joint · L knee 2021', 'Prosthetic joint · L knee 2021'],
];

async function expectFlagFace(testid: string, visible: string, full: string, recordedBy: string): Promise<void> {
  const pill = page.getByTestId(testid);
  await expect(pill).toHaveText(visible);
  await expect(pill).toHaveAttribute('aria-label', full);
  await expect(pill).toHaveAttribute('title', `${full} · Recorded by ${recordedBy}`);
}

test('each risk flag shows as a red alert chip in the fixed order, and premed becomes a status chip once taken today', async () => {
  await withSafetyRecords(async (chartId) => {
    await resizeChartViewport(page, 1600, 950);
    await openSafetyChart();
    const history = await historyOf(chartId);
    const recordedBy = (name: string) => {
      const entry = history.risk_flags.find((flag) => flag.name === name && flag.status === 'active');
      assert.ok(entry);
      return entry.recorded_by;
    };
    const alerts = page.locator('[data-testid="chart-alert"] .pill[data-kind="alert"]');
    await expectTexts(alerts, PRIYA_ALERTS.map(([, visible]) => visible));
    for (const [testid, visible, full] of PRIYA_ALERTS) {
      const flag = testid === 'banner-premed' ? 'premedication' : testid.slice('banner-flag-'.length).replaceAll('-', '_');
      await expectFlagFace(testid, visible, full, recordedBy(flag));
    }
    await expect(page.getByTestId('banner-allergy-unknown')).toHaveText('Allergies not asked');
    await expect(page.getByTestId('banner-review')).toHaveText('History not reviewed');
    await expect(page.getByTestId('banner-premed-taken')).toHaveCount(0);
    await expect(page.getByTestId('banner-asa')).toHaveCount(0);
    await expect(page.getByTestId('banner-bp')).toHaveCount(0);
    const vital = activeVital(history);
    await expect(page.getByTestId('history-risk')).toHaveText(
      'ASA II; Premed · amoxicillin 2 g; Pregnant · due Mar 2027; Anticoagulant · warfarin; Bisphosphonate · alendronate; Immunosuppressed · prednisone; Prosthetic joint · L knee 2021',
    );
    await expect(page.getByTestId('history-vitals')).toHaveText(
      `120/80 · pulse 72 · today ${twelveHour(await officeLocal(page, vital.recorded_at))}`,
    );
    await expect(page.getByTestId('history-vitals')).toHaveAttribute('title', vital.recorded_by);
    const openRows = await headerRows(page);
    assert.equal(openRows.rowOneHeight <= 52, true, `header row one is ${openRows.rowOneHeight}px tall`);
    assert.equal(openRows.rowOneFits, true, 'the chips on row one overflow it');
    assert.equal(openRows.nextWouldFit, false, 'a chip went to row two although it fit on row one');
    assert.equal(openRows.overflowBelow, true);
    assert.equal((openRows.overflowSpan ?? 0) > 0.9, true, `row two spans ${openRows.overflowSpan} of the header`);
    assert.deepEqual(openRows.rowOneChips, [
      'banner-premed',
      'banner-flag-pregnancy',
      'banner-flag-anticoagulant',
      'banner-flag-bisphosphonate',
      'banner-allergy-unknown',
    ]);
    assert.deepEqual(openRows.overflowChips, [
      'banner-flag-immunosuppression',
      'banner-flag-prosthetic-joint',
      'banner-review',
      'banner-forms-missing',
    ]);
    assert.deepEqual(openRows.overflowKinds, ['alert', 'alert', 'warning', 'warning']);
    const redScan = await redsOutsideAlertChips();
    assert.deepEqual(redScan.found, []);
    await expect(page.locator('.pill[data-kind^="alert"]')).toHaveCount(redScan.alertChips);
    assert.equal(redScan.alertChips > 0, true);

    await postCommand(chartId, { command: 'premed_taken' });
    await page.reload();
    await expect(page.getByTestId('history-card')).toBeVisible();
    const taken = (await historyOf(chartId)).premed_taken_today;
    assert.ok(taken);
    const time = twelveHour(await officeLocal(page, taken.recorded_at));
    await expect(page.getByTestId('banner-premed-taken')).toHaveCount(0);
    await expect(page.getByTestId('banner-premed')).toHaveCount(0);
    await expectTexts(alerts, PRIYA_ALERTS.slice(1).map(([, visible]) => visible));
    for (const [testid, visible, full] of PRIYA_ALERTS.slice(1)) {
      await expectFlagFace(testid, visible, full, recordedBy(testid.slice('banner-flag-'.length).replaceAll('-', '_')));
    }
    await expect(page.getByTestId('banner-review')).toHaveText('History not reviewed');
    await expect(page.getByTestId('history-risk')).toContainText(`ASA II; Premed · amoxicillin 2 g · taken ${time}; Pregnant`);
    const takenRows = await headerRows(page);
    assert.equal(takenRows.rowOneFits, true, 'the chips on row one overflow it');
    assert.equal(takenRows.nextWouldFit, false, 'a chip went to row two although it fit on row one');
    assert.deepEqual(takenRows.rowOneChips, [
      'banner-flag-pregnancy',
      'banner-flag-anticoagulant',
      'banner-flag-bisphosphonate',
      'banner-allergy-unknown',
    ]);
    assert.deepEqual(takenRows.overflowChips, [
      'banner-flag-immunosuppression',
      'banner-flag-prosthetic-joint',
      'banner-review',
      'banner-forms-missing',
    ]);
    assert.deepEqual(takenRows.overflowKinds, ['alert', 'alert', 'warning', 'warning']);
  });
});

test('a blood pressure warns at a systolic of 180 or a diastolic of 110 and not one point below either', async () => {
  await withSafetyRecords(async (chartId) => {
    const cases: Array<[string, string]> = [
      ['179/109', 'status'],
      ['180/90', 'warning'],
      ['150/110', 'warning'],
      ['179/110', 'warning'],
      ['180/109', 'warning'],
    ];
    for (const [reading, kind] of cases) {
      await stubHistory(chartId, (history) => {
        activeVital(history).name = reading;
      });
      await openSafetyChart();
      const vital = activeVital(await historyOf(chartId));
      await expect(page.getByTestId('history-vitals')).toHaveText(
        `${reading} · pulse 72 · today ${twelveHour(await officeLocal(page, vital.recorded_at))}`,
      );
      if (kind === 'status') {
        await expect(page.getByTestId('banner-bp')).toHaveCount(0);
      } else {
        await expect(page.getByTestId('banner-bp')).toHaveText(`BP ${reading}`);
        await expect(page.getByTestId('banner-bp')).toHaveAttribute('data-kind', 'warning');
      }
    }
  });
});

test('a blood pressure from an earlier day shows no banner chip but stays on the Medical card with its date and recorder', async () => {
  await withSafetyRecords(async (chartId) => {
    const vital = activeVital(await historyOf(chartId));
    const yesterday = shiftDate(vital.recorded_on, -1);
    await stubHistory(chartId, (history) => {
      activeVital(history).recorded_on = yesterday;
    });
    await openSafetyChart();
    await expect(page.getByTestId('banner-bp')).toHaveCount(0);
    await expect(page.getByTestId('history-vitals')).toHaveText(`120/80 · pulse 72 · ${yesterday} ${twelveHour(await officeLocal(page, vital.recorded_at))}`);
    await expect(page.getByTestId('history-vitals')).toHaveAttribute('title', vital.recorded_by);
  });
});

test('ASA II stays off the banner and ASA III is a warning chip', async () => {
  await withSafetyRecords(async (chartId) => {
    await openSafetyChart();
    await expect(page.getByTestId('banner-asa')).toHaveCount(0);
    await expect(page.getByTestId('history-risk')).toHaveText(
      'ASA II; Premed · amoxicillin 2 g; Pregnant · due Mar 2027; Anticoagulant · warfarin; Bisphosphonate · alendronate; Immunosuppressed · prednisone; Prosthetic joint · L knee 2021',
    );
    await stubHistory(chartId, (history) => {
      const asa = history.risk_flags.find((entry) => entry.name === 'asa' && entry.status === 'active');
      assert.ok(asa);
      asa.detail = 'III';
    });
    await openSafetyChart();
    await expect(page.getByTestId('banner-asa')).toHaveText('ASA III');
    await expect(page.getByTestId('banner-asa')).toHaveAttribute('data-kind', 'warning');
    await expect(page.getByTestId('history-risk')).toHaveText(
      'ASA III; Premed · amoxicillin 2 g; Pregnant · due Mar 2027; Anticoagulant · warfarin; Bisphosphonate · alendronate; Immunosuppressed · prednisone; Prosthetic joint · L knee 2021',
    );
  });
});

async function commandPostsSince(cursor: number): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands')).length;
}

test('the seeded plan items show the patient portion from the Cigna PPO terms and the accept confirm names it, and nothing is posted', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-item').nth(0)).toContainText('#20 · DEMO-RET Bridge retainer · $1,050 · patient $210');
  await expect(page.getByTestId('plan-item').nth(1)).toContainText('#21 · DEMO-PON Pontic · $980 · patient $476');
  await expect(page.getByTestId('plan-item').nth(2)).toContainText('#22 · DEMO-RET Bridge retainer · $1,050 · patient $1,050');
  await expect(page.getByTestId('plan-item').nth(3)).toContainText('#32 · DEMO-EXT Extraction · $210 · patient $210');
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText('Accept #20 DEMO-RET Bridge retainer ($1,050, patient $210) for Marisol Vega?');
  await page.press('Escape');
  assert.equal(await commandPostsSince(cursor), 0);
});

test('plan items whose coverage terms are unknown show no patient portion and the accept confirm names only the price', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const summary = await liveSummary(chartId);
  const items = summary.plan?.items ?? [];
  assert.equal(items.length, 4);
  const unknown = { ...summary, plan: { ...summary.plan, items: items.map((item) => ({ ...item, estimate: null })) } };
  await page.setFetchRules([{ urlIncludes: `/charts/${chartId}/summary`, method: 'GET', respond: { status: 200, body: unknown } }]);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  for (const index of [0, 1, 2, 3]) await expect(page.getByTestId('plan-item').nth(index)).not.toContainText('patient');
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('1');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText('Accept #20 DEMO-RET Bridge retainer ($1,050) for Marisol Vega?');
  await page.press('Escape');
  assert.equal(await commandPostsSince(cursor), 0);
});

test('a user without plan.write sees the plan rows dimmed and the accept and decline rows naming plan.write, and choosing one posts nothing', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, 'Marisol Vega');
  assert.equal(await page.getByTestId('plan-item').nth(0).attribute('data-dimmed'), null);
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'plan.write' }]);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  for (const index of [0, 1, 2, 3]) await expect(page.getByTestId('plan-item').nth(index)).toHaveAttribute('data-dimmed', 'true');
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r']);
  for (const row of ['accept', 'decline']) {
    await expect(page.getByTestId(`menu-row-record.${row}`)).toHaveClass(/dimmed/);
    await expect(page.getByTestId(`menu-row-record.${row}`)).toContainText('Needs treatment planning access');
  }
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  assert.equal(await commandPostsSince(cursor), 0);
});

test('a user who holds plan.write only at a second office is not dimmed on the plan rows or r a, and the accept posts', async () => {
  await signInClinician(page);
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string; name: string; timezone: string }>;
  const here = offices[0];
  const permissions = await pageJson(page, `/api/permissions?office_id=${here.id}`);
  assert.equal((permissions.body as { held: string[] }).held.includes('plan.write'), true);
  const second = { ...here, id: differentId(here.id), name: 'Second office' };
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { status: 200, body: [here, second] } },
    { urlIncludes: `/api/permissions?office_id=${here.id}`, method: 'GET', dropHeldPermission: 'plan.write' },
    { urlIncludes: `/api/permissions?office_id=${second.id}`, method: 'GET', respond: { status: 200, body: permissions.body } },
  ]);
  const narrowed = await pageJson(page, `/api/permissions?office_id=${here.id}`);
  assert.equal((narrowed.body as { held: string[] }).held.includes('plan.write'), false);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  assert.equal(await page.getByTestId('plan-item').nth(0).attribute('data-dimmed'), null);
  await pressSequence(page, ['Control+k', 'r']);
  await expect(page.getByTestId('menu-row-record.accept')).not.toHaveClass(/dimmed/);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Accepted #20 DEMO-RET Bridge retainer for Marisol Vega');
  const after = (await liveSummary(await chartIdNamed(page, 'Marisol Vega'))).plan?.items ?? [];
  assert.equal(after[0]?.decision?.decision, 'accepted');
});

const DIMA_FIRST = '“Dima” · ';

async function openCardFromChart(): Promise<void> {
  await pressSequence(page, ['Control+k', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

test('a patient without a preferred name or an interpreter keeps the one-row header and carries sex, language and provider of record in the name tooltip', async () => {
  await marisolAt1600();
  const summary = await liveSummary(await chartIdOf(page));
  assert.deepEqual(
    [summary.identity?.preferred_name, summary.identity?.interpreter_needed, summary.identity?.provider_of_record?.name],
    [null, false, PROCEDURE_PROVIDER],
  );
  const identity = await page.getByTestId('banner-identity').text();
  assert.equal(identity?.includes('“'), false);
  await expect(page.getByTestId('banner-interpreter')).toHaveCount(0);
  await expect(page.locator('.who')).toHaveAttribute('title', `female · Spanish · Provider of record ${PROCEDURE_PROVIDER}`);
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.overflowChips, []);
  assert.deepEqual(rows.rowOneChips, ['banner-allergy', 'banner-forms-missing']);
});

test('a patient who needs an interpreter shows the preferred name first in the meta line and the interpreter chip first among the warnings', async () => {
  await signInClinician(page);
  const summary = await liveSummary(await chartIdNamed(page, 'Dmitri Kowalczyk'));
  assert.deepEqual(
    [summary.identity?.preferred_name, summary.identity?.language, summary.identity?.interpreter_needed],
    ['Dima', 'ru', true],
  );
  await resizeChartViewport(page, 1600, 950);
  await openChartAsClinician(page, 'Dmitri Kowalczyk');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('banner-interpreter')).toHaveText('Interpreter · Russian');
  await expect(page.getByTestId('banner-interpreter')).toHaveAttribute('data-kind', 'warning');
  const identity = await page.getByTestId('banner-identity').text();
  assert.equal(identity?.startsWith(DIMA_FIRST), true, identity ?? '');
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  const chips = [...rows.rowOneChips, ...rows.overflowChips];
  const kinds = [...rows.rowOneKinds, ...rows.overflowKinds];
  assert.equal(chips[kinds.indexOf('warning')], 'banner-interpreter');
  await expect(page.locator('.who')).toHaveAttribute('title', 'male · Russian');
});

test('the patient card shows goes by, sex, language with the interpreter note and provider of record, and a dash for each absent value', async () => {
  await marisolAt1600();
  await openCardFromChart();
  await expect(page.getByTestId('patient-card-goes-by')).toHaveText('—');
  await expect(page.getByTestId('patient-card-sex')).toHaveText('Female');
  await expect(page.getByTestId('patient-card-language')).toHaveText('Spanish');
  await expect(page.getByTestId('patient-card-provider')).toHaveText(PROCEDURE_PROVIDER);
  await page.press('Escape');
  await openChartAsClinician(page, 'Dmitri Kowalczyk');
  await page.startKeyboardOnly();
  await openCardFromChart();
  await expect(page.getByTestId('patient-card-goes-by')).toHaveText('Dima');
  await expect(page.getByTestId('patient-card-sex')).toHaveText('Male');
  await expect(page.getByTestId('patient-card-language')).toHaveText('Russian · interpreter needed');
  await expect(page.getByTestId('patient-card-provider')).toHaveText('—');
});

test('a predetermination line on the Plan card keeps the header on one row and leaves every card reachable in the rail', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol Vega');
  const people = (await pageJson(page, '/api/people?q=Marisol')).body as Array<{ display_name: string; patient_id: string | null }>;
  const patientId = people.find((person) => person.display_name.startsWith('Marisol'))?.patient_id;
  assert.ok(patientId);
  const claims = (await pageJson(page, `/api/patients/${patientId}/claims`)).body as { coverages: Array<{ coverage_id: string }> };
  const items = (await pageJson(page, `/api/charts/${chartId}/planned-items`)).body as Array<{ plan_item_id: string }>;
  const recorded = await pageJson(page, `/api/patients/${patientId}/predeterminations`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: claims.coverages[0].coverage_id,
      plan_item_ids: items.slice(0, 2).map((item) => item.plan_item_id),
      number: 'RAIL1',
      approved_cents: 94400,
      expires_on: '2099-05-11',
    },
  });
  assert.equal(recorded.ok, true);
  await marisolAt1600();
  await expect(page.getByTestId('plan-footer')).toContainText('Predetermination RAIL1 · 2 items · approved $944 · expires May 11, 2099');
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.overflowChips, []);
  const reach = await page.evaluate(() => {
    const rail = document.querySelector('[data-testid="chart-rail"]');
    const card = document.querySelector('[data-testid="perio-card"]');
    if (!rail || !card) return null;
    rail.scrollTop = rail.scrollHeight;
    const box = card.getBoundingClientRect();
    const frame = rail.getBoundingClientRect();
    return { top: box.top, bottom: box.bottom, railTop: frame.top, railBottom: frame.bottom };
  });
  assert.ok(reach);
  assert.equal(reach.top >= reach.railTop - 1 && reach.bottom <= reach.railBottom + 1, true, JSON.stringify(reach));
});
