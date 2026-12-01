import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { AddCoverageRequest, ChartCommandResult, ChartSummaryPayload, ClaimPayload, InsurancePlanPayload, LedgerPayload, PatientClaimsPayload, PostEobRequest, ProcedureCodeCatalogPayload, RegisteredPatientPayload } from '../src/lib/api/types.ts';
import { longDate } from '../src/lib/time.ts';
import { Browser, type BrowserElement, expectLocator as expect, guard } from './browser.ts';
import { assertNoCommandPosts, bindChartTests, chartIdOf, cleanupEnteredInError, commandPostsSince, delay, DENTIST_ID, openChartAsClinician, openDayBook, openMarisolAsClinician, openMarisolChart, pageJson, postQuickLine, PROCEDURE_PROVIDER, requestJson, rewriteSecondFinding, signInClinician, typeText, waitForCommand } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook } from './keyboard.ts';
import { fixtureUndoReason } from './usability-fixture.ts';

const page = new Browser('prakari-pointer-chart-basics', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('chart-entry', () => {
  function test(name: string, run: () => Promise<void>): void {
    it(name, async () => guard(page, name, run));
  }

  async function openChart(): Promise<void> {
    await page.signInAs(DEMO_USERS.clinician);
    await page.open('/');
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    const chartId = await page.evaluate(async () => {
      const response = await fetch('/api/people?q=Wren');
      const people = await response.json();
      return people.find((person: { chart_id: string | null }) => person.chart_id)?.chart_id as string;
    });
    assert.ok(chartId);
    await page.open(`/#chart=${encodeURIComponent(chartId)}`);
    await expect(page.getByTestId('quick-line')).toBeVisible();
    await page.evalScript(`
      globalThis.chartEntryCommands = [];
      const originalFetch = window.fetch.bind(window);
      window.fetch = async (...args) => {
        const response = await originalFetch(...args);
        if (String(args[0]).includes('/commands') && response.ok) {
          const body = await response.clone().json();
          if (body.undoable) globalThis.chartEntryCommands.push(...body.command_ids);
        }
        return response;
      };
    `);
  }

  async function setEntryDate(value: string): Promise<void> {
    await page.evalScript(`(() => {
      const input = document.querySelector('[data-testid="entry-date"]');
      input.value = ${JSON.stringify(value)};
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await expect(page.getByTestId('entry-date')).toHaveValue(value);
  }

  async function undo(): Promise<void> {
    const result = await page.evalScript(`(async () => {
      if (globalThis.chartEntryCommands.length === 0) return 200;
      const commands = globalThis.chartEntryCommands.splice(0).reverse().map((id) => ({
        command: 'undo', undone_command_id: id, reason: 'Chart entry browser test cleanup',
      }));
      const chartId = new URLSearchParams(location.hash.slice(1)).get('chart') ?? '';
      const response = await fetch('/api/charts/' + encodeURIComponent(chartId) + '/commands', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ idempotency_key: crypto.randomUUID(), commands }),
      });
      return response.status;
    })()`);
    assert.equal(result.result, 200);
  }

  test('a backdated entry appears on its entry date', async () => {
    await openChart();
    const today = await page.getByTestId('chart-history').attribute('data-today');
    await expect(page.getByTestId('entry-date')).toHaveValue(today ?? '');
    await setEntryDate('2025-10-20');
    await page.getByTestId('quick-line').fill('m 28 congenital');
    await page.getByTestId('quick-line').press('Enter');
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
    try {
      await page.getByTestId('chart-history').click();
      const stop = page.locator('[data-testid="timeline-stop"][data-date="2025-10-20"]');
      await expect(stop).toBeVisible();
      await stop.click();
      await expect(page.getByTestId('chart-readonly')).toHaveText(`Viewing ${longDate('2025-10-20')} · read-only`);
      await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
      await expect(page.getByTestId('entry-date')).toHaveValue('2025-10-20');
    } finally {
      const back = page.getByTestId('chart-back-to-today');
      if ((await back.count()) > 0) await back.click();
      await undo();
    }
  });

  test('Tab completes amal to amalgam at the caret', async () => {
    await openChart();
    await page.getByTestId('quick-line').fill('e 14 mo amal');
    await page.getByTestId('quick-line').press('End');
    await page.getByTestId('quick-line').press('Tab');
    await expect(page.getByTestId('quick-line')).toHaveValue('e 14 mo amalgam');
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-testid')), 'quick-line');
  });

  test('the quick line shows the core refusal for an unset entry date, and a refused second command of one entry leaves the chart unchanged and keeps the line', async () => {
    await openChart();
    const today = await page.getByTestId('chart-history').attribute('data-today');
    await setEntryDate('0001-01-01');
    await page.getByTestId('quick-line').fill('m 28');
    await page.getByTestId('quick-line').press('Enter');
    await expect(page.getByTestId('quick-line-error')).toHaveText('Choose a valid entry date.');
    await expect(page.getByTestId('quick-line')).toHaveValue('m 28');
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);
    await setEntryDate(today ?? '');
    await rewriteSecondFinding(page);
    const cursor = await page.fetchCursor();
    for (let index = 0; index < 'm 28'.length; index += 1) await page.press('Backspace');
    await expect(page.getByTestId('quick-line')).toHaveValue('');
    await typeText(page, page.getByTestId('quick-line'), 'm 27 26');
    await page.press('Enter');
    const refused = await waitForCommand(page, cursor);
    assert.equal(refused.ok, false);
    await expect(page.getByTestId('quick-line')).toHaveValue('m 27 26');
    await expect(page.getByTestId('quick-line-error')).toBeVisible();
    await expect(page.getByTestId('glyph-27-missing')).toHaveCount(0);
    await expect(page.getByTestId('glyph-26-missing')).toHaveCount(0);
    assert.equal((await commandPostsSince(page, cursor)).length, 1);
  });
});

describe('chart-delete', () => {
  const test = bindChartTests(page);

  let leftover: { chartId: string; findingId: string } | null = null;

  test('Delete on an entry the reader cannot undo asks for a reason, Escape cancels it and posts nothing, and confirming records entered in error', async () => {
    leftover = null;
    await openMarisolChart(page);
    await typeText(page, page.getByTestId('quick-line'), 'm 28');
    await expect(page.getByTestId('quick-line-preview')).toHaveText('Missing #28');
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    await waitForCommand(page, cursor, (entry) => entry.ok);
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
    const findingId = await page.getByTestId('glyph-28-missing').attribute('data-entry');
    assert.ok(findingId);
    const chartId = await chartIdOf(page);
    leftover = { chartId, findingId };
    await signInClinician(page);
    await page.setFetchRules([{ urlIncludes: '/entries', method: 'GET', clearEntryUndo: true }]);
    await page.getByRole('button', { name: /^Marisol Vega,/ }).click();
    await page.getByTestId('open-chart').click();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    const clinicianGlyph = page.getByTestId('glyph-28-missing');
    await expect(clinicianGlyph).toHaveCount(1);
    await expect(clinicianGlyph).toHaveAttribute('data-entry', findingId);
    const postedAt = await page.fetchCursor();
    await clinicianGlyph.click();
    await page.getByTestId('chart').focus();
    await page.press('Delete');
    const prompt = page.getByTestId('command-menu');
    await expect(prompt).toBeVisible();
    await expect(prompt).toHaveAttribute('data-mode', 'input');
    await expect(page.getByTestId('menu-title')).toContainText('entered in error');
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
    await assertNoCommandPosts(page, postedAt);
    await expect(page.getByTestId('menu-filter')).toBeFocused();
    await typeText(page, page.getByTestId('menu-filter'), 'charted on the wrong patient');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await delay(400);
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
    await expect(page.getByTestId('chart')).toBeVisible();
    assert.equal(
      (await commandPostsSince(page, postedAt)).some((entry) => entry.requestBody.includes('enter_in_error')),
      false,
    );
    await clinicianGlyph.click();
    await page.getByTestId('chart').focus();
    await page.press('Delete');
    await expect(page.getByTestId('command-menu')).toHaveAttribute('data-mode', 'input');
    await typeText(page, page.getByTestId('menu-filter'), 'charted on the wrong tooth');
    await page.getByTestId('menu-input-confirm').click();
    const sent = await waitForCommand(page, postedAt, (entry) => entry.requestBody.includes('enter_in_error'));
    const body = requestJson<{ commands: Array<{ command: string; reason: string; stream: { finding?: string } }> }>(sent);
    assert.equal(body.commands[0]?.command, 'enter_in_error');
    assert.equal(body.commands[0]?.reason, 'charted on the wrong tooth');
    assert.equal(body.commands[0]?.stream.finding, findingId);
    await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);
    leftover = null;
  }, {
    after: async () => {
      if (leftover) await cleanupEnteredInError(page, leftover.chartId, leftover.findingId);
    },
  });

  test('Delete by a reader who may correct any entry undoes another user\'s entry without asking for a reason', async () => {
    leftover = null;
    await openMarisolChart(page);
    await typeText(page, page.getByTestId('quick-line'), 'm 27');
    const recordedAt = await page.fetchCursor();
    await page.press('Enter');
    await waitForCommand(page, recordedAt, (entry) => entry.ok);
    await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
    const findingId = await page.getByTestId('glyph-27-missing').attribute('data-entry');
    assert.ok(findingId);
    leftover = { chartId: await chartIdOf(page), findingId };
    await signInClinician(page);
    await page.getByRole('button', { name: /^Marisol Vega,/ }).click();
    await page.getByTestId('open-chart').click();
    await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
    const postedAt = await page.fetchCursor();
    await page.getByTestId('glyph-27-missing').click();
    await page.getByTestId('chart').focus();
    await page.press('Delete');
    const sent = await waitForCommand(page, postedAt, (entry) => entry.requestBody.includes('"undo"'));
    const body = requestJson<{ commands: Array<{ command: string }> }>(sent);
    assert.equal(body.commands[0]?.command, 'undo');
    await expect(page.getByTestId('glyph-27-missing')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    leftover = null;
  }, {
    after: async () => {
      if (leftover) await cleanupEnteredInError(page, leftover.chartId, leftover.findingId);
    },
  });

  test('pressing Backspace on a selected entry removes it the same way Delete does, and right-click Undo removes a re-entered one', async (ids) => {
    await openMarisolAsClinician(page);
    await typeText(page, page.getByTestId('quick-line'), 'e 14 mo amalgam');
    await expect(page.getByTestId('quick-line-preview')).toHaveText('Existing amalgam restoration MO #14');
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    const entry = await waitForCommand(page, cursor, (item) => item.ok);
    const commandId = (JSON.parse(entry.responseBody) as { command_id: string }).command_id;
    ids.push(commandId);
    const glyph = page.getByTestId('surface-14-M');
    await expect(glyph).toHaveCount(1);
    await expect(glyph).toHaveAttribute('data-kind', 'restoration');
    await expect(glyph).toHaveAttribute('data-shade', 'dark');
    const entryId = await glyph.attribute('data-entry');
    assert.ok(entryId);
    await glyph.click();
    await expect(page.getByTestId('chart')).toHaveAttribute('data-entry', entryId);
    const postedAt = await page.fetchCursor();
    await page.getByTestId('quick-line').focus();
    await typeText(page, page.getByTestId('quick-line'), 'ab');
    await page.press('Backspace');
    await expect(page.getByTestId('quick-line')).toHaveValue('a');
    await page.press('Backspace');
    await expect(page.getByTestId('quick-line')).toHaveValue('');
    await delay(400);
    await assertNoCommandPosts(page, postedAt);
    await expect(glyph).toHaveCount(1);
    await page.getByTestId('tooth-28').click({ button: 'right' });
    await expect(page.getByTestId('chart-context-menu')).toBeFocused();
    await page.press('Delete');
    await page.press('Backspace');
    await delay(400);
    await assertNoCommandPosts(page, postedAt);
    await expect(glyph).toHaveCount(1);
    await expect(page.getByTestId('chart-context-menu')).toBeFocused();
    await page.press('Escape');
    await expect(page.getByTestId('chart-context-menu')).toHaveCount(0);
    await expect(page.getByTestId('chart')).toBeFocused();
    await glyph.click();
    await page.getByTestId('chart').focus();
    await page.press('Backspace');
    await expect(glyph).toHaveCount(0);
    await expect(page.getByTestId('surface-14-O')).toHaveCount(1);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    ids.pop();
    await typeText(page, page.getByTestId('quick-line'), 'e 14 mo amalgam');
    const reentryCursor = await page.fetchCursor();
    await page.press('Enter');
    const reentry = await waitForCommand(page, reentryCursor, (item) => item.ok);
    const reentryId = (JSON.parse(reentry.responseBody) as { command_id: string }).command_id;
    ids.push(reentryId);
    await expect(glyph).toHaveCount(1);
    await glyph.click({ button: 'right' });
    const undo = page.getByTestId('chart-context-menu').locator('[data-testid="context-row"][data-row="undo"]');
    await expect(undo).toBeVisible();
    const undoCursor = await page.fetchCursor();
    await undo.click();
    const undone = await waitForCommand(page, undoCursor, (item) => item.requestBody.includes('"undo"'));
    const sent = requestJson<{ commands: Array<{ command: string; undone_command_id: string; reason: string }> }>(undone);
    assert.equal(sent.commands[0].command, 'undo');
    assert.equal(sent.commands[0].undone_command_id, reentryId);
    assert.equal(sent.commands[0].reason, fixtureUndoReason(9));
    await expect(glyph).toHaveCount(0);
    ids.pop();
  }, true);
});

describe('chart-history', () => {
  const test = bindChartTests(page);

  async function recordCariesThenAmalgamOn28(ids: string[]): Promise<void> {
    await postQuickLine(page, 'c 28 o caries', 'Caries O #28', ids);
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
    await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
    await expect(page.getByTestId('surface-28-M')).toHaveCount(1);
    await expect(page.getByTestId('surface-28-M')).toHaveAttribute('data-kind', 'restoration');
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  }

  test('a tooth with two entries opens its history, escape returns to the chart, deleting the second removes only that entry, and a completed procedure shows its provider', async (ids) => {
    await openMarisolAsClinician(page);
    await recordCariesThenAmalgamOn28(ids);
    await page.getByTestId('tooth-number-28').click();
    const panel = page.getByTestId('tooth-card');
    await expect(panel).toBeFocused();
    await page.press('ArrowDown');
    await expect(page.getByTestId('tooth-card-row').nth(1)).toHaveAttribute('data-active', 'true');
    await page.press('Escape');
    await expect(panel).toHaveCount(0);
    await expect(page.getByTestId('chart')).toBeFocused();
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '28');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-entry', '');
    await expect(page.getByTestId('surface-28-M')).toHaveCount(1);
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
    await page.getByTestId('tooth-number-28').click();
    await expect(panel).toBeVisible();
    await expect(panel).toBeFocused();
    await expect(panel).toHaveAttribute('data-tooth', '28');
    const chart = page.getByTestId('chart');
    await expect(chart).toHaveAttribute('data-selection', '28');
    await expect(chart).toHaveAttribute('data-entry', '');
    const rows = page.getByTestId('tooth-card-row');
    await expect(rows).toHaveCount(2);
    const first = rows.nth(0);
    const second = rows.nth(1);
    await expect(first).toHaveAttribute('data-kind', 'caries');
    await expect(first).toHaveAttribute('data-surfaces', 'O');
    await expect(first).toHaveAttribute('data-status', 'recorded');
    await expect(first).toHaveAttribute('data-active', 'true');
    await expect(second).toHaveAttribute('data-kind', 'existing_restoration');
    await expect(second).toHaveAttribute('data-surfaces', 'MO');
    await expect(second).toHaveAttribute('data-status', 'recorded');
    const date = await first.attribute('data-date');
    assert.match(date ?? '', /^\d{4}-\d{2}-\d{2}$/);
    await expect(second).toHaveAttribute('data-date', date ?? '');
    await expect(first).toHaveAttribute('data-provider', '');
    await expect(first.locator('.provider')).toHaveCount(0);
    await expect(second).toHaveAttribute('data-provider', '');
    await expect(second.locator('.provider')).toHaveCount(0);
    await expect(first).toContainText('caries');
    await expect(second).toContainText('existing_restoration');
    const secondId = await second.attribute('data-id');
    assert.ok(secondId);
    await page.press('ArrowUp');
    await expect(second).toHaveAttribute('data-active', 'true');
    await expect(chart).toHaveAttribute('data-selection', '28');
    await page.press('ArrowDown');
    await expect(first).toHaveAttribute('data-active', 'true');
    await page.press('ArrowRight');
    await expect(second).toHaveAttribute('data-active', 'true');
    await page.press('Delete');
    await expect(panel).toBeVisible();
    await expect(page.getByTestId('surface-28-M')).toHaveCount(1);
    await page.press('Enter');
    await expect(panel).toHaveCount(0);
    await expect(chart).toBeFocused();
    await expect(chart).toHaveAttribute('data-entry', secondId);
    await expect(chart).toHaveAttribute('data-selection', '28');
    await page.press('Delete');
    await expect(page.getByTestId('surface-28-M')).toHaveCount(0);
    await expect(page.getByTestId('surface-28-O')).toHaveCount(1);
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    ids.pop();
    await postQuickLine(page, 'd 28 x', 'Done extraction #28', ids);
    await expect(page.getByTestId('tooth-28')).toContainText('MISS');
    await page.getByTestId('tooth-number-28').click();
    await expect(panel).toBeVisible();
    const finding = page.locator('[data-testid="tooth-card-row"][data-kind="caries"]');
    const procedure = page.locator('[data-testid="tooth-card-row"][data-kind="extraction"]');
    await expect(finding).toHaveCount(1);
    await expect(procedure).toHaveCount(1);
    await expect(finding).toHaveAttribute('data-provider', '');
    await expect(finding.locator('.provider')).toHaveCount(0);
    await expect(procedure).toHaveAttribute('data-provider', PROCEDURE_PROVIDER);
    await expect(procedure.locator('.provider')).toHaveText(PROCEDURE_PROVIDER);
  }, true);
});

describe('plan-basis', () => {
  function estimateNote(today: string): string {
    return `Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, ${today.slice(0, 4)}. The payer's EOB decides.`;
  }

  const CROWN = 'DEMO-CRN';

  const EOB_PAID_CENTS = 61_700;

  const EOB_PATIENT_CENTS = 33_300;

  it('the plan line shows est. with the server note as its title', async () => {
    await openDayBook(page, DEMO_USERS.clinician);
    const ESTIMATE_NOTE = estimateNote((await liveBook(page)).date);
    await openMarisolAsClinician(page);
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
    assert.equal(response.ok, true);
    const summary = response.body as ChartSummaryPayload;
    const retainer = summary.plan?.items.find((row) => row.target === '20' && row.code === 'DEMO-RET');
    assert.ok(retainer);
    assert.equal(retainer.estimate_basis?.kind, 'estimate');
    assert.equal(retainer.estimate_basis?.note, ESTIMATE_NOTE);
    const line = page.getByTestId('plan-item').nth(0);
    await expect(line).toContainText('#20 · DEMO-RET Bridge retainer · $1,050 · patient $210');
    const mark = await line.evaluate((element: BrowserElement) => {
      const node = element.querySelector('[data-testid="basis-mark"]');
      return {
        text: (node?.textContent ?? '').replace(/\s+/g, ' ').trim(),
        title: node?.getAttribute('title') ?? null,
        label: node?.getAttribute('aria-label') ?? null,
      };
    });
    assert.deepEqual(mark, {
      text: 'est.',
      title: `Estimate: ${ESTIMATE_NOTE}`,
      label: `Estimate: ${ESTIMATE_NOTE}`,
    });
  });

  type Json<T> = { status: number; body: T };

  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  function letters(length: number): string {
    const alphabet = 'abcdefghijklmnopqrstuvwxyz';
    let text = '';
    for (let index = 0; index < length; index += 1) text += alphabet[Math.floor(Math.random() * alphabet.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  it('a completed plan item whose claim has an EOB shows EOB with the carrier note as its title', async () => {
    await openDayBook(page, DEMO_USERS.frontDesk);
    const book = await liveBook(page);
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const billing = await sessionFor(DEMO_USERS.billing);
    const firstName = letters(9);
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: book.office_id,
        person: { first_name: firstName, last_name: letters(8), birth_date: '1984-03-09', mobile_phone: '5550101234' },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201);
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === 'Cigna' && entry.name === 'PPO');
    assert.ok(plan);
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: 'MB-5521907',
      group_number: 'GRP-4471',
      ordinal: 'primary',
      effective_from: '2020-01-01',
    };
    const added = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: coverage,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const chartPath = `/api/charts/${registered.body.chart_id}`;
    const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `${chartPath}/procedure-codes`);
    const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(crown);
    const tooth = { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null };
    const planned = await asUser<ChartCommandResult>(clinician, `${chartPath}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'plan_items', items: [{ procedure_code_id: crown.id, phase: 1, target: tooth, material: null, alloy: null }] }],
      },
    });
    assert.equal(planned.status, 200, JSON.stringify(planned.body));
    const before = await asUser<ChartSummaryPayload>(clinician, `${chartPath}/summary`);
    const item = before.body.plan?.items[0];
    assert.ok(item);
    assert.equal(item.estimate_basis?.kind, 'estimate');
    const completed = await asUser<ChartCommandResult>(clinician, `${chartPath}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'complete_procedure',
            input: {
              chart_id: registered.body.chart_id,
              procedure_code_id: crown.id,
              service_date: book.date,
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: tooth,
              plan_item_id: item.plan_item_id,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    });
    assert.equal(completed.status, 200, JSON.stringify(completed.body));
    const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${registered.body.patient_id}/ledger`);
    const charged = await asUser<unknown>(billing, `/api/patients/${registered.body.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: ledger.body.uncharged.map((procedure) => procedure.procedure_id) },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    const claimsPath = `/api/patients/${registered.body.patient_id}/claims`;
    const view = await asUser<PatientClaimsPayload>(billing, claimsPath);
    const created = await asUser<{ claim_id: string }>(billing, claimsPath, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: view.body.coverages[0].coverage_id,
        procedure_ids: view.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const claim = (await asUser<PatientClaimsPayload>(billing, claimsPath)).body.claims.find((row: ClaimPayload) => row.claim_id === created.body.claim_id);
    assert.ok(claim);
    const line = claim.lines[0];
    const eob: PostEobRequest = {
      idempotency_key: crypto.randomUUID(),
      office_id: book.office_id,
      method: 'check',
      lines: [
        {
          procedure_id: line.procedure_id,
          allowed_cents: line.allowed_cents,
          write_off_cents: line.fee_cents - EOB_PAID_CENTS - EOB_PATIENT_CENTS,
          paid_cents: EOB_PAID_CENTS,
          patient_cents: EOB_PATIENT_CENTS,
        },
      ],
    };
    const posted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/eob`, { method: 'POST', body: eob });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    const after = await asUser<ChartSummaryPayload>(clinician, `${chartPath}/summary`);
    const shown = after.body.plan?.items[0];
    assert.equal(shown?.estimate?.patient_cents, EOB_PATIENT_CENTS);
    assert.notEqual(shown?.estimate?.patient_cents, before.body.plan?.items[0]?.estimate?.patient_cents);
    const note = 'From the Cigna EOB.';
    assert.deepEqual(shown?.estimate_basis, { kind: 'from_eob', note });
    await openChartAsClinician(page, firstName);
    const row = page.getByTestId('plan-item').nth(0);
    await expect(row).toContainText(`patient $${EOB_PATIENT_CENTS / 100}`);
    const mark = await row.evaluate((element: BrowserElement) => {
      const node = element.querySelector('[data-testid="basis-mark"]');
      return {
        text: (node?.textContent ?? '').replace(/\s+/g, ' ').trim(),
        title: node?.getAttribute('title') ?? null,
        label: node?.getAttribute('aria-label') ?? null,
      };
    });
    assert.deepEqual(mark, { text: 'EOB', title: `From EOB: ${note}`, label: `From EOB: ${note}` });
  });
});
