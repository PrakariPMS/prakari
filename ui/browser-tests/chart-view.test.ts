import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { assertBannerFitted, assertHeaderRule, bindChartTests, chartIdOf, commandIdsOf, headerRows, openMarisolChart, pageJson, resizeChartViewport, signIn, typeText, waitForCommand } from './chart.ts';
import { longDate } from '../src/lib/time.ts';

const GLYPHS = [
  'glyph-3-root_canal',
  'glyph-4-post_core',
  'glyph-19-crown',
  'glyph-8-veneer',
  'glyph-5-bridge_retainer',
  'glyph-6-pontic',
  'glyph-30-implant',
  'glyph-32-extraction',
  'glyph-1-missing',
  'glyph-16-unerupted',
  'glyph-17-impacted',
  'glyph-18-periapical_lesion',
  'glyph-15-fracture',
  'surface-2-O',
  'surface-13-O',
  'surface-14-O',
  'surface-31-O',
  'bridge-5-7',
  'bridge-20-22',
  'tooth-51',
  'region-upper',
  'region-quadrant-upper_right',
  'region-quadrant-lower_left',
  'region-whole-mouth-0',
  'region-whole-mouth-1',
  'unplaced-0',
];

const PRIMARY = 'ABCDEFGHIJKLMNOPQRST'.split('');

const page = new Browser('prakari-chart-view', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindChartTests(page);

function boxesOverlap(
  left: { x: number; y: number; width: number; height: number },
  right: { x: number; y: number; width: number; height: number },
): boolean {
  return (
    left.x < right.x + right.width &&
    left.x + left.width > right.x &&
    left.y < right.y + right.height &&
    left.y + left.height > right.y
  );
}

test('each chart glyph kind is drawn on its tooth, with the patient named in the header and caries, sealant and defective restoration carrying kind and state', async () => {
  await openMarisolChart(page);
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
  await expect(page.getByTestId('tooth-14')).toBeVisible();
  for (const id of GLYPHS) {
    await expect(page.getByTestId(id)).toHaveCount(1);
  }
  await expect(page.getByTestId('surface-2-O')).toHaveAttribute('data-kind', 'caries');
  await expect(page.getByTestId('surface-2-O')).toHaveAttribute('data-state', 'condition');
  await expect(page.getByTestId('surface-13-O')).toHaveAttribute('data-kind', 'sealant');
  await expect(page.getByTestId('surface-13-O')).toHaveAttribute('data-state', 'existing');
  await expect(page.getByTestId('surface-31-O')).toHaveAttribute('data-kind', 'defective_restoration');
  await expect(page.getByTestId('surface-31-O')).toHaveAttribute('data-state', 'condition');
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await expect(page.getByTestId('show-primary-teeth')).toHaveCount(0);
  await expect(page.getByTestId('unplaced-0')).toContainText('Tooth 99');
  await expect(page.getByTestId('unplaced-heading')).toHaveText('Unplaced entries');
  await expect(page.getByTestId('unplaced-note')).toHaveText('These entries name a tooth, surface or region that the chart does not draw, so they are listed here, not drawn. Correct the entry\'s tooth, surface or region to draw it.');
});

test('an unplaced entry tells the reader the chart does not draw it and how to correct the tooth, surface or region', async () => {
  await openMarisolChart(page);
  await expect(page.getByTestId('chart-patient')).toHaveText('Marisol Vega');
  await expect(page.getByTestId('unplaced-0')).toHaveText('Tooth 99');
  await expect(page.getByTestId('unplaced-heading')).toHaveText('Unplaced entries');
  await expect(page.getByTestId('unplaced-note')).toHaveText('These entries name a tooth, surface or region that the chart does not draw, so they are listed here, not drawn. Correct the entry\'s tooth, surface or region to draw it.');
});

test('a chart with no unplaced entries shows None and does not explain an empty list', async () => {
  await signIn(page);
  await page.getByRole('button', { name: /^Theo Lindqvist,/ }).click();
  await page.getByTestId('open-chart').click();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText('Theo Lindqvist');
  await expect(page.getByTestId('unplaced-none')).toHaveText('None');
  await expect(page.getByTestId('unplaced-0')).toHaveCount(0);
  await expect(page.getByTestId('unplaced-heading')).toHaveCount(0);
  await expect(page.getByTestId('unplaced-note')).toHaveCount(0);
});

test('a nine-year-old chart offers primary teeth that persist, and undo hides them', async () => {
  await signIn(page);
  await page.getByRole('button', { name: /^Theo Lindqvist,/ }).click();
  await page.getByTestId('open-chart').click();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  const toggle = page.getByTestId('show-primary-teeth');
  try {
    await expect(toggle).toBeVisible();
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);
    await toggle.click();
    for (const letter of PRIMARY) {
      await expect(page.getByTestId(`tooth-${letter}`)).toHaveCount(1);
    }
    await expect(page.getByTestId('primary-teeth-undo')).toBeVisible();
    await page.getByTestId('primary-teeth-undo').click();
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);
    await expect(page.getByTestId('tooth-T')).toHaveCount(0);
    await expect(toggle).not.toBeChecked();
    await toggle.click();
    for (const letter of PRIMARY) {
      await expect(page.getByTestId(`tooth-${letter}`)).toHaveCount(1);
    }
    await page.reload();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    for (const letter of PRIMARY) {
      await expect(page.getByTestId(`tooth-${letter}`)).toHaveCount(1);
    }
    await expect(page.getByTestId('show-primary-teeth')).toBeChecked();
  } finally {
    const checked = await page.evaluate(() => {
      const box = document.querySelector('[data-testid="show-primary-teeth"]');
      return box instanceof HTMLInputElement && box.checked;
    });
    if (checked) {
      await page.getByTestId('show-primary-teeth').click();
      await expect(page.getByTestId('tooth-A')).toHaveCount(0);
    }
  }
});

test('a fourteen-year-old whose primary teeth are on is offered the toggle and turning it off hides them', async () => {
  await signIn(page);
  await page.getByRole('button', { name: /^Noor Abdelrahman,/ }).click();
  await page.getByTestId('open-chart').click();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  const toggle = page.getByTestId('show-primary-teeth');
  await expect(toggle).toBeVisible();
  await expect(toggle).toBeChecked();
  for (const letter of PRIMARY) {
    await expect(page.getByTestId(`tooth-${letter}`)).toHaveCount(1);
  }
  await toggle.click();
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await expect(page.getByTestId('tooth-T')).toHaveCount(0);
  await expect(page.getByTestId('show-primary-teeth')).toHaveCount(0);
  await page.getByTestId('primary-teeth-undo').click();
  await expect(page.getByTestId('show-primary-teeth')).toBeChecked();
  for (const letter of PRIMARY) {
    await expect(page.getByTestId(`tooth-${letter}`)).toHaveCount(1);
  }
});

async function recordBackdatedEntry(): Promise<string> {
  await page.evalScript(`(() => {
    const input = document.querySelector('[data-testid="entry-date"]');
    input.value = '2025-10-20';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
  await typeText(page, page.getByTestId('quick-line'), 'm 28 congenital');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const [recorded] = commandIdsOf(await waitForCommand(page, cursor, (item) => item.ok));
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  return recorded;
}

test('a date step made while the primary teeth undo is in flight leaves the toggle usable once the undo answers', async () => {
  await signIn(page);
  await page.getByRole('button', { name: /^Noor Abdelrahman,/ }).click();
  await page.getByTestId('open-chart').click();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  const history = page.getByTestId('chart-history');
  const enabled = page.locator('[data-testid="show-primary-teeth"]:not(:disabled)');
  await recordBackdatedEntry();
  try {
    await page.getByTestId('show-primary-teeth').click();
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);
    await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true }]);
    const cursor = await page.fetchCursor();
    await page.getByTestId('primary-teeth-undo').click();
    await page.getByTestId('chart').focus();
    await page.press('[');
    await expect(history).toHaveAttribute('data-past', 'true');
    await page.releaseHold();
    await waitForCommand(page, cursor, (item) => item.ok);
    await page.setFetchRules([]);
    await expect(history).toHaveAttribute('data-past', 'true');
    await expect(page.getByTestId('chart-readonly')).toHaveCount(1);
    await expect(page.getByTestId('primary-teeth-undo')).toHaveCount(1);
    await page.press(']');
    await expect(history).toHaveAttribute('data-past', 'false');
    await expect(page.getByTestId('tooth-A')).toHaveCount(1);
    await expect(enabled).toHaveCount(1);
    await page.getByTestId('show-primary-teeth').click();
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
  }
});

test('no status glyph is painted in red, the palette fills and the referred flag ink hold, and the command bar takes the dark chart surface under the dark colour scheme', async () => {
  await openMarisolChart(page);
  const fills = await page.evaluate(() => {
    const fillOf = (testId: string) => {
      const path = document.querySelector(`[data-testid="${testId}"] path.filled`);
      return path ? getComputedStyle(path).fill : '';
    };
    return {
      completed: fillOf('glyph-5-bridge_retainer'),
      planned: fillOf('glyph-20-bridge_retainer'),
      existing: fillOf('surface-14-O'),
      condition: fillOf('surface-2-O'),
    };
  });
  assert.equal(fills.completed, 'rgb(107, 138, 224)');
  assert.equal(fills.existing, 'rgb(154, 161, 176)');
  assert.match(fills.planned, /^url\(.*#pat-planned.*\)$/);
  assert.match(fills.condition, /^url\(.*#pat-cond.*\)$/);
  const flags = await page.evaluate(() => {
    const drawn = document.querySelector('[data-testid="referred-flag-32"] path');
    const legend = document.querySelector('[data-testid="legend-referred"] path.flag');
    if (!drawn || !legend) return null;
    const probe = document.createElement('span');
    probe.style.color = 'var(--planned-ink)';
    document.body.appendChild(probe);
    const ink = getComputedStyle(probe).color;
    probe.remove();
    return {
      drawnShape: drawn.getAttribute('d'),
      legendShape: legend.getAttribute('d'),
      drawnStroke: getComputedStyle(drawn).stroke,
      legendStroke: getComputedStyle(legend).stroke,
      drawnFill: getComputedStyle(drawn).fill,
      ink,
    };
  });
  assert.ok(flags);
  assert.equal(flags.drawnShape, flags.legendShape);
  assert.equal(flags.drawnStroke, flags.ink);
  assert.equal(flags.legendStroke, flags.ink);
  assert.equal(flags.drawnFill, 'none');
  const reds = await page.evaluate(() => {
    const probe = document.createElement('span');
    probe.style.color = 'var(--alert)';
    document.body.appendChild(probe);
    const alert = getComputedStyle(probe).color;
    probe.remove();
    const isRed = (paint: string) => {
      if (paint === alert) return true;
      const match = /rgba?\((\d+), (\d+), (\d+)/.exec(paint);
      if (!match) return false;
      const [red, green, blue] = [Number(match[1]), Number(match[2]), Number(match[3])];
      return red >= 150 && green <= 90 && blue <= 90;
    };
    const found: string[] = [];
    for (const group of document.querySelectorAll('[data-testid="odontogram"] [data-legend]')) {
      for (const shape of [group, ...group.querySelectorAll('path, circle, rect')]) {
        const style = getComputedStyle(shape);
        if (isRed(style.fill) || isRed(style.stroke)) found.push(group.getAttribute('data-testid') ?? '');
      }
    }
    for (const tag of document.querySelectorAll('[data-testid="odontogram"] .tags tspan')) {
      if (isRed(getComputedStyle(tag).fill)) found.push(tag.textContent ?? '');
    }
    for (const pattern of ['pat-planned', 'pat-cond']) {
      for (const shape of document.querySelectorAll(`#${pattern} *`)) {
        const style = getComputedStyle(shape);
        if (isRed(style.fill) || isRed(style.stroke)) found.push(`${pattern} ${shape.tagName}`);
      }
    }
    for (const shape of document.querySelectorAll('[data-testid="chart-legend"] .filled')) {
      if (isRed(getComputedStyle(shape).stroke)) found.push('legend swatch');
    }
    const patternShapes = document.querySelectorAll('#pat-planned *, #pat-cond *').length;
    return {
      count: document.querySelectorAll('[data-testid="odontogram"] [data-legend]').length + patternShapes,
      found,
    };
  });
  assert.ok(reds.count > 14);
  assert.deepEqual(reds.found, []);
  await page.run(['set', 'media', 'dark']);
  try {
    await expect(page.getByTestId('command-bar')).toHaveCSS('background-color', 'rgb(23, 27, 35)');
  } finally {
    await page.run(['set', 'media', 'light']);
  }
});

test('click selects one tooth and highlights its number, shift-click a range, ctrl-click adds another, arrows move it, and escape clears it then leaves the chart', async () => {
  await openMarisolChart(page);
  await page.getByTestId('tooth-8').click();
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '8');
  await expect(page.getByTestId('tooth-8')).toHaveAttribute('aria-pressed', 'true');
  const selected = page.getByTestId('tooth-number-8');
  await expect(selected).toHaveAttribute('data-selected', 'true');
  await expect(selected).toHaveClass(/is-selected/);
  await expect(page.getByTestId('tooth-number-9')).toHaveAttribute('data-selected', 'false');
  await expect(selected.locator('.nchip')).toHaveCSS('fill', 'rgb(47, 91, 211)');
  await page.getByTestId('tooth-11').click({ modifiers: ['Shift'] });
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '8 9 10 11');
  await page.getByTestId('tooth-14').click({ modifiers: ['ControlOrMeta'] });
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '8 9 10 11 14');
  await page.getByTestId('tooth-8').click();
  await page.getByTestId('chart').focus();
  await page.press('ArrowRight');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '9');
  await expect(page.getByTestId('tooth-9')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('tooth-8')).toHaveAttribute('aria-pressed', 'false');
  await page.press('Shift+ArrowRight');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '9 10');
  await page.press('Escape');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  await expect(page.getByTestId('tooth-9')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('tooth-10')).toHaveAttribute('aria-pressed', 'false');
  await page.press('Escape');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('odontogram')).toHaveCount(0);
});

test('the history control lists stops newest first, back to today leaves a past date, and the bracket keys step a stop back and forward', async () => {
  await openMarisolChart(page);
  await resizeChartViewport(page, 1440, 900);
  const history = page.getByTestId('chart-history');
  await expect(history).toHaveText('Viewing: Today');
  await expect(history).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('timeline-stop')).toHaveCount(0);
  await history.click();
  const menu = page.getByTestId('chart-history-menu');
  await expect(menu).toBeVisible();
  const stops = page.getByTestId('timeline-stop');
  const count = await stops.count();
  assert.equal(count >= 2, true);
  const dates: string[] = [];
  for (let i = 0; i < count; i += 1) {
    const date = await stops.nth(i).attribute('data-date');
    assert.ok(date);
    dates.push(date);
    const short = new Intl.DateTimeFormat('en-US', {
      timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric',
    }).format(new Date(`${date}T00:00:00Z`));
    await expect(stops.nth(i)).toContainText(short);
    await expect(stops.nth(i)).toHaveAttribute('id', `chart-stop-${date}`);
  }
  for (let i = 1; i < dates.length; i += 1) assert.equal(dates[i - 1] > dates[i], true);
  await expect(page.locator('[data-testid="timeline-stop"][data-pinned="true"]')).toHaveCount(1);
  const earlier = dates[1];
  await menu.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(page.getByTestId('timeline-stop')).toHaveCount(0);
  await history.click();
  await menu.press('ArrowDown');
  await menu.press('Enter');
  await expect(history).toHaveAttribute('data-date', earlier);
  const long = new Intl.DateTimeFormat('en-US', {
    timeZone: 'UTC', weekday: 'long', month: 'long', day: 'numeric', year: 'numeric',
  }).format(new Date(`${earlier}T00:00:00Z`));
  await expect(history).toHaveText(`Viewing: ${long}`);
  await expect(history).toHaveAttribute('data-past', 'true');
  await expect(history).toHaveCSS('background-color', 'rgb(253, 241, 216)');
  await expect(history).toHaveCSS('color', 'rgb(138, 90, 0)');
  await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate(earlier)} · read-only`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await expect(page.getByTestId('odontogram')).toHaveAttribute('data-readonly', 'true');
  const shot = await page.capture('chart-past-1440x900');
  assert.match(shot, /screenshot: /);
  await page.getByTestId('chart-back-to-today').click();
  await expect(history).toHaveText('Viewing: Today');
  await expect(history).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('chart-readonly')).toHaveCount(0);
  await expect(page.getByTestId('odontogram')).toHaveAttribute('data-readonly', 'false');
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await expect(page.getByTestId('glyph-19-crown')).toHaveCount(1);
  await expect(page.getByTestId('glyph-12-fracture')).toHaveCount(1);
  await page.getByTestId('chart').focus();
  const cursor = await page.fetchCursor();
  await page.press('[');
  await expect(page.getByTestId('glyph-19-crown')).toHaveCount(0);
  await expect(page.getByTestId('glyph-12-fracture')).toHaveCount(1);
  await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate(earlier)} · read-only`);
  await expect(page.getByTestId('odontogram')).toHaveAttribute('data-readonly', 'true');
  await expect(history).toHaveAttribute('data-date', earlier);
  await expect(history).toHaveAttribute('data-past', 'true');
  const stepped = (await page.fetchLog()).slice(cursor).map((entry) => entry.url);
  assert.equal(
    stepped.some((url) => url.includes('as_of=') && !url.includes('plan_version_id')),
    true,
  );
  await page.press(']');
  await expect(page.getByTestId('glyph-19-crown')).toHaveCount(1);
  await expect(page.getByTestId('chart-readonly')).toHaveCount(0);
  await expect(page.getByTestId('odontogram')).toHaveAttribute('data-readonly', 'false');
  await expect(history).toHaveAttribute('data-past', 'false');
  const forward = (await page.fetchLog()).slice(cursor).map((entry) => entry.url);
  assert.equal(
    forward.some((url) => url.includes('/state') && !url.includes('as_of=')),
    true,
  );
});

test('an at-date in the quick line jumps to that chart stop', async () => {
  await openMarisolChart(page);
  await page.getByTestId('chart-history').click();
  const earlier = page.locator('[data-testid="timeline-stop"][data-pinned="false"]');
  const date = await earlier.first().attribute('data-date');
  assert.ok(date);
  await page.getByTestId('chart-history-menu').press('Escape');
  await typeText(page, page.getByTestId('quick-line'), `@${date}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${date}`);
  await page.press('Enter');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', date);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate(date)} · read-only`);
});

test('the header keeps one row of at most 52px with the tabs, sends only the chips that do not fit to a full-width second row, the odontogram leads the chart under it at 1440 by 900, the tooth strip sits between the board and the bar beside the rail, and the stage fills its card edge to edge with the legend in the rail', async () => {
  await openMarisolChart(page);
  await resizeChartViewport(page, 1440, 900);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('timeline')).toHaveCount(0);
  await expect(page.getByTestId('timeline-stop')).toHaveCount(0);
  await expect(page.getByTestId('chart-history')).toHaveText('Viewing: Today');
  const layout = await page.evaluate(() => {
    const rect = (selector: string) => {
      const element = document.querySelector(selector);
      if (!element) return null;
      const box = element.getBoundingClientRect();
      return { x: box.x, y: box.y, width: box.width, height: box.height };
    };
    const chart = document.querySelector('[data-testid="chart"]');
    const first = chart?.firstElementChild ?? null;
    return {
      firstTag: first?.tagName ?? '',
      header: rect('header.bar'),
      tabs: rect('[role="tablist"]'),
      odontogram: rect('[data-testid="odontogram"]'),
      quick: rect('[data-testid="quick-line"]'),
      bar: rect('[data-testid="command-bar"]'),
      unplaced: rect('[data-testid="unplaced"]'),
      entryDate: rect('[data-testid="entry-date"]'),
      strip: rect('[data-testid="chart-strip"]'),
      rail: rect('[data-testid="chart-rail"]'),
      dateStrip: document.querySelector('nav[aria-label="Chart dates"]') !== null,
      innerWidth: window.innerWidth,
      innerHeight: window.innerHeight,
    };
  });
  assert.equal(layout.dateStrip, false);
  assert.ok(layout.strip);
  assert.ok(layout.rail);
  assert.equal(layout.firstTag, 'HEADER');
  assert.ok(layout.header);
  assert.ok(layout.tabs);
  assert.ok(layout.odontogram);
  assert.ok(layout.quick);
  assert.ok(layout.bar);
  assert.ok(layout.unplaced);
  assert.ok(layout.entryDate);
  const gap = layout.odontogram.y - (layout.header.y + layout.header.height);
  const aboveBar = layout.bar.y - (layout.strip.y + layout.strip.height);
  assert.equal(layout.odontogram.y < layout.innerHeight, true);
  assert.equal(layout.odontogram.y < 900, true);
  assert.equal(gap < 96, true, `odontogram starts ${gap}px below the header`);
  assert.equal(layout.tabs.y >= layout.header.y && layout.tabs.y + layout.tabs.height <= layout.header.y + layout.header.height, true);
  await assertBannerFitted(page);
  assertHeaderRule(await headerRows(page));
  assert.equal(layout.header.y + layout.header.height <= layout.odontogram.y + 1, true);
  assert.equal(aboveBar >= 11 && aboveBar <= 13, true, `the tooth strip ends ${aboveBar}px above the bar`);
  assert.equal(layout.odontogram.y + layout.odontogram.height <= layout.strip.y, true);
  assert.equal(Math.round(layout.strip.height), 104);
  assert.equal(Math.round(layout.rail.width), 320);
  assert.equal(layout.strip.x + layout.strip.width <= layout.rail.x, true);
  assert.equal(layout.quick.y >= layout.bar.y - 1, true);
  assert.equal(layout.quick.y + layout.quick.height <= layout.bar.y + layout.bar.height + 1, true);
  assert.equal(layout.entryDate.y >= layout.bar.y - 1, true);
  assert.equal(layout.odontogram.y + layout.odontogram.height <= layout.quick.y + 1, true);
  assert.equal(boxesOverlap(layout.odontogram, layout.unplaced), false);
  assert.equal(boxesOverlap(layout.odontogram, layout.entryDate), false);
  assert.equal(boxesOverlap(layout.odontogram, layout.bar), false);
  assert.equal(layout.odontogram.width > layout.unplaced.width, true);
  const shot = await page.capture('chart-today-1440x900');
  assert.match(shot, /screenshot: /);
  const card = await page.evaluate(() => {
    const board = document.querySelector('[data-testid="chart-board"]');
    const chart = document.querySelector('[data-testid="odontogram"]');
    if (!board || !chart) return null;
    const probe = document.createElement('span');
    probe.style.color = 'var(--stage)';
    document.body.appendChild(probe);
    const stage = getComputedStyle(probe).color;
    probe.remove();
    const box = board.getBoundingClientRect();
    const inner = chart.getBoundingClientRect();
    return {
      background: getComputedStyle(board).backgroundColor,
      stage,
      sides: Math.round(box.width - inner.width),
      tall: Math.round(box.height - inner.height),
      legendInRail: document.querySelector('[data-testid="chart-rail"] [data-testid="chart-legend"]') !== null,
    };
  });
  assert.ok(card);
  assert.equal(card.background, card.stage);
  assert.ok(card.sides <= 2);
  assert.ok(card.tall <= 2);
  assert.equal(card.legendInRail, true);
  await resizeChartViewport(page, 2400, 950);
  const wide = await headerRows(page);
  assertHeaderRule(wide);
  assert.deepEqual(wide.overflowChips, []);
  await resizeChartViewport(page, 1440, 900);
});

