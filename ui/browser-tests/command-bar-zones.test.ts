import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { chartIdOf, commandIdsOf, delay, openMarisolAsClinician, pageJson, signIn, typeText, waitForCommand } from './chart.ts';
import { demoRole } from './demo-users.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-command-bar-zones', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
  await page.setViewport(1440, 900);
});
after(async () => {
  await page.close();
});

const SWEEP_WIDTHS = [900, 1280, 1440, 1920, 2560] as const;
const SWEEP_HEIGHT = 720;
const SHORT_WIDTH = 1280;
const SHORT_HEIGHT = 480;
const RESTING_BAR_PX = 45;
const PATIENT_ZONE_MAX_PX = 320;
const PATIENT_ZONE_WINDOW_FRACTION = 0.28;
const PATIENT_CHIP_PADDING_RIGHT_PX = 12;
const PATIENT_CHIP_BORDER_RIGHT_PX = 1;
const VIEWPORT_UNIT_SLACK_PX = 1;
const GLYPH_OVERSHOOT_PX = 1;
const QUICK_LINE_MIN_PX = 320;
const ROW_BAND_PX = 1;
const ROW_HEIGHT_PX = 44;
const CONTROL_HEIGHT_PX = 36;
const ROW_CENTER_GAP_PX = (ROW_HEIGHT_PX - CONTROL_HEIGHT_PX) / 2;
const BAR_PADDING_X_PX = 12;
const BAR_COLUMN_GAP_PX = 12;
const WORKING_SLOT_PX = 64;
const CONTROLS_GAP_PX = 8;
const MESSAGE_CAP_FRACTION = 0.3;
const MESSAGE_CAP_SLACK_PX = 1;
const TOAST_GAP_PX = 8;
const TOAST_GAP_TOLERANCE_PX = 0.5;
const TOAST_GAP_SHORT_PX = 0.05;
const OFFSET_GROWTH_SLACK_PX = 1;
const NOTICE_ABOVE_INPUT_PX = 0.5;
const SAME_LINE_TOP_SLACK_PX = 1;
const NATIVE_DATE_PICKER_INDICATOR_ALLOWANCE_PX = 0;
const DATE_WIDTH_TOLERANCE_PX = 1;
const QUICK_LINE_UNDO_REASON = 'Undone from the chart quick line';
const TWO_DAYS_MS = 2 * 24 * 60 * 60 * 1000;
const CLOCK_NOTICE = "This computer's clock is off by 2880 minutes.";
const NO_PATIENT = 'No patient';
const EN_DASH = '\u2013';
const CROWN_LABEL = 'Crown';
const FULL_PREVIEW = `Plan ${CROWN_LABEL} MO #1${EN_DASH}32`;
const ONE_PREVIEW = `Plan ${CROWN_LABEL} MO #14`;
const UNKNOWN_ERROR = '"zz" is not a state, tooth, surface, procedure, finding type or material.';
const RECORDED_EXTRACTION = 'Recorded: Plan extraction #28 · Ctrl+Z Undo';
const EIGHTEEN_CHART = '123456789012345678';
const M_NAME = `${'m'.repeat(30)} ${'m'.repeat(29)}`;
const I_NAME = `${'i'.repeat(30)} ${'i'.repeat(29)}`;
const M_MASKED = `m. ${'m'.repeat(29)}`;
const I_MASKED = `i. ${'i'.repeat(29)}`;

type Box = {
  top: number;
  bottom: number;
  left: number;
  right: number;
  width: number;
  height: number;
  scrollWidth: number;
  clientWidth: number;
  scrollHeight: number;
  clientHeight: number;
  text: string;
  title: string | null;
  textOverflow: string;
  paddingRight: string;
  borderRightWidth: string;
  boxSizing: string;
};

type Layout = {
  innerWidth: number;
  innerHeight: number;
  offset: string;
  bar: Box | null;
  chip: Box | null;
  name: Box | null;
  chart: Box | null;
  input: Box | null;
  date: Box | null;
  messages: Box | null;
  notice: Box | null;
  toast: Box | null;
  focused: boolean;
  hit: string;
  dateNaturalWidth: number;
};

type PlannedRow = {
  plan_item_id: string;
  target: { tooth: string | null };
};

type LayerRow = {
  kind: string;
  legend: string;
};

type ToothRow = {
  tooth: string;
  layers: LayerRow[];
  surfaces: {
    mesial: LayerRow[];
    occlusal_incisal: LayerRow[];
    distal: LayerRow[];
    buccal_facial: LayerRow[];
    lingual: LayerRow[];
  };
};

type ChartStateRow = {
  teeth: ToothRow[];
};

type DayBookRow = {
  appointments: Array<{ appointment_id: string; confirmation: string }>;
};

type Header = {
  patient_id: string;
  patient_name: string;
  chart_number: string | null;
  medical_alerts: string[];
};

const readCommandBar = () => {
  const dateNaturalWidth = (element) => {
    if (!(element instanceof HTMLInputElement)) return 0;
    const clone = element.cloneNode(true);
    if (!(clone instanceof HTMLInputElement)) return 0;
    const computed = getComputedStyle(element);
    clone.style.position = 'absolute';
    clone.style.left = '0';
    clone.style.top = '0';
    clone.style.visibility = 'hidden';
    clone.style.flex = 'none';
    clone.style.width = 'auto';
    clone.style.minWidth = 'auto';
    clone.style.maxWidth = 'none';
    clone.style.boxSizing = computed.boxSizing;
    clone.style.font = computed.font;
    clone.style.fontFamily = computed.fontFamily;
    clone.style.fontSize = computed.fontSize;
    clone.style.fontWeight = computed.fontWeight;
    clone.style.fontStyle = computed.fontStyle;
    clone.style.letterSpacing = computed.letterSpacing;
    clone.style.paddingLeft = computed.paddingLeft;
    clone.style.paddingRight = computed.paddingRight;
    clone.style.borderLeftWidth = computed.borderLeftWidth;
    clone.style.borderRightWidth = computed.borderRightWidth;
    clone.style.borderLeftStyle = computed.borderLeftStyle;
    clone.style.borderRightStyle = computed.borderRightStyle;
    clone.value = element.value;
    document.body.appendChild(clone);
    try {
      return clone.getBoundingClientRect().width;
    } finally {
      clone.remove();
    }
  };
  const box = (element) => {
    if (!(element instanceof HTMLElement)) return null;
    const rect = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    return {
      top: rect.top,
      bottom: rect.bottom,
      left: rect.left,
      right: rect.right,
      width: rect.width,
      height: rect.height,
      scrollWidth: element.scrollWidth,
      clientWidth: element.clientWidth,
      scrollHeight: element.scrollHeight,
      clientHeight: element.clientHeight,
      text: element.textContent ?? '',
      title: element.getAttribute('title'),
      textOverflow: style.textOverflow,
      paddingRight: style.paddingRight,
      borderRightWidth: style.borderRightWidth,
      boxSizing: style.boxSizing,
    };
  };
  const bar = document.querySelector('[data-testid="command-bar"]');
  const parent = bar instanceof HTMLElement ? bar.parentElement : null;
  const input = document.querySelector('[data-testid="quick-line"]');
  const dateInput = document.querySelector('[data-testid="entry-date"]');
  const toast = document.querySelector('[data-testid="chart-toast"], [data-testid="appointment-toast"]');
  let hit = '';
  if (input instanceof HTMLElement) {
    const rect = input.getBoundingClientRect();
    const target = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
    hit = target instanceof HTMLElement ? (target.getAttribute('data-testid') ?? target.tagName) : '';
  }
  return {
    innerWidth: window.innerWidth,
    innerHeight: window.innerHeight,
    offset: parent instanceof HTMLElement ? parent.style.getPropertyValue('--command-bar-offset') : '',
    bar: box(bar),
    chip: box(document.querySelector('[data-testid="current-patient"]')),
    name: box(document.querySelector('[data-testid="current-patient-name"]')),
    chart: box(document.querySelector('[data-testid="current-patient-chart"]')),
    input: box(input),
    date: box(dateInput),
    messages: box(document.querySelector('[data-testid="command-bar"] .messages')),
    notice: box(document.querySelector('[data-testid="clock-skew"]')),
    toast: box(toast),
    focused: document.activeElement === input,
    hit,
    dateNaturalWidth: dateNaturalWidth(dateInput),
  };
};

function patientZoneLimit(windowWidth: number): number {
  return Math.min(PATIENT_ZONE_MAX_PX, PATIENT_ZONE_WINDOW_FRACTION * windowWidth);
}

function expectedInputWidth(windowWidth: number, chipWidth: number, dateWidth: number): number {
  return windowWidth - BAR_PADDING_X_PX * 2 - BAR_COLUMN_GAP_PX * 2 - WORKING_SLOT_PX - chipWidth - dateWidth - CONTROLS_GAP_PX;
}

function parseOffset(value: string): number {
  assert.match(value, /^\d+px$/);
  return Number(value.slice(0, -2));
}

function crownSurfaceWarning(tooth: number): string {
  return `#${tooth}: ${CROWN_LABEL} does not take surfaces.`;
}

function assertDateFits(date: Box, bar: Box, input: Box, naturalWidth: number, detail: string): void {
  const needed = naturalWidth + NATIVE_DATE_PICKER_INDICATOR_ALLOWANCE_PX;
  assert.ok(date.left >= bar.left - VIEWPORT_UNIT_SLACK_PX, detail);
  assert.ok(date.right <= bar.right + VIEWPORT_UNIT_SLACK_PX, detail);
  assert.ok(date.top >= bar.top - VIEWPORT_UNIT_SLACK_PX, detail);
  assert.ok(date.bottom <= bar.bottom + VIEWPORT_UNIT_SLACK_PX, detail);
  assert.ok(date.left >= input.right - VIEWPORT_UNIT_SLACK_PX, detail);
  assert.ok(naturalWidth > date.height, detail);
  assert.ok(date.width >= needed - DATE_WIDTH_TOLERANCE_PX, detail);
}

function requireBox(box: Box | null, what: string, detail: string): Box {
  assert.ok(box, `${what} missing ${detail}`);
  return box as Box;
}

async function readSettled(): Promise<Layout> {
  const deadline = Date.now() + waitDeadline();
  let previous = '';
  for (;;) {
    const fonts = await page.evaluate(() => document.fonts.status);
    const layout = (await page.evaluate(readCommandBar)) as Layout;
    const encoded = JSON.stringify(layout);
    if (fonts === 'loaded' && encoded === previous) return layout;
    if (Date.now() >= deadline) throw new Error(`layout did not settle ${fonts} ${encoded}`);
    previous = encoded;
    await delay(50);
  }
}

async function restorePage(): Promise<void> {
  await page.setFetchRules([]);
  await page.evalScript(`(() => { sessionStorage.removeItem('__abClockOffsetMs'); return true; })()`);
  await page.setViewport(1440, 900);
  await page.reload();
}

async function headerOf(chartId: string): Promise<Header> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/header`);
  assert.equal(response.ok, true);
  return response.body as Header;
}

function withPatient(header: Header, name: string, chartNumber: string | null = header.chart_number): Header {
  return { ...header, patient_name: name, chart_number: chartNumber };
}

async function stubHeader(chartId: string, header: Header): Promise<void> {
  await page.setFetchRules([
    { urlIncludes: `/api/charts/${chartId}/header`, method: 'GET', respond: { status: 200, body: header } },
  ]);
  await page.reload();
  await expect(page.getByTestId('quick-line')).toBeVisible();
}

async function setPrivacy(on: boolean): Promise<void> {
  if ((await page.getByTestId('chart').count()) > 0) {
    await page.getByTestId('chart-back').click();
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  }
  const button = page.getByRole('button', { name: 'Privacy view' });
  const pressed = (await button.attribute('aria-pressed')) === 'true';
  if (pressed !== on) {
    await button.click();
    await expect(button).toHaveAttribute('aria-pressed', on ? 'true' : 'false');
  }
}

async function returnToChart(chartId: string, label: string): Promise<void> {
  await page.evalScript(`(() => { window.location.hash = ${JSON.stringify(`#chart=${chartId}`)}; return location.hash; })()`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await expect(page.getByTestId('current-patient-name')).toHaveText(label);
  await expect(page.getByTestId('current-patient-name')).toHaveAttribute('title', label);
}

function assertOneRow(layout: Layout, detail: string): void {
  const bar = requireBox(layout.bar, 'bar', detail);
  const chip = requireBox(layout.chip, 'chip', detail);
  const input = requireBox(layout.input, 'input', detail);
  const date = requireBox(layout.date, 'date', detail);
  assert.equal(bar.height, RESTING_BAR_PX, detail);
  assert.equal(layout.offset, `${RESTING_BAR_PX}px`, detail);
  assert.equal(bar.bottom, layout.innerHeight, detail);
  assert.ok(Math.abs(input.top - date.top) <= ROW_BAND_PX, detail);
  assert.ok(Math.abs(input.top - chip.top - ROW_CENTER_GAP_PX) <= ROW_BAND_PX, detail);
  assert.ok(input.top >= chip.top - ROW_BAND_PX, detail);
  assert.ok(input.bottom <= chip.bottom + ROW_BAND_PX, detail);
  assert.ok(date.bottom <= chip.bottom + ROW_BAND_PX, detail);
  assert.ok(Math.abs(chip.bottom - bar.bottom) <= ROW_BAND_PX, detail);
}

function assertZones(layout: Layout, width: number, label: string, raw: string, chartNumber: string, clips: boolean): void {
  const detail = JSON.stringify({ width, label, layout });
  assert.equal(layout.innerWidth, width, detail);
  assert.equal(layout.innerHeight, SWEEP_HEIGHT, detail);
  const bar = requireBox(layout.bar, 'bar', detail);
  const chip = requireBox(layout.chip, 'chip', detail);
  const name = requireBox(layout.name, 'name', detail);
  const chart = requireBox(layout.chart, 'chart', detail);
  const input = requireBox(layout.input, 'input', detail);
  const date = requireBox(layout.date, 'date', detail);
  assertOneRow(layout, detail);
  assert.equal(name.text, label, detail);
  assert.equal(name.title, label, detail);
  assert.equal(name.text.includes(raw), label === raw, detail);
  assert.equal(name.title.includes(raw), label === raw, detail);
  assert.equal(name.textOverflow, 'ellipsis', detail);
  assert.equal(chip.boxSizing, 'border-box', detail);
  assert.equal(chip.paddingRight, `${PATIENT_CHIP_PADDING_RIGHT_PX}px`, detail);
  assert.equal(chip.borderRightWidth, `${PATIENT_CHIP_BORDER_RIGHT_PX}px`, detail);
  const limit = patientZoneLimit(layout.innerWidth);
  assert.ok(chip.width <= limit + VIEWPORT_UNIT_SLACK_PX, detail);
  if (clips) assert.ok(Math.abs(chip.width - limit) <= VIEWPORT_UNIT_SLACK_PX, detail);
  assert.equal(chart.text, chartNumber, detail);
  assert.equal(chart.scrollWidth, chart.clientWidth, detail);
  assert.ok(Math.abs(chart.top - name.top) <= SAME_LINE_TOP_SLACK_PX, detail);
  const contentRight = chip.right - PATIENT_CHIP_PADDING_RIGHT_PX - PATIENT_CHIP_BORDER_RIGHT_PX;
  assert.ok(chart.right <= contentRight + GLYPH_OVERSHOOT_PX, detail);
  assert.equal(name.scrollWidth > name.clientWidth, clips, detail);
  assertDateFits(date, bar, input, layout.dateNaturalWidth, detail);
  assert.ok(input.width >= QUICK_LINE_MIN_PX, detail);
  const expected = expectedInputWidth(layout.innerWidth, chip.width, date.width);
  assert.ok(Math.abs(input.width - expected) <= VIEWPORT_UNIT_SLACK_PX, detail);
}

function assertNarrowName(layout: Layout, width: number, label: string, raw: string, chartNumber: string): void {
  const detail = JSON.stringify({ width, label, layout });
  assert.equal(layout.innerWidth, width, detail);
  assert.equal(layout.innerHeight, SWEEP_HEIGHT, detail);
  const bar = requireBox(layout.bar, 'bar', detail);
  const chip = requireBox(layout.chip, 'chip', detail);
  const name = requireBox(layout.name, 'name', detail);
  const chart = requireBox(layout.chart, 'chart', detail);
  const input = requireBox(layout.input, 'input', detail);
  const date = requireBox(layout.date, 'date', detail);
  assertOneRow(layout, detail);
  assert.equal(name.text, label, detail);
  assert.equal(name.title, label, detail);
  assert.equal(name.text.includes(raw), label === raw, detail);
  assert.equal(name.title.includes(raw), label === raw, detail);
  assert.equal(chart.text, chartNumber, detail);
  assert.equal(chart.scrollWidth, chart.clientWidth, detail);
  const contentRight = chip.right - PATIENT_CHIP_PADDING_RIGHT_PX - PATIENT_CHIP_BORDER_RIGHT_PX;
  assert.ok(chart.right <= contentRight + GLYPH_OVERSHOOT_PX, detail);
  const limit = patientZoneLimit(layout.innerWidth);
  assert.ok(chip.width <= limit + VIEWPORT_UNIT_SLACK_PX, detail);
  const atCap = Math.abs(chip.width - limit) <= VIEWPORT_UNIT_SLACK_PX;
  assert.equal(name.scrollWidth > name.clientWidth, atCap, detail);
  assertDateFits(date, bar, input, layout.dateNaturalWidth, detail);
  assert.ok(input.width >= QUICK_LINE_MIN_PX, detail);
}

it('a wide 60 character name clips on its own span and a narrow one clips only when the patient zone is at its cap', async () => {
  await guard(page, 'patient zone sweep', async () => {
    try {
      await openMarisolAsClinician(page);
      const chartId = await chartIdOf(page);
      const header = await headerOf(chartId);
      assert.equal(header.chart_number, 'C-1001');
      const samples = [
        { raw: M_NAME, masked: M_MASKED, wide: true },
        { raw: I_NAME, masked: I_MASKED, wide: false },
      ];
      for (const sample of samples) {
        await stubHeader(chartId, withPatient(header, sample.raw));
        await expect(page.getByTestId('current-patient-name')).toHaveText(sample.raw);
        for (const privacy of [false, true]) {
          await setPrivacy(privacy);
          const label = privacy ? sample.masked : sample.raw;
          await returnToChart(chartId, label);
          for (const width of SWEEP_WIDTHS) {
            await page.setViewport(width, SWEEP_HEIGHT);
            await expect(page.getByTestId('current-patient-name')).toHaveText(label);
            await expect(page.getByTestId('current-patient-name')).toHaveAttribute('title', label);
            const layout = await readSettled();
            if (sample.wide) assertZones(layout, width, label, sample.raw, 'C-1001', true);
            else assertNarrowName(layout, width, label, sample.raw, 'C-1001');
          }
        }
      }
    } finally {
      await restorePage();
    }
  });
});

it('the day book with no patient shows No patient and the name span is not clipped', async () => {
  await guard(page, 'no patient zone', async () => {
    try {
      await signIn(page);
      for (const privacy of [false, true]) {
        await setPrivacy(privacy);
        await expect(page.getByTestId('current-patient-name')).toHaveText(NO_PATIENT);
        await expect(page.getByTestId('current-patient-name')).toHaveAttribute('title', NO_PATIENT);
        for (const width of SWEEP_WIDTHS) {
          await page.setViewport(width, SWEEP_HEIGHT);
          await expect(page.getByTestId('current-patient-name')).toHaveText(NO_PATIENT);
          const layout = await readSettled();
          const detail = JSON.stringify({ width, privacy, layout });
          assert.equal(layout.innerWidth, width, detail);
          const name = requireBox(layout.name, 'name', detail);
          assert.equal(name.text, NO_PATIENT, detail);
          assert.equal(name.title, NO_PATIENT, detail);
          assert.equal(name.scrollWidth, name.clientWidth, detail);
          assert.equal(layout.chart, null, detail);
          assert.equal(requireBox(layout.bar, 'bar', detail).height, RESTING_BAR_PX, detail);
        }
      }
    } finally {
      await restorePage();
    }
  });
});

it('quick line messages cap at 30 percent of a short window and the input stays visible', async () => {
  await guard(page, 'message cap', async () => {
    try {
      await openMarisolAsClinician(page);
      await page.setViewport(SHORT_WIDTH, SHORT_HEIGHT);
      const teeth = Array.from({ length: 32 }, (_, index) => String(index + 1)).join(' ');
      await page.getByTestId('quick-line').fill(`p ${teeth} DEMO-CRN mo`);
      await expect(page.getByTestId('quick-line-preview')).toHaveText(FULL_PREVIEW);
      await expect(page.getByTestId('quick-line-warning').first()).toHaveText(crownSurfaceWarning(1));
      await expect(page.getByTestId('quick-line-warning').nth(31)).toHaveText(crownSurfaceWarning(32));
      assert.equal(await page.getByTestId('quick-line-warning').count(), 32);
      await expect(page.getByTestId('quick-line')).toBeFocused();
      const layout = await readSettled();
      const detail = JSON.stringify(layout);
      assert.equal(layout.innerWidth, SHORT_WIDTH, detail);
      assert.equal(layout.innerHeight, SHORT_HEIGHT, detail);
      const bar = requireBox(layout.bar, 'bar', detail);
      const chip = requireBox(layout.chip, 'chip', detail);
      const input = requireBox(layout.input, 'input', detail);
      const messages = requireBox(layout.messages, 'messages', detail);
      const cap = layout.innerHeight * MESSAGE_CAP_FRACTION;
      assert.equal(bar.bottom, layout.innerHeight, detail);
      assert.ok(Math.abs(chip.bottom - layout.innerHeight) <= ROW_BAND_PX, detail);
      assert.ok(messages.clientHeight <= cap + MESSAGE_CAP_SLACK_PX, detail);
      assert.ok(messages.clientHeight >= cap - MESSAGE_CAP_SLACK_PX, detail);
      assert.ok(messages.scrollHeight > messages.clientHeight, detail);
      assert.ok(bar.top >= 0, detail);
      assert.ok(input.top >= 0, detail);
      assert.ok(input.bottom <= layout.innerHeight, detail);
      assert.equal(layout.hit, 'quick-line', detail);
      assert.equal(layout.focused, true, detail);
      const offset = parseOffset(layout.offset);
      assert.ok(offset >= bar.height && offset < bar.height + 1, detail);
    } finally {
      await restorePage();
    }
  });
});

it('the reserved offset is the command bar height rounded up while a preview and a warning show', async () => {
  await guard(page, 'offset rounds up', async () => {
    try {
      await openMarisolAsClinician(page);
      await page.getByTestId('quick-line').fill('p 14 DEMO-CRN mo');
      await expect(page.getByTestId('quick-line-preview')).toHaveText(ONE_PREVIEW);
      await expect(page.getByTestId('quick-line-warning')).toHaveText(crownSurfaceWarning(14));
      const layout = await readSettled();
      const bar = requireBox(layout.bar, 'bar', JSON.stringify(layout));
      const offset = parseOffset(layout.offset);
      const fraction = bar.height - Math.floor(bar.height);
      const detail = JSON.stringify({ height: bar.height, offset, fraction });
      assert.ok(fraction > 0 && fraction < 0.5, detail);
      assert.ok(offset >= bar.height && offset < bar.height + 1, detail);
      assert.equal(offset, Math.ceil(bar.height), detail);
    } finally {
      await restorePage();
    }
  });
});

function planIds(rows: PlannedRow[]): string[] {
  return rows.map((row) => row.plan_item_id).sort();
}

function extractionLayers(tooth: ToothRow): LayerRow[] {
  return [
    ...tooth.layers,
    ...tooth.surfaces.mesial,
    ...tooth.surfaces.occlusal_incisal,
    ...tooth.surfaces.distal,
    ...tooth.surfaces.buccal_facial,
    ...tooth.surfaces.lingual,
  ].filter((layer) => layer.kind === 'extraction');
}

async function plannedRows(chartId: string): Promise<PlannedRow[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/planned-items`);
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return response.body as PlannedRow[];
}

async function toothRow(chartId: string, tooth: string): Promise<ToothRow> {
  const version = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/plan-version`);
  assert.equal(version.ok, true, JSON.stringify(version.body));
  const versionId = (version.body as { version_id: string | null }).version_id;
  const path =
    versionId === null
      ? `/api/charts/${encodeURIComponent(chartId)}/state`
      : `/api/charts/${encodeURIComponent(chartId)}/state?plan_version_id=${encodeURIComponent(versionId)}&plan_view=current`;
  const response = await pageJson(page, path);
  assert.equal(response.ok, true, JSON.stringify(response.body));
  const state = response.body as ChartStateRow;
  const found = state.teeth.find((item) => item.tooth === tooth);
  assert.ok(found, tooth);
  return found;
}

async function confirmationOf(officeId: string, date: string, appointmentId: string): Promise<string> {
  const response = await pageJson(
    page,
    `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${encodeURIComponent(date)}`,
  );
  assert.equal(response.ok, true, JSON.stringify(response.body));
  const book = response.body as DayBookRow;
  const visit = book.appointments.find((item) => item.appointment_id === appointmentId);
  assert.ok(visit, appointmentId);
  return visit.confirmation;
}

async function postedPlanCommandId(cursor: number): Promise<string> {
  const entry = await waitForCommand(page, cursor, (item) => item.ok && item.requestBody.includes('"plan_items"'));
  const ids = commandIdsOf(entry);
  assert.equal(ids.length, 1);
  const id = ids[0] ?? '';
  assert.notEqual(id, '');
  return id;
}

async function postedConfirmEventId(cursor: number): Promise<string> {
  const deadline = Date.now() + waitDeadline();
  for (;;) {
    const log = await page.fetchLog();
    const entry = log
      .slice(cursor)
      .find((item) => item.done && item.ok && item.method === 'POST' && item.url.endsWith('/confirm'));
    if (entry) {
      const body = JSON.parse(entry.responseBody) as { event_id?: unknown };
      assert.equal(typeof body.event_id, 'string');
      const eventId = body.event_id as string;
      assert.notEqual(eventId, '');
      return eventId;
    }
    if (Date.now() >= deadline) throw new Error('confirm response had no event id');
    await delay(50);
  }
}

async function undoChartByApi(chartId: string, commandId: string): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'undo', undone_command_id: commandId, reason: QUICK_LINE_UNDO_REASON }],
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function undoVisitByApi(appointmentId: string, eventId: string): Promise<void> {
  const response = await pageJson(page, `/api/appointments/${encodeURIComponent(appointmentId)}/undo`, {
    method: 'POST',
    body: { event_id: eventId },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function officeAndDate(): Promise<{ officeId: string; bookDate: string }> {
  const bookDate = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
  assert.match(bookDate, /^\d{4}-\d{2}-\d{2}$/);
  const officeId = await page.evaluate(() => {
    const select = document.getElementById('office-select');
    return select instanceof HTMLSelectElement ? select.value : '';
  });
  assert.notEqual(officeId, '');
  return { officeId, bookDate };
}

function assertToastGap(layout: Layout, where: string): void {
  const detail = JSON.stringify({ where, layout });
  const bar = requireBox(layout.bar, 'bar', detail);
  const toast = requireBox(layout.toast, 'toast', detail);
  const offset = parseOffset(layout.offset);
  const slack = offset - bar.height;
  const gap = bar.top - toast.bottom;
  assert.ok(slack >= -TOAST_GAP_SHORT_PX && slack < 1, detail);
  assert.ok(Math.abs(gap - (TOAST_GAP_PX + slack)) <= TOAST_GAP_TOLERANCE_PX, detail);
  assert.ok(gap + TOAST_GAP_SHORT_PX >= TOAST_GAP_PX, detail);
}

it('a toast sits 8px above the command bar on the chart and the day book', async () => {
  await guard(page, 'toast gap', async () => {
    let officeId = '';
    let bookDate = '';
    let appointmentId = '';
    let visitUndo: { appointmentId: string; eventId: string } | null = null;
    let chartId = '';
    let planCountBefore = -1;
    let planIdsBefore: string[] = [];
    let chartUndo: { chartId: string; commandId: string } | null = null;
    try {
      await signIn(page);
      const visit = page.getByRole('button', { name: /^Amara Castellanos,/ });
      const originalLabel = (await visit.attribute('aria-label')) ?? '';
      assert.match(originalLabel, /Unconfirmed/);
      appointmentId = (await visit.attribute('data-appointment-id')) ?? '';
      assert.notEqual(appointmentId, '');
      const book = await officeAndDate();
      officeId = book.officeId;
      bookDate = book.bookDate;
      assert.equal(await confirmationOf(officeId, bookDate, appointmentId), 'unconfirmed');
      await visit.click();
      await page.getByTestId('daybook-bar').locator('.brand').click();
      await page.press('Control+Space');
      await page.press('a');
      await expect(page.getByTestId('menu-row-appointment.confirm')).toBeVisible();
      const confirmCursor = await page.fetchCursor();
      await page.press('c');
      visitUndo = { appointmentId, eventId: await postedConfirmEventId(confirmCursor) };
      await expect(page.getByTestId('appointment-toast')).toContainText('Confirmed: Amara Castellanos');
      assert.equal(await confirmationOf(officeId, bookDate, appointmentId), 'confirmed');
      assert.equal(await page.getByTestId('quick-line-error').count(), 0);
      assertToastGap(await readSettled(), 'day book');
      await page.getByTestId('appointment-toast-undo').click();
      await expect(visit).toHaveAttribute('aria-label', `${originalLabel}, selected`);
      assert.equal(await confirmationOf(officeId, bookDate, appointmentId), 'unconfirmed');
      visitUndo = null;
      await openMarisolAsClinician(page);
      chartId = await chartIdOf(page);
      assert.notEqual(chartId, '');
      const before = await plannedRows(chartId);
      planCountBefore = before.length;
      planIdsBefore = planIds(before);
      assert.deepEqual(extractionLayers(await toothRow(chartId, '28')), []);
      await typeText(page, page.getByTestId('quick-line'), '28 x');
      await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan extraction #28');
      const recordCursor = await page.fetchCursor();
      await page.press('Enter');
      chartUndo = { chartId, commandId: await postedPlanCommandId(recordCursor) };
      const recorded = await plannedRows(chartId);
      assert.equal(recorded.length, planCountBefore + 1);
      const layers = extractionLayers(await toothRow(chartId, '28'));
      assert.equal(layers.length, 1);
      assert.equal(layers[0]?.kind, 'extraction');
      assert.equal(layers[0]?.legend, 'planned');
      await expect(page.getByTestId('chart-toast')).toHaveText(RECORDED_EXTRACTION);
      assert.equal(await page.getByTestId('quick-line-error').count(), 0);
      assert.equal(await page.getByTestId('quick-line-preview').count(), 0);
      assertToastGap(await readSettled(), 'chart');
      await page.getByTestId('quick-line').fill('zz');
      await expect(page.getByTestId('quick-line-error')).toHaveText(UNKNOWN_ERROR);
      await expect(page.getByTestId('chart-toast')).toHaveText(RECORDED_EXTRACTION);
      assertToastGap(await readSettled(), 'chart error');
      await page.getByTestId('chart-undo').click();
      await expect(page.getByTestId('chart-toast')).toHaveCount(0);
      await expect(page.getByTestId('glyph-28-extraction')).toHaveCount(0);
      chartUndo = null;
    } finally {
      try {
        if (visitUndo !== null) await undoVisitByApi(visitUndo.appointmentId, visitUndo.eventId);
        if (chartUndo !== null) await undoChartByApi(chartUndo.chartId, chartUndo.commandId);
        if (appointmentId !== '') assert.equal(await confirmationOf(officeId, bookDate, appointmentId), 'unconfirmed');
        if (planCountBefore >= 0) {
          const rows = await plannedRows(chartId);
          assert.equal(rows.length, planCountBefore);
          assert.deepEqual(planIds(rows), planIdsBefore);
          assert.deepEqual(extractionLayers(await toothRow(chartId, '28')), []);
        }
      } finally {
        await restorePage();
      }
    }
  });
});

it('the clock notice is the one copy inside the bar above the quick line and the offset grows by its height', async () => {
  await guard(page, 'clock notice in the bar', async () => {
    try {
      await openMarisolAsClinician(page);
      await expect(page.getByTestId('clock-skew')).toHaveCount(0);
      const before = await readSettled();
      assert.equal(parseOffset(before.offset), RESTING_BAR_PX);
      await page.evalScript(`(() => { sessionStorage.setItem('__abClockOffsetMs', '${-TWO_DAYS_MS}'); return true; })()`);
      await page.reload();
      await expect(page.getByTestId('quick-line')).toBeVisible();
      await expect(page.getByTestId('clock-skew')).toHaveText(CLOCK_NOTICE);
      assert.equal(await page.getByTestId('clock-skew').count(), 1);
      const layout = await readSettled();
      const detail = JSON.stringify(layout);
      const bar = requireBox(layout.bar, 'bar', detail);
      const notice = requireBox(layout.notice, 'notice', detail);
      const input = requireBox(layout.input, 'input', detail);
      const inside = await page.evaluate(() => {
        const host = document.querySelector('[data-testid="command-bar"]');
        const note = document.querySelector('[data-testid="clock-skew"]');
        return host instanceof HTMLElement && note instanceof HTMLElement && host.contains(note);
      });
      assert.equal(inside, true, detail);
      assert.equal(notice.text, CLOCK_NOTICE, detail);
      assert.ok(notice.bottom <= input.top + NOTICE_ABOVE_INPUT_PX, detail);
      const offset = parseOffset(layout.offset);
      assert.ok(Math.abs(offset - RESTING_BAR_PX - notice.height) <= OFFSET_GROWTH_SLACK_PX, detail);
      assert.ok(offset >= bar.height && offset < bar.height + 1, detail);
    } finally {
      await restorePage();
    }
  });
});

it('the sign-in screen still shows the clock notice when the command bar is absent', async () => {
  await guard(page, 'clock notice on sign-in', async () => {
    try {
      await signIn(page);
      const session = await pageJson(page, '/api/session');
      assert.equal(session.ok, true);
      await page.setFetchRules([
        { urlIncludes: '/api/session', method: 'GET', respond: { status: 200, body: session.body } },
        { urlIncludes: '/api/offices', method: 'GET', respond: internalError() },
      ]);
      await page.evalScript(`(() => { sessionStorage.setItem('__abClockOffsetMs', '${-TWO_DAYS_MS}'); return true; })()`);
      await page.reload();
      await expect(demoRole(page, 'Front desk')).toBeVisible();
      await expect(page.getByTestId('clock-skew')).toHaveText(CLOCK_NOTICE);
      assert.equal(await page.getByTestId('clock-skew').count(), 1);
      assert.equal(await page.getByTestId('command-bar').count(), 0);
    } finally {
      await restorePage();
    }
  });
});

it('an 18 character chart number stays whole beside a clipped 60 character name at every sweep width', async () => {
  await guard(page, '18 character chart number', async () => {
    try {
      await openMarisolAsClinician(page);
      const chartId = await chartIdOf(page);
      const header = await headerOf(chartId);
      await stubHeader(chartId, withPatient(header, M_NAME, EIGHTEEN_CHART));
      await setPrivacy(false);
      await returnToChart(chartId, M_NAME);
      await expect(page.getByTestId('current-patient-chart')).toHaveText(EIGHTEEN_CHART);
      for (const width of SWEEP_WIDTHS) {
        await page.setViewport(width, SWEEP_HEIGHT);
        await expect(page.getByTestId('current-patient-name')).toHaveText(M_NAME);
        await expect(page.getByTestId('current-patient-chart')).toHaveText(EIGHTEEN_CHART);
        const layout = await readSettled();
        const detail = JSON.stringify({ width, layout });
        assert.equal(layout.innerWidth, width, detail);
        const chip = requireBox(layout.chip, 'chip', detail);
        const name = requireBox(layout.name, 'name', detail);
        const chart = requireBox(layout.chart, 'chart', detail);
        const input = requireBox(layout.input, 'input', detail);
        assertOneRow(layout, detail);
        assert.equal(name.text, M_NAME, detail);
        assert.ok(name.scrollWidth > name.clientWidth, detail);
        assert.equal(chart.text, EIGHTEEN_CHART, detail);
        assert.equal(chart.scrollWidth, chart.clientWidth, detail);
        assert.ok(Math.abs(chart.top - name.top) <= SAME_LINE_TOP_SLACK_PX, detail);
        const contentRight = chip.right - PATIENT_CHIP_PADDING_RIGHT_PX - PATIENT_CHIP_BORDER_RIGHT_PX;
        assert.ok(chart.right <= contentRight + GLYPH_OVERSHOOT_PX, detail);
        const limit = patientZoneLimit(layout.innerWidth);
        assert.ok(chip.width <= limit + VIEWPORT_UNIT_SLACK_PX, detail);
        assert.ok(input.width >= QUICK_LINE_MIN_PX, detail);
      }
    } finally {
      await restorePage();
    }
  });
});
