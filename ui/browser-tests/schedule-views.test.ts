import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { AppointmentPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { outsideZone } from '../src/lib/layout.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard, type FetchEntry, type Locator } from './browser.ts';
import { delay, pageJson } from './chart.ts';
import { demoRole } from './demo-users.ts';
import { typeIntoFocused } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-schedule-views', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, () => run({ page }));
  });
}

async function signIn(page: Browser) {
  await page.open('/');
  await demoRole(page, 'Front desk').click();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await page.waitForPermissions();
}

async function menuKeys(page: Browser, keys: string[]) {
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-title')).toBeVisible();
  for (const key of keys) await page.press(key);
}

async function providersWithVisits(page: Browser): Promise<number> {
  return page.evaluate(async () => {
    const offices = await (await fetch('/api/offices')).json();
    const date = document.querySelector('[data-testid="date-label"]')?.getAttribute('data-date');
    const query = new URLSearchParams({ office_id: offices[0].id, date: String(date) });
    const book = await (await fetch(`/api/day-book?${query.toString()}`)).json();
    const ids = new Set<string>();
    for (const card of book.appointments) {
      if (card.status === 'cancelled') continue;
      for (const segment of card.provider_segments) {
        if (['dentist', 'hygienist'].includes(segment.role)) ids.add(segment.provider_id);
      }
    }
    return ids.size;
  });
}

async function visibleDays(page: Browser): Promise<number> {
  return page.evaluate(async () => {
    const offices = await (await fetch('/api/offices')).json();
    const date = String(document.querySelector('[data-testid="date-label"]')?.getAttribute('data-date'));
    const [year, month, day] = date.split('-').map(Number);
    const sinceMonday = (new Date(Date.UTC(year, month - 1, day)).getUTCDay() + 6) % 7;
    let visible = 0;
    for (let index = 0; index < 7; index += 1) {
      const current = new Date(Date.UTC(year, month - 1, day - sinceMonday + index))
        .toISOString()
        .slice(0, 10);
      const query = new URLSearchParams({ office_id: offices[0].id, date: current });
      const book = await (await fetch(`/api/day-book?${query.toString()}`)).json();
      const cards = book.appointments.filter((card: { status: string }) => card.status !== 'cancelled');
      if (book.open_hours !== null || cards.length > 0) visible += 1;
    }
    return visible;
  });
}

test('v p shows one column per provider with no draggable visit, and v o returns to the operatory columns', async ({ page }) => {
  await signIn(page);
  const expected = await providersWithVisits(page);
  assert.ok(expected >= 2, `expected at least two providers, got ${expected}`);
  await menuKeys(page, ['v', 'p']);
  await expect(page.getByTestId('provider-header')).toHaveCount(expected);
  await expect(page.getByTestId('provider-column')).toHaveCount(expected);
  await expect(page.getByTestId('operatory-header')).toHaveCount(0);
  await expect(page.getByTestId('provider-header').first()).toContainText('h booked');
  await expect(page.getByTestId('appointment-card').first()).toHaveAttribute('data-movable', 'false');
  await menuKeys(page, ['v', 'o']);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('provider-header')).toHaveCount(0);
});

test('the chosen view and range are remembered after a reload', async ({ page }) => {
  await signIn(page);
  await page.getByRole('button', { name: /^Provider$/ }).click();
  await page.getByRole('button', { name: /^Week$/ }).click();
  await expect(page.getByTestId('week-view')).toBeVisible();
  await page.reload();
  await expect(page.getByTestId('week-view')).toBeVisible();
  await page.getByRole('button', { name: /^Day$/ }).click();
  await expect(page.getByTestId('provider-header').first()).toBeVisible();
  await expect(page.getByTestId('operatory-header')).toHaveCount(0);
});

test('week shows the office visible days, clicking a day opens it in day view, week cards are compact and the arrows move a whole week', async ({ page }) => {
  await signIn(page);
  const expected = await visibleDays(page);
  assert.ok(expected >= 1);
  await menuKeys(page, ['v', 'w']);
  await expect(page.getByTestId('week-view')).toBeVisible();
  await expect(page.getByTestId('week-day')).toHaveCount(expected);
  await expect(page.getByTestId('operatory-header')).toHaveCount(0);
  const last = page.getByTestId('week-day').nth(expected - 1);
  const wanted = await last.attribute('data-date');
  assert.ok(wanted);
  await page.locator(`[data-testid="week-day"][data-date="${wanted}"] [data-testid="week-day-open"]`).click();
  await expect(page.getByTestId('week-view')).toHaveCount(0);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', wanted);
  await page.getByRole('button', { name: /^Week$/ }).click();
  await expect(page.getByTestId('week-card').first()).toContainText('–');
  const first = await page.getByTestId('date-label').attribute('data-date');
  await page.getByRole('button', { name: 'Next week' }).click();
  await expect(page.getByTestId('week-view')).toBeVisible();
  const moved = await page.getByTestId('date-label').attribute('data-date');
  assert.equal((Date.parse(String(moved)) - Date.parse(String(first))) / 86_400_000, 7);
});

test('the Menu, Find patient and Find opening buttons open their menus', async ({ page }) => {
  await signIn(page);
  await page.getByRole('button', { name: 'Menu' }).click();
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
  await expect(page.getByTestId('menu-row-goto')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
  await page.getByTestId('find-patient-button').click();
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
  await page.getByTestId('find-opening-button').click();
  await expect(page.getByTestId('menu-title')).toHaveText('Find opening');
  await expect(page.getByTestId('menu-row-opening.30')).toBeVisible();
  await page.press('3');
  await expect(page.getByTestId('opening-filter')).toHaveAttribute('data-minutes', '30');
});

const EXAM_PHRASE = 'Exam inside hygiene visit';
const VISIT_MINUTES = 60;
const EXAM_MINUTES = 10;
const PX_PER_MINUTE = 2;
const CARD_INSET_PX = 2;
const DAY_SEARCH = 7;

function wallMinutes(local: string): number {
  return Number(local.slice(11, 13)) * 60 + Number(local.slice(14, 16));
}

function spanOn(date: string, startsLocal: string, endsLocal: string): [number, number] {
  const from = startsLocal.slice(0, 10) < date ? 0 : startsLocal.slice(0, 10) > date ? 24 * 60 : wallMinutes(startsLocal);
  const to = endsLocal.slice(0, 10) < date ? 0 : endsLocal.slice(0, 10) > date ? 24 * 60 : wallMinutes(endsLocal);
  return [from, to];
}

function overlaps(left: [number, number], right: [number, number]): boolean {
  return left[0] < right[1] && right[0] < left[1];
}

function clockFace(minutes: number): string {
  const hours = Math.floor(minutes / 60) % 24;
  const rest = minutes % 60;
  const twelve = ((hours + 11) % 12) + 1;
  return `${twelve}:${String(rest).padStart(2, '0')}`;
}

function meridiem(minutes: number): string {
  return Math.floor(minutes / 60) % 24 >= 12 ? 'PM' : 'AM';
}

function cardRange(from: number, to: number): string {
  return `${clockFace(from)}\u2013${clockFace(to)}`;
}

function longRange(from: number, to: number): string {
  if (meridiem(from) === meridiem(to)) return `${clockFace(from)}\u2013${clockFace(to)} ${meridiem(to)}`;
  return `${clockFace(from)} ${meridiem(from)}\u2013${clockFace(to)} ${meridiem(to)}`;
}

function blockHeight(minutes: number): number {
  return Math.round(minutes * PX_PER_MINUTE) - CARD_INSET_PX;
}

function addDays(date: string, days: number): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day + days)).toISOString().slice(0, 10);
}

function localStamp(date: string, minutes: number): string {
  return `${date}T${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}:00`;
}

function typedTime(minutes: number): string {
  return `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, '0')}`;
}

function confirmationWord(value: string): string {
  if (value === 'confirmed') return 'Confirmed';
  if (value === 'left message') return 'Left message';
  if (value === 'unconfirmed') return 'Unconfirmed';
  return '';
}

function blockLabel(input: {
  name: string;
  exam: boolean;
  typeName: string;
  range: string;
  chip: string;
  confirmation: string;
  selected: boolean;
}): string {
  return [input.name, input.exam ? EXAM_PHRASE : '', input.typeName, input.range, input.chip, confirmationWord(input.confirmation), input.selected ? 'selected' : '']
    .filter((part) => part !== '')
    .join(', ');
}

function zoneChip(book: DayBookPayload, card: AppointmentPayload): string {
  if (card.flow !== null || card.status === 'no-show' || card.status === 'completed') return '';
  return outsideZone(book, card) ? 'Outside zone' : '';
}

type Gap = { from: number; to: number; chairId: string; chairName: string };
type Booker = { id: string; name: string };
type ExamCase = {
  book: DayBookPayload;
  visit: AppointmentPayload;
  dentistName: string;
  hygienistName: string;
  chairName: string;
  typeName: string;
  visitFrom: number;
  visitTo: number;
  examFrom: number;
  examTo: number;
  gap: Gap;
  examChair: { id: string; name: string };
  booker: Booker;
};

function covered(book: DayBookPayload, kind: 'provider' | 'operatory', id: string, window: [number, number]): boolean {
  return book.availability.some((band) => {
    if (band.resource.kind !== kind || band.resource.id !== id) return false;
    const span = spanOn(book.date, band.starts_local, band.ends_local);
    return span[0] <= window[0] && window[1] <= span[1];
  });
}

function providerBusy(book: DayBookPayload, providerId: string, window: [number, number]): boolean {
  return book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.provider_segments.some(
        (segment) => segment.provider_id === providerId && overlaps(spanOn(book.date, segment.starts_local, segment.ends_local), window),
      ),
  );
}

function chairBusy(book: DayBookPayload, chairId: string, window: [number, number]): boolean {
  const visit = book.appointments.some(
    (card) =>
      card.status !== 'cancelled' &&
      card.operatory_id === chairId &&
      overlaps(spanOn(book.date, card.starts_local, card.ends_local), window),
  );
  const blocked = book.blockouts.some(
    (blockout) =>
      blockout.resource.kind === 'operatory' &&
      blockout.resource.id === chairId &&
      overlaps(spanOn(book.date, blockout.starts_local, blockout.ends_local), window),
  );
  return visit || blocked;
}

function patientBusy(book: DayBookPayload, patientId: string, window: [number, number]): boolean {
  return book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.patient_id === patientId &&
      overlaps(spanOn(book.date, visit.starts_local, visit.ends_local), window),
  );
}

function chairAt(book: DayBookPayload, chairId: string, window: [number, number]): { id: string; name: string } | null {
  const index = book.operatories.findIndex((operatory) => operatory.id === chairId);
  const operatory = book.operatories[index];
  if (operatory === undefined || operatory.kind !== 'chair' || index < 0 || index >= 9) return null;
  if (chairBusy(book, chairId, window) || !covered(book, 'operatory', chairId, window)) return null;
  return { id: operatory.id, name: operatory.name };
}

function bookers(books: DayBookPayload[], day: DayBookPayload, gap: [number, number], exam: [number, number], patientId: string): Booker[] {
  const names = new Map<string, string>();
  for (const book of books) {
    for (const visit of book.appointments) names.set(visit.patient_id, visit.patient_name);
  }
  const counts = new Map<string, number>();
  for (const name of names.values()) counts.set(name, (counts.get(name) ?? 0) + 1);
  const found: Booker[] = [];
  for (const [id, name] of names) {
    if (id === patientId || counts.get(name) !== 1) continue;
    if (patientBusy(day, id, gap) || patientBusy(day, id, exam)) continue;
    found.push({ id, name });
  }
  return found.sort((left, right) => (left.name < right.name ? -1 : 1));
}

function examCase(books: DayBookPayload[]): ExamCase | null {
  for (const book of books) {
    const active = book.appointments.filter((visit) => visit.status !== 'cancelled');
    for (const visit of active) {
      if (visit.status === 'no-show' || visit.status === 'completed' || visit.flow !== null) continue;
      if (visit.operatory_id === null || visit.appointment_type === null) continue;
      const dentists = visit.provider_segments.filter((segment) => segment.role === 'dentist');
      const hygienists = visit.provider_segments.filter((segment) => segment.role === 'hygienist');
      if (dentists.length !== 1 || hygienists.length !== 1) continue;
      const [visitFrom, visitTo] = spanOn(book.date, visit.starts_local, visit.ends_local);
      const [examFrom, examTo] = spanOn(book.date, dentists[0].starts_local, dentists[0].ends_local);
      if (visitTo - visitFrom !== VISIT_MINUTES || examTo - examFrom !== EXAM_MINUTES) continue;
      if (examFrom <= visitFrom || examTo > visitTo) continue;
      if (active.filter((card) => card.patient_id === visit.patient_id).length !== 1) continue;
      if (active.length < 2) continue;
      const examWindow: [number, number] = [examFrom, examTo];
      if (!providerBusy(book, dentists[0].provider_id, examWindow)) continue;
      if (!covered(book, 'provider', dentists[0].provider_id, examWindow)) continue;
      const chair = book.operatories.find((operatory) => operatory.id === visit.operatory_id);
      if (chair === undefined) continue;
      for (let length = VISIT_MINUTES; length >= EXAM_MINUTES; length -= 5) {
        for (let from = visitFrom; from + length <= visitTo; from += 5) {
          const gapWindow: [number, number] = [from, from + length];
          if (overlaps(gapWindow, examWindow)) continue;
          if (providerBusy(book, dentists[0].provider_id, gapWindow)) continue;
          if (!covered(book, 'provider', dentists[0].provider_id, gapWindow)) continue;
          const gapChair = book.operatories
            .filter((operatory) => operatory.id !== visit.operatory_id)
            .map((operatory) => chairAt(book, operatory.id, gapWindow))
            .find((candidate) => candidate !== null);
          if (gapChair === undefined || gapChair === null) continue;
          const examChair = book.operatories
            .filter((operatory) => operatory.id !== visit.operatory_id)
            .map((operatory) => chairAt(book, operatory.id, examWindow))
            .find((candidate) => candidate !== null && !overlaps(gapWindow, examWindow));
          if (examChair === undefined || examChair === null) continue;
          const [booker] = bookers(books, book, gapWindow, examWindow, visit.patient_id);
          if (booker === undefined) continue;
          return {
            book,
            visit,
            dentistName: dentists[0].provider_name,
            hygienistName: hygienists[0].provider_name,
            chairName: chair.name,
            typeName: visit.appointment_type.name,
            visitFrom,
            visitTo,
            examFrom,
            examTo,
            gap: { from, to: from + length, chairId: gapChair.id, chairName: gapChair.name },
            examChair,
            booker,
          };
        }
      }
    }
  }
  return null;
}

function daySummary(book: DayBookPayload): string {
  const rows = book.appointments
    .filter((visit) => visit.status !== 'cancelled')
    .map((visit) => {
      const segments = visit.provider_segments
        .map((segment) => `${segment.role} ${segment.provider_name} ${segment.starts_local.slice(11, 16)}-${segment.ends_local.slice(11, 16)}`)
        .join(', ');
      return `${visit.patient_name} ${visit.starts_local.slice(11, 16)}-${visit.ends_local.slice(11, 16)} ${visit.status} [${segments}]`;
    });
  return `${book.date}: ${rows.join(' | ') || 'no visits'}`;
}

async function officeAndDays(page: Browser): Promise<{ office: string; books: DayBookPayload[] }> {
  const offices = await pageJson(page, '/api/offices');
  assert.equal(offices.ok, true);
  const office = (offices.body as { id: string }[])[0]?.id;
  assert.ok(office);
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  const books: DayBookPayload[] = [];
  for (let index = 0; index < DAY_SEARCH; index += 1) {
    const date = addDays(shown, index);
    const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(office)}&date=${date}`);
    assert.equal(response.ok, true, `${date} ${response.status}`);
    books.push(response.body as DayBookPayload);
  }
  return { office, books };
}

async function showDate(page: Browser, date: string, appointmentId: string): Promise<void> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  const name = date >= shown ? 'Next day' : 'Previous day';
  let current = shown;
  let steps = 0;
  while (current !== date) {
    const next = addDays(current, date >= shown ? 1 : -1);
    await page.getByRole('button', { name }).click();
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', next);
    current = next;
    steps += 1;
    assert.ok(steps <= DAY_SEARCH, `could not reach ${date} from ${shown}`);
  }
  await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`)).toHaveCount(1);
}

type PlacedCard = {
  provider: string;
  label: string;
  time: string;
  note: string;
  top: number;
  height: number;
  pressed: string | null;
};

async function placedCards(page: Browser, appointmentId: string): Promise<PlacedCard[]> {
  const script = `(() => {
    const titles = Array.from(document.querySelectorAll('[data-testid="provider-header"] .title'), (node) => (node.textContent || '').trim());
    const columns = Array.from(document.querySelectorAll('[data-testid="provider-column"]'));
    const found = [];
    columns.forEach((column, index) => {
      column.querySelectorAll('[data-testid="appointment-card"][data-appointment-id=' + ${JSON.stringify(JSON.stringify(appointmentId))} + ']').forEach((card) => {
        const style = card.getAttribute('style') || '';
        const top = /(?:^|;)\\s*top:\\s*([0-9.]+)px/.exec(style);
        const height = /(?:^|;)\\s*height:\\s*([0-9.]+)px/.exec(style);
        const note = card.querySelector('.exam-note');
        const time = card.querySelector('.time');
        found.push({
          provider: titles[index] || '',
          label: card.getAttribute('aria-label') || '',
          time: time ? (time.textContent || '').replace(/\\s+/g, ' ').trim() : '',
          note: note ? (note.textContent || '').replace(/\\s+/g, ' ').trim() : '',
          top: top ? Number(top[1]) : Number.NaN,
          height: height ? Number(height[1]) : Number.NaN,
          pressed: card.getAttribute('aria-pressed'),
        });
      });
    });
    return found;
  })()`;
  const data = await page.evalScript(script);
  assert.ok(Array.isArray(data.result), JSON.stringify(data.result));
  return data.result as PlacedCard[];
}

async function waitPlaced(page: Browser, appointmentId: string, count: number): Promise<PlacedCard[]> {
  const deadline = Date.now() + waitDeadline();
  let rows: PlacedCard[] = [];
  while (Date.now() < deadline) {
    rows = await placedCards(page, appointmentId);
    if (rows.length === count) return rows;
    await delay(50);
  }
  throw new Error(`saw ${rows.length} blocks for ${appointmentId}: ${JSON.stringify(rows)}`);
}

function cardIn(rows: PlacedCard[], provider: string): PlacedCard {
  const matches = rows.filter((row) => row.provider === provider);
  assert.deepEqual(
    matches.map((row) => row.provider),
    [provider],
    JSON.stringify(rows),
  );
  return matches[0];
}

async function clickPlaced(page: Browser, provider: string, appointmentId: string): Promise<void> {
  const script = `(() => {
    const titles = Array.from(document.querySelectorAll('[data-testid="provider-header"] .title'), (node) => (node.textContent || '').trim());
    const columns = Array.from(document.querySelectorAll('[data-testid="provider-column"]'));
    const index = titles.indexOf(${JSON.stringify(provider)});
    const column = columns[index];
    if (!column) throw new Error('no column ' + ${JSON.stringify(provider)});
    const card = column.querySelector('[data-testid="appointment-card"][data-appointment-id=' + ${JSON.stringify(JSON.stringify(appointmentId))} + ']');
    if (!card) throw new Error('no card in ' + ${JSON.stringify(provider)});
    card.scrollIntoView({ block: 'center', inline: 'center' });
    card.click();
    return true;
  })()`;
  const data = await page.evalScript(script);
  assert.equal(data.result, true);
}

async function waitPressed(page: Browser, appointmentId: string, pressed: string): Promise<PlacedCard[]> {
  const deadline = Date.now() + waitDeadline();
  let rows: PlacedCard[] = [];
  while (Date.now() < deadline) {
    rows = await placedCards(page, appointmentId);
    if (rows.length > 0 && rows.every((row) => row.pressed === pressed)) return rows;
    await delay(50);
  }
  throw new Error(`pressed stayed ${JSON.stringify(rows)}`);
}

function declaredPx(style: string, name: string): number {
  const found = new RegExp(`(?:^|;)\\s*${name}:\\s*([0-9.]+)px`).exec(style);
  assert.ok(found?.[1], `${name} missing from ${style}`);
  return Number(found[1]);
}

async function declaredBox(card: Locator): Promise<{ top: number; height: number }> {
  const style = await card.attribute('style');
  assert.ok(style, 'card has no declared style');
  return { top: declaredPx(style, 'top'), height: declaredPx(style, 'height') };
}

async function menuTitle(page: Browser): Promise<string> {
  return page.getByTestId('menu-title').text();
}

async function titleBecomes(page: Browser, allowed: string[]): Promise<string> {
  const deadline = Date.now() + waitDeadline();
  let seen = '';
  while (Date.now() < deadline) {
    seen = await menuTitle(page);
    if (allowed.includes(seen)) return seen;
    await delay(50);
  }
  throw new Error(`menu stayed on ${JSON.stringify(seen)}; wanted ${allowed.join(' or ')}`);
}

async function bookCrown(
  page: Browser,
  patientName: string,
  date: string,
  minutes: number,
  from: number,
  chairKey: string,
): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), patientName);
  const pattern = new RegExp(patientName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: pattern })).toHaveCount(1);
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('c');
  const afterType = await titleBecomes(page, ['Length', 'Provider', 'Dentist exam', 'Exam dentist']);
  assert.equal(afterType, 'Length', `crown booking left the menu on ${afterType}`);
  await expect(page.getByTestId('menu-row-other')).toBeVisible();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), String(minutes));
  await page.press('Enter');
  const afterLength = await titleBecomes(page, ['Opening', 'Plan items for this visit']);
  if (afterLength === 'Plan items for this visit') {
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  }
  await expect(page.getByTestId('menu-row-choose')).toBeVisible();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Date');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), date);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Time');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), typedTime(from));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(chairKey);
}

function chairKey(book: DayBookPayload, chairId: string): string {
  const index = book.operatories.findIndex((operatory) => operatory.id === chairId);
  assert.ok(index >= 0 && index < 9, `no chair key for ${chairId}`);
  return String(index + 1);
}

function bookingPosts(entries: FetchEntry[]): FetchEntry[] {
  return entries.filter((entry) => entry.method === 'POST' && entry.url.split('?')[0].endsWith('/api/appointments'));
}

test('a hygiene exam block sits in the dentist column at the exam minutes, another visit books in that hour outside the exam, and the patient still has one visit', async ({ page }) => {
  await signIn(page);
  const { office, books } = await officeAndDays(page);
  const found = examCase(books);
  assert.ok(found, `no 60-minute hygiene visit has a 10-minute exam with the dentist free outside it\n${books.map(daySummary).join('\n')}`);
  const { book, visit, dentistName, hygienistName, chairName, typeName, visitFrom, visitTo, examFrom, examTo, gap, examChair, booker } = found;
  const visitId = visit.appointment_id;
  const visitCard = cardRange(visitFrom, visitTo);
  const examCardRange = cardRange(examFrom, examTo);
  const panelRange = longRange(visitFrom, visitTo);
  const otherId = book.appointments.find((card) => card.appointment_id !== visitId && card.status !== 'cancelled')?.appointment_id;
  assert.ok(otherId);
  let cursor: number | null = null;
  try {
    await showDate(page, book.date, visitId);
    const operatory = page.locator(`[data-testid="appointment-card"][data-appointment-id="${visitId}"]`);
    await expect(operatory).toHaveCount(1);
    await expect(operatory.locator('.time')).toHaveText(visitCard);
    await expect(operatory.locator('.exam-note')).toHaveCount(0);
    const operatoryPressed = (await operatory.attribute('aria-pressed')) === 'true';
    assert.equal(
      await operatory.attribute('aria-label'),
      blockLabel({
        name: visit.patient_name,
        exam: false,
        typeName,
        range: visitCard,
        chip: zoneChip(book, visit),
        confirmation: visit.confirmation,
        selected: operatoryPressed,
      }),
    );
    assert.equal((await declaredBox(operatory)).height, blockHeight(VISIT_MINUTES));
    await page.getByRole('button', { name: /^Provider$/ }).click();
    await expect(page.getByTestId('provider-column').first()).toBeVisible();
    await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${visitId}"]`)).toHaveCount(2);
    const placed = await waitPlaced(page, visitId, 2);
    const examBlock = cardIn(placed, dentistName);
    const hygieneBlock = cardIn(placed, hygienistName);
    assert.equal(examBlock.time, examCardRange);
    assert.equal(examBlock.note, EXAM_PHRASE);
    assert.equal(hygieneBlock.time, visitCard);
    assert.equal(hygieneBlock.note, '');
    assert.equal(examBlock.height, blockHeight(EXAM_MINUTES));
    assert.equal(hygieneBlock.height, blockHeight(VISIT_MINUTES));
    assert.equal(examBlock.top - hygieneBlock.top, (examFrom - visitFrom) * PX_PER_MINUTE);
    assert.equal(examBlock.pressed, hygieneBlock.pressed);
    assert.equal(
      examBlock.label,
      blockLabel({
        name: visit.patient_name,
        exam: true,
        typeName,
        range: examCardRange,
        chip: zoneChip(book, visit),
        confirmation: visit.confirmation,
        selected: examBlock.pressed === 'true',
      }),
    );
    assert.equal(
      hygieneBlock.label,
      blockLabel({
        name: visit.patient_name,
        exam: false,
        typeName,
        range: visitCard,
        chip: zoneChip(book, visit),
        confirmation: visit.confirmation,
        selected: hygieneBlock.pressed === 'true',
      }),
    );
    const other = page.locator(`[data-testid="appointment-card"][data-appointment-id="${otherId}"]`).first();
    await other.click();
    await waitPressed(page, visitId, 'false');
    await clickPlaced(page, dentistName, visitId);
    await waitPressed(page, visitId, 'true');
    await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
    await expect(page.getByTestId('panel-range')).toHaveText(panelRange);
    await expect(page.getByTestId('panel-minutes')).toHaveText(`${VISIT_MINUTES} min`);
    await expect(page.getByTestId('panel-chair')).toHaveText(`${chairName} · ${typeName}`);
    await other.click();
    await waitPressed(page, visitId, 'false');
    await clickPlaced(page, hygienistName, visitId);
    await waitPressed(page, visitId, 'true');
    await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
    await expect(page.getByTestId('panel-range')).toHaveText(panelRange);
    await expect(page.getByTestId('panel-minutes')).toHaveText(`${VISIT_MINUTES} min`);
    await expect(page.getByTestId('panel-chair')).toHaveText(`${chairName} · ${typeName}`);
    await page.getByRole('button', { name: /^Week$/ }).click();
    await expect(page.getByTestId('week-view')).toBeVisible();
    const visitCount = book.appointments.filter((card) => card.status !== 'cancelled').length;
    const weekDay = page.locator(`[data-testid="week-day"][data-date="${book.date}"]`);
    await expect(weekDay.locator('.count')).toHaveText(`${visitCount} ${visitCount === 1 ? 'visit' : 'visits'}`);
    const names = await weekDay.locator('[data-testid="week-card"] .name').allTextContents();
    const times = await weekDay.locator('[data-testid="week-card"] .time').allTextContents();
    assert.deepEqual(
      names.flatMap((label, index) => (label === visit.patient_name ? [times[index]] : [])),
      [visitCard],
    );
    await page.getByRole('button', { name: /^Day$/ }).click();
    await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${visitId}"]`)).toHaveCount(2);
    cursor = await page.fetchCursor();
    await bookCrown(page, booker.name, book.date, gap.to - gap.from, gap.from, chairKey(book, gap.chairId));
    const booked = await waitForFetch(page, cursor, '/api/appointments', 'POST');
    assert.equal(booked.status, 200);
    const bookedBody = JSON.parse(booked.responseBody) as { appointment_id: string };
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    const landedId = bookedBody.appointment_id;
    await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${landedId}"]`)).toHaveCount(1);
    const landedRows = await waitPlaced(page, landedId, 1);
    const landed = landedRows[0];
    assert.ok(landed);
    assert.equal(landed.provider, dentistName);
    assert.equal(landed.time, cardRange(gap.from, gap.to));
    assert.equal(landed.note, '');
    assert.equal(landed.height, blockHeight(gap.to - gap.from));
    await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${visitId}"]`)).toHaveCount(2);
    const refusalCursor = await page.fetchCursor();
    await bookCrown(page, booker.name, book.date, EXAM_MINUTES, examFrom, chairKey(book, examChair.id));
    const refused = await waitForFetch(page, refusalCursor, '/api/appointments', 'POST');
    assert.equal(refused.status, 409);
    const refusedBody = JSON.parse(refused.responseBody) as { error: string; message: string };
    const sentence = `${dentistName} is already committed.`;
    assert.equal(refusedBody.error, 'resource_already_reserved');
    assert.equal(refusedBody.message, sentence);
    await expect(page.getByTestId('menu-title')).toHaveText(sentence);
    const posts = bookingPosts((await page.fetchLog()).slice(cursor));
    assert.deepEqual(
      posts.map((entry) => entry.status),
      [200, 409],
    );
    const fresh = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(office)}&date=${book.date}`);
    assert.equal(fresh.ok, true);
    const reread = fresh.body as DayBookPayload;
    const hygieneVisits = reread.appointments.filter((card) => card.patient_id === visit.patient_id && card.status !== 'cancelled');
    assert.equal(hygieneVisits.length, 1);
    assert.equal(hygieneVisits[0]?.appointment_id, visitId);
    const beforeIds = book.appointments
      .filter((card) => card.patient_id === booker.id && card.status !== 'cancelled')
      .map((card) => card.appointment_id)
      .sort();
    const bookerVisits = reread.appointments.filter((card) => card.patient_id === booker.id && card.status !== 'cancelled');
    assert.deepEqual(
      bookerVisits.map((card) => card.appointment_id).sort(),
      [...beforeIds, landedId].sort(),
    );
    const landedVisit = bookerVisits.find((card) => card.appointment_id === landedId);
    assert.ok(landedVisit);
    assert.equal(landedVisit.starts_local, localStamp(book.date, gap.from));
    assert.equal(landedVisit.ends_local, localStamp(book.date, gap.to));
    const landedCard = reread.appointments.find((card) => card.appointment_id === landedId);
    assert.ok(landedCard);
    assert.equal(
      landed.label,
      blockLabel({
        name: booker.name,
        exam: false,
        typeName: landedCard.appointment_type?.name ?? '',
        range: cardRange(gap.from, gap.to),
        chip: zoneChip(reread, landedCard),
        confirmation: landedCard.confirmation,
        selected: landed.pressed === 'true',
      }),
    );
  } finally {
    if ((await page.getByTestId('command-menu').count()) > 0) await page.press('Escape');
    if (cursor !== null) await undoWrites(page, cursor);
  }
});
