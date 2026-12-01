import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { localDateOf } from '../src/lib/menu/notes.ts';
import { localDateTime, longDate, shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, DENTIST_ID, firstOfficeId, openChartAsClinician, openMarisolAsClinician, pageJson, PROCEDURE_PROVIDER } from './chart.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, answerSections, chooseNote, confirmWithY, liveNotes, liveNoteWith, openNoteMenu } from './notes.ts';

const page = new Browser('prakari-chart-past-panel', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const TOOTH = '14';

async function setEntryDate(date: string): Promise<void> {
  await pressSequence(page, ['Control+k', 'v', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Entry date');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), date);
  await page.press('Enter');
  await expect(page.getByTestId('entry-date')).toHaveValue(date);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

async function recordLine(line: string, preview: string): Promise<void> {
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: ${preview}`);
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

async function viewDay(date: string): Promise<void> {
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), `@${date}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${date}`);
  await page.press('Enter');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', date);
}

async function arrowToTooth(): Promise<void> {
  for (let step = 0; step < Number(TOOTH); step += 1) await page.press('ArrowRight');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText(`Tooth ${TOOTH}`);
}

function panelRows(column: string) {
  return page.locator(`[data-testid="tooth-panel-${column}"] [data-testid="tooth-panel-row"]`);
}

async function focusedTestId(): Promise<string> {
  return (await page.evaluate(() => document.activeElement?.getAttribute('data-testid'))) ?? '';
}

async function focusChartSurface(): Promise<void> {
  if ((await page.getByTestId('chart-toast').count()) > 0) {
    await page.press('Escape');
    await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  }
  if ((await focusedTestId()) === 'quick-line') await page.press('Escape');
  for (let step = 0; step < 20 && (await focusedTestId()) !== 'chart'; step += 1) await page.press('Shift+Tab');
  await expect(page.getByTestId('chart')).toBeFocused();
}

async function listedHistoryDates(): Promise<string[]> {
  await focusChartSurface();
  for (let step = 0; step < 20 && (await focusedTestId()) !== 'chart-history'; step += 1) await page.press('Tab');
  await expect(page.getByTestId('chart-history')).toBeFocused();
  await page.press('ArrowDown');
  await expect(page.getByTestId('chart-history-menu')).toBeVisible();
  const stops = page.getByTestId('timeline-stop');
  const count = await stops.count();
  const dates: string[] = [];
  for (let index = 0; index < count; index += 1) dates.push((await stops.nth(index).attribute('data-date')) ?? '');
  await page.press('Escape');
  await expect(page.getByTestId('chart-history-menu')).toHaveCount(0);
  await focusChartSurface();
  return dates;
}

async function replacePrefilled(title: string, previous: string, next: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await expect(page.getByTestId('menu-filter')).toHaveValue(previous);
  for (let index = 0; index < previous.length; index += 1) await page.press('Backspace');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  let value = '';
  for (const character of next) {
    await page.press(character === ' ' ? 'Space' : character);
    value += character;
    await expect(page.getByTestId('menu-filter')).toHaveValue(value);
  }
  await page.press('Enter');
}

type HistoryDate = { kind: string; service_date: string; code: string; description: string };

async function historyOn(chartId: string, asOf: string | null): Promise<HistoryDate[]> {
  const path = asOf === null ? `/api/charts/${chartId}/state` : `/api/charts/${chartId}/state?as_of=${asOf}`;
  const response = await pageJson(page, path);
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return (response.body as { history_dates: HistoryDate[] }).history_dates;
}

const EARLIER_NOTE = 'Tooth 14 occlusal amalgam sound on recheck. No sensitivity to cold. Continue to monitor.';
const TODAY_NOTE = 'Patient arrived for crown prep. Blood pressure reviewed before anaesthetic.';
const CORRECTED_LINE = 'Amalgam rechecked and replaced';

async function assertPanelRows(expected: ReadonlyArray<readonly [string, string]>): Promise<void> {
  const rows = page.getByTestId('tooth-panel-row');
  await expect(rows).toHaveCount(expected.length);
  for (const [index, [state, text]] of expected.entries()) {
    await expect(rows.nth(index)).toHaveAttribute('data-state', state);
    await expect(rows.nth(index)).toHaveText(text);
  }
}

test('on a past day the tooth panel lists entries dated on or before that day and no plan item, hides a note written after that day in the panel and the Last notes card, and the history list still offers every date', async () => {
  await openChartAsClinician(page, 'Felix Okonkwo-Bell');
  await expect(page.getByTestId('chart-patient')).toHaveText('Felix Okonkwo-Bell');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const before = shiftDate(today, -3);
  const on = shiftDate(today, -2);
  const after = shiftDate(today, -1);
  assert.equal(on >= '2026-01-01', true);
  assert.equal(after < today, true);
  const crown = `${before} · Crown · Gold`;
  const rootCanal = `${on} · DEMO-RCT Root canal · ${PROCEDURE_PROVIDER}`;
  const fracture = `${after} · Fracture`;
  const plan = 'PLANNED · DEMO-EXT Extraction';
  const todayRows = [
    ['existing', crown],
    ['completed', rootCanal],
    ['planned', plan],
    ['condition', fracture],
  ] as const;
  const pastRows = [
    ['existing', crown],
    ['completed', rootCanal],
  ] as const;

  await page.startKeyboardOnly();
  await arrowToTooth();
  await expect(page.getByTestId('tooth-panel-row')).toHaveCount(0);

  await setEntryDate(before);
  await recordLine(`e ${TOOTH} crown gold`, `Existing gold crown #${TOOTH}`);
  await setEntryDate(on);
  await recordLine(`d ${TOOTH} rc`, `Done root canal #${TOOTH}`);
  await setEntryDate(after);
  await recordLine(`c ${TOOTH} fracture`, `Fracture #${TOOTH}`);
  await recordLine(`${TOOTH} x`, `Plan extraction #${TOOTH}`);

  await focusChart();
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
  await assertPanelRows(todayRows);
  await expect(panelRows('completed')).toHaveText(rootCanal);

  await viewDay(on);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
  await assertPanelRows(pastRows);
  await expect(panelRows('completed')).toHaveText(rootCanal);
  await expect(panelRows('planned')).toHaveCount(0);
  await expect(page.getByTestId('tooth-panel-planned')).toContainText('None');
  await expect(panelRows('condition')).toHaveCount(0);
  await expect(page.getByTestId('tooth-panel-condition')).toContainText('None');

  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
  await assertPanelRows(todayRows);

  const noteLine = 'Still listed after the viewed day';
  await openNoteMenu(page, 'w');
  await answerSections(page, { S: noteLine });
  await confirmWithY(page, 'Save note', `Save note for Felix Okonkwo-Bell, ${PROCEDURE_PROVIDER}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note saved');
  const written = await liveNoteWith(page, noteLine);
  const offices = await pageJson(page, '/api/offices');
  assert.equal(offices.ok, true);
  const zone = (offices.body as Array<{ timezone: string }>)[0]?.timezone ?? '';
  assert.notEqual(zone, '');
  const notedOn = localDateOf(zone, written.recorded_at);
  assert.equal(notedOn > on, true);
  await expect(panelRows('note')).toHaveText(`${notedOn} · S: ${noteLine}`);
  await expect(page.getByTestId('notes-more')).toHaveText('1 note');
  await expect(page.getByTestId('note-text')).toHaveText(`S: ${noteLine}`);
  assert.deepEqual(await listedHistoryDates(), [today, after, on, before]);

  await viewDay(on);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
  await expect(panelRows('note')).toHaveCount(0);
  await expect(page.getByTestId('tooth-panel-note')).toContainText('None');
  await expect(page.getByTestId('notes-empty')).toHaveText('No notes recorded.');
  await expect(page.getByTestId('note-text')).toHaveCount(0);
  assert.deepEqual(await listedHistoryDates(), [today, after, on, before]);

  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(panelRows('note')).toHaveText(`${notedOn} · S: ${noteLine}`);
  await expect(page.getByTestId('note-text')).toHaveText(`S: ${noteLine}`);
});

test('a note written before the viewed day and corrected after it shows its earlier text then and its corrected text today', async () => {
  await openMarisolAsClinician(page);
  const original = await liveNoteWith(page, 'occlusal amalgam');
  assert.equal(original.body, EARLIER_NOTE);
  assert.equal(original.revisions[0]?.body, EARLIER_NOTE);
  assert.ok(original.signed);
  const todayNote = (await liveNotes(page)).find((item) => item.body === TODAY_NOTE);
  assert.ok(todayNote);
  const offices = await pageJson(page, '/api/offices');
  assert.equal(offices.ok, true);
  const zone = (offices.body as Array<{ timezone: string }>)[0]?.timezone ?? '';
  assert.notEqual(zone, '');
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  const originalOn = localDateOf(zone, original.revisions[0].recorded_at);
  const stopResponse = await pageJson(page, `/api/charts/${await chartIdOf(page)}/stops`);
  assert.equal(stopResponse.ok, true);
  const viewed =
    (stopResponse.body as Array<{ date: string }>)
      .map((stop) => stop.date)
      .filter((date) => date > originalOn && date < today)
      .sort()
      .at(-1) ?? '';
  assert.notEqual(viewed, '');
  assert.equal(originalOn <= viewed, true);
  assert.equal(viewed < today, true);
  const signed = `Signed by ${original.signed.signer_name} · ${localDateTime(zone, original.signed.signed_at)}`;

  await page.startKeyboardOnly();
  await openNoteMenu(page, 'c');
  await chooseNote(page, 'Note to correct', 'occlusal amalgam');
  await answer(page, 'Reason', 'Wrong tooth charted');
  await replacePrefilled('Subjective', EARLIER_NOTE, CORRECTED_LINE);
  await answer(page, 'Objective', '');
  await answer(page, 'Assessment', '');
  await answer(page, 'Plan', '');
  await confirmWithY(page, 'Save correction', 'Save correction for Marisol Vega?');
  await expect(page.getByTestId('menu-title')).toHaveText('Sign corrected note');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const corrected = await liveNoteWith(page, CORRECTED_LINE);
  const correctedOn = localDateOf(zone, corrected.recorded_at);
  assert.equal(correctedOn > viewed, true);
  assert.equal(corrected.body, `S: ${CORRECTED_LINE}`);

  await arrowToTooth();
  await expect(panelRows('note')).toHaveText(`${correctedOn} · S: ${CORRECTED_LINE}`);
  await expect(page.getByTestId('notes-more')).toHaveText('Newest of 2 notes');
  await expect(page.getByTestId('note')).toHaveAttribute('data-note-id', todayNote.id);
  await expect(page.getByTestId('note-text')).toHaveText(TODAY_NOTE);

  await viewDay(viewed);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', viewed);
  await expect(panelRows('note')).toHaveText(`${originalOn} · ${EARLIER_NOTE}`);
  await expect(page.getByTestId('notes-more')).toHaveText('1 note');
  await expect(page.getByTestId('note')).toHaveAttribute('data-note-id', original.id);
  await expect(page.getByTestId('note')).toHaveAttribute('data-signed', 'true');
  await expect(page.getByTestId('note-text')).toHaveText(EARLIER_NOTE);
  await expect(page.getByTestId('note-signed')).toHaveText(signed);

  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(panelRows('note')).toHaveText(`${correctedOn} · S: ${CORRECTED_LINE}`);
  await expect(page.getByTestId('notes-more')).toHaveText('Newest of 2 notes');
  await expect(page.getByTestId('note-text')).toHaveText(TODAY_NOTE);
});

test('on a past view write, sign and correct open no menu and show the read-only sentence', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('[');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  const earlier = (await page.getByTestId('chart-history').attribute('data-date')) ?? '';
  const readOnly = `Viewing ${longDate(earlier)} · read-only`;
  await expect(page.getByTestId('chart-readonly')).toHaveText(readOnly);
  for (const letter of ['w', 's', 'c'] as const) {
    await openNoteMenu(page, letter);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('chart-status')).toHaveText(readOnly);
  }
});

test('on a past view the mouth history omits a procedure dated after that day and lists it again today', async () => {
  await openMarisolAsClinician(page);
  const chartId = await chartIdOf(page);
  const dates = await historyOn(chartId, null);
  const earliest = dates.reduce((left, right) => (left.service_date <= right.service_date ? left : right));
  const later = dates.filter((item) => item.service_date > earliest.service_date);
  const onThatDay = dates.filter((item) => item.service_date <= earliest.service_date);
  assert.equal(later.length > 0, true);
  assert.deepEqual(await historyOn(chartId, earliest.service_date), onThatDay);
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  for (const item of dates) {
    await expect(panelRows(item.kind)).toHaveText(`${item.service_date} · ${item.code} ${item.description}`);
  }

  await page.startKeyboardOnly();
  await viewDay(earliest.service_date);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', earliest.service_date);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  const pastKinds = await page.evaluate(() =>
    [...document.querySelectorAll('[data-testid="tooth-panel"] .column')].map((element) => element.getAttribute('data-testid')),
  );
  assert.deepEqual(
    pastKinds,
    onThatDay.map((item) => `tooth-panel-${item.kind}`),
  );
  for (const item of onThatDay) {
    await expect(panelRows(item.kind)).toHaveText(`${item.service_date} · ${item.code} ${item.description}`);
  }
  for (const item of later) await expect(page.getByTestId(`tooth-panel-${item.kind}`)).toHaveCount(0);

  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  for (const item of dates) {
    await expect(panelRows(item.kind)).toHaveText(`${item.service_date} · ${item.code} ${item.description}`);
  }
});

const SELECT_A_TOOTH = 'Select a tooth (arrows, or a digit) to see what is behind each symbol.';
const PROPHY_CODE = 'DEMO-PROPHY';
const PROPHY_DESCRIPTION = 'Prophylaxis';

async function recordProphyOn(chartId: string, serviceDate: string): Promise<void> {
  const catalog = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
  assert.equal(catalog.ok, true, JSON.stringify(catalog.body));
  const code = (catalog.body as { codes: Array<{ id: string; code: string }> }).codes.find((entry) => entry.code === PROPHY_CODE);
  assert.ok(code, `no ${PROPHY_CODE} in the demo`);
  const visit = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/today-visit`);
  assert.equal(visit.ok, true, JSON.stringify(visit.body));
  const booked = visit.body as { office_id: string; provider_segments: Array<{ role: string; provider_id: string }> } | null;
  const providerId = booked?.provider_segments.find((segment) => segment.role === 'dentist')?.provider_id ?? DENTIST_ID;
  const officeId = booked?.office_id || (await firstOfficeId(page));
  const recorded = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_completed_procedure',
          input: {
            chart_id: chartId,
            procedure_code_id: code.id,
            service_date: serviceDate,
            provider_id: providerId,
            office_id: officeId,
            target: { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null },
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(recorded.ok, true, JSON.stringify(recorded.body));
}

async function reopenChart(chartId: string): Promise<void> {
  await page.evalScript('location.hash = ""');
  await expect(page.getByTestId('quick-line')).toHaveCount(0);
  await page.evalScript(`location.hash = ${JSON.stringify(`#chart=${chartId}`)}`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await expect(page.getByTestId('odontogram')).toBeVisible();
}

test('on a past view with no history kind on or before that day the panel shows the select-a-tooth prompt and no Mouth title, and today lists the mouth columns', async () => {
  await openChartAsClinician(page, 'Felix Okonkwo-Bell');
  await expect(page.getByTestId('chart-patient')).toHaveText('Felix Okonkwo-Bell');
  const chartId = await chartIdOf(page);
  assert.deepEqual(await historyOn(chartId, null), []);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth');
  await expect(page.getByTestId('tooth-panel-empty')).toHaveText(SELECT_A_TOOTH);
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const past = shiftDate(today, -4);
  assert.equal(past < today, true);

  await page.startKeyboardOnly();
  await setEntryDate(past);
  await recordLine(`c ${TOOTH} fracture`, `Fracture #${TOOTH}`);
  await setEntryDate(today);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  await recordProphyOn(chartId, today);
  await reopenChart(chartId);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  const dates = await historyOn(chartId, null);
  assert.deepEqual(
    dates.map((item) => [item.kind, item.service_date, item.code, item.description]),
    [['prophy', today, PROPHY_CODE, PROPHY_DESCRIPTION]],
  );
  assert.deepEqual(await historyOn(chartId, past), []);
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  await expect(panelRows('prophy')).toHaveText(`${today} · ${PROPHY_CODE} ${PROPHY_DESCRIPTION}`);

  await focusChartSurface();
  await viewDay(past);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', past);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth');
  await expect(page.getByTestId('tooth-panel-empty')).toHaveText(SELECT_A_TOOTH);
  await expect(page.locator('[data-testid="tooth-panel"] .column')).toHaveCount(0);
  await expect(page.getByTestId('tooth-panel-prophy')).toHaveCount(0);

  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  await expect(panelRows('prophy')).toHaveText(`${today} · ${PROPHY_CODE} ${PROPHY_DESCRIPTION}`);
});

test('on a past view the mouth lists the earlier procedure of a kind when a later one exists and today lists the later one', async () => {
  await openChartAsClinician(page, 'Felix Okonkwo-Bell');
  await expect(page.getByTestId('chart-patient')).toHaveText('Felix Okonkwo-Bell');
  const chartId = await chartIdOf(page);
  const today = (await page.getByTestId('chart-history').attribute('data-today')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const earlier = shiftDate(today, -10);
  const between = shiftDate(today, -5);
  assert.equal(earlier < between, true);
  assert.equal(between < today, true);
  await recordProphyOn(chartId, earlier);
  await recordProphyOn(chartId, today);
  await reopenChart(chartId);
  const earlierRow: HistoryDate = { kind: 'prophy', service_date: earlier, code: PROPHY_CODE, description: PROPHY_DESCRIPTION };
  const laterRow: HistoryDate = { kind: 'prophy', service_date: today, code: PROPHY_CODE, description: PROPHY_DESCRIPTION };
  assert.deepEqual(await historyOn(chartId, between), [earlierRow]);
  assert.deepEqual(await historyOn(chartId, earlier), [earlierRow]);
  assert.deepEqual(await historyOn(chartId, null), [laterRow]);
  await page.startKeyboardOnly();
  await focusChartSurface();
  await viewDay(earlier);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', earlier);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  await expect(page.locator('[data-testid="tooth-panel"] .column')).toHaveCount(1);
  await expect(panelRows('prophy')).toHaveText(`${earlier} · ${PROPHY_CODE} ${PROPHY_DESCRIPTION}`);
  await viewDay(today);
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('tooth-panel-title')).toHaveText('Mouth');
  await expect(page.locator('[data-testid="tooth-panel"] .column')).toHaveCount(1);
  await expect(panelRows('prophy')).toHaveText(`${today} · ${PROPHY_CODE} ${PROPHY_DESCRIPTION}`);
});
