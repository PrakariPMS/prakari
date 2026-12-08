import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach, it } from 'node:test';

import type { ChartEntryPayload, DocumentPayload, OfficeProviderPayload } from '../src/lib/api/types.ts';
import { recallDay } from '../src/lib/chart/banner.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  commandPostsSince,
  dropChartRecord,
  firstOfficeId,
  officeLocal,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-images-attach', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

const MARISOL = 'Marisol Vega';
const NO_FILES_PATIENT = 'Owen Mbeki';
const NO_FILES_SENTENCE = "No new files in the patient's folder.";
const MISSING_FILE_SENTENCE = "The file is not in the patient's folder or cannot be read. Check the document share.";
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);
const OPEN_FILE_MENU = ['Control+Space', 'r', 'i'];

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'the runner gives each worker a demo share directory');
  return directory;
}

let fileSerial = 0;

function placeFile(chartId: string, kind: string): string {
  fileSerial += 1;
  const name = `${kind}-${process.pid}-${fileSerial}.png`;
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), PNG_BYTES);
  return name;
}

function removeFile(chartId: string, name: string): void {
  rmSync(join(shareDirectory(), chartId, name), { force: true });
}

async function liveJson<T>(path: string): Promise<T> {
  const response = await pageJson(page, path);
  assert.equal(response.ok, true, path);
  return response.body as T;
}

const liveFiles = (chartId: string) => liveJson<string[]>(`/api/charts/${chartId}/documents/files`);
const liveDocuments = (chartId: string) => liveJson<DocumentPayload[]>(`/api/charts/${chartId}/documents`);
const liveEntries = (chartId: string) => liveJson<ChartEntryPayload[]>(`/api/charts/${chartId}/entries`);

async function officeToday(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

type VisitSegments = { provider_segments: Array<{ role: string; provider_id: string }> };

async function providersVisitFirst(chartId: string): Promise<OfficeProviderPayload[]> {
  const providers = await liveJson<OfficeProviderPayload[]>(`/api/providers?office_id=${await firstOfficeId(page)}`);
  const visit = await liveJson<VisitSegments>(`/api/charts/${chartId}/today-visit`);
  const segments = visit.provider_segments;
  const visitProviderId = (segments.find((segment) => segment.role === 'dentist') ?? segments[0]).provider_id;
  const first = providers.filter((provider) => provider.id === visitProviderId);
  assert.equal(first.length, 1);
  return [...first, ...providers.filter((provider) => provider.id !== visitProviderId)];
}

type Target = { tooth: string; procedures: ChartEntryPayload[] };

async function toothWithCompletedProcedures(chartId: string): Promise<Target> {
  const completed = (await liveEntries(chartId)).filter(
    (entry) => entry.stream === 'procedure' && entry.status === 'completed' && entry.tooth !== null,
  );
  const teeth = [...new Set(completed.map((entry) => entry.tooth as string))];
  const tooth = teeth.find((candidate) => completed.filter((entry) => entry.tooth === candidate).length > 1) ?? teeth[0];
  assert.ok(tooth, 'the chart has a tooth with a completed procedure');
  const procedures = completed
    .filter((entry) => entry.tooth === tooth)
    .sort((left, right) => right.date.localeCompare(left.date) || right.position - left.position);
  return { tooth, procedures };
}

async function openImageMenu(): Promise<void> {
  await pressSequence(page, OPEN_FILE_MENU);
  await expect(page.getByTestId('menu-title')).toHaveText('File');
}

async function chooseFileByKey(chartId: string, name: string): Promise<void> {
  const files = await liveFiles(chartId);
  const index = files.findIndex((path) => path.endsWith(`/${name}`));
  assert.ok(index >= 0 && index < 9, `${name} is among the first nine files`);
  await page.press(String(index + 1));
}

async function chooseTooth(tooth: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Tooth');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), tooth);
  await page.press('Enter');
}

async function rowLabels(): Promise<string[]> {
  const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  return labels.map((label) => label.trim());
}

async function postedCommands(cursor: number) {
  return commandPostsSince(page, cursor);
}

test('chairside staff file a picked file from the patient folder on a tooth and procedure by keys, and the chart lists it with the chosen tooth, procedure, provider and day', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, MARISOL);
  const name = placeFile(chartId, 'photo');
  const { tooth, procedures } = await toothWithCompletedProcedures(chartId);
  const procedureIndex = procedures.length > 1 ? 1 : 0;
  const procedure = procedures[procedureIndex];
  const providers = await providersVisitFirst(chartId);
  assert.ok(providers.length > 1);
  const provider = providers[1];
  const today = await officeToday();
  const acquiredOn = `${Number(today.slice(0, 4)) - 1}-06-15`;
  const before = await liveDocuments(chartId);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await openImageMenu();
  await chooseFileByKey(chartId, name);
  await expect(page.getByTestId('menu-title')).toHaveText('Kind');
  await page.press('p');
  await chooseTooth(tooth);
  await expect(page.getByTestId('menu-title')).toHaveText('Procedure');
  assert.deepEqual(await rowLabels(), [
    ...procedures.map((entry) => `${entry.label} · #${tooth} · ${recallDay(entry.date, today)}`),
    'None',
  ]);
  await page.press(String(procedureIndex + 1));
  await expect(page.getByTestId('menu-title')).toHaveText('Acquired on');
  await expect(page.getByTestId('menu-filter')).toHaveValue(today);
  for (let count = 0; count < today.length; count += 1) await page.press('Backspace');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), acquiredOn);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  assert.deepEqual(await rowLabels(), providers.map((item) => item.name));
  await page.press('2');
  const cursor = await page.fetchCursor();
  await confirmWithY(
    page,
    'File image',
    `File ${name} for ${MARISOL}: photo, tooth ${tooth}, procedure ${procedure.label}, by ${provider.name}, acquired ${recallDay(acquiredOn, today)}?`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText(`Filed ${name} for ${MARISOL}`);
  await expect(page.getByTestId('chart-undo')).toHaveCount(0);
  assert.equal((await postedCommands(cursor)).filter((entry) => entry.ok).length, 1);
  const after = await liveDocuments(chartId);
  const added = after.filter((document) => !before.some((old) => old.id === document.id));
  assert.equal(added.length, 1);
  assert.deepEqual(
    [added[0].kind, added[0].teeth, added[0].procedure_id, added[0].provider_name, added[0].acquired_on],
    ['photo', [tooth], procedure.id, provider.name, acquiredOn],
  );
  assert.equal((await liveFiles(chartId)).some((path) => path.endsWith(`/${name}`)), false);
});

test('Esc at every step of the image flow posts nothing and leaves the file unregistered', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, MARISOL);
  const name = placeFile(chartId, 'cancel');
  const { tooth } = await toothWithCompletedProcedures(chartId);
  const before = await liveDocuments(chartId);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  const steps: Array<{ title: string; answer: () => Promise<void>; escapes: number }> = [
    { title: 'File', answer: () => chooseFileByKey(chartId, name), escapes: 1 },
    { title: 'Kind', answer: () => page.press('s'), escapes: 1 },
    { title: 'Tooth', answer: () => chooseTooth(tooth), escapes: 1 },
    { title: 'Procedure', answer: () => page.press('n'), escapes: 1 },
    {
      title: 'Acquired on',
      answer: () => page.press('Enter'),
      escapes: 2,
    },
    { title: 'Provider', answer: () => page.press('1'), escapes: 1 },
    { title: 'File image', answer: () => page.press('y'), escapes: 1 },
  ];
  for (let stop = 0; stop < steps.length; stop += 1) {
    await openImageMenu();
    for (const step of steps.slice(0, stop)) {
      await expect(page.getByTestId('menu-title')).toHaveText(step.title);
      await step.answer();
    }
    await expect(page.getByTestId('menu-title')).toHaveText(steps[stop].title);
    for (let count = 0; count < steps[stop].escapes; count += 1) await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await expect(page.getByTestId('chart-status')).toHaveCount(0);
    await assertNoCommandPosts(page, cursor);
  }
  assert.deepEqual(await liveDocuments(chartId), before);
  assert.equal((await liveFiles(chartId)).some((path) => path.endsWith(`/${name}`)), true);
});

test('a patient whose folder holds no new file gets the empty-folder sentence and no further step', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, NO_FILES_PATIENT);
  assert.deepEqual(await liveFiles(chartId), []);
  await openChartAsClinician(page, NO_FILES_PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, OPEN_FILE_MENU);
  await expect(page.getByTestId('chart-status')).toHaveText(NO_FILES_SENTENCE);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await assertNoCommandPosts(page, cursor);
});

test('a file that vanished before the last key is refused with the server sentence and nothing is filed', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, MARISOL);
  const name = placeFile(chartId, 'vanish');
  const before = await liveDocuments(chartId);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await openImageMenu();
  await chooseFileByKey(chartId, name);
  await expect(page.getByTestId('menu-title')).toHaveText('Kind');
  await page.press('o');
  await chooseTooth('8');
  await expect(page.getByTestId('menu-title')).toHaveText('Procedure');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Acquired on');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await expect(page.locator('[data-testid^="menu-row-"] .key').first()).toHaveText('1');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('File image');
  await expect(page.getByTestId('menu-row-confirm').locator('.key')).toHaveText('y');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  removeFile(chartId, name);
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText(MISSING_FILE_SENTENCE);
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  assert.deepEqual(await liveDocuments(chartId), before);
});

test('without chart.record the Image row is dimmed naming it, and no key of the flow reads or posts anything', async () => {
  await signInClinician(page);
  await dropChartRecord(page);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.image')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.image')).toContainText('Needs clinical charting access');
  await page.press('i');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  const touched = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => /documents|\/api\/providers|\/commands/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('without schedule.view at the office the Image row is dimmed naming it, because the provider list needs it, and nothing is read or posted', async () => {
  await signInClinician(page);
  await page.setFetchRules([
    { urlIncludes: '/api/permissions?office_id=', method: 'GET', dropHeldPermission: 'schedule.view' },
  ]);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.image')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.image')).toContainText('Needs schedule access');
  await expect(page.getByTestId('menu-row-record.note')).not.toHaveClass(/dimmed/);
  await page.press('i');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  const touched = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => /documents|\/api\/providers|\/commands/.test(entry.url));
  assert.deepEqual(touched, []);
});
