import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  BookedAppointmentPayload,
  DayBookPayload,
  DueRecallPayload,
  OfficeProviderPayload,
  RegistrationPayload,
  ReminderTargetPayload,
} from '../src/lib/api/types.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID } from './emergency.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-communication-consent', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const FIRST_OFFSET_MINUTES = 60;
const LAST_OFFSET_MINUTES = 22 * 60;
const SLOT_STEP_MINUTES = 15;
const VISIT_MINUTES = 20;

function wall(timeZone: string, stamp: string): { day: string; time: string } {
  const text = new Date(stamp).toLocaleString('sv-SE', { timeZone }).slice(0, 16);
  return { day: text.slice(0, 10), time: text.slice(11, 16) };
}

function plusMinutes(stamp: string, minutes: number): string {
  return new Date(Date.parse(stamp) + minutes * 60_000).toISOString();
}

function overlaps(starts: string, ends: string, slotStart: string, slotEnd: string): boolean {
  return starts < slotEnd && slotStart < ends;
}

function slotTaken(book: DayBookPayload, chairId: string, providerId: string, slotStart: string, slotEnd: string): boolean {
  for (const visit of book.appointments) {
    if (visit.status === 'cancelled' || visit.status === 'no-show') continue;
    const hits =
      visit.operatory_id === chairId || visit.provider_segments.some((segment) => segment.provider_id === providerId);
    if (hits && overlaps(visit.starts_local, visit.ends_local, slotStart, slotEnd)) return true;
  }
  return book.blockouts.some((block) => {
    const hits =
      (block.resource.kind === 'operatory' && block.resource.id === chairId) ||
      (block.resource.kind === 'provider' && block.resource.id === providerId);
    return hits && overlaps(block.starts_local, block.ends_local, slotStart, slotEnd);
  });
}

async function dayBook(officeId: string, day: string): Promise<DayBookPayload> {
  const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${day}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as DayBookPayload;
}

async function bookSoon(
  officeId: string,
  timeZone: string,
  serverNow: string,
  patientId: string,
  providers: OfficeProviderPayload[],
): Promise<BookedAppointmentPayload> {
  const chairs = (await liveBook(page)).operatories.filter((operatory) => operatory.kind === 'chair');
  assert.ok(chairs.length > 0);
  const books = new Map<string, DayBookPayload>();
  for (let offset = FIRST_OFFSET_MINUTES; offset <= LAST_OFFSET_MINUTES; offset += SLOT_STEP_MINUTES) {
    const at = wall(timeZone, plusMinutes(serverNow, offset));
    const end = wall(timeZone, plusMinutes(serverNow, offset + VISIT_MINUTES));
    if (end.day !== at.day) continue;
    const startsLocal = `${at.day}T${at.time}:00`;
    const endsLocal = `${end.day}T${end.time}:00`;
    let book = books.get(at.day);
    if (book === undefined) {
      book = await dayBook(officeId, at.day);
      books.set(at.day, book);
    }
    for (const provider of providers) {
      for (const chair of chairs) {
        if (slotTaken(book, chair.id, provider.id, startsLocal, endsLocal)) continue;
        const response = await pageJson(page, '/api/appointments', {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            patient_id: patientId,
            office_id: officeId,
            appointment_type_id: EMERGENCY_TYPE_ID,
            starts_local: startsLocal,
            minutes: VISIT_MINUTES,
            operatory_id: chair.id,
            provider_id: provider.id,
            exam_dentist_id: null,
          },
        });
        if (response.ok) return response.body as BookedAppointmentPayload;
        if (response.status !== 409) throw new Error(JSON.stringify(response.body));
      }
    }
  }
  throw new Error('no chair was free inside the next 22 hours');
}

async function findPatientByKeys(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toBeVisible();
  await expect(firstMatch).toContainText(name);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(name);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

function reportCell(key: string, column: string) {
  return page.locator(`[data-testid="report-row"][data-key="${key}"] [data-column="${column}"]`);
}

test('W1-07 and W4-08: p z records text-only no-voicemail preference and marketing opt-out, excludes patient from recall campaigns across channels, and keeps text-only appointment reminders', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const serverNow = (session.body as { server_now: string }).server_now;
  const today = (await officeLocal(page, serverNow)).slice(0, 10);

  const dueRes = await pageJson(page, '/api/recall/due');
  assert.equal(dueRes.status, 200);
  const due = dueRes.body as DueRecallPayload[];
  assert.ok(due.length >= 2, 'need at least two due recall patients');
  const target = due[0];
  const bystander = due[1];

  const providersRes = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(book.office_id)}`);
  assert.equal(providersRes.status, 200);
  const providers = providersRes.body as OfficeProviderPayload[];

  const cleanupCursor = await page.fetchCursor();
  const booked = await bookSoon(book.office_id, book.timezone, serverNow, target.patient_id, providers);
  try {
    await page.startKeyboardOnly();
    await findPatientByKeys(target.patient_name);

    const cancelCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'z']);
    await expect(page.getByTestId('menu-title')).toHaveText('Communication');
    await expect(page.getByTestId('menu-row-preference')).toContainText('Contact preference');
    await expect(page.getByTestId('menu-row-marketing')).toContainText('Marketing consent');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    const cancelPosts = (await page.fetchLog()).slice(cancelCursor).filter((entry) => entry.method === 'POST');
    assert.deepEqual(cancelPosts, []);

    const prefCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'z']);
    await expect(page.getByTestId('menu-title')).toHaveText('Communication');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Preferred channel');
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Voicemail');
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Save preference');
    await expect(page.getByTestId('menu-row-confirm')).toContainText('Text only · no voicemail');
    await page.press('Enter');
    const prefPost = await waitForFetch(
      page,
      prefCursor,
      `/api/patients/${target.patient_id}/communication-preference`,
      'POST',
    );
    assert.equal(prefPost.status, 200);
    await expect(page.getByTestId('registration-toast')).toContainText(
      `Saved communication preference for ${target.patient_name}: Text only · no voicemail.`,
    );

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-communication')).toHaveText(
      `Text only · no voicemail (captured ${today})`,
    );
    await expect(page.getByTestId('patient-card-marketing')).toHaveText('Allowed');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const optCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'z']);
    await expect(page.getByTestId('menu-title')).toHaveText('Communication');
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText('Marketing consent');
    await page.press('d');
    await expect(page.getByTestId('menu-row-confirm')).toContainText('Appointment reminders still apply.');
    await page.press('Enter');
    const optPost = await waitForFetch(
      page,
      optCursor,
      `/api/patients/${target.patient_id}/marketing-consent`,
      'POST',
    );
    assert.equal(optPost.status, 200);
    await expect(page.getByTestId('registration-toast')).toContainText(
      `Opted ${target.patient_name} out of marketing messages.`,
    );

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-marketing')).toHaveText(`Opted out (${today})`);
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const reg = await pageJson(page, `/api/patients/${target.patient_id}/registration`);
    assert.equal(reg.status, 200);
    const stored = reg.body as RegistrationPayload;
    assert.deepEqual(stored.communication_preference, {
      preferred_channel: 'text',
      allow_voicemail: false,
      captured_on: today,
    });
    assert.equal(stored.marketing_consent?.opted_out, true);
    assert.ok(stored.marketing_consent?.occurred_at.endsWith('Z'));

    for (const channel of ['text', 'phone', 'email', 'mail'] as const) {
      const refused = await pageJson(page, `/api/patients/${target.patient_id}/marketing-messages`, {
        method: 'POST',
        body: { idempotency_key: crypto.randomUUID(), channel },
      });
      assert.equal(refused.status, 409, channel);
      assert.deepEqual(refused.body, {
        error: 'marketing_opted_out',
        message: `This patient opted out of marketing messages on ${today}.`,
      });
    }

    const campaignCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 't', 'k']);
    await waitForFetch(page, campaignCursor, '/api/reports/recall_outreach');
    await expect(page.getByTestId('report-title')).toHaveText('Recall outreach');
    const switchCursor = await page.fetchCursor();
    await pressSequence(page, ['f', 'g', 'c']);
    await waitForFetch(page, switchCursor, '/api/reports/recall_outreach?group_by=campaign');
    await expect(page.getByTestId('report-subtitle')).toHaveText('Campaign eligible');
    await expect(page.locator(`[data-testid="report-row"][data-key="${target.patient_id}"]`)).toHaveCount(0);
    await expect(page.locator(`[data-testid="report-row"][data-key="${bystander.patient_id}"]`)).toHaveCount(1);
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    const unconfirmedCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
    await waitForFetch(page, unconfirmedCursor, '/api/reports/unconfirmed');
    await expect(page.getByTestId('report-title')).toHaveText('Unconfirmed call list');
    await expect(reportCell(booked.appointment_id, 'patient')).toHaveText(target.patient_name);
    await expect(reportCell(booked.appointment_id, 'preference')).toHaveText('Text only · no voicemail');
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    const reminderRes = await pageJson(page, `/api/appointments/${booked.appointment_id}/reminder-target`);
    assert.equal(reminderRes.status, 200);
    const reminder = reminderRes.body as ReminderTargetPayload;
    assert.deepEqual(reminder, {
      appointment_id: booked.appointment_id,
      patient_id: target.patient_id,
      channel: 'text',
      allow_voicemail: false,
      captured_on: today,
      delivery_rule: 'Text only · no voicemail',
      marketing_opted_out: true,
    });

    const optInCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'z']);
    await expect(page.getByTestId('menu-title')).toHaveText('Communication');
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText('Marketing consent');
    await page.press('a');
    await expect(page.getByTestId('menu-row-confirm')).toContainText(`Allow marketing messages for ${target.patient_name}?`);
    await page.press('Enter');
    const optInPost = await waitForFetch(
      page,
      optInCursor,
      `/api/patients/${target.patient_id}/marketing-consent`,
      'POST',
    );
    assert.equal(optInPost.status, 200);
    await expect(page.getByTestId('registration-toast')).toContainText(
      `Allowed marketing messages for ${target.patient_name}.`,
    );

    const restoredCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 't', 'k']);
    await waitForFetch(page, restoredCursor, '/api/reports/recall_outreach');
    const restoredCampaignCursor = await page.fetchCursor();
    await pressSequence(page, ['f', 'g', 'c']);
    await waitForFetch(page, restoredCampaignCursor, '/api/reports/recall_outreach?group_by=campaign');
    await expect(page.locator(`[data-testid="report-row"][data-key="${target.patient_id}"]`)).toHaveCount(1);
    await expect(reportCell(target.patient_id, 'preference')).toHaveText('Text only · no voicemail');
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
  } finally {
    await pageJson(page, `/api/patients/${target.patient_id}/marketing-consent`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), opted_out: false },
    });
    await undoWrites(page, cleanupCursor);
  }
});

test('hygienist without patient.edit sees Communication dimmed naming patient.edit and pressing z sends no request', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  await page.startKeyboardOnly();
  await page.press('j');
  await expect(page.getByTestId('current-patient')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'p']);
  const row = page.getByTestId('menu-row-patient.communication');
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs patient editing access');
  const cursor = await page.fetchCursor();
  await page.press('z');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toHaveText(
    'Needs patient editing access. Billing, Dentist, Front desk or Office manager can do this.',
  );
  const posts = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST');
  assert.deepEqual(posts, []);
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});
