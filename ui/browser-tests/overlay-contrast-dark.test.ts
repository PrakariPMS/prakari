import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard, type FetchRule } from './browser.ts';
import type { BreakglassReviewPayload, DaySheetPayload, OfficePayload, PermissionsPayload, ReportPayload } from '../src/lib/api/types.ts';
import { chartIdNamed, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { ledgerKit } from './ledger.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-overlay-contrast-dark', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const { sessionFor, asUser } = ledgerKit(page);

const MINIMUM_RATIO = 4.5;
const SHOWN_TIMEOUT_MS = 20_000;
const CHART_PATIENT = 'Marisol Vega';
const CHART_WITHOUT_PERIO = 'Theo Lindqvist';

type Measured = { ratio: number; text: string; ink: string; behind: string; tag: string; read: number };

const WORST_CONTRAST = `(root) => {
  const canvas = document.createElement('canvas');
  canvas.width = 1;
  canvas.height = 1;
  const context = canvas.getContext('2d', { willReadFrequently: true });
  const rgba = (paint) => {
    context.clearRect(0, 0, 1, 1);
    context.fillStyle = '#000000';
    context.fillStyle = paint;
    context.fillRect(0, 0, 1, 1);
    const [red, green, blue, alpha] = context.getImageData(0, 0, 1, 1).data;
    return { red, green, blue, alpha: alpha / 255 };
  };
  const over = (top, under) => ({
    red: top.red * top.alpha + under.red * (1 - top.alpha),
    green: top.green * top.alpha + under.green * (1 - top.alpha),
    blue: top.blue * top.alpha + under.blue * (1 - top.alpha),
    alpha: 1,
  });
  const luminance = (paint) => {
    const channel = (value) => {
      const unit = value / 255;
      return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * channel(paint.red) + 0.7152 * channel(paint.green) + 0.0722 * channel(paint.blue);
  };
  const backdrop = (element) => {
    const layers = [];
    for (let node = element; node; node = node.parentElement) {
      const paint = rgba(getComputedStyle(node).backgroundColor);
      if (paint.alpha > 0) layers.push(paint);
      if (paint.alpha === 1) break;
    }
    return layers.reduceRight((under, layer) => over(layer, under), { red: 255, green: 255, blue: 255, alpha: 1 });
  };
  const fade = (element) => {
    let opacity = 1;
    for (let node = element; node; node = node.parentElement) opacity *= Number(getComputedStyle(node).opacity);
    return opacity;
  };
  const worst = { ratio: Infinity, text: '', ink: '', behind: '', tag: '' };
  let read = 0;
  for (const element of [root, ...root.querySelectorAll('*')]) {
    const own = Array.from(element.childNodes).filter((node) => node.nodeType === Node.TEXT_NODE).map((node) => node.textContent.trim()).join(' ').trim();
    if (own === '' || getComputedStyle(element).visibility === 'hidden') continue;
    const behind = backdrop(element);
    const paint = rgba(getComputedStyle(element).color);
    const ink = over({ ...paint, alpha: paint.alpha * fade(element) }, behind);
    const [lighter, darker] = [luminance(ink), luminance(behind)].sort((a, b) => b - a);
    const ratio = (lighter + 0.05) / (darker + 0.05);
    read += 1;
    if (ratio < worst.ratio) Object.assign(worst, { ratio, text: own.slice(0, 40), ink: JSON.stringify(ink), behind: JSON.stringify(behind), tag: element.tagName.toLowerCase() + '.' + element.className });
  }
  return { ...worst, read };
}`;

async function measure(selector: string): Promise<Measured> {
  await page.locator(selector).first().waitFor({ state: 'visible', timeout: SHOWN_TIMEOUT_MS });
  const data = await page.evalScript(`(${WORST_CONTRAST})(document.querySelector(${JSON.stringify(selector)}))`);
  return data.result as Measured;
}

function assertReadable(label: string, worst: Measured): void {
  assert.ok(worst.read > 0, `${label}: no text was measured`);
  assert.ok(
    worst.ratio >= MINIMUM_RATIO,
    `${label}: ${worst.ratio.toFixed(2)}:1 for "${worst.text}" in ${worst.tag}, ink ${worst.ink} on ${worst.behind}`,
  );
}

const PRODUCTION_REPORT: ReportPayload = {
  name: 'production',
  title: 'Production',
  generated_at: '2026-11-16T21:42:09Z',
  period: { from: '2026-11-01', to: '2026-11-30', label: 'This month' },
  office_id: null,
  filters: [],
  columns: [
    { key: 'provider', label: 'Provider', kind: 'text', basis: null, phi: false },
    { key: 'gross', label: 'Gross', kind: 'money', basis: 'fees', phi: false },
  ],
  rows: [{ key: 'p1', cells: ['Dr. Abernathy', 120_000], drill: null, patient_id: null }],
  totals: [null, 120_000],
  totals_drill: null,
  definitions: [{ term: 'Gross production', text: 'Fees charged for completed procedures.' }],
  drilled: false,
};

const PRODUCTION_ENTRY = { name: 'production', key: 'p', title: 'Production', group: 'production', default_period: 'this_month', filters: [], required_filters: [], group_by: [] };

const REVIEW_ROWS: BreakglassReviewPayload[] = [
  { id: 'use-1', user_id: 'u1', user_name: 'Rae Hollis', patient_id: 'p1', patient_name: 'Marisol Vega', reason_code: 'patient_on_phone', note: 'Caller asked about a refill', started_at: '2026-11-17T15:04:00Z', overdue: true, allowed_actions: ['review', 'flag'] },
  { id: 'use-2', user_id: 'u2', user_name: 'Ivan Pell', patient_id: 'p2', patient_name: 'Theo Marsh', reason_code: 'patient_on_phone', note: 'Walk-in without a record', started_at: '2026-11-18T09:30:00Z', overdue: false, allowed_actions: ['review'] },
];

async function managerRules(extraHeld: string[]): Promise<FetchRule[]> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const manager = await sessionFor(DEMO_USERS.manager);
  const offices = await asUser<OfficePayload[]>(manager, '/api/offices');
  const office = offices.body[0].id;
  const sheet = await asUser<DaySheetPayload>(manager, `/api/day-sheet?office_id=${office}`);
  const held = await asUser<PermissionsPayload>(frontDesk, `/api/permissions?office_id=${office}`);
  const permissions = { ...held.body, held: [...held.body.held, ...extraHeld] };
  return [
    { method: 'GET', urlIncludes: '/api/permissions', respond: { status: 200, body: permissions } },
    { method: 'GET', urlIncludes: '/api/day-sheet', respond: { status: 200, body: sheet.body } },
    { method: 'GET', urlIncludes: '/api/break-glass/reviews', respond: { status: 200, body: REVIEW_ROWS } },
    { method: 'GET', urlIncludes: '/api/reports/production', respond: { status: 200, body: PRODUCTION_REPORT } },
    { method: 'GET', urlIncludes: '/api/reports', respond: { status: 200, body: [PRODUCTION_ENTRY] } },
  ];
}

async function openChartInDark(userId: string, extraHeld: string[] = [], patient = CHART_PATIENT): Promise<void> {
  await page.signInAs(userId);
  await page.open('/');
  await page.waitForPermissions();
  if (extraHeld.length > 0) await page.setFetchRules(await managerRules(extraHeld));
  await page.open(`/#chart=${encodeURIComponent(await chartIdNamed(page, patient))}`);
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(patient);
  await page.run(['set', 'media', 'dark']);
}

function test(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    try {
      await guard(page, name, run);
    } finally {
      await page.run(['set', 'media', 'light']);
    }
  });
}

const NO_EXTRA: string[] = [];
const CARD_PERMISSIONS = ['report.production', 'report.financial', 'breakglass.review'];
const MENU = '[data-testid="command-menu"]';
const LEDGER_FAILS = { method: 'GET', urlIncludes: '/ledger', respond: internalError() } as const;

async function openMenuPath(keys: string[]): Promise<void> {
  await page.press('Control+k');
  await expect(page.locator(MENU)).toBeVisible();
  for (const [index, key] of keys.entries()) {
    const title = await page.getByTestId('menu-title').text();
    await page.press(key);
    if (index === keys.length - 1) continue;
    await page.run([
      'wait',
      '--fn',
      `(document.querySelector('[data-testid="menu-title"]')?.textContent ?? null) !== ${JSON.stringify(title)}`,
    ]);
  }
}

test('the menu card, its highlighted row and its dimmed rows read at 4.5:1 or better on the dark chart', async () => {
  await openChartInDark(DEMO_USERS.frontDesk);
  await openMenuPath([]);
  assertReadable('menu card', await measure(MENU));
  assertReadable('highlighted row', await measure(`${MENU} .row.hi`));
  await openMenuPath(['d']);
  assertReadable('dimmed row', await measure(`${MENU} .row.dimmed`));
});

test('a disabled menu row reads at 4.5:1 or better on the dark chart', async () => {
  await openChartInDark(DEMO_USERS.treatmentCoordinator, NO_EXTRA, CHART_WITHOUT_PERIO);
  await openMenuPath(['r']);
  assertReadable('disabled row', await measure(`${MENU} .row:disabled`));
});

test('the key list reads at 4.5:1 or better on the dark chart', async () => {
  await openChartInDark(DEMO_USERS.frontDesk);
  await openMenuPath(['?']);
  assertReadable('key list', await measure('[data-testid="key-list"]'));
});

for (const [name, user, held, keys, testId] of [
  ['patient card', DEMO_USERS.frontDesk, NO_EXTRA, ['p', 'd'], 'patient-card'],
  ['ledger card', DEMO_USERS.frontDesk, NO_EXTRA, ['p', 'l'], 'ledger-card'],
  ['claims card', DEMO_USERS.frontDesk, NO_EXTRA, ['p', 'm'], 'claims-card'],
  ['day sheet card', DEMO_USERS.frontDesk, CARD_PERMISSIONS, ['d', 's'], 'daysheet-card'],
  ['break-glass reviews card', DEMO_USERS.frontDesk, CARD_PERMISSIONS, ['g', 'v'], 'reviews-card'],
  ['report card', DEMO_USERS.frontDesk, CARD_PERMISSIONS, ['t', 'p'], 'report-card'],
  ['estimate card', DEMO_USERS.clinician, NO_EXTRA, ['p', 't'], 'estimate-card'],
] as const) {
  test(`the ${name} reads at 4.5:1 or better on the dark chart`, async () => {
    await openChartInDark(user, held);
    await openMenuPath([...keys]);
    assertReadable(name, await measure(`[data-testid="${testId}"]`));
  });
}

test('a toast reads at 4.5:1 or better on the dark chart', async () => {
  await page.setFetchRules([LEDGER_FAILS]);
  await openChartInDark(DEMO_USERS.frontDesk);
  await openMenuPath(['p', 'l']);
  assertReadable('toast', await measure('[data-testid="registration-toast"]'));
});

test('the command bar reads at 4.5:1 or better on the dark chart', async () => {
  await openChartInDark(DEMO_USERS.frontDesk);
  assertReadable('command bar', await measure('[data-testid="command-bar"]'));
});
