import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bookEmergency, dayBookOf, openAt, patientIdNamed, providersFor } from './emergency.ts';

const page = new Browser('prakari-emergency-card-badge', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, run);
  });
}

type Rect = { left: number; right: number; top: number; bottom: number; width: number; height: number };

type CardMeasurement = {
  card: Rect;
  mark: Rect;
  time: Rect;
  chip: Rect | null;
  markText: string;
  markHasChipClass: boolean;
  chipCount: number;
  chipText: string;
  markScrollWidth: number;
  markClientWidth: number;
  contrastRatio: number;
};

const MEASURE_CARD = `(appointmentId) => {
  const card = document.querySelector('[data-appointment-id="' + appointmentId + '"]');
  if (!card) return null;
  const mark = card.querySelector('[data-testid="card-emergency-mark"]');
  const time = card.querySelector('.time');
  const chips = card.querySelectorAll('.chip');
  const chip = chips.length > 0 ? chips[0] : null;
  const box = (el) => {
    const r = el.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height };
  };
  const canvas = document.createElement('canvas');
  canvas.width = 1;
  canvas.height = 1;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  const rgba = (paint) => {
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = '#000000';
    ctx.fillStyle = paint;
    ctx.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
    return { r, g, b, a: a / 255 };
  };
  const lum = (c) => {
    const ch = (v) => {
      const u = v / 255;
      return u <= 0.04045 ? u / 12.92 : ((u + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b);
  };
  const markStyle = mark ? getComputedStyle(mark) : null;
  const fg = markStyle ? rgba(markStyle.color) : { r: 0, g: 0, b: 0, a: 1 };
  const bg = markStyle ? rgba(markStyle.backgroundColor) : { r: 255, g: 255, b: 255, a: 1 };
  const [l1, l2] = [lum(fg), lum(bg)].sort((a, b) => b - a);
  return {
    card: box(card),
    mark: mark ? box(mark) : null,
    time: time ? box(time) : null,
    chip: chip ? box(chip) : null,
    markText: mark ? mark.textContent.trim() : '',
    markHasChipClass: mark ? mark.classList.contains('chip') : false,
    chipCount: chips.length,
    chipText: chip ? chip.textContent.trim() : '',
    markScrollWidth: mark ? mark.scrollWidth : 0,
    markClientWidth: mark ? mark.clientWidth : 0,
    contrastRatio: (l1 + 0.05) / (l2 + 0.05),
  };
}`;

function rectsOverlap(a: Rect, b: Rect): boolean {
  const tolerance = 0.5;
  return a.left < b.right - tolerance && b.left < a.right - tolerance && a.top < b.bottom - tolerance && b.top < a.bottom - tolerance;
}

async function measureEmergencyCard(appointmentId: string): Promise<CardMeasurement> {
  const data = await page.evalScript(`(${MEASURE_CARD})(${JSON.stringify(appointmentId)})`);
  const measured = data.result as CardMeasurement | null;
  assert.ok(measured && measured.mark && measured.time, `missing emergency card or mark for ${appointmentId}`);
  return measured;
}

async function reloadBook(): Promise<void> {
  await page.reload();
  await page.waitUntilAll([page.getByTestId('operatory-header').probe('result.count > 0')], 'the day book');
}

async function waitForViewportWidth(expected: number): Promise<void> {
  await page.setViewport(expected, 900);
  await page.run(['wait', '--fn', `window.innerWidth === ${expected}`]);
}

function assertCleanFit(label: string, m: CardMeasurement, expectedChipPattern: RegExp): void {
  const tolerance = 0.5;
  assert.equal(m.markText, 'Emerg.', `${label}: wrong text`);
  assert.equal(m.markHasChipClass, false, `${label}: emergency mark must not carry .chip`);
  assert.equal(m.chipCount, 1, `${label}: flow .chip count must stay 1`);
  assert.match(m.chipText, expectedChipPattern, `${label}: unexpected flow chip text`);
  assert.ok(m.chip !== null, `${label}: expected flow chip box`);
  assert.ok(m.mark.left >= m.card.left - tolerance, `${label}: mark left ${m.mark.left} outside card left ${m.card.left}`);
  assert.ok(m.mark.right <= m.card.right + tolerance, `${label}: mark right ${m.mark.right} outside card right ${m.card.right}`);
  assert.ok(m.mark.top >= m.card.top - tolerance, `${label}: mark top ${m.mark.top} outside card top ${m.card.top}`);
  assert.ok(m.mark.bottom <= m.card.bottom + tolerance, `${label}: mark bottom ${m.mark.bottom} outside card bottom ${m.card.bottom}`);
  assert.ok(m.markScrollWidth <= m.markClientWidth + tolerance, `${label}: mark text clipped (${m.markScrollWidth} > ${m.markClientWidth})`);
  assert.equal(rectsOverlap(m.mark, m.time), false, `${label}: mark overlaps time`);
  assert.equal(rectsOverlap(m.mark, m.chip), false, `${label}: mark overlaps status chip`);
  assert.ok(m.contrastRatio >= 4.5, `${label}: contrast ${m.contrastRatio.toFixed(2)}:1 below 4.5:1`);
}

test('emergency visits show Emerg. on their schedule card while non-emergency visits never do', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '06:32');
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const ordinary = book.appointments.filter(
    (visit) => visit.status !== 'cancelled' && visit.appointment_type?.is_emergency !== true,
  );
  assert.ok(ordinary.length > 0, 'seed must contain at least one ordinary visit');
  for (const visit of ordinary) {
    const card = page.locator(`[data-appointment-id="${visit.appointment_id}"]`);
    await expect(card).toBeVisible();
    await expect(card.locator('[data-testid="card-emergency-mark"]')).toHaveCount(0);
  }
  const chair = book.operatories.find((operatory) => operatory.kind === 'chair');
  assert.ok(chair);
  const patientId = await patientIdNamed(page, 'Wren Ashdown');
  const provider = (await providersFor(page, opened, patientId)).providers[0];
  assert.ok(provider);
  const appointmentId = await bookEmergency(page, opened, patientId, {
    time: '06:00',
    providerId: provider.id,
    chairId: chair.id,
  });
  try {
    await reloadBook();
    const emergencyCard = page.locator(`[data-appointment-id="${appointmentId}"]`);
    await expect(emergencyCard).toBeVisible();
    await expect(emergencyCard.locator('[data-testid="card-emergency-mark"]')).toHaveCount(1);
    await expect(emergencyCard.locator('[data-testid="card-emergency-mark"]')).toHaveText('Emerg.');
    await expect(emergencyCard.locator('.chip')).toHaveCount(0);
  } finally {
    await pageJson(page, `/api/appointments/${appointmentId}/cancel`, { method: 'POST', body: {} });
  }
});

test('Emerg. fits inside a narrow card with Waiting, In chair, and Checked out chips without overlap or clipping', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '06:32');
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chair = book.operatories.find((operatory) => operatory.kind === 'chair');
  assert.ok(chair);
  const patientId = await patientIdNamed(page, 'Wren Ashdown');
  const provider = (await providersFor(page, opened, patientId)).providers[0];
  assert.ok(provider);
  const appointmentId = await bookEmergency(page, opened, patientId, {
    time: '06:30',
    providerId: provider.id,
    chairId: chair.id,
  });
  try {
    const arrive = await pageJson(page, `/api/appointments/${appointmentId}/arrive`, { method: 'POST' });
    assert.equal(arrive.ok, true, JSON.stringify(arrive.body));
    await reloadBook();
    for (const width of [900, 1024]) {
      await waitForViewportWidth(width);
      const measured = await measureEmergencyCard(appointmentId);
      assertCleanFit(`arrived@${width}px`, measured, /^Waiting/);
    }

    const seat = await pageJson(page, `/api/appointments/${appointmentId}/seat`, { method: 'POST' });
    assert.equal(seat.ok, true, JSON.stringify(seat.body));
    await reloadBook();
    for (const width of [900, 1024]) {
      await waitForViewportWidth(width);
      const measured = await measureEmergencyCard(appointmentId);
      assertCleanFit(`seated@${width}px`, measured, /^In chair$/);
    }

    const out = await pageJson(page, `/api/appointments/${appointmentId}/check-out`, { method: 'POST' });
    assert.equal(out.ok, true, JSON.stringify(out.body));
    await reloadBook();
    for (const width of [900, 1024]) {
      await waitForViewportWidth(width);
      const measured = await measureEmergencyCard(appointmentId);
      assertCleanFit(`checked-out@${width}px`, measured, /^Checked out$/);
    }
  } finally {
    await page.setViewport(1280, 900);
  }
});
