import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  BookAppointmentRequest,
  CancelledVisitPayload,
  ChartNotePayload,
  ChartStopPayload,
  ChartSummaryPayload,
  DayBookPayload,
  DueRecallPayload,
  ShortNoticePayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard, type FetchRule } from './browser.ts';
import {
  assertBannerFitted,
  chartIdOf,
  openChartAsClinician,
  openMarisolAsClinician,
  pageJson,
  settleAndUndo,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID, dayBookOf, heldChairs, openAt, providerBusy } from './emergency.ts';
import { pressSequence } from './keyboard.ts';
import { bodyOf, liveNoteWith, marker, postNoteCommand, seedSignedNote } from './notes.ts';

const page = new Browser('prakari-bar-clearance', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const DESKTOP_WIDTH = 1280;
const DESKTOP_HEIGHT = 720;
const NARROW_DAYBOOK_WIDTH = 900;
const NARROW_CHART_WIDTH = 1100;
const PINNED_CLOCK = '10:00';
const SCROLL_EPSILON = 1;

type Clearance = {
  overflows: boolean;
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
  scrollerBottom: number;
  itemBottom: number;
  barTop: number;
  cx: number;
  cy: number;
  hitItem: boolean;
  hitDesc: string;
};

async function scrollElementAndMeasure(scrollerSelector: string, itemSelector: string, pickLowest = false): Promise<Clearance> {
  const result = await page.evalScript(
    `(() => new Promise((resolve) => {
      const scroller = document.querySelector(${JSON.stringify(scrollerSelector)});
      const bar = document.querySelector('[data-testid="command-bar"]');
      if (!(scroller instanceof HTMLElement) || !(bar instanceof HTMLElement)) {
        resolve({ error: 'missing scroller or bar' });
        return;
      }
      const chooseItem = () => {
        const list = Array.from(scroller.querySelectorAll(${JSON.stringify(itemSelector)})).filter((el) => {
          const box = el.getBoundingClientRect();
          return box.width > 0 && box.height > 0;
        });
        if (list.length === 0) return null;
        if (!${JSON.stringify(pickLowest)}) return list[list.length - 1];
        return list.reduce((best, node) =>
          node.getBoundingClientRect().bottom > best.getBoundingClientRect().bottom ? node : best
        );
      };
      const finish = () => {
        const item = chooseItem();
        if (!(item instanceof Element)) {
          resolve({ error: 'missing item' });
          return;
        }
        const scrollerBox = scroller.getBoundingClientRect();
        const itemBox = item.getBoundingClientRect();
        const barBox = bar.getBoundingClientRect();
        const cx = itemBox.left + itemBox.width / 2;
        const cy = itemBox.top + itemBox.height / 2;
        const hit = document.elementFromPoint(cx, cy);
        const desc = hit === null ? 'null' : hit.tagName.toLowerCase() + '[data-testid=' + (hit.getAttribute('data-testid') || '') + ']';
        resolve({
          overflows: scroller.scrollHeight > scroller.clientHeight + 1,
          scrollTop: scroller.scrollTop,
          scrollHeight: scroller.scrollHeight,
          clientHeight: scroller.clientHeight,
          scrollerBottom: scrollerBox.bottom,
          itemBottom: itemBox.bottom,
          barTop: barBox.top,
          cx,
          cy,
          hitItem: hit !== null && (hit === item || item.contains(hit)),
          hitDesc: desc,
        });
      };
      window.scrollTo(0, 0);
      const maxTop = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
      scroller.scrollTop = maxTop;
      let tries = 0;
      const settle = () => {
        const currentMax = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
        if (currentMax > 0 && Math.abs(scroller.scrollTop - currentMax) > 1 && tries < 20) {
          tries += 1;
          scroller.scrollTop = currentMax;
          requestAnimationFrame(settle);
          return;
        }
        const item = chooseItem();
        if (item instanceof Element && scroller.scrollWidth > scroller.clientWidth + 1) {
          const sBox = scroller.getBoundingClientRect();
          const iBox = item.getBoundingClientRect();
          if (iBox.right > sBox.right || iBox.left < sBox.left) {
            scroller.scrollLeft += iBox.left - sBox.left;
          }
        }
        requestAnimationFrame(() => requestAnimationFrame(finish));
      };
      requestAnimationFrame(settle);
    }))()`,
  );
  const measured = result.result as Clearance | { error: string };
  assert.ok(measured && !('error' in measured), JSON.stringify(measured));
  return measured;
}

async function scrollWindowAndMeasure(itemSelector: string): Promise<Clearance> {
  const result = await page.evalScript(
    `(() => new Promise((resolve) => {
      const bar = document.querySelector('[data-testid="command-bar"]');
      const items = Array.from(document.querySelectorAll(${JSON.stringify(itemSelector)}));
      const item = items[items.length - 1] || null;
      if (!(bar instanceof HTMLElement) || !(item instanceof Element)) {
        resolve({ error: 'missing bar or item' });
        return;
      }
      const root = document.documentElement;
      const finish = () => {
        const itemBox = item.getBoundingClientRect();
        const barBox = bar.getBoundingClientRect();
        const cx = itemBox.left + itemBox.width / 2;
        const cy = itemBox.top + itemBox.height / 2;
        const hit = document.elementFromPoint(cx, cy);
        const desc = hit === null ? 'null' : hit.tagName.toLowerCase() + '[data-testid=' + (hit.getAttribute('data-testid') || '') + ']';
        resolve({
          overflows: root.scrollHeight > window.innerHeight + 1,
          scrollTop: window.scrollY,
          scrollHeight: root.scrollHeight,
          clientHeight: window.innerHeight,
          scrollerBottom: window.innerHeight,
          itemBottom: itemBox.bottom,
          barTop: barBox.top,
          cx,
          cy,
          hitItem: hit !== null && (hit === item || item.contains(hit)),
          hitDesc: desc,
        });
      };
      window.scrollTo(0, root.scrollHeight);
      let tries = 0;
      const settle = () => {
        const maxY = Math.max(0, root.scrollHeight - window.innerHeight);
        if (maxY > 0 && Math.abs(window.scrollY - maxY) > 1 && tries < 20) {
          tries += 1;
          window.scrollTo(0, maxY);
          requestAnimationFrame(settle);
          return;
        }
        requestAnimationFrame(() => requestAnimationFrame(finish));
      };
      requestAnimationFrame(settle);
    }))()`,
  );
  const measured = result.result as Clearance | { error: string };
  assert.ok(measured && !('error' in measured), JSON.stringify(measured));
  return measured;
}

function assertClear(measured: Clearance, label: string, requireOverflow = true): void {
  const detail = `${label}: ${JSON.stringify(measured)}`;
  if (requireOverflow) {
    assert.equal(measured.overflows, true, detail);
    assert.ok(measured.scrollTop > 0, detail);
    assert.ok(Math.abs(measured.scrollTop + measured.clientHeight - measured.scrollHeight) <= SCROLL_EPSILON, detail);
  }
  assert.ok(measured.itemBottom <= measured.barTop, detail);
  assert.equal(measured.hitItem, true, detail);
}

async function openDayBookAt(
  width: number,
  height: number,
  rules: FetchRule[] = [],
): Promise<{ day: string; officeId: string }> {
  await page.setViewport(width, height);
  const opened = await openAt(page, DEMO_USERS.clinician, PINNED_CLOCK, { rules });
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  return { day: opened.day, officeId: opened.officeId };
}

async function pinnedChartDate(chartId: string): Promise<string> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/stops`);
  assert.equal(response.ok, true);
  const stops = response.body as ChartStopPayload[];
  const pinned = stops.find((stop) => stop.pinned)?.date ?? '';
  assert.notEqual(pinned, '');
  return pinned;
}

it('the day book rail slot clears the command bar at 1280x720', async () => {
  await guard(page, 'day book rail slot clearance', async () => {
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    const measured = await scrollElementAndMeasure('.rail-slot', '[data-testid="recall-open"]');
    assertClear(measured, 'day book rail slot');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
  });
});

it('the day book side panel clears the command bar at 1280x720', async () => {
  await guard(page, 'day book side panel clearance', async () => {
    const { day, officeId } = await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    const people = (await pageJson(page, '/api/people?q=Wren')).body as Array<{
      display_name: string;
      patient_id: string | null;
      chart_id: string | null;
    }>;
    const wren = people.find((entry) => entry.display_name.startsWith('Wren Ashdown'));
    assert.ok(wren?.patient_id && wren.chart_id);
    const chartId = wren.chart_id;
    const codesRes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
    assert.equal(codesRes.ok, true, JSON.stringify(codesRes.body));
    const codes = (codesRes.body as { codes: Array<{ id: string; treatment_area: string }> }).codes;
    const toothCode = codes.find((code) => code.treatment_area === 'tooth');
    assert.ok(toothCode);
    const planCommand = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'plan_items',
            items: ['2', '3', '4', '5', '6', '7', '10', '11', '12', '13', '14', '15'].map((tooth) => ({
              procedure_code_id: toothCode.id,
              phase: 1,
              target: { numbering_system: 'universal', tooth, surfaces: null, region_kind: null, region: null },
              material: null,
              alloy: null,
            })),
          },
        ],
      },
    });
    assert.equal(planCommand.ok, true, JSON.stringify(planCommand.body));
    let appointmentId: string | null = null;
    try {
      const summary = (await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`)).body as ChartSummaryPayload;
      const planItemIds = (summary.plan?.items ?? []).map((item) => item.plan_item_id);
      assert.ok(planItemIds.length >= 12, `expected >= 12 plan items, got ${planItemIds.length}`);
      const book: DayBookPayload = await dayBookOf(page, officeId, day);
      const providers = (await pageJson(page, `/api/providers?office_id=${officeId}`)).body as Array<{ id: string }>;
      const held = heldChairs(book, '22:00', 30);
      const chair = book.operatories.find((entry) => entry.kind === 'chair' && !held.includes(entry.id));
      const provider = providers.find((entry) => !providerBusy(book, entry.id, '22:00', 30));
      assert.ok(chair && provider);
      const request: BookAppointmentRequest = {
        idempotency_key: crypto.randomUUID(),
        patient_id: wren.patient_id,
        office_id: officeId,
        appointment_type_id: EMERGENCY_TYPE_ID,
        starts_local: `${day}T22:00:00`,
        minutes: 30,
        operatory_id: chair.id,
        provider_id: provider.id,
        exam_dentist_id: null,
        plan_item_ids: planItemIds,
      };
      const booked = await pageJson(page, '/api/appointments', { method: 'POST', body: request });
      assert.equal(booked.ok, true, JSON.stringify(booked.body));
      appointmentId = (booked.body as { appointment_id: string }).appointment_id;
      await page.reload();
      await expect(page.getByTestId('appointment-card').first()).toBeVisible();
      await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
      await page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`).click();
      await expect(page.getByTestId('patient-estimate')).toBeVisible();
      await expect(page.getByTestId('visit-primary')).toBeVisible();
      const measured = await scrollElementAndMeasure('[data-testid="side-panel"] .scroll', '[data-testid="patient-estimate"]');
      assertClear(measured, 'day book side panel');
      assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
      const footer = await scrollElementAndMeasure('[data-testid="side-panel"]', '[data-testid="visit-primary"]');
      assertClear(footer, 'day book side panel footer', false);
      assert.ok(footer.scrollerBottom <= footer.barTop, JSON.stringify(footer));
    } finally {
      if (appointmentId !== null) {
        const cancelled = await pageJson(page, `/api/appointments/${appointmentId}/cancel`, { method: 'POST' });
        assert.equal(cancelled.ok, true, JSON.stringify(cancelled.body));
      }
    }
  });
});

it('the day book week view clears the command bar at 1280x720', async () => {
  await guard(page, 'day book week view clearance', async () => {
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await pressSequence(page, ['Control+Space', 'v', 'w']);
    await expect(page.getByTestId('week-view')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('week-card').first()).toBeVisible();
    const measured = await scrollElementAndMeasure('[data-testid="week-view"]', '[data-testid="week-card"]', true);
    assertClear(measured, 'day book week view');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
  });
});

it('the day book at 900px wide clears the command bar by window scroll', async () => {
  await guard(page, 'day book narrow window scroll clearance', async () => {
    await openDayBookAt(NARROW_DAYBOOK_WIDTH, DESKTOP_HEIGHT);
    await page.getByRole('button', { name: /^Marisol Vega,/ }).click();
    await expect(page.getByTestId('panel-name')).toHaveText('Marisol Vega');
    await expect(page.getByTestId('visit-primary')).toBeVisible();
    const measured = await scrollWindowAndMeasure('[data-testid="side-panel"] [data-testid="visit-primary"]');
    assertClear(measured, 'day book at 900px');
  });
});

it('the chart rail clears the command bar at 1280x720', async () => {
  await guard(page, 'chart rail clearance', async () => {
    await page.setViewport(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await openMarisolAsClinician(page);
    await expect(page.getByTestId('chart-patient')).toBeVisible();
    await expect(page.getByTestId('chart-legend')).toBeVisible();
    const measured = await scrollElementAndMeasure('[data-testid="chart-rail"]', '[data-testid="chart-legend"] li');
    assertClear(measured, 'chart rail');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
  });
});

it('the chart tooth panel clears the command bar at 1280x720', async () => {
  await guard(page, 'chart tooth panel clearance', async () => {
    await page.setViewport(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await openMarisolAsClinician(page);
    await expect(page.getByTestId('chart-patient')).toBeVisible();
    const chartId = await chartIdOf(page);
    const today = await pinnedChartDate(chartId);
    const ids: string[] = [];
    const findings = [
      { finding_type: 'caries', surfaces: 'M' },
      { finding_type: 'caries', surfaces: 'D' },
      { finding_type: 'fracture', surfaces: 'O' },
      { finding_type: 'defective_restoration', surfaces: 'B' },
    ];
    try {
      for (const item of findings) {
        const res = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            commands: [
              {
                command: 'record_finding',
                input: {
                  chart_id: chartId,
                  finding_type: item.finding_type,
                  observed_on: today,
                  target: {
                    numbering_system: 'universal',
                    tooth: '19',
                    surfaces: item.surfaces,
                    region_kind: null,
                    region: null,
                  },
                  material: null,
                  alloy: null,
                  label: null,
                  missing_reason: null,
                },
              },
            ],
          },
        });
        assert.equal(res.ok, true, JSON.stringify(res.body));
        const body = res.body as { command_id?: string; command_ids?: string[] };
        if (body.command_id) ids.push(body.command_id);
        if (Array.isArray(body.command_ids)) ids.push(...body.command_ids);
      }
      await page.reload();
      await expect(page.getByTestId('odontogram')).toBeVisible();
      await expect(page.getByTestId('chart-patient')).toBeVisible();
      await page.getByTestId('tooth-19').click();
      if ((await page.getByTestId('tooth-card').count()) > 0) {
        await page.press('Escape');
        await expect(page.getByTestId('tooth-card')).toHaveCount(0);
      }
      await expect(page.getByTestId('tooth-panel-title')).toHaveText('Tooth 19');
      const measured = await scrollElementAndMeasure('[data-testid="tooth-panel"] .columns', '[data-testid="tooth-panel-row"]', true);
      assertClear(measured, 'chart tooth panel');
      assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
    } finally {
      await settleAndUndo(page, ids);
    }
  });
});

it('the chart notes list clears the command bar at 1280x720', async () => {
  await guard(page, 'chart notes list clearance', async () => {
    await page.setViewport(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await openChartAsClinician(page, 'Lowell Ahern');
    await expect(page.getByTestId('chart-patient')).toBeVisible();
    const tag = marker();
    const original: ChartNotePayload = await seedSignedNote(page, `Clearance check ${tag}`);
    const revised = await postNoteCommand(page, {
      command: 'add_note_revision',
      note_id: original.id,
      body: bodyOf({ S: `Revised ${tag}`, O: 'Updated exam findings for overflow check' }),
      reason: 'Added follow-up detail',
    });
    assert.equal(revised.ok, true, JSON.stringify(revised.body));
    const current = await liveNoteWith(page, `Revised ${tag}`);
    const signedAgain = await postNoteCommand(page, {
      command: 'sign_note',
      note_id: current.id,
      revision_hash: current.revision_hash,
    });
    assert.equal(signedAgain.ok, true, JSON.stringify(signedAgain.body));
    const revisedAgain = await postNoteCommand(page, {
      command: 'add_note_revision',
      note_id: original.id,
      body: bodyOf({ S: `Final ${tag}`, O: 'Second follow-up line for scroll overflow' }),
      reason: 'Added second detail',
    });
    assert.equal(revisedAgain.ok, true, JSON.stringify(revisedAgain.body));
    await page.reload();
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toBeVisible();
    await page.locator('[data-testid="notes-card"] .earlier summary').click();
    await expect(page.locator('[data-testid="notes-card"] .earlier')).toHaveAttribute('open', '');
    await expect(page.getByTestId('note-revision').first()).toBeVisible();
    const measured = await scrollElementAndMeasure('[data-testid="notes-card"] .list', '[data-testid="note-revision"]');
    assertClear(measured, 'chart notes list');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
  });
});

it('the chart perio grid clears the command bar at 1280x720', async () => {
  await guard(page, 'chart perio grid clearance', async () => {
    await page.setViewport(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await openMarisolAsClinician(page);
    await expect(page.getByTestId('chart-patient')).toBeVisible();
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    const cell = await scrollElementAndMeasure('[data-testid="perio-grid"]', '[data-testid="perio-arch-lower"] .cell', true);
    assertClear(cell, 'chart perio grid cell', false);
    assert.ok(cell.scrollerBottom <= cell.barTop, JSON.stringify(cell));
    const lowestRow = await scrollElementAndMeasure(
      '[data-testid="perio-grid"]',
      '[data-testid="perio-arch-lower"] [data-row="cal"] .figure',
      true,
    );
    assertClear(lowestRow, 'chart perio grid cal row', false);
    assert.ok(lowestRow.scrollerBottom <= lowestRow.barTop, JSON.stringify(lowestRow));
  });
});

it('the chart body under 1200px clears the command bar', async () => {
  await guard(page, 'chart narrow body clearance', async () => {
    await page.setViewport(NARROW_CHART_WIDTH, DESKTOP_HEIGHT);
    await openMarisolAsClinician(page);
    await assertBannerFitted(page);
    await expect(page.getByTestId('chart-legend')).toBeVisible();
    const measured = await scrollElementAndMeasure('[data-testid="chart"] .body', '[data-testid="chart-legend"] li');
    assertClear(measured, 'chart body under 1200px');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
  });
});

const LONG_LIST_COUNT = 40;

type ButtonHit = {
  buttonBottom: number;
  barTop: number;
  cx: number;
  cy: number;
  hitButton: boolean;
  hitDesc: string;
};

type DocumentScroll = {
  scrollY: number;
  scrollHeight: number;
  innerHeight: number;
  barTop: number;
  barHeight: number;
  shellPaddingBottom: number;
  pageBottom: number;
};

type HighlightBox = {
  patient: string | null;
  rowTop: number;
  rowBottom: number;
  scrollerTop: number;
  scrollerBottom: number;
  scrollerScrollTop: number;
  barTop: number;
  hitRow: boolean;
  hitDesc: string;
};

async function fetchRealRecall(path: '/api/recall/due' | '/api/recall/unbooked'): Promise<DueRecallPayload[]> {
  const token = await page.signInAs(DEMO_USERS.clinician);
  const response = await page.request(path, { headers: { cookie: `session=${token}` } });
  assert.equal(response.status, 200, `${path} returned ${response.status}`);
  const rows = (await response.json()) as DueRecallPayload[];
  assert.ok(Array.isArray(rows) && rows.length > 0, `expected non-empty ${path}`);
  return rows;
}

function repeatRecallRows(realRows: DueRecallPayload[], count: number): DueRecallPayload[] {
  const first = realRows[0];
  assert.ok(first);
  const distinctBookable =
    realRows.find((entry) => entry.bookable && entry.patient_id !== first.patient_id) ??
    realRows.find((entry) => entry.bookable);
  assert.ok(distinctBookable, `expected a bookable row in ${JSON.stringify(realRows)}`);
  const repeated: DueRecallPayload[] = [];
  for (let index = 0; index < count; index += 1) {
    const source = index === count - 1 ? distinctBookable : realRows[index % realRows.length];
    assert.ok(source);
    repeated.push({
      ...source,
      chart_id: `${source.chart_id}-copy-${index + 1}`,
      patient_name: `${source.patient_name} #${index + 1}`,
    });
  }
  return repeated;
}

async function measureLastRecallBookButton(): Promise<ButtonHit> {
  const result = await page.evalScript(
    `(() => {
      const rows = Array.from(document.querySelectorAll('[data-testid="recall-row"]'));
      const last = rows[rows.length - 1] || null;
      const button = last ? last.querySelector('[data-testid="recall-book"]') : null;
      const bar = document.querySelector('[data-testid="command-bar"]');
      if (!(button instanceof HTMLElement) || !(bar instanceof HTMLElement)) {
        return { error: 'missing recall book button or command bar' };
      }
      const buttonBox = button.getBoundingClientRect();
      const barBox = bar.getBoundingClientRect();
      const cx = buttonBox.left + buttonBox.width / 2;
      const cy = buttonBox.top + buttonBox.height / 2;
      const hit = document.elementFromPoint(cx, cy);
      const desc = hit === null ? 'null' : hit.tagName.toLowerCase() + '[data-testid=' + (hit.getAttribute('data-testid') || '') + ']';
      return {
        buttonBottom: buttonBox.bottom,
        barTop: barBox.top,
        cx,
        cy,
        hitButton: hit !== null && (hit === button || button.contains(hit)),
        hitDesc: desc,
      };
    })()`,
  );
  const measured = result.result as ButtonHit | { error: string };
  assert.ok(measured && !('error' in measured), JSON.stringify(measured));
  return measured;
}

async function readDocumentScroll(): Promise<DocumentScroll> {
  const result = await page.evalScript(
    `(() => {
      const root = document.documentElement;
      const bar = document.querySelector('[data-testid="command-bar"]');
      const shell = document.querySelector('.app-shell');
      const pageEl = document.querySelector('.page');
      if (!(bar instanceof HTMLElement) || !(shell instanceof HTMLElement) || !(pageEl instanceof HTMLElement)) {
        return { error: 'missing bar, app-shell or page' };
      }
      const barBox = bar.getBoundingClientRect();
      const pageBox = pageEl.getBoundingClientRect();
      return {
        scrollY: window.scrollY,
        scrollHeight: root.scrollHeight,
        innerHeight: window.innerHeight,
        barTop: barBox.top,
        barHeight: barBox.height,
        shellPaddingBottom: parseFloat(getComputedStyle(shell).paddingBottom),
        pageBottom: pageBox.bottom,
      };
    })()`,
  );
  const measured = result.result as DocumentScroll | { error: string };
  assert.ok(measured && !('error' in measured), JSON.stringify(measured));
  return measured;
}

async function clickAt(x: number, y: number): Promise<void> {
  await page.run(['mouse', 'move', String(Math.round(x)), String(Math.round(y))]);
  await page.run(['mouse', 'down', 'left']);
  await page.run(['mouse', 'up', 'left']);
}

async function assertBookingStartedFor(patientId: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  const before = (await page.fetchLog()).length;
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  const log = (await page.fetchLog()).slice(before);
  const providersRead = log.find(
    (entry) => entry.method === 'GET' && entry.url.includes('/api/booking-providers'),
  );
  assert.ok(providersRead, `expected /api/booking-providers request in ${JSON.stringify(log)}`);
  const params = new URL(providersRead.url, 'http://localhost').searchParams;
  assert.equal(params.get('patient_id'), patientId, providersRead.url);
  for (let step = 0; step < 3; step += 1) {
    if ((await page.getByTestId('command-menu').count()) === 0) break;
    await page.press('Escape');
  }
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

async function measureHighlightedRecallRow(): Promise<HighlightBox> {
  const result = await page.evalScript(
    `(() => {
      const scroller = document.querySelector('[data-testid="recall-list"]');
      const row = document.querySelector('[data-testid="recall-row"][data-highlighted="true"]');
      const bar = document.querySelector('[data-testid="command-bar"]');
      if (!(scroller instanceof HTMLElement) || !(row instanceof HTMLElement) || !(bar instanceof HTMLElement)) {
        return { error: 'missing recall scroller, highlighted row or command bar' };
      }
      const sBox = scroller.getBoundingClientRect();
      const rBox = row.getBoundingClientRect();
      const bBox = bar.getBoundingClientRect();
      const cx = rBox.left + rBox.width / 2;
      const cy = rBox.top + rBox.height / 2;
      const hit = document.elementFromPoint(cx, cy);
      const desc = hit === null ? 'null' : hit.tagName.toLowerCase() + '[data-testid=' + (hit.getAttribute('data-testid') || '') + ']';
      return {
        patient: row.getAttribute('data-patient'),
        rowTop: rBox.top,
        rowBottom: rBox.bottom,
        scrollerTop: sBox.top,
        scrollerBottom: sBox.bottom,
        scrollerScrollTop: scroller.scrollTop,
        barTop: bBox.top,
        hitRow: hit !== null && (hit === row || row.contains(hit)),
        hitDesc: desc,
      };
    })()`,
  );
  const measured = result.result as HighlightBox | { error: string };
  assert.ok(measured && !('error' in measured), JSON.stringify(measured));
  return measured;
}

it('the day book recall due list clears the command bar at 1280x720', async () => {
  await guard(page, 'day book recall due clearance', async () => {
    const longRows = repeatRecallRows(await fetchRealRecall('/api/recall/due'), LONG_LIST_COUNT);
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT, [
      { urlIncludes: '/api/recall/due', method: 'GET', respond: { body: longRows } },
    ]);
    await page.getByTestId('recall-open').click();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('recall-row')).toHaveCount(LONG_LIST_COUNT);
    const measured = await scrollElementAndMeasure('[data-testid="recall-list"]', '[data-testid="recall-row"]');
    assertClear(measured, 'day book recall due list');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
    const doc = await readDocumentScroll();
    assert.equal(doc.scrollY, 0, JSON.stringify(doc));
    assert.ok(doc.scrollHeight <= doc.innerHeight, JSON.stringify(doc));
    const button = await measureLastRecallBookButton();
    assert.ok(button.buttonBottom <= button.barTop, JSON.stringify(button));
    assert.equal(button.hitButton, true, JSON.stringify(button));
    await clickAt(button.cx, button.cy);
    await assertBookingStartedFor(longRows[LONG_LIST_COUNT - 1]!.patient_id);
  });
});

it('the day book recall unbooked list clears the command bar at 1280x720', async () => {
  await guard(page, 'day book recall unbooked clearance', async () => {
    const longRows = repeatRecallRows(await fetchRealRecall('/api/recall/unbooked'), LONG_LIST_COUNT);
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT, [
      { urlIncludes: '/api/recall/unbooked', method: 'GET', respond: { body: longRows } },
    ]);
    await page.getByTestId('recall-open').click();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await page.getByTestId('recall-view-unbooked').click();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('recall-row')).toHaveCount(LONG_LIST_COUNT);
    const measured = await scrollElementAndMeasure('[data-testid="recall-list"]', '[data-testid="recall-row"]');
    assertClear(measured, 'day book recall unbooked list');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
    const doc = await readDocumentScroll();
    assert.equal(doc.scrollY, 0, JSON.stringify(doc));
    assert.ok(doc.scrollHeight <= doc.innerHeight, JSON.stringify(doc));
    const button = await measureLastRecallBookButton();
    assert.ok(button.buttonBottom <= button.barTop, JSON.stringify(button));
    assert.equal(button.hitButton, true, JSON.stringify(button));
    await clickAt(button.cx, button.cy);
    await assertBookingStartedFor(longRows[LONG_LIST_COUNT - 1]!.patient_id);
  });
});

it('keys move recall highlight to the last row inside the scroller and above the command bar at 1280x720', async () => {
  await guard(page, 'day book recall keys clearance', async () => {
    const longRows = repeatRecallRows(await fetchRealRecall('/api/recall/due'), LONG_LIST_COUNT);
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT, [
      { urlIncludes: '/api/recall/due', method: 'GET', respond: { body: longRows } },
    ]);
    await pressSequence(page, ['Control+Space', 'g', 'r']);
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('recall-row')).toHaveCount(LONG_LIST_COUNT);
    const highlighted = page.locator('[data-testid="recall-row"][data-highlighted="true"]');
    await expect(highlighted).toHaveAttribute('data-patient', longRows[0]!.patient_name);
    for (let index = 1; index < LONG_LIST_COUNT; index += 1) {
      await page.press('j');
      await expect(highlighted).toHaveAttribute('data-patient', longRows[index]!.patient_name);
    }
    const atBottom = await measureHighlightedRecallRow();
    assert.equal(atBottom.patient, longRows[LONG_LIST_COUNT - 1]!.patient_name, JSON.stringify(atBottom));
    assert.ok(atBottom.scrollerScrollTop > 0, JSON.stringify(atBottom));
    assert.ok(atBottom.rowTop >= atBottom.scrollerTop - SCROLL_EPSILON, JSON.stringify(atBottom));
    assert.ok(atBottom.rowBottom <= atBottom.scrollerBottom + SCROLL_EPSILON, JSON.stringify(atBottom));
    assert.ok(atBottom.rowBottom <= atBottom.barTop, JSON.stringify(atBottom));
    assert.equal(atBottom.hitRow, true, JSON.stringify(atBottom));
    await pressSequence(page, ['Control+Space', 'l', 'b']);
    await assertBookingStartedFor(longRows[LONG_LIST_COUNT - 1]!.patient_id);
    for (let index = LONG_LIST_COUNT - 2; index >= 0; index -= 1) {
      await page.press('k');
      await expect(highlighted).toHaveAttribute('data-patient', longRows[index]!.patient_name);
    }
    const atTop = await measureHighlightedRecallRow();
    assert.equal(atTop.patient, longRows[0]!.patient_name, JSON.stringify(atTop));
    assert.ok(atTop.rowTop >= atTop.scrollerTop - SCROLL_EPSILON, JSON.stringify(atTop));
    assert.ok(atTop.rowBottom <= atTop.scrollerBottom + SCROLL_EPSILON, JSON.stringify(atTop));
  });
});

it('the long recall list clears the command bar at 900px wide', async () => {
  await guard(page, 'day book recall narrow clearance', async () => {
    const longRows = repeatRecallRows(await fetchRealRecall('/api/recall/due'), LONG_LIST_COUNT);
    await openDayBookAt(NARROW_DAYBOOK_WIDTH, DESKTOP_HEIGHT, [
      { urlIncludes: '/api/recall/due', method: 'GET', respond: { body: longRows } },
    ]);
    await page.getByTestId('recall-open').click();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('recall-row')).toHaveCount(LONG_LIST_COUNT);
    const listScroll = await page.evalScript(
      `(() => {
        const el = document.querySelector('[data-testid="recall-list"]');
        if (!(el instanceof HTMLElement)) return { error: 'missing recall list' };
        return { scrollHeight: el.scrollHeight, clientHeight: el.clientHeight };
      })()`,
    );
    const listBox = listScroll.result as { scrollHeight: number; clientHeight: number };
    assert.equal(listBox.scrollHeight, listBox.clientHeight, JSON.stringify(listBox));
    await page.evalScript(
      `(() => new Promise((resolve) => {
        const root = document.documentElement;
        window.scrollTo(0, root.scrollHeight);
        requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
      }))()`,
    );
    const atEnd = await readDocumentScroll();
    assert.ok(atEnd.scrollHeight > atEnd.innerHeight + 1, JSON.stringify(atEnd));
    assert.ok(atEnd.scrollY > 0, JSON.stringify(atEnd));
    assert.equal(atEnd.shellPaddingBottom, atEnd.barHeight, JSON.stringify(atEnd));
    assert.ok(atEnd.pageBottom <= atEnd.barTop + SCROLL_EPSILON, JSON.stringify(atEnd));
    await page.evalScript(
      `(() => new Promise((resolve) => {
        const rows = Array.from(document.querySelectorAll('[data-testid="recall-row"]'));
        const last = rows[rows.length - 1];
        if (last instanceof HTMLElement) last.scrollIntoView({ block: 'end' });
        requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
      }))()`,
    );
    const rowHit = await page.evalScript(
      `(() => {
        const rows = Array.from(document.querySelectorAll('[data-testid="recall-row"]'));
        const last = rows[rows.length - 1];
        const bar = document.querySelector('[data-testid="command-bar"]');
        if (!(last instanceof HTMLElement) || !(bar instanceof HTMLElement)) return { error: 'missing row or bar' };
        const rBox = last.getBoundingClientRect();
        const bBox = bar.getBoundingClientRect();
        const cx = rBox.left + rBox.width / 2;
        const cy = rBox.top + rBox.height / 2;
        const hit = document.elementFromPoint(cx, cy);
        return {
          rowTop: rBox.top,
          rowBottom: rBox.bottom,
          barTop: bBox.top,
          hitRow: hit !== null && (hit === last || last.contains(hit)),
        };
      })()`,
    );
    const measuredRow = rowHit.result as { rowTop: number; rowBottom: number; barTop: number; hitRow: boolean };
    assert.ok(measuredRow.rowTop >= 0, JSON.stringify(measuredRow));
    assert.ok(measuredRow.rowBottom <= measuredRow.barTop, JSON.stringify(measuredRow));
    assert.equal(measuredRow.hitRow, true, JSON.stringify(measuredRow));
    const button = await measureLastRecallBookButton();
    assert.ok(button.buttonBottom <= button.barTop, JSON.stringify(button));
    assert.equal(button.hitButton, true, JSON.stringify(button));
    await clickAt(button.cx, button.cy);
    await assertBookingStartedFor(longRows[LONG_LIST_COUNT - 1]!.patient_id);
  });
});

it('a short recall list has no scrollbar and does not scroll the document at 1280x720', async () => {
  await guard(page, 'day book short recall list', async () => {
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await page.getByTestId('recall-open').click();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await expect(page.getByTestId('recall-row')).toHaveCount(3);
    const measured = await page.evalScript(
      `(() => {
        const list = document.querySelector('[data-testid="recall-list"]');
        const rows = Array.from(document.querySelectorAll('[data-testid="recall-row"]'));
        const last = rows[rows.length - 1];
        const bar = document.querySelector('[data-testid="command-bar"]');
        const root = document.documentElement;
        if (!(list instanceof HTMLElement) || !(last instanceof HTMLElement) || !(bar instanceof HTMLElement)) {
          return { error: 'missing list, row or bar' };
        }
        const rBox = last.getBoundingClientRect();
        const bBox = bar.getBoundingClientRect();
        const hit = document.elementFromPoint(rBox.left + rBox.width / 2, rBox.top + rBox.height / 2);
        return {
          listScrollHeight: list.scrollHeight,
          listClientHeight: list.clientHeight,
          docScrollHeight: root.scrollHeight,
          innerHeight: window.innerHeight,
          rowBottom: rBox.bottom,
          barTop: bBox.top,
          hitRow: hit !== null && (hit === last || last.contains(hit)),
        };
      })()`,
    );
    const box = measured.result as {
      listScrollHeight: number;
      listClientHeight: number;
      docScrollHeight: number;
      innerHeight: number;
      rowBottom: number;
      barTop: number;
      hitRow: boolean;
    };
    assert.equal(box.listScrollHeight, box.listClientHeight, JSON.stringify(box));
    assert.ok(box.docScrollHeight <= box.innerHeight, JSON.stringify(box));
    assert.ok(box.rowBottom <= box.barTop, JSON.stringify(box));
    assert.equal(box.hitRow, true, JSON.stringify(box));
  });
});

it('the schedule-view-withheld notice in the centre column clears the command bar at 1280x720', async () => {
  await guard(page, 'day book schedule-view-notice clearance', async () => {
    await page.setViewport(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    await page.signInAs(DEMO_USERS.outsideAccountant);
    await page.open('/');
    await expect(page.getByTestId('schedule-view-notice')).toBeVisible();
    const measured = await page.evalScript(
      `(() => {
        const notice = document.querySelector('[data-testid="schedule-view-notice"]');
        const bar = document.querySelector('[data-testid="command-bar"]');
        const root = document.documentElement;
        if (!(notice instanceof HTMLElement) || !(bar instanceof HTMLElement)) {
          return { error: 'missing notice or bar' };
        }
        const nBox = notice.getBoundingClientRect();
        const bBox = bar.getBoundingClientRect();
        const hit = document.elementFromPoint(nBox.left + nBox.width / 2, nBox.top + nBox.height / 2);
        return {
          noticeBottom: nBox.bottom,
          barTop: bBox.top,
          hitNotice: hit !== null && (hit === notice || notice.contains(hit)),
          docScrollHeight: root.scrollHeight,
          innerHeight: window.innerHeight,
        };
      })()`,
    );
    const box = measured.result as {
      noticeBottom: number;
      barTop: number;
      hitNotice: boolean;
      docScrollHeight: number;
      innerHeight: number;
    };
    assert.ok(box.noticeBottom <= box.barTop, JSON.stringify(box));
    assert.equal(box.hitNotice, true, JSON.stringify(box));
    assert.ok(box.docScrollHeight <= box.innerHeight, JSON.stringify(box));
  });
});

it('long unscheduled and short-notice lists stay inside the day book rail slot above the command bar at 1280x720', async () => {
  await guard(page, 'day book long rail lists clearance', async () => {
    const { day: officeDay, officeId } = await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT);
    const asapRes = await pageJson(page, '/api/short-notice');
    assert.equal(asapRes.ok, true);
    const realAsap = asapRes.body as ShortNoticePayload[];
    assert.ok(realAsap.length > 0, 'expected seeded short-notice visit');
    const longAsap: ShortNoticePayload[] = Array.from({ length: LONG_LIST_COUNT }, (_, index) => {
      const source = realAsap[index % realAsap.length]!;
      return { ...source, appointment_id: `${source.appointment_id}-copy-${index + 1}` };
    });
    const day = await dayBookOf(page, officeId, officeDay);
    const candidate = day.appointments.find((visit) => visit.allowed_actions.includes('cancel'));
    let realCancelled: CancelledVisitPayload[] = [];
    if (candidate !== undefined) {
      const cancelled = await pageJson(page, `/api/appointments/${candidate.appointment_id}/cancel`, { method: 'POST' });
      assert.equal(cancelled.ok, true, JSON.stringify(cancelled.body));
      const eventId = (cancelled.body as { event_id: string }).event_id;
      try {
        const listRes = await pageJson(page, '/api/cancelled-visits');
        assert.equal(listRes.ok, true);
        realCancelled = listRes.body as CancelledVisitPayload[];
      } finally {
        const undone = await pageJson(
          page,
          `/api/appointments/${candidate.appointment_id}/undo`,
          { method: 'POST', body: { event_id: eventId } },
        );
        assert.equal(undone.ok, true, JSON.stringify(undone.body));
      }
    }
    assert.ok(realCancelled.length > 0, 'expected a cancelled visit row');
    const longCancelled: CancelledVisitPayload[] = Array.from({ length: LONG_LIST_COUNT }, (_, index) => {
      const source = realCancelled[index % realCancelled.length]!;
      return {
        ...source,
        appointment_id: `${source.appointment_id}-copy-${index + 1}`,
        patient_name: `${source.patient_name} #${index + 1}`,
      };
    });
    await openDayBookAt(DESKTOP_WIDTH, DESKTOP_HEIGHT, [
      { urlIncludes: '/api/cancelled-visits', method: 'GET', respond: { body: longCancelled } },
      { urlIncludes: '/api/short-notice', method: 'GET', respond: { body: longAsap } },
    ]);
    await expect(page.getByTestId('unscheduled-row')).toHaveCount(LONG_LIST_COUNT);
    await expect(page.getByTestId('asap-row')).toHaveCount(LONG_LIST_COUNT);
    const measured = await scrollElementAndMeasure('.rail-slot', '[data-testid="recall-open"]');
    assertClear(measured, 'day book rail slot with long unscheduled and short-notice lists');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
    const doc = await readDocumentScroll();
    assert.equal(doc.scrollY, 0, JSON.stringify(doc));
    assert.ok(doc.scrollHeight <= doc.innerHeight, JSON.stringify(doc));
  });
});

it('the home offered list scrolls above the command bar and its last row takes a click at 1280x480', async () => {
  await guard(page, 'home offered list clearance at 1280x480', async () => {
    await page.setViewport(DESKTOP_WIDTH, 480);
    await page.signInAs(DEMO_USERS.outsideAccountant);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('home-offered-row').first()).toBeVisible();
    const measured = await scrollElementAndMeasure('[data-testid="home-offered-list"]', '[data-testid="home-offered-row"]');
    assertClear(measured, 'home offered list at 1280x480');
    assert.ok(measured.scrollerBottom <= measured.barTop, JSON.stringify(measured));
    const doc = await readDocumentScroll();
    assert.equal(doc.scrollY, 0, JSON.stringify(doc));
    assert.ok(doc.scrollHeight <= doc.innerHeight, JSON.stringify(doc));
    await clickAt(measured.cx, measured.cy);
    await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  });
});

it('the home offered list clears the command bar by window scroll at 900x480', async () => {
  await guard(page, 'home offered list clearance at 900x480', async () => {
    await page.setViewport(NARROW_DAYBOOK_WIDTH, 480);
    await page.signInAs(DEMO_USERS.outsideAccountant);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('home-offered-row').first()).toBeVisible();
    const measured = await scrollWindowAndMeasure('[data-testid="home-offered-row"]');
    assertClear(measured, 'home offered list at 900x480');
    await clickAt(measured.cx, measured.cy);
    await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  });
});
