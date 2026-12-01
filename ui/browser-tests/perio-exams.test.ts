import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence } from './keyboard.ts';
import { shortDate } from '../src/lib/time.ts';

const page = new Browser('prakari-perio-exams', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, () => run({ page }));
  });
}

async function openPatientPerio(page: Browser, query: string) {
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await page.open('/api/people?q=' + encodeURIComponent(query));
  const chartId = await page.evaluate(() => {
    const people = JSON.parse(document.body.textContent ?? '') as Array<{ chart_id: string | null }>;
    return people[0]?.chart_id ?? '';
  });
  assert.notEqual(chartId, '');
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.getByTestId('perio-tab').click();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

async function openKahalePerio(page: Browser) {
  await openPatientPerio(page, 'Kahale');
}

function pastExam(page: Browser) {
  return page.getByTestId('perio-exams').getByRole('button', { name: /^[A-Z][a-z]{2} \d{1,2}, \d{4} · \d+\/\d+ sites assessed(?: · incomplete)?$/ });
}

test('the perio tab lists the past exam beside a new one; picking it shows its depths and dated heading read-only; choosing the new exam again empties the grid and frees the quick line', async ({ page }) => {
  await openKahalePerio(page);
  const today = (await page.getByTestId('chart-history').evaluate((element) => element.getAttribute('data-date'))) ?? '';
  assert.notEqual(today, '');
  const chartId = new URLSearchParams(await page.evaluate(() => location.hash.slice(1))).get('chart') ?? '';
  const live = (await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${today}`)).body as Array<{ exam_on: string; sites_assessed: number; sites_eligible: number; coverage: string }>;
  assert.equal(live.length, 1);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  await expect(page.getByTestId('perio-exam-new')).toHaveText(`New exam ${shortDate(today)}`);
  await expect(page.getByTestId('perio-readonly')).toHaveCount(0);
  await expect(pastExam(page)).toHaveCount(1);
  await expect(pastExam(page)).toHaveText(`${shortDate(live[0].exam_on)} · ${live[0].sites_assessed}/${live[0].sites_eligible} sites assessed · incomplete`);
  await expect(pastExam(page)).toContainText(`9/${live[0].sites_eligible} sites assessed`)
  assert.equal(live[0].coverage, 'partial');
  await expect(pastExam(page)).toHaveAttribute('data-testid', 'perio-exam');
  await expect(pastExam(page)).toHaveAttribute('data-takes-readings', 'false');
  await expect(page.locator('[data-testid^="perio-site-"][data-depth]:not([data-depth=""])')).toHaveCount(0);
  await pastExam(page).click();

  await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${shortDate(live[0].exam_on)}`);
  await expect(page.getByTestId('perio-readonly')).toBeVisible();
  await expect(page.getByTestId('perio-exams')).toHaveAttribute('data-readonly', 'true');
  for (const tooth of [2, 4]) {
    for (const site of ['DB', 'B', 'MB']) {
      await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toHaveAttribute('data-depth', '3');
    }
  }
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '5');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-bleeding', 'true');
  await expect(page.getByTestId('perio-site-3-L')).toHaveAttribute('data-depth', '');

  assert.equal(await page.getByTestId('quick-line').evaluate((element) => (element as HTMLInputElement).readOnly), true);

  await page.getByTestId('perio-exam-new').click();

  await expect(page.getByTestId('perio-readonly')).toHaveCount(0);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '');
  assert.equal(await page.getByTestId('quick-line').evaluate((element) => (element as HTMLInputElement).readOnly), false);
});

test('a line typed before picking the past exam posts nothing when Enter is pressed on it', async ({ page }) => {
  await openKahalePerio(page);
  await page.getByTestId('quick-line').fill('6 b 4');
  await expect(page.getByTestId('quick-line-preview')).toContainText('Perio #6');
  await pastExam(page).click();
  await expect(page.getByTestId('perio-readonly')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toHaveValue('6 b 4');

  await page.getByTestId('quick-line').press('Enter');

  await expect(page.getByTestId('quick-line-error')).toContainText('read-only');
  await expect(page.getByTestId('quick-line')).toHaveValue('6 b 4');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  assert.equal(await page.evaluate(() => (globalThis as { __abCommandPosts?: number }).__abCommandPosts), 0);
  const sites = await page.evaluate(async () => {
    const chartId = encodeURIComponent(new URLSearchParams(location.hash.slice(1)).get('chart') ?? '');
    const rows = (await (await fetch(`/api/charts/${chartId}/perio/exams?on=2000-01-01`)).json()) as Array<{
      status: string;
      site_count: number;
    }>;
    return rows.filter((row) => row.status === 'recorded').map((row) => row.site_count);
  });
  assert.deepEqual(sites, [9]);
});

function firstSite(page: Browser, tooth: number, band: 'buccal' | 'lingual') {
  return page.getByTestId(`perio-tooth-${tooth}`).locator(`[data-band="${band}"] [data-testid^="perio-site-"]`).first();
}

test('a past exam tints 5 mm with the warn token, 3 mm as neutral, mutes the grid, and draws cells, rings and silhouettes as designed', async ({ page }) => {
  await page.setViewport(1440, 900);
  await openKahalePerio(page);
  await pastExam(page).click();
  const heights = await page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as HTMLElement;
    const filled = grid.querySelector('[data-testid="perio-site-2-DB"]') as HTMLElement;
    const empty = grid.querySelector('[data-testid="perio-site-5-DB"]') as HTMLElement;
    return {
      filled: filled.getBoundingClientRect().height,
      empty: empty.getBoundingClientRect().height,
    };
  });
  assert.ok(Math.abs(heights.filled - heights.empty) < 0.5);
  await expect(page.getByTestId('perio-site-3-B')).toHaveClass(/band-warn/);
  await expect(page.getByTestId('perio-site-2-DB')).toHaveClass(/band-neutral/);
  await expect(page.getByTestId('perio-grid')).toHaveClass(/readonly/);
  const muted = await page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as HTMLElement;
    const warn = grid.querySelector('[data-testid="perio-site-3-B"]') as HTMLElement;
    const neutral = grid.querySelector('[data-testid="perio-site-2-DB"]') as HTMLElement;
    const probe = document.createElement('span');
    probe.style.color = 'var(--muted)';
    probe.style.backgroundColor = 'color-mix(in srgb, var(--warn-fill) 60%, var(--surface))';
    grid.appendChild(probe);
    const probeStyle = getComputedStyle(probe);
    const expectedColor = probeStyle.color;
    const expectedWarn = probeStyle.backgroundColor;
    probe.remove();
    const board = getComputedStyle(grid.parentElement as HTMLElement).backgroundColor;
    return {
      color: getComputedStyle(neutral).color,
      expectedColor,
      warn: getComputedStyle(warn).backgroundColor,
      expectedWarn,
      gridBg: getComputedStyle(grid).backgroundColor,
      board,
    };
  });
  assert.equal(muted.color, muted.expectedColor);
  assert.equal(muted.warn, muted.expectedWarn);
  assert.notEqual(muted.gridBg, muted.board);
  assert.notEqual(muted.gridBg, 'rgba(0, 0, 0, 0)');

  const pus = page.getByTestId('perio-pus-3-B');
  const bleed = page.getByTestId('perio-bleed-3-B');
  await expect(pus).toBeVisible();
  await expect(bleed).toBeVisible();
  const ringPaint = (element: Element) => {
    const style = getComputedStyle(element);
    return { fill: style.backgroundColor, ring: style.borderTopColor };
  };
  const pusPaint = await pus.evaluate(ringPaint);
  const bleedPaint = await bleed.evaluate(ringPaint);
  assert.notEqual(pusPaint.ring, bleedPaint.fill);
  assert.equal(pusPaint.fill, 'rgba(0, 0, 0, 0)');
  assert.notEqual(bleedPaint.fill, 'rgba(0, 0, 0, 0)');
  const [red, green] = (pusPaint.ring.match(/\d+/g) ?? []).map(Number);
  assert.ok(red - green < 60, `suppuration ring ${pusPaint.ring} reads red`);
  const pusBox = await pus.boundingBox();
  const bleedBox = await bleed.boundingBox();
  assert.ok(pusBox.x + pusBox.width <= bleedBox.x + 1);
  const warnInk = await page.getByTestId('perio-grid').evaluate((grid) => {
    const probe = document.createElement('span');
    probe.style.color = getComputedStyle(grid).getPropertyValue('--perio-warn-ink').trim();
    grid.appendChild(probe);
    const resolved = getComputedStyle(probe).color;
    probe.remove();
    return resolved;
  });
  assert.notEqual(warnInk, '');
  assert.equal(pusPaint.ring, warnInk);

  const measured = await page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as HTMLElement;
    const board = grid.closest('[data-testid="chart-board"]') as HTMLElement;
    const ink = (id: string) => {
      const svg = grid.querySelector(`[data-testid="perio-silhouette-${id}"]`) as SVGSVGElement;
      const box = svg.getBBox();
      const matrix = svg.getScreenCTM();
      return {
        viewBox: svg.getAttribute('viewBox'),
        scale: matrix ? Math.abs(matrix.a) : 0,
        height: matrix ? box.height * Math.abs(matrix.d) : 0,
        slot: svg.getBoundingClientRect().height,
      };
    };
    const canine = ink('6');
    const molar = ink('1');
    const lower = ink('30');
    const boardBox = board.getBoundingClientRect();
    const gridBox = grid.getBoundingClientRect();
    return {
      canine,
      molar,
      lower,
      board: boardBox.height,
      share: gridBox.height / boardBox.height,
      scrolls: grid.scrollHeight - grid.clientHeight,
    };
  });
  assert.equal(measured.canine.viewBox, measured.molar.viewBox);
  assert.ok(Math.abs(measured.canine.scale - measured.molar.scale) < 0.02);
  assert.ok(Math.abs(measured.canine.scale - measured.lower.scale) < 0.05);
  assert.ok(measured.canine.height > measured.molar.height + 8);
  assert.ok(measured.canine.slot > 80);
  assert.ok(measured.share > 0.7);
  assert.ok(measured.scrolls <= 1, `the grid scrolls by ${measured.scrolls}px`);

  const drawn = await drawnGeometry(page);
  assert.ok(drawn.upper.rootGap <= SPARE_ROOT_GAP_PX, `upper roots end ${drawn.upper.rootGap}px from the buccal rows`);
  assert.ok(drawn.lower.rootGap <= SPARE_ROOT_GAP_PX, `lower roots end ${drawn.lower.rootGap}px from the buccal rows`);
  assert.ok(drawn.betweenArches >= BETWEEN_ARCHES_MIN_PX, `only ${drawn.betweenArches}px between the arches`);
  const ink = drawn.upper.inkHeight + drawn.lower.inkHeight;
  assert.ok(ink / measured.board > 0.4, `drawn teeth cover ${ink}px of a ${measured.board}px board`);
});

const SPARE_ROOT_GAP_PX = 10;
const BETWEEN_ARCHES_MIN_PX = 30;
const NUMBER_TO_LINGUAL_ROW_PX = 6;

type DrawnArch = { rootGap: number; inkHeight: number };

async function drawnGeometry(page: Browser): Promise<{ upper: DrawnArch; lower: DrawnArch; betweenArches: number }> {
  return page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as HTMLElement;
    const boxOf = (testId: string) => (grid.querySelector(`[data-testid="${testId}"]`) as HTMLElement).getBoundingClientRect();
    const ink = (arch: string) =>
      [...grid.querySelectorAll(`[data-testid="perio-arch-${arch}"] svg path.root, [data-testid="perio-arch-${arch}"] svg path.crown`)].map((path) =>
        path.getBoundingClientRect(),
      );
    const upper = ink('upper');
    const lower = ink('lower');
    const upperTop = Math.min(...upper.map((box) => box.top));
    const upperBottom = Math.max(...upper.map((box) => box.bottom));
    const lowerTop = Math.min(...lower.map((box) => box.top));
    const lowerBottom = Math.max(...lower.map((box) => box.bottom));
    return {
      upper: { rootGap: upperTop - boxOf('perio-cal-8-B').bottom, inkHeight: upperBottom - upperTop },
      lower: { rootGap: boxOf('perio-site-25-B').top - lowerBottom, inkHeight: lowerBottom - lowerTop },
      betweenArches: boxOf('perio-site-25-L').top - boxOf('perio-cal-8-L').bottom,
    };
  });
}

test('every lower tooth number sits on its crown side, nearer the crown than the root tip and right under the lingual rows, as the upper numbers do', async ({ page }) => {
  await page.setViewport(1440, 900);
  await openKahalePerio(page);
  const numbers = await page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as HTMLElement;
    return [...grid.querySelectorAll('[data-testid^="perio-tooth-"]')].map((column) => {
      const tooth = Number((column as HTMLElement).dataset.testid?.replace('perio-tooth-', ''));
      const upper = tooth <= 16;
      const rect = (selector: string) => [...column.querySelectorAll(selector)].map((node) => node.getBoundingClientRect());
      const number = rect('.number')[0];
      const middle = (number.top + number.bottom) / 2;
      const crown = rect('svg path.crown')[0];
      const roots = rect('svg path.root');
      const crownEdge = upper ? crown.bottom : crown.top;
      const rootTip = upper ? Math.min(...roots.map((root) => root.top)) : Math.max(...roots.map((root) => root.bottom));
      const lingualRow = upper ? rect('[data-band="lingual"]')[0].top : rect('.secondary[data-row="cal"]')[0].bottom;
      return {
        tooth,
        toCrown: Math.abs(middle - crownEdge),
        toTip: Math.abs(middle - rootTip),
        toLingualRow: upper ? lingualRow - number.bottom : number.top - lingualRow,
      };
    });
  });
  assert.equal(numbers.length, 32);
  for (const entry of numbers) {
    assert.ok(entry.toCrown < entry.toTip, `#${entry.tooth} number is ${entry.toCrown}px from its crown and ${entry.toTip}px from its root tip`);
    assert.ok(entry.toLingualRow <= NUMBER_TO_LINGUAL_ROW_PX, `#${entry.tooth} number is ${entry.toLingualRow}px from the lingual rows`);
  }
});

async function figure(page: Browser, row: 'rec' | 'cal', tooth: number, site: string): Promise<string> {
  return page.getByTestId(`perio-${row}-${tooth}-${site}`).evaluate((element) => element.textContent ?? '');
}

test('a 6 mm pocket with recession and suppuration wears the alert token, fills the grid with tooth 9 buccal starting at MB, shows Rec and CAL smaller, muted and untinted, and undo clears it', async ({ page }) => {
  await openKahalePerio(page);
  try {
    await page.getByTestId('quick-line').fill('9 mb 6 rec 1 sup');
    await expect(page.getByTestId('quick-line-preview')).toContainText('suppuration');
    await expect(page.getByTestId('quick-line-preview')).toContainText('recession 1 mm');
    await page.getByTestId('quick-line').press('Enter');
    await expect(page.getByTestId('chart-toast')).toBeVisible();
    const toastBox = await page.getByTestId('chart-toast').boundingBox();
    await page.mouseMove(toastBox.x + toastBox.width / 2, toastBox.y + toastBox.height / 2);
    await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-depth', '6');
    await expect(page.getByTestId('perio-site-9-MB')).toHaveClass(/band-alert/);
    await expect(page.getByTestId('perio-pus-9-MB')).toBeVisible();
    assert.deepEqual([await figure(page, 'rec', 9, 'MB'), await figure(page, 'cal', 9, 'MB')], ['1', '7']);
    const paint = await page.getByTestId('perio-site-9-MB').evaluate((element) => {
      const node = element as HTMLElement;
      const probe = document.createElement('span');
      probe.style.backgroundColor = 'var(--alert-bg)';
      node.appendChild(probe);
      const expected = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return { actual: getComputedStyle(node).backgroundColor, expected };
    });
    assert.equal(paint.actual, paint.expected);
    assert.equal(await firstSite(page, 9, 'buccal').evaluate((element) => element.getAttribute('data-testid')), 'perio-site-9-MB');
    assert.equal(await firstSite(page, 9, 'lingual').evaluate((element) => element.getAttribute('data-testid')), 'perio-site-9-ML');
    assert.equal(await firstSite(page, 8, 'buccal').evaluate((element) => element.getAttribute('data-testid')), 'perio-site-8-DB');
    assert.equal(await firstSite(page, 24, 'buccal').evaluate((element) => element.getAttribute('data-testid')), 'perio-site-24-MB');
    assert.equal(await firstSite(page, 25, 'buccal').evaluate((element) => element.getAttribute('data-testid')), 'perio-site-25-DB');
    await expect(page.getByTestId('perio-grid')).not.toHaveClass(/readonly/);
    const figurePaint = (element: Element) => {
      const style = getComputedStyle(element);
      return { size: parseFloat(style.fontSize), color: style.color, background: style.backgroundColor };
    };
    const mutedInk = await page.getByTestId('perio-grid').evaluate((grid) => {
      const probe = document.createElement('span');
      probe.style.color = getComputedStyle(grid).getPropertyValue('--muted').trim();
      grid.appendChild(probe);
      const resolved = getComputedStyle(probe).color;
      probe.remove();
      return resolved;
    });
    assert.notEqual(mutedInk, '');
    const depth = await page.getByTestId('perio-site-9-MB').locator('.depth').evaluate(figurePaint);
    const cell = await page.getByTestId('perio-site-9-MB').evaluate(figurePaint);
    assert.notEqual(cell.background, 'rgba(0, 0, 0, 0)');
    for (const row of ['rec', 'cal'] as const) {
      const figureStyle = await page.getByTestId(`perio-${row}-9-MB`).evaluate(figurePaint);
      assert.ok(figureStyle.size < depth.size, `${row} font ${figureStyle.size} is not smaller than depth ${depth.size}`);
      assert.notEqual(figureStyle.color, depth.color, `${row} uses the depth ink`);
      assert.equal(figureStyle.color, mutedInk, `${row} is not the muted token`);
      assert.equal(figureStyle.background, 'rgba(0, 0, 0, 0)', `${row} has a band tint`);
    }
  } finally {
    await page.getByTestId('chart-undo').click();
  }
  await expect(page.getByTestId('perio-pus-9-MB')).toHaveCount(0);
  await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-depth', '');
  assert.equal(await figure(page, 'rec', 9, 'MB'), '');
});

test('tab stops on one perio cell and arrows move that stop, a focused cell shows the accent outline, and a missing tooth is a disabled ghost', async ({ page }) => {
  await openKahalePerio(page);
  const stops = await page.getByTestId('perio-grid').evaluate((element) => {
    const cells = [...element.querySelectorAll('[data-testid^="perio-site-"]')] as HTMLButtonElement[];
    return {
      cells: cells.length,
      tabStops: cells.filter((cell) => cell.tabIndex === 0).map((cell) => cell.dataset.testid),
    };
  });
  assert.equal(stops.cells, 192);
  assert.deepEqual(stops.tabStops, ['perio-site-1-DB']);
  const stop = page.locator('[data-testid^="perio-site-"][tabindex="0"]');
  await stop.press('ArrowRight');
  await expect(page.getByTestId('perio-site-1-B')).toHaveAttribute('tabindex', '0');
  const moved = await page.evaluate(() => ({
    active: document.activeElement?.getAttribute('data-testid') ?? '',
    tabStops: [...document.querySelectorAll('[data-testid^="perio-site-"]')]
      .filter((cell) => (cell as HTMLButtonElement).tabIndex === 0)
      .map((cell) => (cell as HTMLElement).dataset.testid),
  }));
  assert.equal(moved.active, 'perio-site-1-B');
  assert.deepEqual(moved.tabStops, ['perio-site-1-B']);

  await openPatientPerio(page, 'Vega');
  const cell = page.getByTestId('perio-site-9-B');
  await cell.focus();
  await expect(cell).toBeFocused();
  const ring = await cell.evaluate((element) => {
    const node = element as HTMLElement;
    const style = getComputedStyle(node);
    const probe = document.createElement('span');
    probe.style.color = 'var(--accent)';
    node.appendChild(probe);
    const accent = getComputedStyle(probe).color;
    probe.remove();
    return {
      style: style.outlineStyle,
      width: style.outlineWidth,
      offset: style.outlineOffset,
      color: style.outlineColor,
      accent,
    };
  });
  assert.equal(ring.style, 'solid');
  assert.equal(ring.width, '2px');
  assert.equal(ring.offset, '1px');
  assert.equal(ring.color, ring.accent);
  assert.equal(
    await page.getByTestId('perio-site-1-DB').evaluate((element) => (element as HTMLButtonElement).disabled),
    true,
  );
  await expect(page.getByTestId('perio-silhouette-1')).toHaveClass(/ghost/);
  await expect(page.getByTestId('perio-silhouette-9')).toBeVisible();
  await expect(page.getByTestId('perio-silhouette-9')).not.toHaveClass(/ghost/);
});


type ExamRow = { id: string; status: string; exam_on: string; site_count: number; sites_assessed: number; sites_eligible: number; coverage: string };

async function postExamCommand(page: Browser, chartId: string, command: unknown): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.status, 200);
}

async function examRows(page: Browser, chartId: string, on: string): Promise<ExamRow[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${on}`);
  assert.equal(response.status, 200);
  return response.body as ExamRow[];
}

test('keyboard exam toggle hides entered-in-error exams until opened and folds them again', async ({ page }) => {
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  const on = (await page.getByTestId('date-label').evaluate((element) => element.getAttribute('data-date'))) ?? '';
  assert.notEqual(on, '');
  const people = await pageJson(page, '/api/people?q=Kahale');
  assert.equal(people.status, 200);
  const chartId = (people.body as Array<{ chart_id: string | null }>)[0]?.chart_id ?? '';
  assert.notEqual(chartId, '');
  const reading = (depth: number) => ({
    command: 'record_perio_exam',
    input: {
      chart_id: chartId,
      exam_on: on,
      entries: [{ teeth: { first: 2, last: 2 }, sites: ['B'], depth_mm: depth, bleeding: null }],
    },
  });
  const known = new Set((await examRows(page, chartId, on)).map((row) => row.id));
  await postExamCommand(page, chartId, reading(2));
  const wrong = (await examRows(page, chartId, on)).find((row) => !known.has(row.id));
  assert.ok(wrong);
  await postExamCommand(page, chartId, { command: 'enter_in_error', stream: { perio_exam: wrong.id }, reason: 'wrong chart' });
  await postExamCommand(page, chartId, reading(3));
  const rows = await examRows(page, chartId, on);
  const errors = rows.filter((row) => row.status === 'entered_in_error');
  const recorded = rows.filter((row) => row.status === 'recorded');
  assert.ok(errors.some((row) => row.id === wrong.id));
  assert.ok(recorded.length >= 2);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.startKeyboardOnly();
  try {
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    const toggle = page.getByTestId('perio-exam-errors');
    await expect(toggle).toHaveText(`${errors.length} entered in error`);
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    for (const exam of recorded) await expect(page.locator(`[data-exam-id="${exam.id}"]`)).toBeVisible();
    for (const exam of errors) await expect(page.locator(`[data-exam-id="${exam.id}"]`)).toHaveCount(0);
    await pressSequence(page, ['Control+k', 'v', 'e']);
    await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
    await page.press('e');
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    for (const exam of errors) {
      const chip = page.locator(`[data-exam-id="${exam.id}"]`);
      await expect(chip).toBeVisible();
      await expect(chip).toHaveText(`${shortDate(exam.exam_on)} · ${exam.sites_assessed}/${exam.sites_eligible} sites assessed${exam.coverage === 'partial' ? ' · incomplete' : ''} · entered in error`);
    }
    await page.press('Escape');
    for (let step = 0; step < 40; step += 1) {
      if (await toggle.evaluate((element) => document.activeElement === element)) break;
      await page.press('Tab');
    }
    await expect(toggle).toBeFocused();
    await page.press('Enter');
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    for (const exam of errors) await expect(page.locator(`[data-exam-id="${exam.id}"]`)).toHaveCount(0);
  } finally {
    await page.endKeyboardOnly();
  }
});
