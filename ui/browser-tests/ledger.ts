import assert from 'node:assert/strict';

import type {
  ChartCommandResult,
  LedgerPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { expectLocator as expect, type Browser, type FetchEntry } from './browser.ts';
import { DENTIST_ID, delay, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { waitDeadline } from './deadline.ts';
import { liveBook, pressSequence, settledPostsTo as settledPostsOf } from './keyboard.ts';

export const ROOT_CANAL = 'DEMO-RCT';
const ADULT_BIRTH = '1984-03-09';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
export const NO_PROCEDURES: Procedure[] = [];
export const SEEDED_MONEY_CHART = 'C-1022';

export type Procedure = { tooth: string; surfaces: string | null };
export type Json<T> = { status: number; body: T };

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function digits(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
  return text;
}

export function dollars(cents: number): string {
  return `$${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
}

export function typedDollars(cents: number): string {
  return dollars(cents).slice(1);
}

export function bodyOf<T>(entry: FetchEntry): T {
  return JSON.parse(entry.requestBody) as T;
}

export function shortDay(iso: string): string {
  return new Date(`${iso}T00:00:00Z`).toLocaleDateString('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' });
}

export function ledgerKit(page: Browser) {
  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await pageJson(page, path, init);
    return { status: response.status, body: response.body as T };
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function liveLedger(patientId: string): Promise<LedgerPayload> {
    const response = await api<LedgerPayload>(`/api/patients/${patientId}/ledger`);
    assert.equal(response.status, 200);
    return response.body;
  }

  async function patientWithCompleted(procedures: Procedure[]): Promise<RegisteredPatientPayload> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: officeId,
        person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201);
    if (procedures.length === 0) return registered.body;
    const catalog = await asUser<ProcedureCodeCatalogPayload>(
      clinician,
      `/api/charts/${registered.body.chart_id}/procedure-codes`,
    );
    const code = catalog.body.codes.find((entry) => entry.code === ROOT_CANAL);
    assert.ok(code, `no ${ROOT_CANAL} in the demo`);
    const commands = procedures.map((procedure) => ({
      command: 'record_completed_procedure',
      input: {
        chart_id: registered.body.chart_id,
        procedure_code_id: code.id,
        service_date: today,
        provider_id: DENTIST_ID,
        office_id: officeId,
        target: {
          numbering_system: 'universal',
          tooth: procedure.tooth,
          surfaces: procedure.surfaces,
          region_kind: null,
          region: null,
        },
        plan_item_id: null,
        material: null,
        alloy: null,
      },
    }));
    const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands },
    });
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
    return registered.body;
  }

  async function paidPatient(overpaidCents = 0): Promise<{ patient: RegisteredPatientPayload; fee: number }> {
    const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
    const fee = uncharged.fee_cents;
    assert.ok(fee !== null);
    const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    const paid = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/receipts`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: fee + overpaidCents },
    });
    assert.equal(paid.status, 200, JSON.stringify(paid.body));
    return { patient, fee };
  }

  async function makeCurrent(patientId: string): Promise<void> {
    await page.open(`/#patient=${patientId}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  }

  async function openLedger(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
  }

  async function fieldsOf(rowTestId: string, fields: string[]): Promise<string[][]> {
    const columns = await Promise.all(
      fields.map((field) => page.locator(`[data-testid="${rowTestId}"] [data-field="${field}"]`).allTextContents()),
    );
    return columns[0].map((_, index) => columns.map((column) => column[index]));
  }

  async function postsTo(cursor: number, pattern: RegExp): Promise<FetchEntry[]> {
    return (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && pattern.test(entry.url) && entry.done);
  }

  function settledPostsTo(cursor: number, pattern: RegExp, count: number): Promise<FetchEntry[]> {
    return settledPostsOf(page, cursor, pattern, count);
  }

  async function requested(cursor: number, path: string): Promise<void> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path))) return;
      await delay(50);
    }
    throw new Error(`${path} was never requested`);
  }

  return { sessionFor, asUser, api, shownDate, liveLedger, patientWithCompleted, paidPatient, makeCurrent, openLedger, fieldsOf, postsTo, settledPostsTo, requested };
}
