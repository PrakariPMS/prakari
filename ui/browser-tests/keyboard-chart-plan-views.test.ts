import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { ChartEntryPayload, ChartHeaderPayload, ChartStatePayload, ChartSummaryPayload, LedgerPayload, MedicalHistoryPayload, PatientClaimsPayload, ProcedureCodeCatalogPayload, SessionPayload, SummaryPlanItemPayload } from '../src/lib/api/types.ts';
import { identityParts, nameTitle, visitChipText, visitText } from '../src/lib/chart/banner.ts';
import { longDate, shortDate } from '../src/lib/time.ts';
import { undoWrites } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { assertBannerFitted, assertHeaderRule, chartIdNamed, chartIdOf, commandIdsOf, commandPostsSince, DENTIST_ID, headerRows, officeLocal, openChartAsClinician, openDayBook, pageJson, PROCEDURE_PROVIDER, requestJson, resizeChartViewport, signInClinician, waitForCommand } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { OFFICE_TIMEZONE } from './environment.ts';
import { bindKeyboardTests, pressSequence, runKeyboardTest, typeIntoFocused } from './keyboard.ts';
import { dollars } from './ledger.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-chart-plan-views', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('chart-banner-fit', () => {
  const test = bindKeyboardTests(page);

  const MARISOL = 'Marisol Vega';

  const OWEN = 'Owen Mbeki';

  const GUARANTOR = 'Guarantor Daniel Chen (other)';

  const ALLERGY = 'Penicillin · Rash';

  const PREMED = 'Premed · Amoxicillin 2 g, 1 hour before';

  const PREMED_SHORT = 'Premed';

  const ANTICOAGULANT = 'Anticoagulant · Warfarin';

  const WIDE_ALLERGIES = [
    'Penicillin V potassium',
    'Cephalosporin antibiotic',
    'Sulfonamide antibiotic',
    'Neuromuscular blocking agent',
    'Radiocontrast dye preparation',
  ] as const;

  function timeOnly(line: string): string {
    const mark = line.lastIndexOf(' · ');
    return mark < 0 ? line : line.slice(0, mark);
  }

  async function officeToday(): Promise<string> {
    return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  }

  async function liveSummary(chartId: string): Promise<ChartSummaryPayload> {
    const response = await pageJson(page, `/api/charts/${chartId}/summary`);
    assert.equal(response.ok, true);
    return response.body as ChartSummaryPayload;
  }

  async function historyOf(chartId: string): Promise<MedicalHistoryPayload> {
    const response = await pageJson(page, `/api/charts/${chartId}/history`);
    assert.equal(response.ok, true);
    return response.body as MedicalHistoryPayload;
  }

  async function postCommand(chartId: string, command: Record<string, unknown>): Promise<void> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
  }

  async function shownText(testId: string): Promise<string> {
    return page.getByTestId(testId).evaluate((element) => element.innerText.replace(/\s+/g, ' ').trim());
  }

  async function keyCaps(): Promise<string[]> {
    return page.getByTestId('chart-banner').evaluate((element) =>
      [...element.querySelectorAll('kbd')].map((node) => (node.textContent ?? '').replace(/\s+/g, ' ').trim()),
    );
  }

  async function measuredShortMinimum(): Promise<number> {
    return page.getByTestId('chart-banner').evaluate((element) => {
      const pill = element.querySelector('.chip-pill[data-kind="alert"]');
      if (!(pill instanceof HTMLElement)) return 0;
      const probe = pill.cloneNode(true);
      if (!(probe instanceof HTMLElement)) return 0;
      probe.style.width = 'auto';
      probe.style.minWidth = 'max-content';
      probe.style.maxWidth = 'none';
      probe.style.position = 'absolute';
      probe.style.left = '0';
      probe.style.top = '0';
      probe.style.visibility = 'hidden';
      probe.style.flex = 'none';
      document.body.appendChild(probe);
      const face = probe.querySelector('.pill-label');
      const widths = ['Immunosuppressed', 'Prosthetic joint'].map((text) => {
        if (face) face.textContent = text;
        return probe.offsetWidth;
      });
      probe.remove();
      return Math.max(...widths);
    });
  }

  test('marisol keeps penicillin, premed and anticoagulant readable on one row at 1280 and full on one row at 1600', async () => {
    await signInClinician(page);
    const chartId = await chartIdNamed(page, MARISOL);
    const summary = await liveSummary(chartId);
    const history = await historyOf(chartId);
    const today = await officeToday();
    const visit = summary.visit;
    assert.ok(visit);
    const visitLine = visitChipText(visit, null, OFFICE_TIMEZONE, today);
    const visitTip = visitText(visit, null, OFFICE_TIMEZONE, today);
    const premedBy = history.risk_flags.find((entry) => entry.name === 'premedication' && entry.status === 'active')?.recorded_by ?? '';
    const anticoagulantBy = history.risk_flags.find((entry) => entry.name === 'anticoagulant' && entry.status === 'active')?.recorded_by ?? '';
    assert.notEqual(premedBy, '');
    assert.notEqual(anticoagulantBy, '');
    assert.notEqual(PREMED, ANTICOAGULANT);
    const identity = summary.identity;
    assert.ok(identity);
    const responsible = { name: 'Daniel Chen', relationship: 'other' as const, is_guardian: false };
    await page.setFetchRules([
      {
        urlIncludes: `/charts/${chartId}/summary`,
        method: 'GET',
        respond: {
          status: 200,
          body: { ...summary, missing_forms_count: 0, identity: { ...identity, responsible_party: responsible } },
        },
      },
    ]);
    await resizeChartViewport(page, 1600, 900);
    await openChartAsClinician(page, MARISOL);
    await page.startKeyboardOnly();
    const identityText = await page.getByTestId('banner-identity').evaluate((element) => element.textContent ?? '');
    const chartNumberText = identityText.match(/C-\d+/)?.[0] ?? '';
    assert.match(chartNumberText, /^C-\d+$/);
    const baseParts = identityParts({
      birthDate: identity.birth_date,
      today,
      preferredName: identity.preferred_name,
      chartNumber: chartNumberText,
      responsible: null,
    }).join(' · ');
    const fullIdentity = identityParts({
      birthDate: identity.birth_date,
      today,
      preferredName: identity.preferred_name,
      chartNumber: chartNumberText,
      responsible,
    }).join(' · ');
    assert.equal(fullIdentity.endsWith(GUARANTOR), true);
    assert.equal(baseParts.includes(GUARANTOR), false);
    const baseTitle = nameTitle({ ...identity, responsible_party: responsible });
    assert.ok(baseTitle);
    assert.equal(baseTitle.includes('Daniel Chen'), false);
    const narrowTitle = `${baseTitle} · ${GUARANTOR}`;
    await expect(page.getByTestId('banner-allergy')).toHaveText(ALLERGY);
    await expect(page.getByTestId('banner-premed')).toHaveText(PREMED_SHORT);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveText('Anticoagulant');
    await expect(page.getByTestId('banner-allergy')).toHaveAttribute('aria-label', ALLERGY);
    await expect(page.getByTestId('banner-premed')).toHaveAttribute('aria-label', PREMED);
    await expect(page.getByTestId('banner-premed')).toHaveAttribute('title', `${PREMED} · Recorded by ${premedBy}`);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveAttribute('aria-label', ANTICOAGULANT);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveAttribute('title', `${ANTICOAGULANT} · Recorded by ${anticoagulantBy}`);
    await expect(page.getByTestId('chart-history')).toHaveText('Viewing: Today');
    await expect(page.getByTestId('banner-visit')).toHaveText(visitLine);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', visitTip);
    await expect(page.getByTestId('chart-menu')).toHaveText('Menu^Space');
    await expect(page.getByTestId('chart-menu')).toHaveAttribute('title', 'Menu (Ctrl+Space)');
    assert.equal((await shownText('chart-menu')).includes('Menu'), true);
    await expect(page.getByTestId('chart-tab')).toHaveText('Chart');
    await expect(page.getByTestId('perio-tab')).toHaveText('Perio P');
    await expect(page.locator('[data-testid="perio-tab"] kbd')).toHaveText('P');
    await expect(page.getByTestId('banner-identity')).toHaveText(fullIdentity);
    await expect(page.getByTestId('banner-identity')).toHaveAttribute('aria-label', fullIdentity);
    assert.equal(await shownText('banner-identity'), fullIdentity);
    await expect(page.locator('.who')).toHaveAttribute('title', baseTitle);
    assert.deepEqual(await keyCaps(), ['Esc', 'P', '^Space']);
    await assertBannerFitted(page);
    const wide = await headerRows(page);
    assertHeaderRule(wide);
    assert.deepEqual(wide.overflowChips, []);
    assert.deepEqual(wide.rowOneChips, ['banner-allergy', 'banner-premed', 'banner-flag-anticoagulant']);
    await resizeChartViewport(page, 1280, 800);
    await expect(page.getByTestId('banner-allergy')).toHaveText(ALLERGY);
    await expect(page.getByTestId('banner-premed')).toHaveText(PREMED_SHORT);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveText(ANTICOAGULANT);
    await expect(page.getByTestId('banner-allergy')).toHaveAttribute('aria-label', ALLERGY);
    await expect(page.getByTestId('banner-premed')).toHaveAttribute('aria-label', PREMED);
    await expect(page.getByTestId('banner-premed')).toHaveAttribute('title', `${PREMED} · Recorded by ${premedBy}`);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveAttribute('aria-label', ANTICOAGULANT);
    await expect(page.getByTestId('banner-flag-anticoagulant')).toHaveAttribute('title', `${ANTICOAGULANT} · Recorded by ${anticoagulantBy}`);
    await expect(page.getByTestId('chart-history')).toHaveText('Today');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('aria-label', 'Viewing: Today');
    await expect(page.getByTestId('chart-history').locator('svg')).toBeVisible();
    await expect(page.getByTestId('banner-visit')).toHaveText(timeOnly(visitLine));
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', visitLine);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', visitTip);
    assert.notEqual(timeOnly(visitLine), visitLine);
    await expect(page.getByTestId('chart-menu')).toHaveText('Menu^Space');
    await expect(page.getByTestId('chart-menu')).toHaveAttribute('aria-label', 'Menu');
    await expect(page.getByTestId('chart-menu')).toHaveAttribute('title', 'Menu (Ctrl+Space)');
    assert.equal(await shownText('chart-menu'), '^Space');
    await expect(page.locator('[data-testid="chart-menu"] kbd')).toHaveText('^Space');
    await expect(page.getByTestId('chart-tab')).toHaveText('Chart');
    await expect(page.getByTestId('perio-tab')).toHaveText('Perio P');
    await expect(page.getByTestId('banner-identity')).toHaveText(fullIdentity);
    await expect(page.getByTestId('banner-identity')).toHaveAttribute('aria-label', fullIdentity);
    assert.equal(await shownText('banner-identity'), baseParts);
    await expect(page.locator('.who')).toHaveAttribute('title', narrowTitle);
    assert.deepEqual(await keyCaps(), ['Esc', 'P', '^Space']);
    await assertBannerFitted(page);
    const narrow = await headerRows(page);
    assertHeaderRule(narrow);
    assert.deepEqual(narrow.overflowChips, []);
    assert.deepEqual(narrow.rowOneChips, ['banner-allergy', 'banner-premed', 'banner-flag-anticoagulant']);
    const minimum = Number(await page.getByTestId('chart-banner').attribute('data-alert-minimum'));
    const measured = await measuredShortMinimum();
    assert.equal(minimum, measured);
    assert.equal(measured > 100, true);
    const widths = await page.getByTestId('chart-banner').evaluate((element) =>
      [...element.querySelectorAll('.chip-pill')].map((pill) => {
        const label = pill.querySelector('.pill-label');
        const node = label instanceof HTMLElement ? label : pill;
        return {
          text: (pill.textContent ?? '').replace(/\s+/g, ' ').trim(),
          width: pill.getBoundingClientRect().width,
          natural: node.scrollWidth,
          display: node.clientWidth,
        };
      }),
    );
    assert.deepEqual(
      widths.map((pill) => pill.text),
      [ALLERGY, PREMED_SHORT, ANTICOAGULANT],
    );
    for (const pill of widths) {
      const floor = Math.min(pill.natural, minimum);
      assert.equal(pill.width + 1 >= floor, true, `${pill.text} is ${pill.width}px, natural ${pill.natural}px, floor ${floor}px`);
      assert.equal(pill.display + 1 >= floor, true, `${pill.text} label is ${pill.display}px of ${pill.natural}px`);
    }
    await page.press('[');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
    const past = await page.getByTestId('chart-history').attribute('data-date');
    assert.ok(past);
    assert.notEqual(past, today);
    await expect(page.getByTestId('chart-history')).toHaveText(shortDate(past));
    await expect(page.getByTestId('chart-history')).toHaveAttribute('aria-label', `Viewing: ${longDate(past)}`);
    await page.press(']');
    await expect(page.getByTestId('chart-history')).toHaveText('Today');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('aria-label', 'Viewing: Today');
  });

  test('a warning that cannot sit beside alerts at their minimum keeps its full text on row two', async () => {
    await signInClinician(page);
    const chartId = await chartIdNamed(page, OWEN);
    const before = await historyOf(chartId);
    const open = before.allergies.filter((entry) => entry.allowed_actions.includes('inactivate') || entry.allowed_actions.includes('entered_in_error'));
    try {
      for (const name of WIDE_ALLERGIES) {
        await postCommand(chartId, { command: 'record_history', kind: 'allergy', name, detail: 'Hives' });
      }
      await resizeChartViewport(page, 1280, 800);
      await openChartAsClinician(page, OWEN);
      await page.startKeyboardOnly();
      await expect(page.getByTestId('banner-review')).toHaveText('History not reviewed');
      for (const name of WIDE_ALLERGIES) {
        const chip = page.locator(`[data-testid="banner-allergy"][aria-label="${name} · Hives"]`);
        await expect(chip).toHaveCount(1);
        await expect(chip).toHaveAttribute('aria-label', `${name} · Hives`);
      }
      await assertBannerFitted(page);
      const rows = await headerRows(page);
      assert.equal(rows.rowOneChips.includes('banner-review'), false);
      const reviewAt = rows.overflowChips.indexOf('banner-review');
      assert.equal(reviewAt >= 0, true);
      assert.equal(rows.overflowKinds.slice(0, reviewAt).every((kind) => kind.startsWith('alert')), true);
      assert.equal(rows.overflowKinds.slice(reviewAt).every((kind) => kind === 'warning'), true);
      const review = await page.getByTestId('banner-review').evaluate((element) => ({
        text: (element.textContent ?? '').replace(/\s+/g, ' ').trim(),
        display: element.clientWidth,
        natural: element.scrollWidth,
      }));
      assert.equal(review.text, 'History not reviewed');
      assert.equal(review.display + 1 >= review.natural, true, `review shows ${review.display}px of ${review.natural}px`);
      const minimum = Number(await page.getByTestId('chart-banner').attribute('data-alert-minimum'));
      const rowOneWidths = await page.getByTestId('banner-chips').evaluate((element) =>
        [...element.querySelectorAll('.chip-pill[data-kind="alert"]')].map((pill) => pill.getBoundingClientRect().width),
      );
      assert.equal(rowOneWidths.length > 0, true);
      for (const width of rowOneWidths) assert.equal(width + 1 >= minimum, true, `row one alert is ${width}px`);
    } finally {
      await page.setFetchRules([]);
      const history = await historyOf(chartId);
      for (const entry of history.allergies) {
        if (open.some((kept) => kept.id === entry.id)) continue;
        if (entry.allowed_actions.includes('inactivate')) {
          await postCommand(chartId, { command: 'history_inactivated', kind: 'allergy', id: entry.id, reason: 'Test cleanup' });
        }
      }
    }
  });
});

describe('chart-claim-detail', () => {
  const test = bindKeyboardTests(page);

  const MISSING_1 = '2020-01-15';

  const MISSING_16 = '2021-06-01';

  const CROWN_19 = '2022-03-10';

  const IMPLANT_30 = '2023-08-20';

  const PAST_STOP = CROWN_19;

  const ALL_TEETH = Array.from({ length: 32 }, (_, index) => String(index + 1)).join(' ');

  async function setEntryDate(date: string): Promise<void> {
    await pressSequence(page, ['Control+k', 'v', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Entry date');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), date);
    await page.press('Enter');
    await expect(page.getByTestId('entry-date')).toHaveValue(date);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  }

  async function submitChartLine(line: string, preview: string): Promise<void> {
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
    await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: ${preview}`);
  }

  async function chartLine(line: string, preview: string, glyph: string, legend: string): Promise<void> {
    await submitChartLine(line, preview);
    await expect(page.getByTestId(glyph)).toHaveAttribute('data-legend', legend);
  }

  async function focusChart(): Promise<void> {
    if ((await page.getByTestId('chart-toast').count()) > 0) {
      await page.press('Escape');
      await expect(page.getByTestId('chart-toast')).toHaveCount(0);
    }
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await page.press('Escape');
    await expect(page.getByTestId('chart')).toBeFocused();
  }

  async function selectWholeMouth(): Promise<void> {
    await page.press('ArrowRight');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '1');
    for (let step = 0; step < 15; step += 1) await page.press('Shift+ArrowRight');
    await page.press('Shift+ArrowDown');
    for (let step = 0; step < 15; step += 1) await page.press('Shift+ArrowLeft');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', ALL_TEETH);
    await expect(page.getByTestId('tooth-panel-title')).toHaveText('Selected 1\u201332');
  }

  test('existing conditions stay distinct from treatment completed in this practice, each tied to a tooth and a date, and a past date shows only what existed then', async () => {
    await openChartAsClinician(page, 'Yuki Fernsby');
    await expect(page.getByTestId('chart-patient')).toHaveText('Yuki Fernsby');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
    const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
    assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
    assert.equal(today > IMPLANT_30, true);
    await page.startKeyboardOnly();
    for (const glyph of ['glyph-1-missing', 'glyph-16-missing', 'glyph-19-crown', 'glyph-30-implant', 'glyph-14-root_canal']) {
      await expect(page.getByTestId(glyph)).toHaveCount(0);
    }

    await setEntryDate(MISSING_1);
    await chartLine('m 1', 'Missing #1', 'glyph-1-missing', 'condition');
    await setEntryDate(MISSING_16);
    await chartLine('m 16', 'Missing #16', 'glyph-16-missing', 'condition');
    await setEntryDate(CROWN_19);
    await chartLine('e 19 crown gold', 'Existing gold crown #19', 'glyph-19-crown', 'existing');
    await setEntryDate(IMPLANT_30);
    await chartLine('e 30 implant', 'Existing implant #30', 'glyph-30-implant', 'existing');
    await setEntryDate(today);
    await chartLine('d 14 rc', 'Done root canal #14', 'glyph-14-root_canal', 'completed');

    await focusChart();
    await selectWholeMouth();
    await expect(page.getByTestId('glyph-1-missing')).toHaveAttribute('data-legend', 'condition');
    await expect(page.getByTestId('glyph-16-missing')).toHaveAttribute('data-legend', 'condition');
    await expect(page.getByTestId('glyph-19-crown')).toHaveAttribute('data-legend', 'existing');
    await expect(page.getByTestId('glyph-30-implant')).toHaveAttribute('data-legend', 'existing');
    await expect(page.getByTestId('glyph-14-root_canal')).toHaveAttribute('data-legend', 'completed');
    const rows = page.getByTestId('tooth-panel-row');
    await expect(rows).toHaveCount(5);
    const history = [
      ['existing', `${IMPLANT_30} · #30 · Implant`],
      ['existing', `${CROWN_19} · #19 · Crown · Gold`],
      ['completed', `${today} · #14 · DEMO-RCT Root canal · ${PROCEDURE_PROVIDER}`],
      ['condition', `${MISSING_16} · #16 · Missing`],
      ['condition', `${MISSING_1} · #1 · Missing`],
    ];
    for (const [index, [state, text]] of history.entries()) {
      await expect(rows.nth(index)).toHaveAttribute('data-state', state);
      await expect(rows.nth(index)).toHaveText(text);
    }

    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await typeIntoFocused(page, page.getByTestId('quick-line'), '@2023-01-01');
    await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${PAST_STOP}`);
    await page.press('Enter');
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', PAST_STOP);
    await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
    await expect(page.getByTestId('glyph-30-implant')).toHaveCount(0);
    await expect(page.getByTestId('glyph-14-root_canal')).toHaveCount(0);
    await expect(page.getByTestId('glyph-1-missing')).toHaveAttribute('data-legend', 'condition');
    await expect(page.getByTestId('glyph-16-missing')).toHaveAttribute('data-legend', 'condition');
    await expect(page.getByTestId('glyph-19-crown')).toHaveAttribute('data-legend', 'existing');
    const readOnly = `Viewing ${longDate(PAST_STOP)} · read-only`;
    await expect(page.getByTestId('chart-readonly')).toHaveText(readOnly);
    await expect(page.getByTestId('chart-status')).toHaveCount(0);
    await pressSequence(page, ['Control+k', 'r', 'm']);
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('glyph-30-implant')).toHaveCount(0);
    await expect(page.getByTestId('glyph-1-missing')).toHaveAttribute('data-legend', 'condition');
  });

  const COMPOSITE = 'D2392';

  const COMPOSITE_LABEL = 'resin-based composite, two surfaces, posterior';

  const COMPOSITE_TOOTH = '3';

  const COMPOSITE_SURFACES = 'MO';

  const OFFICE_FEE_CENTS = 18_740;

  const PLAN_FEE_CENTS = 17_150;

  const ALLOWED_FEE_CENTS = 16_330;

  const COMPOSITE_PLAN = 'PPO composite';

  const COMPOSITE_CARRIER = 'Delta';

  const COMPOSITE_PATIENT = 'Felix Okonkwo-Bell';

  const DISCARD_CONFIRM = 'Discard this draft claim? Its procedures go back to Not yet claimed.';

  async function fieldsOf(rowTestId: string, fields: string[]): Promise<string[][]> {
    const columns = await Promise.all(
      fields.map((field) => page.locator(`[data-testid="${rowTestId}"] [data-field="${field}"]`).allTextContents()),
    );
    return columns[0].map((_, index) => columns.map((column) => column[index]));
  }

  function postedComposite(log: FetchEntry[]): { provider_id: string; tooth: string | null; surfaces: string | null } {
    const posts = log.filter((entry) => entry.method === 'POST' && entry.url.includes('/commands') && entry.done && entry.ok);
    assert.equal(posts.length, 1);
    const body = JSON.parse(posts[0].requestBody) as {
      commands: Array<{
        command: string;
        input: { provider_id: string; target: { tooth: string | null; surfaces: string | null } };
      }>;
    };
    assert.equal(body.commands.length, 1);
    assert.equal(body.commands[0].command, 'record_completed_procedure');
    return {
      provider_id: body.commands[0].input.provider_id,
      tooth: body.commands[0].input.target.tooth,
      surfaces: body.commands[0].input.target.surfaces,
    };
  }

  test('a two-surface posterior composite on tooth 3 records D2392 for the treating dentist at the plan schedule fee and reaches the ledger and the claim without re-entry', async () => {
    await openChartAsClinician(page, COMPOSITE_PATIENT);
    await expect(page.getByTestId('chart-patient')).toHaveText(COMPOSITE_PATIENT);
    const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
    assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
    await page.startKeyboardOnly();
    const cursor = await page.fetchCursor();

    await submitChartLine('d 3 mo r', 'Done resin MO #3');
    for (const letter of ['M', 'O']) {
      const mark = page.getByTestId(`surface-${COMPOSITE_TOOTH}-${letter}`);
      await expect(mark).toHaveAttribute('data-kind', 'restoration');
      await expect(mark).toHaveAttribute('data-legend', 'completed');
    }
    const session = (await pageJson(page, '/api/session')).body as SessionPayload;
    assert.equal(session.provider_id, DENTIST_ID);
    const sent = postedComposite((await page.fetchLog()).slice(cursor));
    assert.equal(sent.provider_id, session.provider_id);
    assert.equal(sent.tooth, COMPOSITE_TOOTH);
    assert.equal(sent.surfaces, COMPOSITE_SURFACES);

    const chartId = await chartIdOf(page);
    const header = (await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/header`)).body as ChartHeaderPayload;
    assert.equal(header.patient_name, COMPOSITE_PATIENT);
    const entries = (await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/entries`)).body as ChartEntryPayload[];
    const procedures = entries.filter((entry) => entry.stream === 'procedure');
    assert.equal(procedures.length, 1);
    const [stored] = procedures;
    assert.equal(stored.label, COMPOSITE);
    assert.equal(stored.tooth, COMPOSITE_TOOTH);
    assert.equal(stored.surfaces, COMPOSITE_SURFACES);
    assert.equal(stored.provider, session.provider_name);
    assert.equal(stored.provider, PROCEDURE_PROVIDER);
    assert.equal(stored.date, today);

    await focusChart();
    await page.press('ArrowRight');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '1');
    await page.press('ArrowRight');
    await page.press('ArrowRight');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', COMPOSITE_TOOTH);
    await page.press('Shift+ArrowRight');
    await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '3 4');
    await expect(page.getByTestId('tooth-panel-title')).toHaveText('Selected 3\u20134');
    const rows = page.getByTestId('tooth-panel-row');
    await expect(rows).toHaveCount(1);
    await expect(rows).toHaveAttribute('data-state', 'completed');
    await expect(rows).toHaveText(
      `${today} · #${COMPOSITE_TOOTH} · ${COMPOSITE} ${COMPOSITE_LABEL} · ${COMPOSITE_SURFACES} · ${PROCEDURE_PROVIDER}`,
    );

    const ledger = (await pageJson(page, `/api/patients/${header.patient_id}/ledger`)).body as LedgerPayload;
    const charged = ledger.uncharged.filter((row) => row.procedure_id === stored.id);
    assert.equal(charged.length, 1);
    assert.equal(charged[0].code, COMPOSITE);
    assert.equal(charged[0].tooth, COMPOSITE_TOOTH);
    assert.equal(charged[0].surfaces, COMPOSITE_SURFACES);
    assert.equal(charged[0].fee_cents, PLAN_FEE_CENTS);
    assert.notEqual(charged[0].fee_cents, OFFICE_FEE_CENTS);

    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
    assert.deepEqual(await fieldsOf('ledger-uncharged-row', ['code', 'tooth', 'surfaces', 'provider', 'fee']), [
      [COMPOSITE, COMPOSITE_TOOTH, COMPOSITE_SURFACES, PROCEDURE_PROVIDER, dollars(PLAN_FEE_CENTS)],
    ]);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(1);
    assert.deepEqual(await fieldsOf('claims-unclaimed-row', ['code', 'tooth', 'surfaces', 'fee']), [
      [COMPOSITE, COMPOSITE_TOOTH, COMPOSITE_SURFACES, dollars(PLAN_FEE_CENTS)],
    ]);

    await openDayBook(page, DEMO_USERS.billing);
    await page.open(`/#patient=${encodeURIComponent(header.patient_id)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', header.patient_id);
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByText('Not yet charged')).toBeVisible();
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
    assert.deepEqual(await fieldsOf('ledger-uncharged-row', ['code', 'tooth', 'surfaces', 'provider', 'fee']), [
      [COMPOSITE, COMPOSITE_TOOTH, COMPOSITE_SURFACES, PROCEDURE_PROVIDER, dollars(PLAN_FEE_CENTS)],
    ]);
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${COMPOSITE_PATIENT}`);
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(0);
    const posted = (await pageJson(page, `/api/patients/${header.patient_id}/ledger`)).body as LedgerPayload;
    const charges = posted.rows.filter((row) => row.kind === 'charge');
    assert.equal(charges.length, 1);
    const [charge] = charges;
    assert.equal(charge.code, COMPOSITE);
    assert.equal(charge.tooth, COMPOSITE_TOOTH);
    assert.equal(charge.surfaces, COMPOSITE_SURFACES);
    assert.equal(charge.amount_cents, PLAN_FEE_CENTS);
    assert.notEqual(charge.amount_cents, OFFICE_FEE_CENTS);
    assert.equal(charge.procedure_id, stored.id);
    assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'code', 'tooth', 'surfaces', 'provider', 'amount']), [
      ['Charge', COMPOSITE, COMPOSITE_TOOTH, COMPOSITE_SURFACES, PROCEDURE_PROVIDER, dollars(PLAN_FEE_CENTS)],
    ]);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Create a claim for ${shortDate(today)} · 1 procedure · ${dollars(PLAN_FEE_CENTS)}`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
    await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(0);
    await expect(page.getByTestId('claim-summary')).toHaveText(
      `Primary · ${COMPOSITE_CARRIER} · ${COMPOSITE_PLAN} · Created · Fee ${dollars(PLAN_FEE_CENTS)} · Allowed ${dollars(ALLOWED_FEE_CENTS)}`,
    );
    assert.deepEqual(await fieldsOf('claim-line', ['code', 'tooth', 'surfaces', 'fee', 'allowed']), [
      [COMPOSITE, COMPOSITE_TOOTH, COMPOSITE_SURFACES, dollars(PLAN_FEE_CENTS), dollars(ALLOWED_FEE_CENTS)],
    ]);

    const claims = (await pageJson(page, `/api/patients/${header.patient_id}/claims`)).body as PatientClaimsPayload;
    assert.equal(claims.claims.length, 1);
    assert.equal(claims.claims[0].lines.length, 1);
    const [line] = claims.claims[0].lines;
    assert.equal(line.code, COMPOSITE);
    assert.equal(line.tooth, COMPOSITE_TOOTH);
    assert.equal(line.surfaces, COMPOSITE_SURFACES);
    assert.equal(line.fee_cents, PLAN_FEE_CENTS);
    assert.notEqual(line.fee_cents, OFFICE_FEE_CENTS);
    assert.equal(line.allowed_cents, ALLOWED_FEE_CENTS);
    assert.equal(line.procedure_id, stored.id);

    await page.press('d');
    await expect(page.getByTestId('menu-confirm')).toContainText(DISCARD_CONFIRM);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim discarded.');
    await page.signInAs(DEMO_USERS.clinician);
    await page.open(`/#chart=${encodeURIComponent(chartId)}`);
    await expect(page.getByTestId('chart')).toBeVisible();
  });
});

describe('keyboard-mixed-dentition', () => {
  const THEO = 'Theo Lindqvist';

  const MARISOL = 'Marisol Vega';

  const NOOR = 'Noor Abdelrahman';

  const PERMANENT_FIRST_MOLARS = ['3', '14', '19', '30'] as const;

  const PRIMARY_MOLARS = ['A', 'B', 'I', 'J', 'K', 'L', 'S', 'T'] as const;

  type TrackedWrite = {
    chartId: string;
    commandId: string;
    kind: 'entry' | 'primary';
  };

  type CommandBatch = {
    commands: Array<{
      command: string;
      input?: { procedure_code_id?: string; target?: { tooth?: string | null; region_kind?: string | null } };
      items?: Array<{ procedure_code_id?: string; target?: { tooth?: string | null; region_kind?: string | null } | null }>;
    }>;
  };

  function test(name: string, run: (writes: TrackedWrite[]) => Promise<void>): void {
    it(name, () => {
      const writes: TrackedWrite[] = [];
      return runKeyboardTest(page, name, () => run(writes), () => [() => undoTracked(writes)]);
    });
  }

  async function undoTracked(writes: TrackedWrite[]): Promise<void> {
    if (writes.length === 0) return;
    const cookie = await page.sessionCookie();
    for (const write of [...writes].reverse()) {
      const command =
        write.kind === 'primary'
          ? { command: 'undo_show_primary_teeth', undone_command_id: write.commandId }
          : { command: 'undo', undone_command_id: write.commandId, reason: 'Undone from test cleanup' };
      const response = await fetch(new URL(`/api/charts/${encodeURIComponent(write.chartId)}/commands`, page.baseURL), {
        method: 'POST',
        headers: { 'content-type': 'application/json', cookie: `session=${cookie}` },
        body: JSON.stringify({
          idempotency_key: crypto.randomUUID(),
          commands: [command],
        }),
        signal: AbortSignal.timeout(waitDeadline()),
      });
      if (!response.ok) {
        throw new Error(`cleanup undo ${write.commandId} on ${write.chartId} returned ${response.status}`);
      }
    }
  }

  async function catalogByCode(chartId: string): Promise<Map<string, { id: string; code: string; label: string }>> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
    assert.equal(response.ok, true);
    const catalog = response.body as ProcedureCodeCatalogPayload;
    return new Map(catalog.codes.map((item) => [item.code, { id: item.id, code: item.code, label: item.label }]));
  }

  async function openPatientChartByKeyboard(name: string): Promise<string> {
    await pressSequence(page, ['Control+k', 'f']);
    await expect(page.getByTestId('menu-filter')).toBeFocused();
    await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(name);
    await page.press('c');
    await expect(page.getByTestId('chart-patient')).toContainText(name);
    await expect(page.getByTestId('quick-line')).toBeVisible();
    return chartIdOf(page);
  }

  async function postLine(
    chartId: string,
    line: string,
    preview: string,
    writes: TrackedWrite[],
  ): Promise<CommandBatch> {
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    const entry = await waitForCommand(page, cursor, (item) => item.ok);
    for (const commandId of commandIdsOf(entry)) {
      writes.push({ chartId, commandId, kind: 'entry' });
    }
    await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: ${preview}`);
    return requestJson<CommandBatch>(entry);
  }

  test('dentist charts mixed dentition on 9-year-old Theo Lindqvist with permanent-molar D1351 sealants, child D1120 prophy, and adult DEMO-PROPHY for permanent dentition', async (writes) => {
    await openChartAsClinician(page, THEO);
    const theoChartId = await chartIdOf(page);
    await expect(page.getByTestId('chart-patient')).toContainText(THEO);
    await expect(page.getByTestId('banner-identity')).toContainText('9 y');
    await expect(page.getByTestId('banner-identity')).toContainText('C-1002');
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);

    const codes = await catalogByCode(theoChartId);
    const sealantCode = codes.get('D1351');
    const childProphyCode = codes.get('D1120');
    const adultProphyCode = codes.get('DEMO-PROPHY');
    assert.ok(sealantCode, 'demo catalog has D1351');
    assert.ok(childProphyCode, 'demo catalog has D1120');
    assert.ok(adultProphyCode, 'demo catalog has DEMO-PROPHY');

    await page.startKeyboardOnly();

    const toggleCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'v', 't']);
    const toggleEntry = await waitForCommand(page, toggleCursor, (item) => item.ok);
    for (const commandId of commandIdsOf(toggleEntry)) {
      writes.push({ chartId: theoChartId, commandId, kind: 'primary' });
    }
    await expect(page.getByTestId('primary-teeth-toast')).toContainText('Primary teeth shown');

    for (const molar of PRIMARY_MOLARS) {
      await expect(page.getByTestId(`tooth-${molar}`)).toHaveCount(1);
      await expect(page.getByTestId(`tooth-number-${molar}`)).toHaveText(molar);
      const transform = await page.getByTestId(`tooth-${molar}`).attribute('transform');
      assert.ok(transform?.includes('scale(0.62)'), `primary tooth ${molar} is scaled`);
    }
    for (const molar of PERMANENT_FIRST_MOLARS) {
      await expect(page.getByTestId(`tooth-${molar}`)).toHaveCount(1);
      await expect(page.getByTestId(`tooth-number-${molar}`)).toHaveText(molar);
      const transform = await page.getByTestId(`tooth-${molar}`).attribute('transform');
      assert.ok(transform && !transform.includes('scale(0.62)'), `permanent molar ${molar} is full scale`);
      await expect(page.getByTestId(`glyph-${molar}-unerupted`)).toHaveCount(0);
    }
    await expect(page.getByTestId('glyph-4-unerupted')).toHaveCount(1);

    const sealantBatch = await postLine(
      theoChartId,
      'd 3 14 19 30 s',
      'Done sealant #3, #14, #19, #30',
      writes,
    );
    assert.deepEqual(
      sealantBatch.commands.map((command) => [
        command.command,
        command.input?.procedure_code_id,
        command.input?.target?.tooth,
      ]),
      PERMANENT_FIRST_MOLARS.map((tooth) => ['record_completed_procedure', sealantCode.id, tooth]),
    );

    const entriesRes = await pageJson(page, `/api/charts/${encodeURIComponent(theoChartId)}/entries`);
    assert.equal(entriesRes.ok, true);
    const sealantEntries = (entriesRes.body as ChartEntryPayload[]).filter((entry) => entry.label === 'D1351');
    assert.deepEqual(
      sealantEntries.map((entry) => entry.tooth).sort((left, right) => Number(left) - Number(right)),
      ['3', '14', '19', '30'],
    );
    assert.equal(
      sealantEntries.some((entry) => entry.tooth !== null && /^[A-T]$/.test(entry.tooth)),
      false,
    );

    const stateRes = await pageJson(page, `/api/charts/${encodeURIComponent(theoChartId)}/state`);
    assert.equal(stateRes.ok, true);
    const theoState = stateRes.body as ChartStatePayload;
    for (const molar of PERMANENT_FIRST_MOLARS) {
      const tooth = theoState.teeth.find((item) => item.tooth === molar);
      assert.ok(
        tooth?.layers.some((layer) => layer.kind === 'sealant' && layer.legend === 'completed'),
        `tooth ${molar} carries completed sealant layer`,
      );
    }
    for (const primary of PRIMARY_MOLARS) {
      const tooth = theoState.teeth.find((item) => item.tooth === primary);
      assert.equal(
        tooth?.layers.some((layer) => layer.kind === 'sealant'),
        false,
        `primary tooth ${primary} has no sealant layer`,
      );
    }

    await page.press('Escape');
    await page.press('Escape');
    await pressSequence(page, ['ArrowRight', 'ArrowRight', 'ArrowRight']);
    await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth 3');
    await expect(page.locator('[data-testid="tooth-panel-completed"] [data-testid="tooth-panel-row"]')).toContainText('D1351 Sealant - per tooth');
    await page.press('Escape');

    const childProphyBatch = await postLine(
      theoChartId,
      'd prophy',
      'Done prophy whole mouth',
      writes,
    );
    assert.deepEqual(
      childProphyBatch.commands.map((command) => [
        command.command,
        command.input?.procedure_code_id,
        command.input?.target?.region_kind,
      ]),
      [['record_completed_procedure', childProphyCode.id, 'whole_mouth']],
    );
    await page.getByTestId('whole-mouth-toggle').click();
    await expect(page.getByTestId('region-whole-mouth')).toContainText('Prophylaxis, child');
    await page.getByTestId('whole-mouth-toggle').click();
    await expect(page.locator('[data-testid="tooth-panel-prophy"] [data-testid="tooth-panel-row"]')).toContainText('D1120 Prophylaxis, child');

    await page.press('Escape');
    const marisolChartId = await openPatientChartByKeyboard(MARISOL);
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);
    await expect(page.getByTestId('show-primary-teeth')).toHaveCount(0);

    const adultProphyBatch = await postLine(
      marisolChartId,
      'p prophy',
      'Plan prophy whole mouth',
      writes,
    );
    assert.deepEqual(
      adultProphyBatch.commands.map((command) => [
        command.command,
        command.items?.map((item) => [item.procedure_code_id, item.target?.region_kind]),
      ]),
      [['plan_items', [[adultProphyCode.id, 'whole_mouth']]]],
    );
    await expect(page.getByTestId('plan-card')).toContainText('DEMO-PROPHY Prophylaxis');
  });

  test('retained primary teeth on 14-year-old Noor Abdelrahman resolve child prophylaxis while explicit code numbers override dentition', async (writes) => {
    await openChartAsClinician(page, NOOR);
    const noorChartId = await chartIdOf(page);
    await expect(page.getByTestId('chart-patient')).toContainText(NOOR);
    await expect(page.getByTestId('banner-identity')).toContainText('14 y');
    await expect(page.getByTestId('tooth-A')).toHaveCount(1);

    const codes = await catalogByCode(noorChartId);
    const childProphyCode = codes.get('D1120');
    const adultProphyCode = codes.get('DEMO-PROPHY');
    assert.ok(childProphyCode);
    assert.ok(adultProphyCode);

    await page.startKeyboardOnly();

    const retainedBatch = await postLine(noorChartId, 'p prophy', 'Plan prophy whole mouth', writes);
    assert.deepEqual(
      retainedBatch.commands.map((command) => command.items?.map((item) => item.procedure_code_id)),
      [[childProphyCode.id]],
    );
    await expect(page.getByTestId('plan-card')).toContainText('D1120 Prophylaxis, child');

    await page.press('Escape');
    const theoChartId = await openPatientChartByKeyboard(THEO);
    await expect(page.getByTestId('tooth-A')).toHaveCount(0);

    const overrideBatch = await postLine(
      theoChartId,
      'p DEMO-PROPHY',
      'Plan Prophylaxis whole mouth',
      writes,
    );
    assert.deepEqual(
      overrideBatch.commands.map((command) => command.items?.map((item) => item.procedure_code_id)),
      [[adultProphyCode.id]],
    );
    await expect(page.getByTestId('plan-card')).toContainText('DEMO-PROPHY Prophylaxis');
  });
});

describe('keyboard-plan-phase-decisions', () => {
  const PHASE_DECISION_PATIENT = 'Beatrix Hollis';

  const DECLINE_NO_FOLLOWUP_PATIENT = 'Dmitri Kowalczyk';

  async function liveItems(): Promise<SummaryPlanItemPayload[]> {
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
    assert.equal(response.ok, true);
    return (response.body as ChartSummaryPayload).plan?.items ?? [];
  }

  function monthDay(date: string): string {
    return shortDate(date).replace(/, \d{4}$/, '');
  }

  async function enterPlanLine(line: string, preview: string, expectedCount: number): Promise<void> {
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
    await expect(page.getByTestId('plan-item')).toHaveCount(expectedCount);
  }

  async function leaveQuickLine(): Promise<void> {
    await page.press('Escape');
    await page.press('Escape');
  }

  async function arrowToRow(testId: string, maxSteps: number): Promise<void> {
    for (let step = 0; step < maxSteps; step += 1) {
      const cls = (await page.getByTestId(testId).attribute('class')) ?? '';
      if (cls.split(/\s+/).includes('hi')) return;
      await page.press('ArrowDown');
    }
    await expect(page.getByTestId(testId)).toHaveClass(/\bhi\b/);
  }

  async function undoPlanVersionsNewestFirst(): Promise<void> {
    const ids = (await page.fetchLog())
      .filter((entry) => entry.done && entry.ok && entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('"plan_items"'))
      .flatMap(commandIdsOf)
      .reverse();
    const chartId = await chartIdOf(page);
    if (chartId === '' || ids.length === 0) return;
    for (const id of ids) {
      const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'Undone from test cleanup' }],
        },
      });
      if (response.ok) continue;
      const error = typeof response.body === 'object' && response.body !== null && 'error' in response.body ? response.body.error : undefined;
      if (response.status === 409 && error === 'stream_changed_after_command') return;
      assert.equal(response.ok, true, `cleanup undo ${id}: ${JSON.stringify(response.body)}`);
    }
  }

  it('coordinator accepts phase 1 and phase 2 by phase and defers phase 3 with follow-up and reason by keys, showing accepted dates and accepted and deferred totals on PlanCard', () => runKeyboardTest(page, 'coordinator accepts phase 1 and phase 2 by phase and defers phase 3 with follow-up and reason by keys, showing accepted dates and accepted and deferred totals on PlanCard', async () => {
    await openChartAsClinician(page, PHASE_DECISION_PATIENT);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await enterPlanLine('30 x ph3', 'Plan extraction #30 · phase 3', 1);
    await enterPlanLine('31 rc ph3', 'Plan root canal #31 · phase 3', 2);
    await enterPlanLine('ur scal ph1', 'Plan scaling UR · phase 1', 3);
    await enterPlanLine('ul scal ph1', 'Plan scaling UL · phase 1', 4);
    await enterPlanLine('14 demo-crn ph2', 'Plan Crown #14 · phase 2', 5);
    await leaveQuickLine();

    await expect(page.getByTestId('plan-phase')).toHaveCount(3);
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $480');
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450');
    await expect(page.getByTestId('plan-phase').nth(2)).toHaveText('Phase 3 · $942.50');
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $2,872.50 · Accepted $0 · Deferred $0 · Unaccepted $2,872.50',
    );

    const acceptPhase1Cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await expect(page.getByTestId('menu-row-phase:1')).toContainText('Phase 1 · 2 items · $480');
    await expect(page.getByTestId('menu-row-phase:2')).toContainText('Phase 2 · 1 item · $1,450');
    await expect(page.getByTestId('menu-row-phase:3')).toContainText('Phase 3 · 2 items · $942.50');
    await expect(page.getByTestId('menu-row-all')).toContainText('All 5 items');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'phase 1');
    await expect(page.getByTestId('menu-row-phase:1')).toHaveClass(/\bhi\b/);
    await page.press('Enter');
    await confirmWithY(page, 'Accept', `Accept Phase 1 (2 items, $480) for ${PHASE_DECISION_PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted Phase 1 (2 items) for ${PHASE_DECISION_PATIENT}`);
    const phase1Post = await waitForCommand(page, acceptPhase1Cursor, (entry) => entry.ok && entry.requestBody.includes('accept_plan_item'));
    const phase1Commands = requestJson<{ commands: Array<{ command: string; plan_item_id: string; expected_fee_cents?: number }> }>(phase1Post).commands;
    assert.equal(phase1Commands.length, 2);
    assert.deepEqual(
      phase1Commands.map((cmd) => [cmd.command, cmd.expected_fee_cents]),
      [
        ['accept_plan_item', 24000],
        ['accept_plan_item', 24000],
      ],
    );
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $2,872.50 · Accepted $480 · Deferred $0 · Unaccepted $2,392.50',
    );

    const acceptPhase2Cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await expect(page.getByTestId('menu-row-phase:1')).toHaveCount(0);
    await expect(page.getByTestId('menu-row-phase:2')).toContainText('Phase 2 · 1 item · $1,450');
    await expect(page.getByTestId('menu-row-phase:3')).toContainText('Phase 3 · 2 items · $942.50');
    await arrowToRow('menu-row-phase:2', 6);
    await page.press('Enter');
    await confirmWithY(page, 'Accept', `Accept Phase 2 (1 item, $1,450) for ${PHASE_DECISION_PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted Phase 2 (1 item) for ${PHASE_DECISION_PATIENT}`);
    const phase2Post = await waitForCommand(page, acceptPhase2Cursor, (entry) => entry.ok && entry.requestBody.includes('accept_plan_item'));
    const phase2Commands = requestJson<{ commands: Array<{ command: string; expected_fee_cents?: number }> }>(phase2Post).commands;
    assert.deepEqual(phase2Commands.map((cmd) => [cmd.command, cmd.expected_fee_cents]), [['accept_plan_item', 145000]]);
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $2,872.50 · Accepted $1,930 · Deferred $0 · Unaccepted $942.50',
    );

    const deferPhase3Cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'd']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
    await expect(page.getByTestId('menu-row-phase:3')).toContainText('Phase 3 · 2 items · $942.50');
    await expect(page.getByTestId('menu-row-all')).toContainText('All 5 items');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'phase 3');
    await expect(page.getByTestId('menu-row-phase:3')).toHaveClass(/\bhi\b/);
    await page.press('Enter');
    await answer(page, 'Reason', 'budget for next year');
    await answer(page, 'Follow up', '2027-06-15');
    await confirmWithY(page, 'Decline', `Decline Phase 3 (2 items, $942.50) for ${PHASE_DECISION_PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Declined Phase 3 (2 items) for ${PHASE_DECISION_PATIENT}`);
    const phase3Post = await waitForCommand(page, deferPhase3Cursor, (entry) => entry.ok && entry.requestBody.includes('decline_plan_item'));
    const phase3Commands = requestJson<{
      commands: Array<{ command: string; reason?: string; follow_up_on?: string; expected_fee_cents?: number }>;
    }>(phase3Post).commands;
    assert.equal(phase3Commands.length, 2);
    assert.deepEqual(
      phase3Commands.map((cmd) => [cmd.command, cmd.reason, cmd.follow_up_on, cmd.expected_fee_cents]),
      [
        ['decline_plan_item', 'budget for next year', '2027-06-15', 21000],
        ['decline_plan_item', 'budget for next year', '2027-06-15', 73250],
      ],
    );

    const finalItems = await liveItems();
    const phase1Items = finalItems.filter((item) => item.phase === 1);
    const phase2Items = finalItems.filter((item) => item.phase === 2);
    const phase3Items = finalItems.filter((item) => item.phase === 3);
    assert.equal(phase1Items.length, 2);
    assert.equal(phase2Items.length, 1);
    assert.equal(phase3Items.length, 2);
    for (const item of [...phase1Items, ...phase2Items]) assert.equal(item.decision?.decision, 'accepted');
    for (const item of phase3Items) {
      assert.equal(item.decision?.decision, 'declined');
      assert.equal(item.decision?.reason, 'budget for next year');
      assert.equal(item.decision?.follow_up_on, '2027-06-15');
    }
    const acceptedDate1 = monthDay(phase1Items[0]?.decision?.decided_on ?? '');
    const acceptedDate2 = monthDay(phase2Items[0]?.decision?.decided_on ?? '');
    const declinedDate3 = monthDay(phase3Items[0]?.decision?.decided_on ?? '');

    const phase1Rows = page.locator('[data-testid="plan-phase"][data-phase="1"] + ul [data-testid="plan-item"]');
    const phase1Labels = page.locator('[data-testid="plan-phase"][data-phase="1"] + ul [data-testid="plan-item"] .state .label');
    await expect(phase1Rows).toHaveCount(2);
    for (const index of [0, 1]) {
      await expect(phase1Rows.nth(index)).toHaveAttribute('data-state', 'accepted');
      await expect(phase1Labels.nth(index)).toHaveText(`Accepted ${acceptedDate1}`);
    }
    const phase2Rows = page.locator('[data-testid="plan-phase"][data-phase="2"] + ul [data-testid="plan-item"]');
    const phase2Labels = page.locator('[data-testid="plan-phase"][data-phase="2"] + ul [data-testid="plan-item"] .state .label');
    await expect(phase2Rows).toHaveCount(1);
    await expect(phase2Rows.nth(0)).toHaveAttribute('data-state', 'accepted');
    await expect(phase2Labels.nth(0)).toHaveText(`Accepted ${acceptedDate2}`);

    const phase3Rows = page.locator('[data-testid="plan-phase"][data-phase="3"] + ul [data-testid="plan-item"]');
    const phase3Declined = page.locator('[data-testid="plan-phase"][data-phase="3"] + ul [data-testid="plan-declined"]');
    await expect(phase3Rows).toHaveCount(2);
    for (const index of [0, 1]) {
      await expect(phase3Rows.nth(index)).toHaveAttribute('data-state', 'declined');
      await expect(phase3Declined.nth(index)).toHaveText(
        `Declined ${declinedDate3} · budget for next year · follow up Jun 2027`,
      );
    }
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $2,872.50 · Accepted $1,930 · Deferred $942.50 · Unaccepted $942.50',
    );
  }, (cursor) => [() => undoWrites(page, cursor), () => undoPlanVersionsNewestFirst()]));

  it('declining a phase without a follow-up date records the decline without counting it in the deferred footer total', () => runKeyboardTest(page, 'declining a phase without a follow-up date records the decline without counting it in the deferred footer total', async () => {
    await openChartAsClinician(page, DECLINE_NO_FOLLOWUP_PATIENT);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await enterPlanLine('30 x ph1', 'Plan extraction #30 · phase 1', 1);
    await enterPlanLine('14 demo-crn ph2', 'Plan Crown #14 · phase 2', 2);
    await leaveQuickLine();

    await pressSequence(page, ['Control+k', 'r', 'd']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'phase 2');
    await expect(page.getByTestId('menu-row-phase:2')).toHaveClass(/\bhi\b/);
    await page.press('Enter');
    await answer(page, 'Reason', 'wants second opinion');
    await answer(page, 'Follow up', '');
    await confirmWithY(page, 'Decline', `Decline Phase 2 (1 item, $1,450) for ${DECLINE_NO_FOLLOWUP_PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Declined Phase 2 (1 item) for ${DECLINE_NO_FOLLOWUP_PATIENT}`);

    const items = await liveItems();
    const phase2 = items.find((item) => item.phase === 2);
    assert.ok(phase2);
    assert.equal(phase2.decision?.decision, 'declined');
    assert.equal(phase2.decision?.reason, 'wants second opinion');
    assert.equal(phase2.decision?.follow_up_on, null);
    const declinedDay = monthDay(phase2.decision?.decided_on ?? '');
    const phase2Row = page.locator('[data-testid="plan-phase"][data-phase="2"] + ul [data-testid="plan-item"]').nth(0);
    const phase2Declined = page.locator('[data-testid="plan-phase"][data-phase="2"] + ul [data-testid="plan-declined"]').nth(0);
    await expect(phase2Row).toHaveAttribute('data-state', 'declined');
    await expect(phase2Declined).toHaveText(`Declined ${declinedDay} · wants second opinion`);
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $1,660 · Accepted $0 · Deferred $0 · Unaccepted $1,660',
    );
  }, (cursor) => [() => undoWrites(page, cursor), () => undoPlanVersionsNewestFirst()]));
});

describe('plan-phases', () => {
  const PATIENT = 'Owen Mbeki';

  async function enterLine(line: string, preview: string): Promise<void> {
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
  }

  async function undoPlanVersionsNewestFirst(): Promise<void> {
    const ids = (await page.fetchLog())
      .filter((entry) => entry.done && entry.ok && entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('"plan_items"'))
      .flatMap(commandIdsOf)
      .reverse();
    const chartId = await chartIdOf(page);
    assert.notEqual(chartId, '');
    assert.ok(ids.length >= 1);
    for (const [index, id] of ids.entries()) {
      const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'Undone from the chart quick line' }],
        },
      });
      if (response.ok) continue;
      const error = typeof response.body === 'object' && response.body !== null && 'error' in response.body ? response.body.error : undefined;
      if (index > 0 && response.status === 409 && error === 'stream_changed_after_command') return;
      assert.equal(response.ok, true, `cleanup undo ${id}: ${JSON.stringify(response.body)}`);
    }
  }

  it('the dentist plans scaling in phase 1, a crown on 14 in phase 2 and an implant on 30 in phase 3 by keys, and the card groups them under three headings with each phase total and the case total', () => runKeyboardTest(page, 'the dentist plans scaling in phase 1, a crown on 14 in phase 2 and an implant on 30 in phase 3 by keys, and the card groups them under three headings with each phase total and the case total', async () => {
    await openChartAsClinician(page, PATIENT);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await enterLine('30 x ph3', 'Plan extraction #30 · phase 3');
    await expect(page.getByTestId('plan-item')).toHaveCount(1);
    await enterLine('ur scal ph1', 'Plan scaling UR · phase 1');
    await expect(page.getByTestId('plan-item')).toHaveCount(2);
    await enterLine('14 demo-crn ph2', 'Plan Crown #14 · phase 2');
    await expect(page.getByTestId('plan-phase')).toHaveCount(3);
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $240');
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveAttribute('data-phase', '1');
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450');
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveAttribute('data-phase', '2');
    await expect(page.getByTestId('plan-phase').nth(2)).toHaveText('Phase 3 · $210');
    await expect(page.getByTestId('plan-phase').nth(2)).toHaveAttribute('data-phase', '3');
    await expect(page.locator('[data-testid="plan-phase"][data-phase="1"] + ul .what')).toHaveText(
      'upper_right · DEMO-SCAL Scaling and root planing · $240 · patient unknown',
    );
    await expect(page.locator('[data-testid="plan-phase"][data-phase="2"] + ul .what')).toHaveText(
      '#14 · DEMO-CRN Crown · $1,450 · patient unknown',
    );
    await expect(page.locator('[data-testid="plan-phase"][data-phase="3"] + ul .what')).toHaveText(
      '#30 · DEMO-EXT Extraction · $210 · patient unknown',
    );
    await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
      'Total $1,900 · Accepted $0 · Deferred $0 · Unaccepted $1,900',
    );
  }, (cursor) => [() => undoWrites(page, cursor), () => undoPlanVersionsNewestFirst()]));
});

describe('plan-phase-targets', () => {
  const PATIENT = 'Priya Nandakumar';
  const PICK_PHASE = 'Phase for target date';
  const TARGET_DATE = 'Target date (Enter to clear)';
  const PHASE_DATE = 'Phase date';

  async function enterLine(line: string, preview: string, expectedCount: number): Promise<void> {
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
    await expect(page.getByTestId('plan-item')).toHaveCount(expectedCount);
  }

  async function phaseTargets(): Promise<Array<[number, string | null]>> {
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
    assert.equal(response.ok, true);
    return ((response.body as ChartSummaryPayload).plan?.phases ?? []).map((phase) => [phase.phase, phase.target_on]);
  }

  async function dateAPhase(phaseKey: string, typed: string, sentence: string, toast: string): Promise<void> {
    await pressSequence(page, ['Control+k', 'r', 'w']);
    await expect(page.getByTestId('menu-title')).toHaveText(PICK_PHASE);
    await page.press(phaseKey);
    await answer(page, TARGET_DATE, typed);
    await confirmWithY(page, PHASE_DATE, sentence);
    await expect(page.getByTestId('chart-toast')).toContainText(toast);
  }

  async function undoPlanVersionsNewestFirst(): Promise<void> {
    const ids = (await page.fetchLog())
      .filter((entry) => entry.done && entry.ok && entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('"plan_items"'))
      .flatMap(commandIdsOf)
      .reverse();
    const chartId = await chartIdOf(page);
    if (chartId === '' || ids.length === 0) return;
    for (const id of ids) {
      const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'Undone from test cleanup' }],
        },
      });
      if (response.ok) continue;
      const error = typeof response.body === 'object' && response.body !== null && 'error' in response.body ? response.body.error : undefined;
      if (response.status === 409 && error === 'stream_changed_after_command') return;
      assert.equal(response.ok, true, `cleanup undo ${id}: ${JSON.stringify(response.body)}`);
    }
  }

  it('r w sets phase 2 to Jan 15, 2027 and the heading shows it, then phase 1 and phase 2 keep their own dates until a blank date clears one', () => runKeyboardTest(page, 'r w sets phase 2 to Jan 15, 2027 and the heading shows it, then phase 1 and phase 2 keep their own dates until a blank date clears one', async () => {
    await openChartAsClinician(page, PATIENT);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await enterLine('ur scal ph1', 'Plan scaling UR · phase 1', 1);
    await enterLine('14 demo-crn ph2', 'Plan Crown #14 · phase 2', 2);
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $240');
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450');
    assert.deepEqual(await phaseTargets(), [[1, null], [2, null]]);

    const setCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'w']);
    await expect(page.getByTestId('menu-title')).toHaveText(PICK_PHASE);
    await expect(page.getByTestId('menu-row-1')).toContainText('Phase 1 · $240');
    await expect(page.getByTestId('menu-row-2')).toContainText('Phase 2 · $1,450');
    await page.press('2');
    await answer(page, TARGET_DATE, '2027-01-15');
    await confirmWithY(page, PHASE_DATE, `Set the phase 2 target to Jan 15, 2027 for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Set the phase 2 target to Jan 15, 2027 for ${PATIENT}`);
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450 · target Jan 15, 2027');
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $240');
    const post = await waitForCommand(page, setCursor, (entry) => entry.ok && entry.requestBody.includes('set_plan_phase_target'));
    assert.deepEqual(requestJson<{ commands: unknown[] }>(post).commands, [{ command: 'set_plan_phase_target', phase: 2, target_on: '2027-01-15' }]);
    assert.deepEqual(await phaseTargets(), [[1, null], [2, '2027-01-15']]);

    await pressSequence(page, ['Control+k', 'r', 'w']);
    await expect(page.getByTestId('menu-row-1')).toContainText('Phase 1 · $240');
    await expect(page.getByTestId('menu-row-1')).not.toContainText('target');
    await expect(page.getByTestId('menu-row-2')).toContainText('Phase 2 · $1,450 · target Jan 15, 2027');
    await page.press('Escape');
    await page.press('Escape');

    await dateAPhase('1', '2026-12-01', `Set the phase 1 target to Dec 1, 2026 for ${PATIENT}?`, `Set the phase 1 target to Dec 1, 2026 for ${PATIENT}`);
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $240 · target Dec 1, 2026');
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450 · target Jan 15, 2027');
    assert.deepEqual(await phaseTargets(), [[1, '2026-12-01'], [2, '2027-01-15']]);

    await dateAPhase('2', '2027-02-20', `Set the phase 2 target to Feb 20, 2027 for ${PATIENT}?`, `Set the phase 2 target to Feb 20, 2027 for ${PATIENT}`);
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450 · target Feb 20, 2027');
    assert.deepEqual(await phaseTargets(), [[1, '2026-12-01'], [2, '2027-02-20']]);

    const badCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'w']);
    await page.press('2');
    await answer(page, TARGET_DATE, '2027-02-30');
    await expect(page.getByTestId('chart-status')).toHaveText('Enter the target date as YYYY-MM-DD.');
    assert.equal((await commandPostsSince(page, badCursor)).length, 0);
    assert.deepEqual(await phaseTargets(), [[1, '2026-12-01'], [2, '2027-02-20']]);

    await dateAPhase('2', '', `Clear the phase 2 target for ${PATIENT}?`, `Cleared the phase 2 target for ${PATIENT}`);
    await expect(page.getByTestId('plan-phase').nth(1)).toHaveText('Phase 2 · $1,450');
    await expect(page.getByTestId('plan-phase').nth(0)).toHaveText('Phase 1 · $240 · target Dec 1, 2026');
    assert.deepEqual(await phaseTargets(), [[1, '2026-12-01'], [2, null]]);

    const unknown = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [{ command: 'set_plan_phase_target', phase: 4, target_on: '2027-01-15' }] },
    });
    assert.equal(unknown.status, 409);
    assert.deepEqual(unknown.body, { error: 'plan_phase_unknown', message: 'This plan has no phase 4.' });
    assert.deepEqual(await phaseTargets(), [[1, '2026-12-01'], [2, null]]);
  }, (cursor) => [() => undoWrites(page, cursor), () => undoPlanVersionsNewestFirst()]));
});

describe('plan-alternatives', () => {
  const PATIENT = 'Amara Castellanos';
  const PICK_OPTIONS = 'Items to offer as alternatives';
  const OFFER = 'Alternatives';
  const ACCEPT = 'Accept';
  const CROWN = '#30 DEMO-CRN Crown';
  const EXTRACTION = '#30 DEMO-EXT Extraction';
  const ROOT_CANAL = '#30 DEMO-RCT Root canal';
  const CROWN_NOTE = '15 years';
  const ROOT_CANAL_NOTE = '8 years';

  async function enterLine(line: string, preview: string, expectedCount: number): Promise<void> {
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    await page.press('Enter');
    await expect(page.getByTestId('plan-item')).toHaveCount(expectedCount);
  }

  async function texts(testId: string): Promise<string[]> {
    return page.locator(`[data-testid="${testId}"]`).allTextContents();
  }

  async function liveItems(): Promise<SummaryPlanItemPayload[]> {
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
    assert.equal(response.ok, true);
    return (response.body as ChartSummaryPayload).plan?.items ?? [];
  }

  async function undoPlanVersionsNewestFirst(): Promise<void> {
    const ids = (await page.fetchLog())
      .filter((entry) => entry.done && entry.ok && entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('"plan_items"'))
      .flatMap(commandIdsOf)
      .reverse();
    const chartId = await chartIdOf(page);
    if (chartId === '' || ids.length === 0) return;
    for (const id of ids) {
      const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'Undone from test cleanup' }],
        },
      });
      if (response.ok) continue;
      const error = typeof response.body === 'object' && response.body !== null && 'error' in response.body ? response.body.error : undefined;
      if (response.status === 409 && error === 'stream_changed_after_command') return;
      assert.equal(response.ok, true, `cleanup undo ${id}: ${JSON.stringify(response.body)}`);
    }
  }

  it('W11-04: r y offers three plan items on #30 as options with their own fees and longevity notes, and accepting one records it as accepted and keeps the other two declined', () => runKeyboardTest(page, 'W11-04: r y offers three plan items on #30 as options with their own fees and longevity notes, and accepting one records it as accepted and keeps the other two declined', async () => {
    await openChartAsClinician(page, PATIENT);
    await page.startKeyboardOnly();
    await page.press('Space');
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await enterLine('30 demo-crn ph3', 'Plan Crown #30 · phase 3', 1);
    await enterLine('30 demo-ext ph3', 'Plan Extraction #30 · phase 3', 2);
    await enterLine('30 demo-rct ph3', 'Plan Root canal #30 · phase 3', 3);
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('plan-phase')).toHaveCount(0);
    await expect(page.getByTestId('plan-footer').locator('[data-key="unaccepted"]')).toHaveText(
      'Total $2,392.50 · Accepted $0 · Deferred $0 · Unaccepted $2,392.50',
    );

    const offerCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'y']);
    await expect(page.getByTestId('menu-title')).toHaveText(PICK_OPTIONS);
    await page.press('1');
    await page.press('3');
    await page.press('2');
    await page.press('Enter');
    await answer(page, `Expected longevity of ${CROWN} (Enter to skip)`, CROWN_NOTE);
    await answer(page, `Expected longevity of ${EXTRACTION} (Enter to skip)`, '');
    await answer(page, `Expected longevity of ${ROOT_CANAL} (Enter to skip)`, ROOT_CANAL_NOTE);
    await confirmWithY(page, OFFER, `Offer ${CROWN}, ${EXTRACTION} and ${ROOT_CANAL} as alternatives for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(
      `Offered ${CROWN}, ${EXTRACTION} and ${ROOT_CANAL} as alternatives for ${PATIENT}`,
    );
    const offered = await liveItems();
    const [crown, extraction, rootCanal] = ['DEMO-CRN', 'DEMO-EXT', 'DEMO-RCT'].map((code) => {
      const found = offered.find((item) => item.code === code);
      assert.ok(found);
      return found;
    });
    const post = await waitForCommand(page, offerCursor, (entry) => entry.ok && entry.requestBody.includes('link_plan_alternatives'));
    assert.deepEqual(requestJson<{ commands: unknown[] }>(post).commands, [
      {
        command: 'link_plan_alternatives',
        item_ids: [crown.plan_item_id, extraction.plan_item_id, rootCanal.plan_item_id],
        longevity_notes: [CROWN_NOTE, null, ROOT_CANAL_NOTE],
      },
    ]);

    assert.deepEqual(
      offered.map((item) => [item.code, item.fee_cents, item.alternative_to, item.longevity_note, item.counted]),
      [
        ['DEMO-CRN', 145_000, null, CROWN_NOTE, true],
        ['DEMO-EXT', 21_000, crown.plan_item_id, null, false],
        ['DEMO-RCT', 73_250, crown.plan_item_id, ROOT_CANAL_NOTE, false],
      ],
    );
    await expect(page.getByTestId('plan-item')).toHaveCount(3);
    assert.deepEqual(await texts('plan-option'), [
      'Option · in the totals · expected longevity 15 years',
      'Option · not in the totals',
      'Option · not in the totals · expected longevity 8 years',
    ]);
    await expect(page.getByTestId('plan-footer').locator('[data-key="unaccepted"]')).toHaveText(
      'Total $1,450 · Accepted $0 · Deferred $0 · Unaccepted $1,450',
    );
    await expect(page.locator('[data-testid="plan-item"] .what').nth(0)).toContainText('$1,450');
    await expect(page.locator('[data-testid="plan-item"] .what').nth(1)).toContainText('$210');
    await expect(page.locator('[data-testid="plan-item"] .what').nth(2)).toContainText('$732.50');

    const acceptCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(3);
    await page.press('2');
    await confirmWithY(
      page,
      ACCEPT,
      `Accept ${EXTRACTION} ($210) for ${PATIENT}? Declines ${CROWN} and ${ROOT_CANAL}.`,
    );
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted ${EXTRACTION} for ${PATIENT}`);
    await waitForCommand(page, acceptCursor, (entry) => entry.ok && entry.requestBody.includes('accept_plan_item'));

    const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
    const chosen = await liveItems();
    assert.deepEqual(
      chosen.map((item) => [item.code, item.status, item.decision?.decision, item.decision?.reason ?? null, item.counted]),
      [
        ['DEMO-CRN', 'declined', 'declined', 'Chose another option', false],
        ['DEMO-EXT', 'accepted', 'accepted', null, true],
        ['DEMO-RCT', 'declined', 'declined', 'Chose another option', false],
      ],
    );
    await expect(page.getByTestId('plan-item')).toHaveCount(3);
    assert.deepEqual(
      (await page.evalScript(`Array.from(document.querySelectorAll('[data-testid="plan-item"]')).map((row) => row.getAttribute('data-state'))`)).result,
      ['declined', 'accepted', 'declined'],
    );
    const declinedOn = shortDate(today).replace(/, \d+$/, '');
    assert.deepEqual(await texts('plan-declined'), [
      `Declined ${declinedOn} · Chose another option`,
      `Declined ${declinedOn} · Chose another option`,
    ]);
    assert.deepEqual(await texts('plan-option'), [
      'Option · not in the totals · expected longevity 15 years',
      'Option · in the totals',
      'Option · not in the totals · expected longevity 8 years',
    ]);
    await expect(page.getByTestId('plan-footer').locator('[data-key="unaccepted"]')).toHaveText(
      'Total $210 · Accepted $210 · Deferred $0 · Unaccepted $0',
    );
  }, (cursor) => [() => undoWrites(page, cursor), () => undoPlanVersionsNewestFirst()]));
});
