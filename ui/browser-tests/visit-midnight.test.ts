import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { BookAppointmentRequest, ChartSummaryPayload, ChartVisitPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard, type BrowserElement, type FetchRule } from './browser.ts';
import {
  assertHeaderRule,
  firstOfficeId,
  headerRows,
  officeLocal,
  openChart,
  pageJson,
  resizeChartViewport,
  signInClinician,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID, dayBookOf, heldChairs, openAt, providerBusy } from './emergency.ts';
import { pressSequence, typeIntoFocused } from './keyboard.ts';
import { waitForFetch } from './appointment-undo.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';

const page = new Browser('prakari-visit-midnight', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const NARROWEST_GRID_WIDTH = 900;
const WHOLE_DAY_GRID_HEIGHT = 2400;
const GRID_HEIGHT = 900;
const PINNED_CLOCK = '23:59';
const OVERRIDE_REASON = 'Emergency while the doctor is with another patient';
const ATTEMPTS = 2;

type Booked = {
  day: string;
  chartId: string;
  appointmentId: string;
  chairName: string;
  providerId: string;
  cancelled: boolean;
};

function nextDay(day: string): string {
  const [year, month, date] = day.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, date + 1)).toISOString().slice(0, 10);
}

async function officeDay(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function place(
  day: string,
  patientName: string,
  start: string,
  minutes: number,
  options: { providerId?: string; override?: string } = {},
): Promise<Booked> {
  const officeId = await firstOfficeId(page);
  const dayBook = await dayBookOf(page, officeId, day);
  const providers = (await pageJson(page, `/api/providers?office_id=${officeId}`)).body as Array<{ id: string }>;
  const held = heldChairs(dayBook, start, minutes);
  const chair = dayBook.operatories.find((operatory) => operatory.kind === 'chair' && !held.includes(operatory.id));
  const providerId =
    options.providerId ?? providers.find((candidate) => !providerBusy(dayBook, candidate.id, start, minutes))?.id;
  assert.ok(chair && providerId);
  const people = (await pageJson(page, `/api/people?q=${encodeURIComponent(patientName)}`)).body as Array<{
    display_name: string;
    chart_id: string | null;
    patient_id: string | null;
  }>;
  const person = people.find((entry) => entry.display_name.startsWith(patientName));
  assert.ok(person?.chart_id && person.patient_id);
  const request: BookAppointmentRequest = {
    idempotency_key: crypto.randomUUID(),
    patient_id: person.patient_id,
    office_id: officeId,
    appointment_type_id: EMERGENCY_TYPE_ID,
    starts_local: `${day}T${start}:00`,
    minutes,
    operatory_id: chair.id,
    provider_id: providerId,
    exam_dentist_id: null,
    ...(options.override === undefined ? {} : { double_booking_override: options.override }),
  };
  const response = await pageJson(page, '/api/appointments', { method: 'POST', body: request });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  const appointmentId = (response.body as { appointment_id: string }).appointment_id;
  return { day, chartId: person.chart_id, appointmentId, chairName: chair.name, providerId, cancelled: false };
}

async function cancel(booked: Booked): Promise<void> {
  if (booked.cancelled) return;
  const response = await pageJson(page, `/api/appointments/${booked.appointmentId}/cancel`, { method: 'POST' });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  booked.cancelled = true;
}

function test(name: string, run: (made: Booked[]) => Promise<void>): void {
  it(name, async () => {
    for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {
      await page.signInAs(DEMO_USERS.clinician);
      await page.open('/');
      const startedOn = await officeDay();
      const made: Booked[] = [];
      let failure: unknown = null;
      try {
        await guard(page, name, () => run(made));
      } catch (error) {
        failure = error;
      } finally {
        for (const booked of made) await cancel(booked);
      }
      if (failure === null) return;
      const rolled = (await officeDay()) !== startedOn;
      if (!rolled || attempt === ATTEMPTS) throw failure;
    }
  });
}

async function bookAsTodaysVisit(made: Booked[], patientName: string, start: string, minutes: number): Promise<Booked> {
  for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {
    const day = await officeDay();
    const booked = await place(day, patientName, start, minutes);
    made.push(booked);
    const today = await pageJson(page, `/api/charts/${encodeURIComponent(booked.chartId)}/today-visit`);
    if ((today.body as ChartVisitPayload | null)?.appointment_id === booked.appointmentId) return booked;
    assert.notEqual(await officeDay(), day, 'the visit is not today\'s visit although the office day did not change');
    await cancel(booked);
  }
  throw new Error('the office day rolled over on every attempt');
}

async function summaryProvider(chartId: string): Promise<string> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(response.ok, true);
  const provider = (response.body as ChartSummaryPayload).visit?.provider ?? null;
  assert.ok(provider);
  return provider;
}

async function cardOf(booked: Booked): Promise<DayBookPayload['appointments'][number]> {
  const dayBook = await dayBookOf(page, await firstOfficeId(page), booked.day);
  const card = dayBook.appointments.find((entry) => entry.appointment_id === booked.appointmentId);
  assert.ok(card);
  return card;
}

const PERMISSIONS_ARRIVE_LATE = { method: 'GET', urlIncludes: '/api/permissions', holdFirst: true, holdMs: 3000 } as const;

async function openPinnedDay(rules: FetchRule[] = []): Promise<string> {
  const opened = await openAt(page, DEMO_USERS.clinician, PINNED_CLOCK, { rules });
  await permissionsRead();
  return opened.day;
}

async function permissionsRead(): Promise<void> {
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
}

async function reloadDay(): Promise<void> {
  await page.reload();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await permissionsRead();
}

async function selectCard(name: RegExp): Promise<void> {
  await page.getByRole('button', { name }).click();
}

async function showProviderColumns(): Promise<void> {
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-title')).toBeVisible();
  await page.press('v');
  await page.press('p');
  await expect(page.getByTestId('provider-column').first()).toBeVisible();
}

async function timeFit(name: RegExp) {
  return page.getByRole('button', { name }).evaluate((element: BrowserElement) => {
    const style = getComputedStyle(element);
    const time = element.querySelector('.time');
    const box = element.getBoundingClientRect();
    return {
      width: box.width,
      shared: element.classList.contains('shared'),
      timeRight: time ? time.getBoundingClientRect().right : Number.NaN,
      contentRight: box.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight),
    };
  });
}

test('the banner tooltip reads 5 min for a visit from 23:55 to midnight', async (made) => {
  await signInClinician(page);
  const booked = await bookAsTodaysVisit(made, 'Lowell', '23:55', 5);
  assert.equal((await cardOf(booked)).ends_local, `${nextDay(booked.day)}T00:00:00`);
  await openChart(page, booked.chartId);
  const provider = await summaryProvider(booked.chartId);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute(
    'title',
    `11:55 PM · ${booked.chairName} · ${provider} · Emergency · 5 min`,
  );
});

test('the banner tooltip reads 30 min for a visit from 23:40 to 00:10', async (made) => {
  await signInClinician(page);
  const booked = await bookAsTodaysVisit(made, 'Wren', '23:40', 30);
  assert.equal((await cardOf(booked)).ends_local, `${nextDay(booked.day)}T00:10:00`);
  await openChart(page, booked.chartId);
  const provider = await summaryProvider(booked.chartId);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute(
    'title',
    `11:40 PM · ${booked.chairName} · ${provider} · Emergency · 30 min`,
  );
});

const VIEWPORT_WIDTHS = [900, 1600, 1920];
const ORDINARY_PATIENTS = [
  { name: 'Wren', label: /^Wren Ashdown, Emergency/, start: '23:35', minutes: 20, range: '11:35–11:55' },
  { name: 'Marisol', label: /^Marisol Vega, Emergency/, start: '23:45', minutes: 13, range: '11:45–11:58' },
];
const MIDNIGHT_LABEL = /^Lowell Ahern, Emergency/;
const CLIP_TOLERANCE = 0.01;

async function bookLanes(made: Booked[], day: string, lanes: number): Promise<void> {
  const first = await place(day, 'Lowell', '23:40', 30);
  made.push(first);
  for (const ordinary of ORDINARY_PATIENTS.slice(0, lanes - 1)) {
    made.push(
      await place(day, ordinary.name, ordinary.start, ordinary.minutes, {
        providerId: first.providerId,
        override: OVERRIDE_REASON,
      }),
    );
  }
}

async function timeMeasure(name: RegExp) {
  return page.getByRole('button', { name }).evaluate((element: BrowserElement) => {
    const style = getComputedStyle(element);
    const time = element.querySelector('.time');
    const box = element.getBoundingClientRect();
    const timeBox = time ? time.getBoundingClientRect() : null;
    const contentRight = box.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
    return {
      cardWidth: box.width,
      shared: element.classList.contains('shared'),
      text: time?.textContent ?? '',
      title: time?.getAttribute('title') ?? null,
      timeWidth: timeBox ? timeBox.width : Number.NaN,
      clipped: timeBox ? Math.max(0, timeBox.right - contentRight) : Number.NaN,
    };
  });
}

for (const lanes of [2, 3]) {
  test(`a midnight card in ${lanes} lanes shows its true end in the width of an ordinary range and is clipped no more than it at every viewport`, async (made) => {
    await page.setViewport(VIEWPORT_WIDTHS[0], GRID_HEIGHT);
    const day = await openPinnedDay();
    await bookLanes(made, day, lanes);
    await reloadDay();
    await showProviderColumns();
    await expect(page.getByRole('button', { name: MIDNIGHT_LABEL })).toHaveAttribute(
      'aria-label',
      'Lowell Ahern, Emergency, 11:40–12:10 (+1 day), Unconfirmed',
    );
    for (const width of VIEWPORT_WIDTHS) {
      await page.setViewport(width, GRID_HEIGHT);
      const midnight = await timeMeasure(MIDNIGHT_LABEL);
      assert.equal(midnight.text, '11:40–12:10');
      assert.equal(midnight.title, '11:40 PM–12:10 AM (+1 day)');
      assert.equal(midnight.shared, true);
      for (const ordinary of ORDINARY_PATIENTS.slice(0, lanes - 1)) {
        const measured = await timeMeasure(ordinary.label);
        assert.equal(measured.text, ordinary.range);
        assert.equal(measured.title, null);
        assert.equal(Math.abs(midnight.cardWidth - measured.cardWidth) < CLIP_TOLERANCE, true, `${width}: card widths differ`);
        assert.equal(Math.abs(midnight.timeWidth - measured.timeWidth) < CLIP_TOLERANCE, true, `${width}: ${midnight.timeWidth} against ${measured.timeWidth}`);
        assert.ok(midnight.clipped <= measured.clipped + CLIP_TOLERANCE, `${width}, ${lanes} lanes: midnight clipped ${midnight.clipped}px, ordinary ${measured.clipped}px`);
      }
    }
  });
}

test('the side panel reads the true length and the range of a visit crossing midnight', async (made) => {
  const day = await openPinnedDay();
  made.push(await place(day, 'Lowell', '23:40', 30));
  await reloadDay();
  await selectCard(/^Lowell Ahern, Emergency/);
  const panel = page.getByTestId('side-panel');
  await expect(panel.getByTestId('panel-range')).toHaveText('11:40 PM–12:10 AM (+1 day)');
  await expect(panel.getByTestId('panel-minutes')).toHaveText('30 min');
});

test('the side panel reads 5 min and a day change for a visit ending exactly at midnight', async (made) => {
  const day = await openPinnedDay();
  made.push(await place(day, 'Wren', '23:55', 5));
  await reloadDay();
  await selectCard(/^Wren Ashdown, Emergency/);
  const panel = page.getByTestId('side-panel');
  await expect(panel.getByTestId('panel-range')).toHaveText('11:55 PM–12:00 AM (+1 day)');
  await expect(panel.getByTestId('panel-minutes')).toHaveText('5 min');
});

test('at 1280x720 a 23:50 card scrolled to the end sits above the command bar and takes a real click', async (made) => {
  await page.setViewport(1280, 720);
  const day = await openPinnedDay();
  const booked = await place(day, 'Lowell', '23:50', 10);
  made.push(booked);
  await reloadDay();
  const measurement = await page.evaluate(
    () =>
      new Promise<{
        scrollTop: number;
        scrollHeight: number;
        clientHeight: number;
        gridBottom: number;
        cardBottom: number;
        barTop: number;
        cx: number;
        cy: number;
        hitCard: boolean;
        hitTag: string;
      }>((resolve) => {
        const scroller = document.querySelector('[data-testid="grid-scroller"]') as HTMLElement;
        const bar = document.querySelector('[data-testid="command-bar"]') as HTMLElement;
        const card = document.querySelector('[data-testid="appointment-card"][aria-label^="Lowell Ahern, Emergency"]') as HTMLElement;
        scroller.scrollTop = scroller.scrollHeight;
        const finish = () => {
          const gridBox = scroller.getBoundingClientRect();
          const cardBox = card.getBoundingClientRect();
          const barBox = bar.getBoundingClientRect();
          const cx = cardBox.left + cardBox.width / 2;
          const cy = cardBox.top + cardBox.height / 2;
          const hit = document.elementFromPoint(cx, cy);
          resolve({
            scrollTop: scroller.scrollTop,
            scrollHeight: scroller.scrollHeight,
            clientHeight: scroller.clientHeight,
            gridBottom: gridBox.bottom,
            cardBottom: cardBox.bottom,
            barTop: barBox.top,
            cx,
            cy,
            hitCard: hit !== null && (hit === card || card.contains(hit)),
            hitTag: hit === null ? 'null' : `${hit.tagName.toLowerCase()}[data-testid=${hit.getAttribute('data-testid') ?? ''}]`,
          });
        };
        let tries = 0;
        const waitForEnd = () => {
          const atEnd = Math.abs(scroller.scrollTop + scroller.clientHeight - scroller.scrollHeight) <= 1;
          if (!atEnd && tries < 20) {
            tries += 1;
            scroller.scrollTop = scroller.scrollHeight;
            requestAnimationFrame(waitForEnd);
            return;
          }
          requestAnimationFrame(() => requestAnimationFrame(finish));
        };
        requestAnimationFrame(waitForEnd);
      }),
  );
  assert.ok(measurement.scrollTop > 0, JSON.stringify(measurement));
  assert.ok(
    Math.abs(measurement.scrollTop + measurement.clientHeight - measurement.scrollHeight) <= 1,
    JSON.stringify(measurement),
  );
  assert.ok(measurement.gridBottom <= measurement.barTop, JSON.stringify(measurement));
  assert.ok(measurement.cardBottom <= measurement.barTop, JSON.stringify(measurement));
  assert.equal(measurement.hitCard, true, JSON.stringify(measurement));
  await page.mouseMove(measurement.cx, measurement.cy, 1);
  await page.mouseDown();
  await page.mouseUp();
  const panel = page.getByTestId('side-panel');
  await expect(panel.getByTestId('panel-range')).toHaveText('11:50 PM–12:00 AM (+1 day)');
  await expect(panel.getByTestId('panel-minutes')).toHaveText('10 min');
});

test('the cancel prompt names the range of a visit crossing midnight with its day change', async (made) => {
  const day = await openPinnedDay();
  made.push(await place(day, 'Lowell', '23:40', 30));
  await reloadDay();
  await selectCard(/^Lowell Ahern, Emergency/);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel Lowell Ahern at 11:40 PM–12:10 AM (+1 day)?');
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Escape');
});

test('the cancel prompt names the range of a visit crossing midnight when the day book reads its permissions after it draws its cards', async (made) => {
  const day = await openPinnedDay([PERMISSIONS_ARRIVE_LATE]);
  made.push(await place(day, 'Lowell', '23:40', 30));
  await reloadDay();
  await selectCard(/^Lowell Ahern, Emergency/);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel Lowell Ahern at 11:40 PM–12:10 AM (+1 day)?');
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Escape');
});

const BLOCKER_PATIENT = 'Wren';
const MOVED_PATIENT = 'Lowell';
const PIXELS_PER_MINUTE = 2;
const DRAG_UP_PIXELS = 60 * PIXELS_PER_MINUTE;
const GHOST_RANGE = /^(\d+):(\d{2})–(\d+):(\d{2})$/;

type RescheduleBody = { starts_local: string; minutes: number; operatory_id: string };

async function reschedulePosts(): Promise<RescheduleBody[]> {
  return (await page.fetchLog())
    .filter((entry) => entry.method === 'POST' && entry.url.includes('/reschedule') && entry.ok)
    .map((entry) => JSON.parse(entry.requestBody) as RescheduleBody);
}

async function otherProvider(booked: Booked): Promise<string> {
  const providers = (await pageJson(page, `/api/providers?office_id=${await firstOfficeId(page)}`)).body as Array<{ id: string }>;
  const other = providers.find((candidate) => candidate.id !== booked.providerId);
  assert.ok(other);
  return other.id;
}

async function chairKeyOf(booked: Booked): Promise<string> {
  const book = await dayBookOf(page, await firstOfficeId(page), booked.day);
  const index = book.operatories.findIndex((operatory) => operatory.name === booked.chairName);
  assert.ok(index >= 0 && index < 9);
  return String(index + 1);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function rescheduleByMenu(booked: Booked, time: string): Promise<void> {
  await selectCard(MIDNIGHT_LABEL);
  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('c');
  await typeStep('Date', booked.day);
  await typeStep('Time', time);
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKeyOf(booked));
}

async function dragCard(card: RegExp, across: number, down: number): Promise<void> {
  await page.setViewport(NARROWEST_GRID_WIDTH, WHOLE_DAY_GRID_HEIGHT);
  const from = await page.getByRole('button', { name: card }).center();
  await page.mouseMove(from.x, from.y, 2);
  await page.mouseDown();
  await page.mouseMove(from.x + 12, from.y, 3);
  await page.mouseMove(from.x + 12 + across, from.y + down, 8);
}

async function dragCardUp(pixels: number): Promise<void> {
  await dragCard(MIDNIGHT_LABEL, 0, -pixels);
}

async function columnShift(card: RegExp, step: number): Promise<number> {
  const box = await page.getByRole('button', { name: card }).boundingBox();
  const columns = page.getByTestId('operatory-column');
  const count = await columns.count();
  for (let index = 0; index < count; index += 1) {
    const column = await columns.nth(index).boundingBox();
    if (box.x >= column.x && box.x < column.x + column.width) {
      const target = await columns.nth(index + step).boundingBox();
      return target.x - column.x;
    }
  }
  throw new Error('the card is in no column');
}

function ghostMinutes(range: string): { start: number; length: number } {
  const match = GHOST_RANGE.exec(range);
  assert.ok(match, range);
  const clock = (hours: string, minutes: string) => (Number(hours) % 12) * 60 + Number(minutes);
  const start = clock(match[1], match[2]);
  return { start, length: (clock(match[3], match[4]) - start + 720) % 720 };
}

test('a card that crosses midnight is movable, and dragging it to an earlier time shows and posts its full length and ends it before midnight', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  await reloadDay();
  await expect(page.getByRole('button', { name: MIDNIGHT_LABEL })).toHaveAttribute('data-movable', 'true');
  await dragCardUp(DRAG_UP_PIXELS);
  const ghost = page.getByTestId('drag-ghost');
  await expect(ghost).toHaveAttribute('data-verdict', 'free');
  const shown = ghostMinutes((await ghost.text()).trim());
  assert.equal(shown.length, 30);
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toContainText('Rescheduled Lowell Ahern.');
  const [posted] = await reschedulePosts();
  assert.ok(posted);
  assert.equal(posted.minutes, 30);
  assert.equal(posted.starts_local, `${day}T22:40:00`);
  const card = await cardOf(booked);
  assert.equal(card.starts_local, `${day}T22:40:00`);
  assert.equal(card.ends_local, `${day}T23:10:00`);
});

test('dragging a card that crosses midnight onto a booked chair shows the server sentence on the ghost and again when dropped, and moves nothing', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  made.push(await place(day, BLOCKER_PATIENT, '22:00', 60, { providerId: await otherProvider(booked) }));
  await reloadDay();
  await dragCardUp(DRAG_UP_PIXELS);
  const sentence = `${booked.chairName} is already booked: Wren Ashdown 10:00–11:00 PM holds the chair.`;
  await expect(page.getByTestId('drag-ghost')).toHaveAttribute('data-verdict', 'conflict');
  await expect(page.getByTestId('drag-reason')).toHaveText(sentence);
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toContainText(sentence);
  assert.deepEqual(await reschedulePosts(), []);
  const card = await cardOf(booked);
  assert.equal(card.starts_local, `${day}T23:40:00`);
  assert.equal(card.ends_local, `${nextDay(day)}T00:10:00`);
});

test('a card that crosses midnight is rescheduled from the menu to a time that still crosses and then to one that does not, keeping its length', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  await reloadDay();
  await rescheduleByMenu(booked, '11:50pm');
  await expect(page.getByTestId('appointment-toast')).toContainText('Rescheduled Lowell Ahern.');
  let card = await cardOf(booked);
  assert.equal(card.starts_local, `${day}T23:50:00`);
  assert.equal(card.ends_local, `${nextDay(day)}T00:20:00`);
  await expect(page.getByRole('button', { name: MIDNIGHT_LABEL })).toHaveAttribute('aria-label', /11:50–12:20 \(\+1 day\)/);
  await rescheduleByMenu(booked, '10:30pm');
  await expect(page.getByRole('button', { name: MIDNIGHT_LABEL })).toHaveAttribute('aria-label', /10:30–11:00, /);
  card = await cardOf(booked);
  assert.equal(card.starts_local, `${day}T22:30:00`);
  assert.equal(card.ends_local, `${day}T23:00:00`);
  assert.deepEqual(
    (await reschedulePosts()).map((posted) => [posted.starts_local, posted.minutes]),
    [
      [`${day}T23:50:00`, 30],
      [`${day}T22:30:00`, 30],
    ],
  );
});

test('rescheduling a card that crosses midnight onto a booked chair shows the server sentence and keeps the visit where it was', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  made.push(await place(day, BLOCKER_PATIENT, '22:00', 60, { providerId: await otherProvider(booked) }));
  await reloadDay();
  await rescheduleByMenu(booked, '10:30pm');
  await expect(page.getByTestId('menu-title')).toHaveText(`${booked.chairName} is already booked.`);
  await page.press('Escape');
  assert.deepEqual(await reschedulePosts(), []);
  const card = await cardOf(booked);
  assert.equal(card.starts_local, `${day}T23:40:00`);
  assert.equal(card.ends_local, `${nextDay(day)}T00:10:00`);
});

test('a cancelled visit that crossed midnight is rebooked from Unscheduled for its full length', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  await cancel(booked);
  await page.reload();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  await permissionsRead();
  await pressSequence(page, ['Control+Space', 'g', 'u']);
  await expect(page.getByTestId('menu-title')).toHaveText('Unscheduled and ASAP');
  await page.getByTestId(`menu-row-cancelled:${booked.appointmentId}`).click();
  await expect(page.getByTestId('menu-row-rebook')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  for (let step = 0; step < 6; step += 1) {
    if ((await page.getByTestId('menu-title').text()) === 'Opening') break;
    await page.press('Enter');
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('Enter');
  const posted = await waitForFetch(page, cursor, '/rebook', 'POST');
  assert.equal(posted.ok, true, posted.responseBody);
  assert.equal((JSON.parse(posted.requestBody) as { minutes: number }).minutes, 30);
  const rebooked = (JSON.parse(posted.responseBody) as { appointment_id: string }).appointment_id;
  made.push({ ...booked, appointmentId: rebooked, cancelled: false });
  await expect(page.getByTestId('appointment-toast')).toContainText('Rebooked Lowell Ahern.');
});

const CHIP_VIEWPORTS = [
  [1280, 800],
  [1600, 950],
  [1920, 1080],
];
const FULL_HEADER_PATIENT = 'Marisol Vega';
const CHIP_SLACK = 0.5;
const TWO_DAY_MINUTES = 1470;

async function chartVisitOf(chartId: string): Promise<ChartVisitPayload | null> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/today-visit`);
  assert.equal(response.ok, true);
  return response.body as ChartVisitPayload | null;
}

async function summaryOf(chartId: string): Promise<ChartSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(response.ok, true);
  return response.body as ChartSummaryPayload;
}

async function chipFit() {
  return page.evaluate(() => {
    const chip = document.querySelector('[data-testid="banner-visit"]') as HTMLElement;
    const banner = document.querySelector('[data-testid="chart-banner"]') as HTMLElement;
    const box = chip.getBoundingClientRect();
    const bar = banner.getBoundingClientRect();
    const style = getComputedStyle(banner);
    return {
      text: chip.textContent ?? '',
      clipped: chip.scrollWidth - chip.clientWidth,
      overshoot: box.right - (bar.right - parseFloat(style.paddingRight)),
    };
  });
}

function chipTextAt(line: string, width: number): string {
  if (width >= 1440) return line;
  const mark = line.lastIndexOf(' · ');
  return mark < 0 ? line : line.slice(0, mark);
}

async function assertChipFitsAtEveryViewport(fullLine: string): Promise<void> {
  for (const [width, height] of CHIP_VIEWPORTS) {
    await resizeChartViewport(page, width, height);
    const expectedText = chipTextAt(fullLine, width);
    await expect(page.getByTestId('banner-visit')).toHaveText(expectedText);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', fullLine);
    assertHeaderRule(await headerRows(page));
    const fit = await chipFit();
    assert.equal(fit.text, expectedText);
    assert.equal(fit.clipped <= CHIP_SLACK, true, `${width}: the visit chip is clipped by ${fit.clipped}px`);
    assert.equal(fit.overshoot <= CHIP_SLACK, true, `${width}: the visit chip passes the header by ${fit.overshoot}px`);
  }
}

async function bookLastNight(made: Booked[], patientName: string, start: string, minutes: number, daysBack = 1): Promise<Booked> {
  const day = await officeDay();
  const booked = await place(shiftDate(day, -daysBack), patientName, start, minutes);
  made.push(booked);
  return booked;
}

test('a visit that began last night and is still the chart visit reads Yesterday in the chip and its tooltip, and the header rule holds at three viewports', async (made) => {
  await signInClinician(page);
  const booked = await bookLastNight(made, MOVED_PATIENT, '23:40', 30);
  assert.equal((await chartVisitOf(booked.chartId))?.appointment_id, booked.appointmentId);
  await openChart(page, booked.chartId);
  const provider = (await summaryOf(booked.chartId)).visit?.provider ?? '';
  assert.notEqual(provider, '');
  await assertChipFitsAtEveryViewport(`Yesterday 11:40 PM · ${provider}`);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute(
    'title',
    `Yesterday 11:40 PM · ${booked.chairName} · ${provider} · Emergency · 30 min`,
  );
});

test('a visit that began two days ago and still reaches today reads its short date in the chip and its tooltip', async (made) => {
  await signInClinician(page);
  const booked = await bookLastNight(made, MOVED_PATIENT, '23:40', TWO_DAY_MINUTES, 2);
  assert.equal((await chartVisitOf(booked.chartId))?.appointment_id, booked.appointmentId);
  await openChart(page, booked.chartId);
  const provider = (await summaryOf(booked.chartId)).visit?.provider ?? '';
  const started = shortDate(shiftDate(await officeDay(), -2));
  await expect(page.getByTestId('banner-visit')).toHaveText(`${started} 11:40 PM`);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', `${started} 11:40 PM · ${provider}`);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute(
    'title',
    `${started} 11:40 PM · ${booked.chairName} · ${provider} · Emergency · ${TWO_DAY_MINUTES} min`,
  );
});

test('the fullest header with the Yesterday chip puts only lesser chips on row two at three viewports and clips nothing', async (made) => {
  await signInClinician(page);
  const booked = await bookLastNight(made, MOVED_PATIENT, '23:40', 30);
  const visit = (await summaryOf(booked.chartId)).visit;
  assert.ok(visit);
  const marisol = (await pageJson(page, `/api/people?q=${encodeURIComponent(FULL_HEADER_PATIENT)}`)).body as Array<{
    display_name: string;
    chart_id: string | null;
  }>;
  const marisolChart = marisol.find((person) => person.display_name.startsWith(FULL_HEADER_PATIENT))?.chart_id;
  assert.ok(marisolChart);
  const summary = await summaryOf(marisolChart);
  await page.setFetchRules([
    { urlIncludes: `/charts/${marisolChart}/summary`, method: 'GET', respond: { status: 200, body: { ...summary, visit } } },
  ]);
  await openChart(page, marisolChart);
  await assertChipFitsAtEveryViewport(`Yesterday 11:40 PM · ${visit.provider ?? ''}`);
  for (const [width, height] of CHIP_VIEWPORTS) {
    await resizeChartViewport(page, width, height);
    const rows = await headerRows(page);
    assertHeaderRule(rows);
    assert.equal(rows.rowOneChips.includes('banner-allergy'), true, String(width));
    const chips = [...rows.rowOneChips, ...rows.overflowChips];
    for (const id of ['banner-money', 'banner-coverage', 'banner-recall', 'banner-asa', 'banner-bp']) {
      assert.equal(chips.includes(id), false, `${id} at ${width}`);
    }
  }
  await expect(page.getByTestId('banner-visit')).toHaveText(`Yesterday 11:40 PM · ${visit.provider ?? ''}`);
});

test('a patient with a visit today and a visit that began last night shows the visit today with no prefix', async (made) => {
  await signInClinician(page);
  const booked = await bookLastNight(made, FULL_HEADER_PATIENT.split(' ')[0], '23:40', 30);
  const todays = await chartVisitOf(booked.chartId);
  assert.notEqual(todays?.appointment_id, booked.appointmentId);
  const summary = await summaryOf(booked.chartId);
  assert.ok(summary.visit);
  assert.equal(summary.visit.flow, 'arrived');
  assert.equal(summary.visit.starts_local.slice(0, 10), await officeDay());
  await openChart(page, booked.chartId);
  const minutes = Number(summary.visit.starts_local.slice(11, 13)) * 60 + Number(summary.visit.starts_local.slice(14, 16));
  const hours = Math.floor(minutes / 60);
  const clockText = `${((hours + 11) % 12) + 1}:${String(minutes % 60).padStart(2, '0')} ${hours >= 12 ? 'PM' : 'AM'}`;
  const plain = `${clockText} · ${summary.visit.provider ?? ''}`;
  await expect(page.getByTestId('banner-visit')).toHaveText(clockText);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('aria-label', plain);
  assert.notEqual(summary.visit.provider ?? '', '');
  assert.notEqual(clockText, plain);
});

const OTHER_LABEL = /^Wren Ashdown, Emergency/;

for (const crossing of [
  { start: '23:40', minutes: 30 },
  { start: '23:00', minutes: 90 },
]) {
  test(`a card of ${crossing.minutes} minutes from ${crossing.start} that crosses midnight, dropped back where it was, posts nothing and stays`, async (made) => {
    const day = await openPinnedDay();
    const booked = await place(day, MOVED_PATIENT, crossing.start, crossing.minutes);
    made.push(booked);
    await reloadDay();
    await dragCard(MIDNIGHT_LABEL, 0, 0);
    await expect(page.getByTestId('drag-ghost')).toHaveAttribute('data-verdict', 'free');
    await page.mouseUp();
    await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
    await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
    assert.deepEqual(await reschedulePosts(), []);
    const card = await cardOf(booked);
    assert.equal(card.starts_local, `${day}T${crossing.start}:00`);
  });
}

test('a card that crosses midnight dropped in another chair at the same time posts the same start and length', async (made) => {
  const day = await openPinnedDay();
  const booked = await place(day, MOVED_PATIENT, '23:40', 30);
  made.push(booked);
  await reloadDay();
  const before = await cardOf(booked);
  await dragCard(MIDNIGHT_LABEL, await columnShift(MIDNIGHT_LABEL, 1), 0);
  await expect(page.getByTestId('drag-ghost')).toHaveAttribute('data-verdict', 'free');
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toContainText('Rescheduled Lowell Ahern.');
  const [posted] = await reschedulePosts();
  assert.ok(posted);
  assert.equal(posted.starts_local, `${day}T23:40:00`);
  assert.equal(posted.minutes, 30);
  assert.notEqual(posted.operatory_id, before.operatory_id);
  const after = await cardOf(booked);
  assert.equal(after.operatory_id, posted.operatory_id);
  assert.equal(after.ends_local, `${nextDay(day)}T00:10:00`);
});

for (const ordinary of [
  { start: '22:30', minutes: 60, lands: '23:00' },
  { start: '23:20', minutes: 15, lands: '23:40' },
]) {
  test(`an ordinary card of ${ordinary.minutes} minutes from ${ordinary.start} dragged below the grid clamps so it still ends inside it`, async (made) => {
    const day = await openPinnedDay();
    const booked = await place(day, BLOCKER_PATIENT, ordinary.start, ordinary.minutes);
    made.push(booked);
    await reloadDay();
    await dragCard(OTHER_LABEL, 0, 600);
    await page.mouseUp();
    await expect(page.getByTestId('appointment-toast')).toContainText('Rescheduled Wren Ashdown.');
    const [posted] = await reschedulePosts();
    assert.ok(posted);
    assert.equal(posted.starts_local, `${day}T${ordinary.lands}:00`);
    assert.equal(posted.minutes, ordinary.minutes);
  });
}
