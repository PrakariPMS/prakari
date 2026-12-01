import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import { Browser, expectLocator as expect, type FetchRule, guard } from './browser.ts';
import { assertNoCommandPosts, bindChartTests, chartIdNamed, commandIdsOf, delay, holdFirstChartPost, openChart, openChartAsClinician, openMarisolAsClinician, openNamedChart, pageJson, postQuickLine, reloadIntoPerio, requestJson, signIn, signInClinician, typeText, waitForCommand, waitForCommands } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';

const page = new Browser('prakari-pointer-perio-views', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('perio', () => {
  const test = bindChartTests(page);

  const BUCCAL = ['DB', 'B', 'MB'] as const;

  const LINGUAL = ['DL', 'L', 'ML'] as const;

  const SITES = [...BUCCAL, ...LINGUAL] as const;

  type PostedEntry = {
    teeth: { first: number; last: number };
    sites: string[];
    depth_mm: number | null;
    bleeding: boolean | null;
    fill_empty_only?: boolean;
  };

  type PostedCommand = {
    command: string;
    input?: { entries: PostedEntry[] };
  };

  async function showPerio(): Promise<void> {
    await page.getByTestId('chart').focus();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('quick-line')).toHaveAttribute('data-perio', 'true');
  }

  async function enterLine(line: string, ids: string[]): Promise<{ commandId: string; command: PostedCommand }> {
    await typeText(page, page.getByTestId('quick-line'), line);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    const entry = await waitForCommand(page, cursor, (item) => item.ok);
    const command = requestJson<{ commands: PostedCommand[] }>(entry).commands[0];
    assert.ok(command);
    const recorded = commandIdsOf(entry);
    ids.push(...recorded);
    await expect(page.getByTestId('quick-line')).toHaveValue('');
    return { commandId: recorded[0] ?? '', command };
  }

  test('p switches between the chart and the perio tab both ways', async () => {
    await openMarisolAsClinician(page);
    await expect(page.getByTestId('perio-tab')).toHaveAttribute('aria-selected', 'false');
    await page.getByTestId('chart').focus();
    await page.press('p');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'perio');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('odontogram')).toHaveCount(0);
    await expect(page.getByTestId('perio-tab')).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByTestId('perio-tooth-1')).toHaveAttribute('data-missing', 'true');
    await expect(page.getByTestId('perio-missing-1')).toBeVisible();
    await page.press('p');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'chart');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('perio-grid')).toHaveCount(0);
    await expect(page.getByTestId('chart-tab')).toHaveAttribute('aria-selected', 'true');
    await page.getByTestId('quick-line').focus();
    await page.press('p');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-surface', 'chart');
    await expect(page.getByTestId('quick-line')).toHaveValue('p');
    await page.press('Escape');
    await expect(page.getByTestId('quick-line')).toHaveValue('');
  });

  test('1-8 buccal then lingual depths of 2 skip missing tooth 1 and pontic tooth 6 and fill the other 36 sites, and a line that is only that tooth is not posted', async (ids) => {
    await openMarisolAsClinician(page);
    await showPerio();
    await page.getByTestId('quick-line').focus();
    await typeText(page, page.getByTestId('quick-line'), '1-8 b 2');
    await expect(page.getByTestId('quick-line-warning')).toHaveText('Skipped missing #1, #6.');
    await page.press('Escape');
    const buccal = await enterLine('1-8 b 2', ids);
    assert.equal(buccal.command.command, 'record_perio_readings');
    assert.deepEqual(buccal.command.input?.entries, [
      { teeth: { first: 2, last: 5 }, sites: ['DB', 'B', 'MB'], depth_mm: 2, bleeding: null, fill_empty_only: true },
      { teeth: { first: 7, last: 8 }, sites: ['DB', 'B', 'MB'], depth_mm: 2, bleeding: null, fill_empty_only: true },
    ]);
    await expect(page.locator('[data-testid^="perio-site-"][data-depth="2"]')).toHaveCount(18);

    const lingual = await enterLine('1-8 l 2', ids);
    assert.equal(lingual.command.command, 'record_perio_readings');
    assert.deepEqual(lingual.command.input?.entries, [
      { teeth: { first: 2, last: 5 }, sites: ['DL', 'L', 'ML'], depth_mm: 2, bleeding: null, fill_empty_only: true },
      { teeth: { first: 7, last: 8 }, sites: ['DL', 'L', 'ML'], depth_mm: 2, bleeding: null, fill_empty_only: true },
    ]);
    await expect(page.locator('[data-testid^="perio-site-"][data-depth="2"]')).toHaveCount(36);
    for (const tooth of [2, 3, 4, 5, 7, 8]) {
      for (const site of SITES) {
        await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toHaveAttribute('data-depth', '2');
      }
    }
    for (const absent of [1, 6]) {
      for (const site of SITES) {
        const cell = page.getByTestId(`perio-site-${absent}-${site}`);
        await expect(cell).toHaveAttribute('data-missing', 'true');
        await expect(cell).toHaveAttribute('data-depth', '');
        await expect(cell).toHaveAttribute('data-bleeding', 'false');
      }
      await expect(page.getByTestId(`perio-missing-${absent}`)).toBeVisible();
    }

    const cursor = await page.fetchCursor();
    await page.getByTestId('quick-line').focus();
    await typeText(page, page.getByTestId('quick-line'), '1 b 2');
    await expect(page.getByTestId('quick-line-error')).toHaveText('Every tooth in that range is missing.');
    await page.press('Enter');
    await expect(page.getByTestId('quick-line')).toHaveValue('1 b 2');
    await delay(400);
    await assertNoCommandPosts(page, cursor);
  }, true);

  test('usability task 7: 1-8 b 2 then 1-8 l 2 shows 48 values on a chart with teeth 1-8 present', async (ids) => {
    await signInClinician(page);
    await openNamedChart(page, 'Amara Castellanos');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await showPerio();
    await holdFirstChartPost(page);
    const cursor = await page.fetchCursor();
    for (const tooth of [1, 2, 3, 4, 5, 6, 7, 8]) {
      await expect(page.getByTestId(`perio-tooth-${tooth}`)).toHaveAttribute('data-missing', 'false');
    }
    await page.getByTestId('quick-line').focus();
    await typeText(page, page.getByTestId('quick-line'), '1-8 b 2');
    await page.press('Enter');
    await typeText(page, page.getByTestId('quick-line'), '1-8 l 2');
    await page.press('Enter');
    await expect(page.getByTestId('quick-line-preview')).toHaveText('Waiting…');
    await page.releaseHold();
    await expect(page.locator('[data-testid^="perio-site-"][data-depth="2"]')).toHaveCount(48);
    const posts = await waitForCommands(page, cursor, 2);
    assert.deepEqual(
      posts.map((entry) => requestJson<{ commands: PostedCommand[] }>(entry).commands[0]?.command),
      ['record_perio_readings', 'record_perio_readings'],
    );
    assert.equal(
      posts.every((entry) => entry.ok && commandIdsOf(entry).some((id) => id !== '')),
      true,
    );
    for (const entry of posts) ids.push(...commandIdsOf(entry));
  }, true);

  test('12 b bop marks bleeding on DB, B and MB of tooth 12, and undo on the toast removes the perio readings', async (ids) => {
    await openMarisolAsClinician(page);
    await showPerio();
    const posted = await enterLine('12 b bop', ids);
    await expect(page.getByTestId('chart-toast')).toBeVisible();
    const toastBox = await page.getByTestId('chart-toast').boundingBox();
    await page.mouseMove(toastBox.x + toastBox.width / 2, toastBox.y + toastBox.height / 2);
    assert.equal(posted.command.command, 'record_perio_readings');
    assert.deepEqual(posted.command.input?.entries[0].sites, ['DB', 'B', 'MB']);
    assert.equal(posted.command.input?.entries[0].bleeding, true);
    for (const site of BUCCAL) {
      await expect(page.getByTestId(`perio-bleed-12-${site}`)).toBeVisible();
      await expect(page.getByTestId(`perio-site-12-${site}`)).toHaveAttribute('data-bleeding', 'true');
    }
    for (const site of LINGUAL) {
      await expect(page.getByTestId(`perio-bleed-12-${site}`)).toHaveCount(0);
    }
    await expect(page.getByTestId('chart-toast')).toContainText('Undo');
    await page.getByTestId('chart-undo').click();
    await expect(page.getByTestId('perio-bleed-12-DB')).toHaveCount(0);
    await expect(page.getByTestId('perio-bleed-12-B')).toHaveCount(0);
    await expect(page.getByTestId('perio-bleed-12-MB')).toHaveCount(0);
  }, true);
});

describe('perio-quick-line', () => {
  const test = bindChartTests(page);

  const BAND_FILLED = '#9 buccal sites already have readings; name a site to change one';

  async function openFrontDeskPerio(): Promise<string> {
    await signIn(page);
    const chartId = await chartIdNamed(page, 'Leilani');
    await openChart(page, chartId);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    return chartId;
  }

  async function undoAsClinician(chartId: string, ids: string[]): Promise<void> {
    if (ids.length === 0) return;
    await signInClinician(page);
    for (const id of [...ids].reverse()) {
      const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'test cleanup' }],
        },
      });
      if (!response.ok) throw new Error(`undo ${id} returned ${response.status}`);
    }
  }

  async function depthsOfTooth9(chartId: string): Promise<Record<string, number | null>> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.equal(response.ok, true);
    const exam = response.body as { sites: Array<{ tooth: number; site: string; depth_mm: number | null }> };
    return Object.fromEntries(exam.sites.filter((site) => site.tooth === 9).map((site) => [site.site, site.depth_mm]));
  }

  let chartUnderTest = '';

  let recorded: string[] = [];

  test(
    'a band after a single site as Front Desk records the empty sites, keeps the filled one, and refuses a full band by name',
    async (ids) => {
      recorded = ids;
      chartUnderTest = await openFrontDeskPerio();

      await postQuickLine(page, '9 mb 6', 'Perio #9 MB: depth 6 mm', ids);
      await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-depth', '6');

      await postQuickLine(page, '9 b 4', 'Perio #9 DB/B/MB: depth 4 mm', ids);
      await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Perio #9 DB, B: depth 4 mm; MB: depth kept');
      await expect(page.getByTestId('perio-site-9-DB')).toHaveAttribute('data-depth', '4');
      await expect(page.getByTestId('perio-site-9-B')).toHaveAttribute('data-depth', '4');
      await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-depth', '6');
      assert.deepEqual(await depthsOfTooth9(chartUnderTest), { DB: 4, B: 4, MB: 6 });

      await page.getByTestId('quick-line').fill('9 b 5');
      await page.getByTestId('quick-line').press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText(BAND_FILLED);
      assert.deepEqual(await depthsOfTooth9(chartUnderTest), { DB: 4, B: 4, MB: 6 });

      await page.getByTestId('quick-line').fill('');
      await postQuickLine(page, '9 b bop', 'Perio #9 DB/B/MB: bleeding', ids);
      for (const site of ['DB', 'B', 'MB']) {
        await expect(page.getByTestId(`perio-site-9-${site}`)).toHaveAttribute('data-bleeding', 'true');
      }
      assert.deepEqual(await depthsOfTooth9(chartUnderTest), { DB: 4, B: 4, MB: 6 });

      await postQuickLine(page, '9 b 4 sup', 'Perio #9 DB/B/MB: depth 4 mm, suppuration', ids);
      await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Perio #9 DB, B, MB: suppuration (depth kept)');
      assert.deepEqual(await depthsOfTooth9(chartUnderTest), { DB: 4, B: 4, MB: 6 });

      await page.getByTestId('quick-line').fill('9 mb 2');
      await page.getByTestId('quick-line').press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText('You do not have permission to record this, so it was not saved.');
      assert.deepEqual(await depthsOfTooth9(chartUnderTest), { DB: 4, B: 4, MB: 6 });
    },
    {
      after: async () => {
        await undoAsClinician(chartUnderTest, recorded);
        const tooth = await depthsOfTooth9(chartUnderTest).catch(() => ({}));
        assert.deepEqual(tooth, {});
      },
    },
  );

  let mobilityChart = '';

  let mobilityRecorded: string[] = [];

  test(
    'mobility and furcation typed on the perio tab reach the grid, and a tooth without that furcation is refused before anything posts',
    async (ids) => {
      mobilityRecorded = ids;
      mobilityChart = await openFrontDeskPerio();

      await postQuickLine(page, '30 mob 2', 'Perio #30: mobility 2', ids);
      await expect(page.getByTestId('perio-mob-30')).toHaveText('2');
      await postQuickLine(page, '30 b furc 3', 'Perio #30 B: furcation 3', ids);
      await expect(page.getByTestId('perio-furc-30-B')).toHaveText('3');
      await expect(page.getByTestId('perio-site-30-B')).toHaveAttribute('data-furcation', '3');
      await expect(page.getByTestId('perio-mob-30')).toHaveText('2');
      const placed = await page.getByTestId('perio-tooth-30').evaluate((column) => {
        const rect = (selector: string) => (column.querySelector(selector) as HTMLElement).getBoundingClientRect();
        const furcation = rect('[data-testid="perio-furc-30-B"]');
        const cell = rect('[data-testid="perio-site-30-B"]');
        return {
          mobilityAfterLingualRows: rect('[data-testid="perio-mob-30"]').top - rect('.secondary[data-row="cal"]').bottom,
          numberAfterMobility: rect('.number').top - rect('[data-testid="perio-mob-30"]').bottom,
          furcationInsideCell: furcation.left >= cell.left && furcation.right <= cell.right && furcation.top >= cell.top && furcation.bottom <= cell.bottom,
        };
      });
      assert.ok(placed.mobilityAfterLingualRows >= 0 && placed.mobilityAfterLingualRows <= 4, `mobility is ${placed.mobilityAfterLingualRows}px under the lingual rows`);
      assert.ok(placed.numberAfterMobility >= 0 && placed.numberAfterMobility <= 2, `number is ${placed.numberAfterMobility}px under the mobility figure`);
      assert.equal(placed.furcationInsideCell, true);

      const cursor = await page.fetchCursor();
      await page.getByTestId('quick-line').fill('8 b furc 1');
      await page.getByTestId('quick-line').press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText('Tooth 8 has no furcation.');
      await page.getByTestId('quick-line').fill('3 l furc 2');
      await page.getByTestId('quick-line').press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText('Name one site: #3 has furcations at ML and DL.');
      const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
      assert.deepEqual(posted, []);
    },
    {
      after: async () => {
        await undoAsClinician(mobilityChart, mobilityRecorded);
      },
    },
  );

  let underChart = '';

  let underRecorded: string[] = [];

  test(
    'an under line shows a dash with the protocol label, fills like a depth, and is never shown as a number',
    async (ids) => {
      underRecorded = ids;
      underChart = await openFrontDeskPerio();

      await postQuickLine(page, '9 mb 6', 'Perio #9 MB: depth 6 mm', ids);
      await postQuickLine(page, '9 b under', 'Perio #9 DB/B/MB: under threshold', ids);
      await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Perio #9 DB, B: under threshold; MB: depth kept');

      for (const site of ['DB', 'B']) {
        const cell = page.getByTestId(`perio-site-9-${site}`);
        await expect(cell).toHaveAttribute('data-under', 'true');
        await expect(cell).toHaveAttribute('data-depth', '');
        await expect(cell).toHaveAttribute('aria-label', `Tooth 9 ${site}, assessed, exact depth not recorded under threshold protocol`);
        await expect(cell.locator('.depth')).toHaveText('–');
      }
      const kept = page.getByTestId('perio-site-9-MB');
      await expect(kept).toHaveAttribute('data-under', 'false');
      await expect(kept).toHaveAttribute('data-depth', '6');
      assert.deepEqual(await depthsOfTooth9(underChart), { DB: null, B: null, MB: 6 });

      await page.getByTestId('quick-line').fill('9 b 4');
      await page.getByTestId('quick-line').press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText(
        '#9 buccal sites already have readings; name a site to change one',
      );
      await page.getByTestId('quick-line').fill('9 b under 4');
      await expect(page.getByTestId('quick-line-error')).toHaveText('Give a depth or under, not both.');
      await expect(page.getByTestId('perio-site-9-DB')).toHaveAttribute('data-under', 'true');
    },
    {
      after: async () => {
        await undoAsClinician(underChart, underRecorded);
        const tooth = await depthsOfTooth9(underChart).catch(() => ({}));
        assert.deepEqual(tooth, {});
      },
    },
  );
});

describe('perio-reload', () => {
  const SESSION_READ_HELD_MS = 500;

  const HOLD_SESSION_READ: FetchRule = {
    urlIncludes: '/api/session',
    method: 'GET',
    holdFirst: true,
    holdMs: SESSION_READ_HELD_MS,
  };

  async function reloadThenPress(key: string): Promise<void> {
    await page.reload();
    await page.press(key);
  }

  async function openChartWithSessionReadHeld(): Promise<void> {
    await signInClinician(page);
    await openChartAsClinician(page, 'Marisol Vega');
    await page.setFetchRules([HOLD_SESSION_READ]);
  }

  it('reloading into the perio grid ends with the grid open although the session read is held for half a second', async () => {
    await openChartWithSessionReadHeld();
    await reloadIntoPerio(page);
    await expect(page.getByTestId('perio-grid')).toBeVisible();
  });

  it('a p pressed straight after a reload is dropped while the session read is held', async () => {
    await openChartWithSessionReadHeld();
    await reloadThenPress('p');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('perio-grid')).toHaveCount(0);
  });
});

describe('perio-snapshot', () => {
  function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
    it(name, async () => {
      await guard(page, name, () => run({ page }));
    });
  }

  async function openKahalePerio(page: Browser): Promise<string> {
    await page.signInAs(DEMO_USERS.clinician);
    await page.open('/');
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    const found = await pageJson(page, '/api/people?q=Kahale');
    const chartId = (found.body as Array<{ chart_id: string | null }>)[0]?.chart_id ?? '';
    assert.notEqual(chartId, '');
    await openChart(page, chartId);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    return chartId;
  }

  async function reopenPerio(page: Browser, chartId: string): Promise<void> {
    await page.reload();
    await expect(page.getByTestId('quick-line')).toBeVisible();
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
  }

  async function today(page: Browser): Promise<string> {
    return (await page.getByTestId('chart-history').evaluate((element) => element.getAttribute('data-date'))) ?? '';
  }

  async function postCommand(page: Browser, chartId: string, command: unknown): Promise<string> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
    return (response.body as { command_id: string }).command_id;
  }

  async function undoCommand(page: Browser, chartId: string, commandId: string): Promise<void> {
    await postCommand(page, chartId, { command: 'undo', undone_command_id: commandId, reason: 'test cleanup' });
  }

  function pastExam(page: Browser) {
    return page.getByTestId('perio-exams').getByRole('button', { name: /^[A-Z][a-z]{2} \d{1,2}, \d{4} · \d+\/\d+ sites assessed(?: · incomplete)?$/ });
  }

  test('an exam drawn after a later extraction still shows the extracted tooth with its readings, while the new exam shows it absent', async ({ page }) => {
    const chartId = await openKahalePerio(page);
    const observedOn = await today(page);
    const extraction = await postCommand(page, chartId, {
      command: 'record_finding',
      input: {
        chart_id: chartId,
        finding_type: 'missing',
        observed_on: observedOn,
        target: { numbering_system: 'universal', tooth: '3', surfaces: null, region_kind: null, region: null },
        material: null,
        alloy: null,
        label: null,
        missing_reason: null,
      },
    });
    try {
      await reopenPerio(page, chartId);
      await expect(page.getByTestId('perio-tooth-3')).toHaveAttribute('data-missing', 'true');
      await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-label', 'Tooth 3 B, tooth absent');

      await pastExam(page).click();

      await expect(page.getByTestId('perio-readonly')).toBeVisible();
      await expect(page.getByTestId('perio-tooth-3')).toHaveAttribute('data-missing', 'false');
      await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '5');
      await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-label', 'Tooth 3 B, 5 mm, bleeding, suppuration');
      await expect(page.getByTestId('perio-site-3-L')).toHaveAttribute('aria-label', 'Tooth 3 L, not measured');
      await expect(page.getByTestId('perio-site-2-DB')).toHaveAttribute('aria-label', 'Tooth 2 DB, 3 mm');
    } finally {
      await undoCommand(page, chartId, extraction);
    }
  });

  test('a negative attachment level shows an exclamation mark with its depth and recession while the legend names the CAL formula', async ({ page }) => {
    const chartId = await openKahalePerio(page);
    const examOn = await today(page);
    const entry = (site: string, extra: Record<string, number>) => ({
      teeth: { first: 6, last: 6 },
      sites: [site],
      depth_mm: null,
      bleeding: null,
      ...extra,
    });
    const recorded = await postCommand(page, chartId, {
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: examOn,
        entries: [
          entry('B', { depth_mm: 1 }),
          entry('B', { recession_mm: -2 }),
          entry('MB', { depth_mm: 2 }),
          entry('MB', { recession_mm: 3 }),
        ],
      },
    });
    try {
      await reopenPerio(page, chartId);
      await expect(page.getByTestId('perio-cal-6-B')).toHaveText('!');
      await expect(page.getByTestId('perio-cal-6-B')).toHaveAttribute('aria-label', 'Tooth 6 B CAL, inconsistent: depth 1, recession −2');
      await expect(page.getByTestId('perio-site-6-B')).toHaveAttribute('data-depth', '1');
      await expect(page.getByTestId('perio-rec-6-B')).toHaveText('-2');
      await expect(page.getByTestId('perio-cal-6-MB')).toHaveText('5');
      await expect(page.getByTestId('perio-cal-6-MB')).toHaveAttribute('aria-label', 'Tooth 6 MB CAL');
      await expect(page.getByTestId('perio-cal-formula')).toHaveText('CAL = depth + recession; recession positive apical');
      const fits = await page.getByTestId('perio-grid').evaluate((element) => {
        const grid = element as HTMLElement;
        const formula = grid.querySelector('[data-testid="perio-cal-formula"]') as HTMLElement;
        const box = formula.getBoundingClientRect();
        const gridBox = grid.getBoundingClientRect();
        return {
          scrolls: grid.scrollHeight - grid.clientHeight,
          inside: box.height > 0 && box.bottom <= gridBox.bottom && box.right <= gridBox.right,
        };
      });
      assert.ok(fits.scrolls <= 1, `the grid scrolls by ${fits.scrolls}px`);
      assert.equal(fits.inside, true);
    } finally {
      await undoCommand(page, chartId, recorded);
    }
  });
});
