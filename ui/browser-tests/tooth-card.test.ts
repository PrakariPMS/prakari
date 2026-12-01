import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach } from 'node:test';

import type { ChartEntryPayload, DocumentPayload, OfficeProviderPayload } from '../src/lib/api/types.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  bindChartTests,
  chartIdNamed,
  delay,
  firstOfficeId,
  officeLocal,
  openChartAsClinician,
  pageJson,
  postQuickLine,
  signInClinician,
} from './chart.ts';
import { pressSequence } from './keyboard.ts';

const page = new Browser('prakari-tooth-card', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindChartTests(page);

const MARISOL = 'Marisol Vega';
const TOOTH = '28';
const RADIOGRAPH_NOTICE = 'Reference only. Not for diagnostic use.';
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);
const FORM_BYTES = Buffer.from('Consent form for the extraction of tooth 28\n');

type Fixture = { radiograph: DocumentPayload; form: DocumentPayload; radiographText: string; formText: string };

let fixture: Promise<Fixture> | null = null;

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'the runner gives each worker a demo share directory');
  return directory;
}

async function liveJson<T>(path: string): Promise<T> {
  const response = await pageJson(page, path);
  assert.equal(response.ok, true, path);
  return response.body as T;
}

async function officeToday(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function fileDocument(chartId: string, name: string, bytes: Buffer, fields: Record<string, unknown>): Promise<DocumentPayload> {
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), bytes);
  const files = await liveJson<string[]>(`/api/charts/${chartId}/documents/files`);
  const relativePath = files.find((path) => path.endsWith(`/${name}`));
  assert.ok(relativePath, `${name} is listed among the unregistered files`);
  const before = await liveJson<DocumentPayload[]>(`/api/charts/${chartId}/documents`);
  const posted = await page.request(`/api/charts/${chartId}/commands`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', cookie: `session=${await page.sessionCookie()}` },
    body: JSON.stringify({
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'register_document', relative_path: relativePath, teeth: [TOOTH], ...fields }],
    }),
  });
  assert.equal(posted.ok, true, await posted.text());
  const after = await liveJson<DocumentPayload[]>(`/api/charts/${chartId}/documents`);
  const added = after.filter((document) => !before.some((old) => old.id === document.id));
  assert.equal(added.length, 1);
  return added[0];
}

function monthDay(day: string): string {
  return shortDate(day).replace(/, \d{4}$/, '');
}

function filedDocuments(): Promise<Fixture> {
  fixture ??= (async () => {
    const chartId = await chartIdNamed(page, MARISOL);
    const providers = await liveJson<OfficeProviderPayload[]>(`/api/providers?office_id=${await firstOfficeId(page)}`);
    assert.ok(providers.length > 1);
    const [radiographProvider, formProvider] = providers;
    const today = await officeToday();
    const year = Number(today.slice(0, 4));
    const radiographDay = `${year - 1}-06-15`;
    const formDay = shiftDate(today, -10);
    const serial = `${process.pid}-${Date.now()}`;
    const radiograph = await fileDocument(chartId, `bitewing-${serial}.png`, PNG_BYTES, {
      kind: 'radiograph',
      provider_id: radiographProvider.id,
      acquired_on: radiographDay,
    });
    const form = await fileDocument(chartId, `consent-${serial}.txt`, FORM_BYTES, {
      kind: 'form',
      provider_id: formProvider.id,
      acquired_on: formDay,
    });
    const formDate = formDay.slice(0, 4) === today.slice(0, 4) ? monthDay(formDay) : shortDate(formDay);
    return {
      radiograph,
      form,
      radiographText: `radiograph · ${monthDay(radiographDay)}, ${year - 1} · ${radiographProvider.name}`,
      formText: `form · ${formDate} · ${formProvider.name}`,
    };
  })();
  return fixture;
}

async function recordEntriesOn28(ids: string[]): Promise<void> {
  await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  await postQuickLine(page, 'c 28 o caries', 'Caries O #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveCount(1);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
}

async function prepare(ids: string[]): Promise<Fixture> {
  await signInClinician(page);
  const filed = await filedDocuments();
  await openChartAsClinician(page, MARISOL);
  await recordEntriesOn28(ids);
  return filed;
}

async function selectToothByKeys(): Promise<void> {
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('chart')).toBeFocused();
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  await pressSequence(page, ['ArrowRight', 'ArrowDown', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight']);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
}

async function openCardByKeys(): Promise<void> {
  await selectToothByKeys();
  await page.press('h');
  await expect(page.getByTestId('tooth-card')).toBeFocused();
  await expect(page.getByTestId('tooth-card-row')).toHaveCount(2);
  await expect(page.getByTestId('tooth-card-image-row')).toHaveCount(2);
}

async function imageRowTexts(): Promise<string[]> {
  const texts = await page.getByTestId('tooth-card-image-row').allTextContents();
  return texts.map((text) => text.replace(/^\s*\d?\s*/, '').trim());
}

async function cardMeasured(): Promise<string> {
  try {
    const measured = await page.getByTestId('tooth-card').evaluate((panel) => {
      const box = panel.getBoundingClientRect();
      const active = panel.querySelector('[data-active="true"]');
      const row = active === null ? null : active.getBoundingClientRect();
      return {
        windowWidth: window.innerWidth,
        windowHeight: window.innerHeight,
        maxHeight: (panel as HTMLElement).style.maxHeight,
        top: box.top,
        bottom: box.bottom,
        scrollHeight: panel.scrollHeight,
        clientHeight: panel.clientHeight,
        scrollTop: panel.scrollTop,
        scrolls: panel.scrollHeight > panel.clientHeight,
        rowTop: row === null ? null : row.top,
        rowBottom: row === null ? null : row.bottom,
      };
    });
    return JSON.stringify(measured);
  } catch (error) {
    return `not measured: ${error instanceof Error ? error.message : String(error)}`;
  }
}

async function waitForCard(expression: string): Promise<void> {
  try {
    await page.getByTestId('tooth-card').matches(expression);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    throw new Error(`${message}\nthe card did not settle; measured ${await cardMeasured()}`);
  }
}

async function loadedWidth(): Promise<number> {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    const width = await page.getByTestId('tooth-card-image').evaluate((element) => (element as HTMLImageElement).naturalWidth);
    if (width > 0) return width;
    await delay(100);
  }
  return 0;
}

async function entryIds(): Promise<string[]> {
  const entries = await liveJson<ChartEntryPayload[]>(`/api/charts/${await chartIdNamed(page, MARISOL)}/entries`);
  return entries.map((entry) => entry.id).sort();
}

test('h on a selected tooth opens its card with its entries and then its images newest registration first, each as kind, day and provider', async (ids) => {
  const filed = await prepare(ids);
  await openCardByKeys();
  const card = page.getByTestId('tooth-card');
  await expect(card).toHaveAttribute('data-tooth', TOOTH);
  const rows = page.getByTestId('tooth-card-row');
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toHaveAttribute('data-kind', 'existing_restoration');
  await expect(rows.nth(1)).toHaveAttribute('data-kind', 'caries');
  await expect(page.getByTestId('tooth-card-images-title')).toHaveText('Images');
  assert.deepEqual(await imageRowTexts(), [filed.formText, filed.radiographText]);
  await expect(page.getByTestId('tooth-card-image-row').nth(0)).toHaveAttribute('data-id', filed.form.id);
  await expect(page.getByTestId('tooth-card-image-row').nth(1)).toHaveAttribute('data-id', filed.radiograph.id);
}, true);

test('the command menu opens the same card through View then c', async (ids) => {
  await prepare(ids);
  await selectToothByKeys();
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.tooth')).toContainText('Tooth card');
  await page.press('c');
  await expect(page.getByTestId('tooth-card')).toHaveAttribute('data-tooth', TOOTH);
  await expect(page.getByTestId('tooth-card')).toBeFocused();
  await expect(page.getByTestId('tooth-card-image-row')).toHaveCount(2);
}, true);

test('a digit and Enter on an image row open that image in the viewer, which loads the file, and Esc closes the viewer before the card', async (ids) => {
  const filed = await prepare(ids);
  await openCardByKeys();
  await page.press('4');
  await expect(page.getByTestId('tooth-card-image-row').nth(1)).toHaveAttribute('data-active', 'true');
  await page.press('Enter');
  const viewer = page.getByTestId('tooth-card-viewer');
  await expect(viewer).toHaveAttribute('data-document-id', filed.radiograph.id);
  const image = page.getByTestId('tooth-card-image');
  await expect(image).toHaveAttribute('src', `/api/documents/${filed.radiograph.id}/file`);
  assert.equal(await loadedWidth(), 1);
  await page.press('Escape');
  await expect(viewer).toHaveCount(0);
  await expect(page.getByTestId('tooth-card')).toBeVisible();
  await expect(page.getByTestId('tooth-card')).toBeFocused();
  await page.press('Escape');
  await expect(page.getByTestId('tooth-card')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toBeFocused();
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', TOOTH);
}, true);

test('a radiograph says it is reference only and a form does not', async (ids) => {
  await prepare(ids);
  await openCardByKeys();
  await page.press('4');
  await page.press('Enter');
  await expect(page.getByTestId('tooth-card-radiograph-notice')).toHaveText(RADIOGRAPH_NOTICE);
  await page.press('Escape');
  await expect(page.getByTestId('tooth-card-viewer')).toHaveCount(0);
  await page.press('3');
  await expect(page.getByTestId('tooth-card-image-row').nth(0)).toHaveAttribute('data-active', 'true');
  await page.press('Enter');
  await expect(page.getByTestId('tooth-card-viewer')).toBeVisible();
  await expect(page.getByTestId('tooth-card-radiograph-notice')).toHaveCount(0);
}, true);

test('a document that is not an image shows Open file linking to the file route, which the server sends as a download', async (ids) => {
  const filed = await prepare(ids);
  await openCardByKeys();
  await page.press('3');
  await expect(page.getByTestId('tooth-card-image-row').nth(0)).toHaveAttribute('data-active', 'true');
  await page.press('Enter');
  const link = page.getByTestId('tooth-card-open-file');
  await expect(link).toHaveText('Open file');
  await expect(link).toHaveAttribute('href', `/api/documents/${filed.form.id}/file`);
  await expect(page.getByTestId('tooth-card-image')).toHaveCount(0);
  const served = await page.evalScript(
    `(() => fetch(${JSON.stringify(`/api/documents/${filed.form.id}/file`)}, { credentials: 'same-origin' }).then((response) => ({ type: response.headers.get('content-type'), disposition: response.headers.get('content-disposition'), sniff: response.headers.get('x-content-type-options') })))()`,
  );
  const headers = served.result as { type: string; disposition: string; sniff: string };
  assert.equal(headers.type, 'application/octet-stream');
  assert.match(headers.disposition, /^attachment/);
  assert.equal(headers.sniff, 'nosniff');
}, true);

test('keys behind the open card do nothing: the tab, the selection, the entries and the quick line stay as they were', async (ids) => {
  await prepare(ids);
  await openCardByKeys();
  const before = await entryIds();
  for (const key of ['p', '7', '.', ']', 'Delete', 'Backspace']) await page.press(key);
  const chart = page.getByTestId('chart');
  await expect(page.getByTestId('tooth-card')).toBeVisible();
  await expect(chart).toHaveAttribute('data-surface', 'chart');
  await expect(chart).toHaveAttribute('data-selection', TOOTH);
  await expect(chart).toHaveAttribute('data-entry', '');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  assert.deepEqual(await entryIds(), before);
  await page.press('Escape');
  await expect(page.getByTestId('tooth-card')).toHaveCount(0);
  await page.press('p');
  await expect(chart).toHaveAttribute('data-surface', 'perio');
}, true);

test('Enter on an entry row selects that entry and closes the card', async (ids) => {
  await prepare(ids);
  await openCardByKeys();
  const second = page.getByTestId('tooth-card-row').nth(1);
  const secondId = await second.attribute('data-id');
  assert.ok(secondId);
  await page.press('2');
  await expect(second).toHaveAttribute('data-active', 'true');
  await page.press('Enter');
  await expect(page.getByTestId('tooth-card')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-entry', secondId);
}, true);

test('right-clicking a surface with two entries shows the same card with the same entries and images', async (ids) => {
  const filed = await prepare(ids);
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('chart')).toBeFocused();
  await page.getByTestId('surface-28-O').click({ button: 'right' });
  await expect(page.getByTestId('tooth-card')).toHaveAttribute('data-tooth', TOOTH);
  await expect(page.getByTestId('tooth-card-row')).toHaveCount(2);
  await expect(page.getByTestId('tooth-card-image-row')).toHaveCount(2);
  assert.deepEqual(await imageRowTexts(), [filed.formText, filed.radiographText]);
}, true);

test('the card stays inside a short window and scrolls the active row into view inside the card', async (ids) => {
  await prepare(ids);
  const WINDOW_HEIGHT = 170;
  const CARD_EDGE = 8;
  await page.setViewport(900, WINDOW_HEIGHT);
  await openCardByKeys();
  await page.press('4');
  const card = page.getByTestId('tooth-card');
  await expect(page.getByTestId('tooth-card-image-row').nth(1)).toHaveAttribute('data-active', 'true');
  await waitForCard(
    `window.innerHeight === ${WINDOW_HEIGHT} && result.found && result.node.style.maxHeight === '${WINDOW_HEIGHT - 2 * CARD_EDGE}px' && (() => {
      const row = result.node.querySelector('[data-active="true"]').getBoundingClientRect();
      const box = result.node.getBoundingClientRect();
      return row.top >= box.top && row.bottom <= box.bottom;
    })()`,
  );
  const measured = await card.evaluate((panel) => {
    const box = panel.getBoundingClientRect();
    const active = panel.querySelector('[data-active="true"]');
    const row = active === null ? null : active.getBoundingClientRect();
    return {
      top: box.top,
      bottom: box.bottom,
      windowHeight: window.innerHeight,
      scrolls: panel.scrollHeight > panel.clientHeight,
      rowTop: row === null ? null : row.top,
      rowBottom: row === null ? null : row.bottom,
    };
  });
  assert.ok(measured.top >= 0 && measured.bottom <= measured.windowHeight, JSON.stringify(measured));
  assert.equal(measured.scrolls, true, JSON.stringify(measured));
  assert.ok(measured.rowTop !== null && measured.rowBottom !== null);
  assert.ok(measured.rowTop >= measured.top && measured.rowBottom <= measured.bottom, JSON.stringify(measured));
}, true);

test('the card must stay usable when the window changes size while it is open', async (ids) => {
  await prepare(ids);
  const CARD_EDGE = 8;
  const CARD_HEIGHT = 480;
  const ruleHeight = (windowHeight: number) => Math.min(CARD_HEIGHT, windowHeight - 2 * CARD_EDGE);
  const SHORT_HEIGHT = 170;
  await openCardByKeys();
  await page.press('4');
  const card = page.getByTestId('tooth-card');
  await expect(page.getByTestId('tooth-card-image-row').nth(1)).toHaveAttribute('data-active', 'true');
  const opened = await card.evaluate((panel) => ({
    windowWidth: window.innerWidth,
    windowHeight: window.innerHeight,
    maxHeight: panel.style.maxHeight,
  }));
  assert.equal(opened.maxHeight, `${ruleHeight(opened.windowHeight)}px`, JSON.stringify(opened));
  assert.ok(opened.windowHeight > SHORT_HEIGHT + 2 * CARD_EDGE, JSON.stringify(opened));

  await page.setViewport(opened.windowWidth, SHORT_HEIGHT);
  await waitForCard(
    `window.innerHeight === ${SHORT_HEIGHT} && result.found && result.node.style.maxHeight === '${ruleHeight(SHORT_HEIGHT)}px' && (() => {
      const row = result.node.querySelector('[data-active="true"]').getBoundingClientRect();
      const box = result.node.getBoundingClientRect();
      return box.top >= 0 && box.bottom <= window.innerHeight && row.top >= box.top && row.bottom <= box.bottom;
    })()`,
  );
  const shrunk = await card.evaluate((panel) => {
    const box = panel.getBoundingClientRect();
    const active = panel.querySelector('[data-active="true"]');
    const row = active === null ? null : active.getBoundingClientRect();
    return {
      top: box.top,
      bottom: box.bottom,
      windowHeight: window.innerHeight,
      rowTop: row === null ? null : row.top,
      rowBottom: row === null ? null : row.bottom,
    };
  });
  assert.ok(shrunk.top >= 0 && shrunk.bottom <= shrunk.windowHeight, JSON.stringify(shrunk));
  assert.ok(shrunk.rowTop !== null && shrunk.rowBottom !== null);
  assert.ok(shrunk.rowTop >= shrunk.top && shrunk.rowBottom <= shrunk.bottom, JSON.stringify(shrunk));

  await page.setViewport(opened.windowWidth, opened.windowHeight);
  await card.matches(
    `window.innerHeight === ${opened.windowHeight} && result.found && result.node.style.maxHeight === '${ruleHeight(opened.windowHeight)}px'`,
  );
  const grown = await card.evaluate((panel) => ({
    maxHeight: panel.style.maxHeight,
    windowHeight: window.innerHeight,
  }));
  assert.equal(grown.maxHeight, `${ruleHeight(grown.windowHeight)}px`, JSON.stringify(grown));
}, true);
