import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { after, beforeEach, it } from 'node:test';

import type {
  ChartCommandRequest,
  ChartCommandResult,
  ChartStatePayload,
  CoreCommandPayload,
  LayerPayload,
  PerioExamPayload,
  ToothStatePayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard, type FetchEntry } from './browser.ts';
import {
  chartIdOf,
  delay,
  pageJson,
  requestJson,
  settleAndUndo,
  signInClinician,
  typeText,
  waitForCommand,
} from './chart.ts';
import { waitDeadline } from './deadline.ts';

const UNDO_REASON = 'Undone from the chart quick line';
const SURFACE_KEYS = ['mesial', 'occlusal_incisal', 'distal', 'buccal_facial', 'lingual'] as const;
const BLANK_TOOTH = { presence: 'erupted', missing_reason: null, layers: [], surfaces: {} };
const POST_TIMEOUT_MS = waitDeadline();

type LayerFact = { kind: string; legend: string; material: string | null; alloy: string | null };
type ToothFact = {
  presence: string;
  missing_reason: string | null;
  layers: LayerFact[];
  surfaces: Record<string, LayerFact[]>;
};
type ChartFacts = { teeth: Record<string, ToothFact> };
type TargetFact = {
  numbering_system: string | null;
  tooth: string | null;
  surfaces: string | null;
  region_kind: string | null;
  region: string | null;
};
type FindingInputFact = {
  chart_id: string;
  finding_type: string;
  observed_on: string;
  target: TargetFact;
  material: string | null;
  alloy: string | null;
  label: string | null;
  missing_reason: string | null;
};
type PlanItemFact = {
  procedure_code_id: string;
  phase: number;
  target: TargetFact;
  material: string | null;
  alloy: string | null;
};
type PerioEntryFact = {
  teeth: { first: number; last: number };
  sites: string[];
  depth_mm: number | null;
  bleeding: boolean | null;
};
type StepFact = {
  lines: string[];
  payload:
    | { command: 'record_finding'; input: FindingInputFact }
    | { command: 'plan_items'; items: PlanItemFact[] }
    | { command: 'record_perio_readings'; input: { chart_id: string; exam_on: string; entries: PerioEntryFact[] } }
    | { command: 'undo'; undone_command_id: string; reason: string };
};
type PerioFacts = {
  site_count: number;
  readings: Array<{
    teeth: [number, number];
    sites: string[];
    depth_mm: number | null;
    bleeding: boolean;
  }>;
};
type VariantFact = {
  name: string;
  setup: StepFact[];
  steps: StepFact[];
  chart_state?: ChartFacts;
  chart_state_after_setup?: ChartFacts;
  perio?: PerioFacts;
};
type TaskFact = { number: number; variants: VariantFact[] };
type Fixture = { tasks: TaskFact[] };
type Posted = { commandId: string; commandIds: string[]; command: CoreCommandPayload };
type SiteFact = { tooth: number; site: string; depth_mm: number | null; bleeding: boolean };

const fixture = JSON.parse(
  readFileSync(new URL('../../tests/fixtures/usability_nine.json', import.meta.url), 'utf8'),
) as Fixture;

const page = new Browser('prakari-usability-nine', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    const problems: unknown[] = [];
    try {
      await guard(page, name, run);
    } catch (error) {
      problems.push(error);
    }
    try {
      await settleAndUndo(page, []);
    } catch (error) {
      problems.push(error);
    }
    if (problems.length === 1) throw problems[0];
    if (problems.length > 1) {
      throw new Error(problems.map((error) => (error instanceof Error ? error.message : String(error))).join('\n'));
    }
  });
}

function taskOf(number: number): TaskFact {
  const found = fixture.tasks.find((task) => task.number === number);
  if (found === undefined) throw new Error(`fixture task ${number} is missing`);
  return found;
}

function onlyVariant(number: number): VariantFact {
  const variant = taskOf(number).variants[0];
  if (variant === undefined) throw new Error(`fixture task ${number} has no variant`);
  return variant;
}

function variantNamed(number: number, name: string): VariantFact {
  const variant = taskOf(number).variants.find((item) => item.name === name);
  if (variant === undefined) throw new Error(`fixture task ${number} has no variant ${name}`);
  return variant;
}

function stepAt(variant: VariantFact, index: number): StepFact {
  const step = variant.steps[index];
  if (step === undefined) throw new Error(`${variant.name} has no step ${index}`);
  return step;
}

function setupAt(variant: VariantFact): StepFact {
  const step = variant.setup[0];
  if (step === undefined) throw new Error(`${variant.name} has no setup`);
  return step;
}

function lineOf(step: StepFact): string {
  const line = step.lines[0];
  if (line === undefined) throw new Error('fixture step has no line');
  return line;
}

function chartFacts(variant: VariantFact, which: 'chart_state' | 'chart_state_after_setup'): ChartFacts {
  const facts = variant[which];
  if (facts === undefined) throw new Error(`${variant.name} has no ${which}`);
  return facts;
}

function perioFacts(variant: VariantFact): PerioFacts {
  if (variant.perio === undefined) throw new Error(`${variant.name} has no perio`);
  return variant.perio;
}

function findingInput(step: StepFact): FindingInputFact {
  if (step.payload.command !== 'record_finding') throw new Error(step.payload.command);
  return step.payload.input;
}

function perioExamInput(step: StepFact): { entries: PerioEntryFact[] } {
  if (step.payload.command !== 'record_perio_readings') throw new Error(step.payload.command);
  return step.payload.input;
}

function undoReason(step: StepFact): string {
  if (step.payload.command !== 'undo') throw new Error(step.payload.command);
  return step.payload.reason;
}

function layerFact(layer: LayerPayload): LayerFact {
  return { kind: layer.kind, legend: layer.legend, material: layer.material, alloy: layer.alloy };
}

function toothFact(tooth: ToothStatePayload): ToothFact {
  const surfaces: Record<string, LayerFact[]> = {};
  for (const key of SURFACE_KEYS) {
    const layers = tooth.surfaces[key].map(layerFact);
    if (layers.length > 0) surfaces[key] = layers;
  }
  return {
    presence: tooth.presence.kind,
    missing_reason: tooth.presence.kind === 'missing' ? tooth.presence.reason : null,
    layers: tooth.layers.map(layerFact),
    surfaces,
  };
}

function assertChartFacts(state: ChartStatePayload, facts: ChartFacts, context: string) {
  for (const tooth of state.teeth) {
    if (!/^\d+$/.test(tooth.tooth)) continue;
    const expected = facts.teeth[tooth.tooth] ?? BLANK_TOOTH;
    assert.deepEqual(toothFact(tooth), expected, `${context}: tooth ${tooth.tooth}`);
  }
  for (const designation of Object.keys(facts.teeth)) {
    assert.equal(
      state.teeth.some((tooth) => tooth.tooth === designation),
      true,
      `${context}: tooth ${designation} is not in the chart state`,
    );
  }
}

function expandedPerio(facts: PerioFacts): SiteFact[] {
  const sites: SiteFact[] = [];
  for (const group of facts.readings) {
    const [first, last] = group.teeth;
    for (let tooth = first; tooth <= last; tooth += 1) {
      for (const site of group.sites) {
        sites.push({ tooth, site, depth_mm: group.depth_mm, bleeding: group.bleeding });
      }
    }
  }
  return sites;
}

function assertPerio(exam: PerioExamPayload | null, facts: PerioFacts, context: string) {
  assert.notEqual(exam, null, context);
  if (exam === null) return;
  const expected = expandedPerio(facts);
  assert.equal(expected.length, facts.site_count, `${context}: fixture site count`);
  const actual = exam.sites.map((site) => ({
    tooth: site.tooth,
    site: site.site,
    depth_mm: site.depth_mm,
    bleeding: site.bleeding,
  }));
  const order = (left: SiteFact, right: SiteFact) => left.tooth - right.tooth || left.site.localeCompare(right.site);
  assert.deepEqual([...actual].sort(order), [...expected].sort(order), context);
}

function expectFinding(posted: CoreCommandPayload, expected: FindingInputFact, chartId: string, asOf: string) {
  if (posted.command !== 'record_finding') {
    assert.equal(posted.command, 'record_finding');
    return;
  }
  assert.equal(posted.input.chart_id, chartId);
  assert.equal(posted.input.finding_type, expected.finding_type);
  assert.equal(posted.input.observed_on, asOf);
  assert.deepEqual(posted.input.target, expected.target);
  assert.equal(posted.input.material, expected.material);
  assert.equal(posted.input.alloy, expected.alloy);
  assert.equal(posted.input.label, expected.label);
  assert.equal(posted.input.missing_reason, expected.missing_reason);
}

function expectPerioExam(posted: CoreCommandPayload, entries: PerioEntryFact[], chartId: string, asOf: string) {
  if (posted.command !== 'record_perio_readings') {
    assert.equal(posted.command, 'record_perio_readings');
    return;
  }
  assert.equal(posted.input.chart_id, chartId);
  assert.equal(posted.input.exam_on, asOf);
  assert.deepEqual(posted.input.entries, entries);
}

function expectUndo(posted: CoreCommandPayload, undoneId: string, reason: string) {
  if (posted.command !== 'undo') {
    assert.equal(posted.command, 'undo');
    return;
  }
  assert.equal(posted.undone_command_id, undoneId);
  assert.equal(posted.reason, reason);
}

function postedFrom(entry: FetchEntry): Posted {
  if (!entry.ok) {
    assert.equal(entry.status, 200, entry.responseBody);
    throw new Error(entry.responseBody);
  }
  const body = requestJson<ChartCommandRequest>(entry);
  const command = body.commands[0];
  if (command === undefined) throw new Error('chart post had no command');
  assert.equal(body.commands.length, 1);
  const result = JSON.parse(entry.responseBody) as ChartCommandResult;
  return { commandId: result.command_id, commandIds: result.command_ids, command };
}

function recordedIds(posted: Posted): string[] {
  return posted.commandIds.length > 0 ? posted.commandIds : [posted.commandId];
}

async function waitForChartId(): Promise<string> {
  const deadline = Date.now() + POST_TIMEOUT_MS;
  let href = '';
  while (Date.now() < deadline) {
    const id = await chartIdOf(page);
    if (id !== '') return id;
    href = await page.evaluate(() => window.location.href);
    await delay(50);
  }
  throw new Error(`chart did not open, url ${href}`);
}

async function openChartBySearch(query: string): Promise<string> {
  await signInClinician(page);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.pressText(query);
  const row = page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(query, 'i') });
  await expect(row).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await page.press('c');
  const chartId = await waitForChartId();
  assert.match(await page.evaluate(() => window.location.href), /#chart=/);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toBeVisible();
  return chartId;
}

async function readState(chartId: string): Promise<ChartStatePayload> {
  const versionResponse = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/plan-version`);
  assert.equal(versionResponse.ok, true);
  const version = versionResponse.body as { version_id: string | null };
  const query =
    version.version_id === null
      ? ''
      : `?${new URLSearchParams({ plan_version_id: version.version_id, plan_view: 'current' }).toString()}`;
  const stateResponse = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/state${query}`);
  assert.equal(stateResponse.ok, true);
  return stateResponse.body as ChartStatePayload;
}

async function readPerio(chartId: string): Promise<PerioExamPayload | null> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  return response.body as PerioExamPayload | null;
}

async function expectBlank(chartId: string) {
  assertChartFacts(await readState(chartId), { teeth: {} }, 'before');
}

async function undoCommands(chartId: string, ids: string[]) {
  for (const id of [...ids].reverse()) {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'undo', undone_command_id: id, reason: UNDO_REASON }],
      },
    });
    const detail = typeof response.body === 'string' ? response.body : JSON.stringify(response.body);
    assert.equal(response.ok, true, detail);
  }
}

async function enterLine(line: string, ids: string[]): Promise<Posted> {
  const quickLine = page.getByTestId('quick-line');
  await quickLine.focus();
  await typeText(page, quickLine, line);
  const cursor = await page.fetchCursor();
  await quickLine.press('Enter');
  const entry = await waitForCommand(page, cursor);
  const posted = postedFrom(entry);
  ids.push(...recordedIds(posted));
  await expect(quickLine).toHaveValue('');
  return posted;
}

async function selectTooth(tooth: string) {
  await page.getByTestId(`tooth-${tooth}`).click();
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', tooth);
}

async function postMenu(rows: readonly string[], ids: string[], surfaces: readonly string[] = []): Promise<Posted> {
  await page.getByTestId('chart-menu').click();
  await expect(page.getByTestId('command-menu')).toBeVisible();
  const parents = surfaces.length > 0 ? rows : rows.slice(0, -1);
  for (const id of parents) await page.getByTestId(`menu-row-${id}`).click();
  if (surfaces.length === 0) {
    const leaf = rows[rows.length - 1];
    if (leaf === undefined) throw new Error('menu path is empty');
    const cursor = await page.fetchCursor();
    await page.getByTestId(`menu-row-${leaf}`).click();
    const entry = await waitForCommand(page, cursor);
    const posted = postedFrom(entry);
    ids.push(...recordedIds(posted));
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    return posted;
  }
  for (const surface of surfaces) {
    const row = page.getByTestId(`menu-row-${surface}`);
    await row.click();
    await expect(row).toHaveAttribute('aria-pressed', 'true');
  }
  const cursor = await page.fetchCursor();
  await page.getByTestId('chart').press('Enter');
  const entry = await waitForCommand(page, cursor);
  const posted = postedFrom(entry);
  ids.push(...recordedIds(posted));
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  return posted;
}

async function openPerioTab() {
  await page.getByTestId('perio-tab').click();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toHaveAttribute('data-perio', 'true');
}

async function mouseFinding(
  query: string,
  taskNumber: number,
  tooth: string,
  rows: readonly string[],
  surfaces: readonly string[] = [],
) {
  const variant = onlyVariant(taskNumber);
  const step = stepAt(variant, 0);
  let chartId = '';
  const ids: string[] = [];
  try {
    chartId = await openChartBySearch(query);
    await expectBlank(chartId);
    await selectTooth(tooth);
    const posted = await postMenu(rows, ids, surfaces);
    const state = await readState(chartId);
    expectFinding(posted.command, findingInput(step), chartId, state.as_of);
    assertChartFacts(state, chartFacts(variant, 'chart_state'), variant.name);
  } finally {
    if (chartId !== '') await undoCommands(chartId, ids);
  }
}

async function undoAmalgam(query: string) {
  const variant = variantNamed(9, 'last entry by the user is undone');
  const setup = setupAt(variant);
  const step = stepAt(variant, 0);
  let chartId = '';
  const ids: string[] = [];
  try {
    chartId = await openChartBySearch(query);
    await expectBlank(chartId);
    const created = await enterLine(lineOf(setup), ids);
    const placed = await readState(chartId);
    expectFinding(created.command, findingInput(setup), chartId, placed.as_of);
    assertChartFacts(placed, chartFacts(variant, 'chart_state_after_setup'), 'after setup');
    const glyph = page.getByTestId('surface-14-M');
    await expect(glyph).toHaveCount(1);
    await expect(glyph).toHaveAttribute('data-kind', 'restoration');
    await expect(glyph).toHaveAttribute('data-shade', 'dark');
    assert.ok(await glyph.attribute('data-entry'));
    const posted = await enterLine(lineOf(step), []);
    ids.length = 0;
    expectUndo(posted.command, created.commandId, undoReason(step));
    assertChartFacts(await readState(chartId), chartFacts(variant, 'chart_state'), variant.name);
    await expect(glyph).toHaveCount(0);
  } finally {
    if (chartId !== '') await undoCommands(chartId, ids);
  }
}

test('Condition, Caries, then surfaces M O D records MOD caries on tooth 2, and Existing, Restoration, Amalgam then M and O records an MO amalgam on tooth 14', async () => {
  await mouseFinding('Mbeki', 2, '2', ['record.condition', 'record.condition.caries'], ['M', 'O', 'D']);
  await mouseFinding('Hollis', 3, '14', ['record.existing', 'record.existing.restoration', 'record.existing.restoration.amalgam'], ['M', 'O']);
});

test('the perio menu DB, B, MB then Bleeding records bleeding on tooth 12 buccal', async () => {
  const variant = onlyVariant(8);
  const step = stepAt(variant, 0);
  let chartId = '';
  const ids: string[] = [];
  try {
    chartId = await openChartBySearch('Haugen');
    await expectBlank(chartId);
    assert.equal(await readPerio(chartId), null);
    await selectTooth('12');
    await openPerioTab();
    const posted = await postMenu(['record.buccal', 'record.buccal.bleeding'], ids);
    const state = await readState(chartId);
    expectPerioExam(posted.command, perioExamInput(step).entries, chartId, state.as_of);
    assertPerio(await readPerio(chartId), perioFacts(variant), variant.name);
  } finally {
    if (chartId !== '') await undoCommands(chartId, ids);
  }
});

test('typing delete 14 mo amalgam undoes the MO amalgam on tooth 14', async () => {
  await undoAmalgam('Delacroix');
});
