import assert from 'node:assert/strict';
import { after, beforeEach, describe } from 'node:test';
import type { ChartEntryPayload, ChartSummaryPayload, ProcedureCodeCatalogPayload, SummaryPlanItemPayload } from '../src/lib/api/types.ts';
import { longDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { assertNoCommandPosts, bindChartTests, chartIdOf, commandPostsSince, delay, DENTIST_ID, firstOfficeId, officeLocal, openMarisolAsClinician, pageJson, requestJson, waitForCommand } from './chart.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-chart-basics', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('chart-missing-tooth', () => {
  const test = bindKeyboardTests(page);

  const MISSING_TOOTH = '1';

  const LINE = `d ${MISSING_TOOTH} rc`;

  const REASON = 'patient asked for a root canal on the retained root';

  const REFUSAL = 'Tooth 1 is shown missing; add a reason to chart on it anyway.';

  const HINT = 'Tooth #1 is shown missing. Add reason <why> to chart on it anyway.';

  async function entriesOnTooth(chartId: string): Promise<ChartEntryPayload[]> {
    const reply = await pageJson(page, `/api/charts/${chartId}/entries`);
    assert.equal(reply.ok, true);
    return (reply.body as ChartEntryPayload[]).filter((entry) => entry.tooth === MISSING_TOOTH);
  }

  test('a completed procedure on a tooth charted missing is refused in the command bar, keeps the typed line, and is saved once the reason is appended', async () => {
    await openMarisolAsClinician(page);
    await expect(page.getByTestId('tooth-1')).toContainText('MISS');
    const chartId = await chartIdOf(page);
    const before = await entriesOnTooth(chartId);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    const cursor = await page.fetchCursor();
    await typeIntoFocused(page, page.getByTestId('quick-line'), LINE);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(`Done root canal #${MISSING_TOOTH}`);
    await expect(page.getByTestId('quick-line-warning')).toHaveText(HINT);
    await page.press('Enter');
    const refused = await waitForCommand(page, cursor);
    assert.equal(refused.status, 409);
    assert.equal(JSON.parse(refused.responseBody).error, 'tooth_shown_missing');
    assert.equal(requestJson<{ commands: Array<{ input: object }> }>(refused).commands[0].input.hasOwnProperty('missing_tooth_override'), false);
    await expect(page.getByTestId('quick-line-error')).toHaveText(REFUSAL);
    await expect(page.getByTestId('quick-line')).toHaveValue(LINE);
    await expect(page.getByTestId('chart-toast')).toHaveCount(0);
    assert.equal((await entriesOnTooth(chartId)).length, before.length);
    await page.pressText(` reason ${REASON}`);
    await expect(page.getByTestId('quick-line')).toHaveValue(`${LINE} reason ${REASON}`);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(`Done root canal #${MISSING_TOOTH} (reason: ${REASON})`);
    await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
    const retryCursor = await page.fetchCursor();
    await page.press('Enter');
    const saved = await waitForCommand(page, retryCursor, (entry) => entry.ok);
    assert.equal(requestJson<{ commands: Array<{ input: { missing_tooth_override: string } }> }>(saved).commands[0].input.missing_tooth_override, REASON);
    assert.equal((await commandPostsSince(page, cursor)).filter((entry) => entry.ok).length, 1);
    await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: Done root canal #${MISSING_TOOTH}`);
    const after = await entriesOnTooth(chartId);
    assert.equal(after.length, before.length + 1);
    const added = after.filter((entry) => !before.some((old) => old.id === entry.id));
    assert.equal(added.length, 1);
    assert.equal(added[0].status, 'completed');
    assert.deepEqual(saved.responseBody.includes(added[0].command_id), true);
    await expect(page.getByTestId('tooth-1')).toContainText('MISS');
  });

  async function lineWarning(line: string, previous = ''): Promise<void> {
    for (let index = 0; index < previous.length; index += 1) await page.press('Backspace');
    await expect(page.getByTestId('quick-line')).toHaveValue('');
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toContainText('Done');
  }

  test('a completed procedure on a pontic or an unerupted tooth gets no shown-missing warning, while a missing tooth still does', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await lineWarning('d 6 rc');
    await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
    await lineWarning('d 16 rc', 'd 6 rc');
    await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
    await lineWarning(LINE, 'd 16 rc');
    await expect(page.getByTestId('quick-line-warning')).toHaveText(HINT);
  });

  test('with a past perio exam still selected, the chart tab quick line checks teeth against the current chart', async () => {
    await openMarisolAsClinician(page);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await page
      .getByTestId('perio-exams')
      .getByRole('button', { name: /^[A-Z][a-z]{2} \d{1,2}, \d{4} · \d+\/\d+ sites assessed(?: · incomplete)?$/ })
      .first()
      .click();
    await expect(page.getByTestId('perio-readonly')).toBeVisible();
    await page.getByTestId('chart-tab').click();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await lineWarning(LINE);
    await expect(page.getByTestId('quick-line-warning')).toHaveText(HINT);
    await lineWarning('d 6 rc', LINE);
    await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
  });
});

describe('chart-past-readonly', () => {
  const test = bindChartTests(page);

  test('on a past chart stop the menu, tooth context menu, Delete and entered in error post nothing and say the chart is read-only', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await page.press('[');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
    const earlier = (await page.getByTestId('chart-history').attribute('data-date')) ?? '';
    const readOnly = `Viewing ${longDate(earlier)} · read-only`;
    await expect(page.getByTestId('chart-readonly')).toHaveText(readOnly);
    await expect(page.getByTestId('glyph-12-fracture')).toHaveCount(1);
    const cursor = await page.fetchCursor();

    await page.press('ArrowRight');
    await expect(page.locator('[data-testid^="tooth-"][aria-pressed="true"]')).toHaveCount(1);
    await pressSequence(page, ['Control+k', 'r', 'm']);
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await assertNoCommandPosts(page, cursor);
    await page.endKeyboardOnly();

    await page.getByTestId('tooth-28').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Missing', exact: true }).click();
    await expect(page.getByTestId('chart-context-menu')).toHaveCount(0);
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);
    await assertNoCommandPosts(page, cursor);

    await page.getByTestId('glyph-12-fracture').click();
    await expect(page.getByTestId('chart')).toHaveAttribute('data-entry', /.+/);
    await page.getByTestId('chart').focus();
    await page.press('Delete');
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await assertNoCommandPosts(page, cursor);

    await page.getByTestId('glyph-12-fracture').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Entered in error', exact: true }).click();
    await expect(page.getByTestId('chart-context-menu')).toHaveCount(0);
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await delay(300);
    await assertNoCommandPosts(page, cursor);
  }, true);
});

describe('chart-refer', () => {
  const test = bindKeyboardTests(page);

  const RETAINER_20 = '#20 DEMO-RET Bridge retainer';

  const PONTIC_21 = '#21 DEMO-PON Pontic';

  const COMPLETED_SENTENCE = 'That plan item is already completed.';

  async function livePlanItems(): Promise<SummaryPlanItemPayload[]> {
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
    assert.equal(response.ok, true);
    return (response.body as ChartSummaryPayload).plan?.items ?? [];
  }

  function itemAt(items: SummaryPlanItemPayload[], tooth: string): SummaryPlanItemPayload {
    const found = items.find((item) => item.target === tooth);
    assert.ok(found, `no plan item on ${tooth}`);
    return found;
  }

  function referPosition(items: SummaryPlanItemPayload[], tooth: string): number {
    const offered = items.filter((item) => item.allowed_actions.includes('refer') || item.allowed_actions.includes('unrefer'));
    const index = offered.findIndex((item) => item.target === tooth);
    assert.notEqual(index, -1, `${tooth} is not offered refer or unrefer`);
    return index + 1;
  }

  test('chairside staff mark a plan item referred and see the flag, then clear it and the flag is gone', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('referred-flag-20')).toHaveCount(0);
    await expect(page.getByTestId('referred-flag-32')).toBeVisible();
    const before = await livePlanItems();
    assert.deepEqual(itemAt(before, '20').allowed_actions, ['accept', 'decline', 'refer']);
    assert.deepEqual(itemAt(before, '32').allowed_actions, ['accept', 'decline', 'unrefer']);
    await pressSequence(page, ['Control+k', 'r', 'j']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to refer');
    await page.press(String(referPosition(before, '20')));
    await confirmWithY(page, 'Refer', `Mark ${RETAINER_20} ($1,050, patient $210) referred for Marisol Vega?`);
    await expect(page.getByTestId('referred-flag-20')).toBeVisible();
    await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Marked ${RETAINER_20} referred for Marisol Vega`);
    await expect(page.getByTestId('referred-flag-32')).toBeVisible();
    const marked = await livePlanItems();
    assert.deepEqual(itemAt(marked, '20').allowed_actions, ['accept', 'decline', 'unrefer']);
    assert.deepEqual(itemAt(marked, '21').allowed_actions, ['accept', 'decline', 'refer']);
    await pressSequence(page, ['Control+k', 'r', 'j']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to refer');
    await page.press(String(referPosition(marked, '20')));
    await confirmWithY(page, 'Refer', `Clear the referred mark on ${RETAINER_20} ($1,050, patient $1,050) for Marisol Vega?`);
    await expect(page.getByTestId('referred-flag-20')).toHaveCount(0);
    await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Cleared the referred mark on ${RETAINER_20} for Marisol Vega`);
    await expect(page.getByTestId('referred-flag-32')).toBeVisible();
    assert.deepEqual(itemAt(await livePlanItems(), '20').allowed_actions, ['accept', 'decline', 'refer']);
  });

  test('the Record menu omits Refer when no plan item offers refer or unrefer', async () => {
    await openMarisolAsClinician(page);
    const chartId = await chartIdOf(page);
    const response = await pageJson(page, `/api/charts/${chartId}/summary`);
    assert.equal(response.ok, true);
    const summary = response.body as ChartSummaryPayload;
    assert.ok(summary.plan);
    const live = summary.plan.items;
    assert.equal(live.some((item) => item.allowed_actions.includes('refer') || item.allowed_actions.includes('unrefer')), true);
    const kept = live.map((item) => ({
      ...item,
      allowed_actions: item.allowed_actions.filter((action) => action !== 'refer' && action !== 'unrefer'),
    }));
    assert.equal(kept.some((item) => item.allowed_actions.includes('refer') || item.allowed_actions.includes('unrefer')), false);
    const openItem = kept[0];
    assert.ok(openItem);
    assert.equal(openItem.allowed_actions.includes('accept'), true);
    assert.equal(openItem.allowed_actions.includes('decline'), true);
    assert.notEqual(openItem.code, openItem.label);
    await page.setFetchRules([
      {
        urlIncludes: `/charts/${chartId}/summary`,
        method: 'GET',
        respond: { status: 200, body: { ...summary, plan: { ...summary.plan, items: kept } } },
      },
    ]);
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('plan-item').nth(0)).toContainText(openItem.code);
    await expect(page.getByTestId('plan-item').nth(0)).toContainText(openItem.label);
    await pressSequence(page, ['Control+k', 'r']);
    await expect(page.getByTestId('menu-title')).toHaveText('Record');
    await expect(page.getByTestId('menu-row-record.refer')).toHaveCount(0);
    await expect(page.getByTestId('menu-row-record.accept')).toBeVisible();
    await expect(page.getByTestId('menu-row-record.decline')).toBeVisible();
    await page.press('j');
    await expect(page.getByTestId('menu-title')).toHaveText('Record');
    await expect(page.getByTestId('menu-row-record.refer')).toHaveCount(0);
  });

  test('referring an item that was completed after the confirm was shown shows the server sentence', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    const before = await livePlanItems();
    const pontic = itemAt(before, '21');
    await expect(page.getByTestId('referred-flag-21')).toHaveCount(0);
    await pressSequence(page, ['Control+k', 'r', 'j']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to refer');
    await page.press(String(referPosition(before, '21')));
    const sentence = `Mark ${PONTIC_21} ($980, patient $476) referred for Marisol Vega?`;
    await expect(page.getByTestId('menu-title')).toHaveText('Refer');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(sentence);
    const catalog = await pageJson(page, `/api/charts/${await chartIdOf(page)}/procedure-codes`);
    assert.equal(catalog.ok, true);
    const code = (catalog.body as ProcedureCodeCatalogPayload).codes.find((entry) => entry.code === 'DEMO-PON');
    assert.ok(code);
    const completed = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{
          command: 'complete_procedure',
          input: {
            chart_id: await chartIdOf(page),
            procedure_code_id: code.id,
            service_date: (await officeLocal(page, new Date().toISOString())).slice(0, 10),
            provider_id: DENTIST_ID,
            office_id: await firstOfficeId(page),
            target: { numbering_system: 'universal', tooth: pontic.target, surfaces: null, region_kind: null, region: null },
            plan_item_id: pontic.plan_item_id,
            material: null,
            alloy: null,
          },
        }],
      },
    });
    assert.equal(completed.ok, true, JSON.stringify(completed.body));
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(sentence);
    await page.press('y');
    await expect(page.getByTestId('chart-status')).toHaveText(COMPLETED_SENTENCE);
    await expect(page.getByTestId('referred-flag-21')).toHaveCount(0);
    assert.deepEqual(itemAt(await livePlanItems(), '21').allowed_actions, []);
  });
});

describe('chart-refusals', () => {
  const test = bindKeyboardTests(page);

  test('an unset entry date shows the server sentence and keeps the refused line', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+k', 'v', 'a']);
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '2026-01-05');
    await page.press('Enter');
    await expect(page.getByTestId('entry-date')).toHaveValue('2026-01-05');
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await page.press('Tab');
    await expect(page.getByTestId('entry-date')).toBeFocused();
    await pressSequence(page, ['Backspace', 'Shift+Tab']);
    await expect(page.getByTestId('entry-date')).toHaveValue('');
    await typeIntoFocused(page, page.getByTestId('quick-line'), 'm 28');
    await page.press('Enter');
    await expect(page.getByTestId('quick-line-error')).toHaveText('Choose a valid entry date.');
    await expect(page.getByTestId('quick-line')).toHaveValue('m 28');
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);
  });
});

describe('keyboard-clinical', () => {
  const test = bindKeyboardTests(page);

  async function enterLine(line: string, preview: string): Promise<void> {
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
  }

  test('the clinician reviews the chart at an earlier date and returns to today without touching a pointer', async () => {
    await openMarisolAsClinician(page);
    const today = await page.getByTestId('chart-history').attribute('data-today');
    await expect(page.getByTestId('chart-readonly')).toHaveCount(0);
    await page.startKeyboardOnly();
    await page.press('[');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
    const earlier = await page.getByTestId('chart-history').attribute('data-date');
    await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate(earlier)} · read-only`);
    await page.press(']');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', today ?? '');
    await expect(page.getByTestId('chart-readonly')).toHaveCount(0);
    await page.press('Space');
    await typeIntoFocused(page, page.getByTestId('quick-line'), `@${earlier}`);
    await page.press('Enter');
    await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate(earlier)} · read-only`);
  });

  test('the clinician records a caries finding without touching a pointer', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await page.press('Space');
    await enterLine('c 30 do caries', 'Caries OD #30');
    await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Caries OD #30');
    await expect(page.getByTestId('surface-30-O')).toHaveAttribute('data-kind', 'caries');
    await expect(page.getByTestId('surface-30-D')).toHaveAttribute('data-kind', 'caries');
  });

  test('the clinician records a completed procedure directly without touching a pointer', async () => {
    await openMarisolAsClinician(page);
    await page.startKeyboardOnly();
    await page.press('Space');
    await enterLine('d 14 x', 'Done extraction #14');
    await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Done extraction #14');
    await expect(page.getByTestId('tooth-14')).toContainText('MISS');
  });
});
