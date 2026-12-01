import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { AppointmentPayload, DayBookPayload, ProviderSegmentPayload } from './api/types.ts';
import {
  DEFAULT_PREFS,
  loadPrefs,
  parsePrefs,
  providerColumns,
  savePrefs,
  visibleWeek,
  weekDates,
} from './views.ts';

const DATE = '2026-11-09';

function segment(
  role: ProviderSegmentPayload['role'],
  id: string,
  name: string,
  from: string,
  to: string,
): ProviderSegmentPayload {
  return {
    role,
    provider_id: id,
    provider_name: name,
    starts_local: `${DATE}T${from}:00`,
    ends_local: `${DATE}T${to}:00`,
  };
}

function visit(
  id: string,
  from: string,
  to: string,
  segments: ProviderSegmentPayload[],
  status = 'scheduled',
): AppointmentPayload {
  return {
    appointment_id: id,
    chart_id: `chart-${id}`,
    patient_id: `patient-${id}`,
    patient_name: `Patient ${id}`,
    chart_number: null,
    birth_date: null,
    plan_name: null,
    balance_cents: null,
    lab: null,
    alerts: [],
    appointment_type: null,
    starts_local: `${DATE}T${from}:00`,
    ends_local: `${DATE}T${to}:00`,
    status,
    confirmation: 'unconfirmed',
    asap: false,
    time_review: false,
    procedure_codes: [],
    items: [],
    operatory_id: 'op-1',
    provider_segments: segments,
    flow: null,
    arrived_at: null,
    allowed_actions: [],
    undo: null,
  };
}

function book(
  appointments: AppointmentPayload[],
  options: { date?: string; open?: boolean } = {},
): DayBookPayload {
  const date = options.date ?? DATE;
  return {
    office_id: 'office',
    office_name: 'Office',
    timezone: 'UTC',
    date,
    open_hours:
      options.open === false ? null : { opens_local: `${date}T08:00:00`, closes_local: `${date}T17:00:00` },
    operatories: [],
    appointments,
    blockouts: [],
    availability: [],
    zones: [],
    utilization: { available_minutes: 0, booked_minutes: 0, open_minutes: 0, ratio: 0 },
    production: null,
    cancelled_production_cents: 0,
  };
}

const ABE = 'dentist-abe';
const HANA = 'hyg-hana';

describe('providerColumns', () => {
  it('makes one column per provider even when a provider works in two chairs', () => {
    const first = visit('a', '08:00', '09:00', [segment('dentist', ABE, 'Dr. Abe', '08:00', '09:00')]);
    const second = { ...first, appointment_id: 'b', operatory_id: 'op-2' };
    const columns = providerColumns(book([first, second]));
    assert.deepEqual(
      columns.map((column) => [column.id, column.cards.map((card) => card.appointment_id)]),
      [[ABE, ['a', 'b']]],
    );
  });

  it('puts a visit with a dentist and a hygienist in both columns', () => {
    const shared = visit('a', '08:00', '09:00', [
      segment('hygienist', HANA, 'Hana', '08:00', '09:00'),
      segment('dentist', ABE, 'Dr. Abe', '08:40', '08:50'),
    ]);
    const columns = providerColumns(book([shared]));
    assert.deepEqual(
      columns.map((column) => column.id),
      [ABE, HANA],
    );
    assert.ok(columns.every((column) => column.cards.length === 1));
  });

  it('counts each provider own segment minutes as booked', () => {
    const shared = visit('a', '08:00', '09:00', [
      segment('hygienist', HANA, 'Hana', '08:00', '09:00'),
      segment('dentist', ABE, 'Dr. Abe', '08:40', '08:50'),
    ]);
    const booked = Object.fromEntries(
      providerColumns(book([shared])).map((column) => [column.id, column.bookedMinutes]),
    );
    assert.deepEqual(booked, { [ABE]: 10, [HANA]: 60 });
  });

  it('ignores cancelled visits and the chair and patient reservation roles', () => {
    const cancelled = visit(
      'a',
      '08:00',
      '09:00',
      [segment('dentist', ABE, 'Dr. Abe', '08:00', '09:00')],
      'cancelled',
    );
    const chair = visit('b', '09:00', '10:00', [
      segment('operatory', 'op-1', 'Op 1', '09:00', '10:00'),
      segment('patient', 'pt', 'Patient', '09:00', '10:00'),
    ]);
    assert.deepEqual(providerColumns(book([cancelled, chair])), []);
  });

  it('orders cards in a column by start time', () => {
    const late = visit('late', '10:00', '11:00', [segment('dentist', ABE, 'Dr. Abe', '10:00', '11:00')]);
    const early = visit('early', '08:00', '09:00', [segment('dentist', ABE, 'Dr. Abe', '08:00', '09:00')]);
    const [column] = providerColumns(book([late, early]));
    assert.deepEqual(
      column?.cards.map((card) => card.appointment_id),
      ['early', 'late'],
    );
  });

  it('reads a provider availability from provider bands only', () => {
    const one = visit('a', '08:00', '09:00', [segment('dentist', ABE, 'Dr. Abe', '08:00', '09:00')]);
    const day = book([one]);
    day.availability = [
      {
        resource: { kind: 'provider', id: ABE },
        resource_name: 'Dr. Abe',
        starts_local: `${DATE}T08:00:00`,
        ends_local: `${DATE}T12:00:00`,
      },
      {
        resource: { kind: 'operatory', id: ABE },
        resource_name: 'Op',
        starts_local: `${DATE}T13:00:00`,
        ends_local: `${DATE}T17:00:00`,
      },
    ];
    assert.deepEqual(providerColumns(day)[0]?.availability, [{ from: 480, to: 720 }]);
  });
});

describe('weekDates', () => {
  it('runs Monday through Sunday around any day in the week', () => {
    const expected = [
      '2026-11-09',
      '2026-11-10',
      '2026-11-11',
      '2026-11-12',
      '2026-11-13',
      '2026-11-14',
      '2026-11-15',
    ];
    assert.deepEqual(weekDates('2026-11-09'), expected);
    assert.deepEqual(weekDates('2026-11-12'), expected);
    assert.deepEqual(weekDates('2026-11-15'), expected);
  });

  it('crosses a month and year boundary', () => {
    assert.deepEqual(weekDates('2027-01-01').slice(0, 5), [
      '2026-12-28',
      '2026-12-29',
      '2026-12-30',
      '2026-12-31',
      '2027-01-01',
    ]);
  });
});

describe('visibleWeek', () => {
  it('drops closed days with no visits and keeps closed days that still hold one', () => {
    const open = book([], { date: '2026-11-09' });
    const closed = book([], { date: '2026-11-14', open: false });
    const held = book(
      [
        {
          ...visit('a', '09:00', '10:00', []),
          starts_local: '2026-11-15T09:00:00',
          ends_local: '2026-11-15T10:00:00',
        },
      ],
      { date: '2026-11-15', open: false },
    );
    assert.deepEqual(
      visibleWeek([held, closed, open]).map((day) => day.date),
      ['2026-11-09', '2026-11-15'],
    );
  });

  it('marks a visit that ends the next day on its week card', () => {
    const crossing = {
      ...visit('late', '23:40', '23:59', []),
      ends_local: '2026-11-10T00:10:00',
    };
    const [week] = visibleWeek([book([crossing])]);
    assert.deepEqual(
      week?.cards.map((card) => card.range),
      ['11:40–12:10'],
    );
  });

  it('lists compact cards by start time and leaves cancelled visits out', () => {
    const day = book([
      visit('late', '13:00', '13:50', []),
      visit('gone', '09:00', '10:00', [], 'cancelled'),
      visit('early', '08:30', '09:00', []),
    ]);
    const [week] = visibleWeek([day]);
    assert.deepEqual(
      week?.cards.map((card) => [card.appointmentId, card.range]),
      [
        ['early', '8:30–9:00'],
        ['late', '1:00–1:50'],
      ],
    );
  });
});

function memory(): () => Storage {
  const items = new Map<string, string>();
  const storage = {
    getItem: (name: string) => items.get(name) ?? null,
    setItem: (name: string, value: string) => void items.set(name, value),
  } as unknown as Storage;
  return () => storage;
}

describe('view preferences', () => {
  it('start at the operatory day view', () => {
    assert.deepEqual(loadPrefs('u1', memory()), { view: 'operatory', span: 'day' });
  });

  it('round trip per user', () => {
    const storage = memory();
    savePrefs('u1', { view: 'provider', span: 'week' }, storage);
    assert.deepEqual(loadPrefs('u1', storage), { view: 'provider', span: 'week' });
    assert.deepEqual(loadPrefs('u2', storage), DEFAULT_PREFS);
  });

  it('fall back to the defaults on garbage', () => {
    assert.deepEqual(parsePrefs('{nope'), DEFAULT_PREFS);
    assert.deepEqual(parsePrefs('7'), DEFAULT_PREFS);
    assert.deepEqual(parsePrefs('{"view":"x","span":"y"}'), DEFAULT_PREFS);
  });

  it('survive storage that throws', () => {
    const broken = () => {
      throw new Error('denied');
    };
    assert.deepEqual(loadPrefs('u1', broken), DEFAULT_PREFS);
    assert.doesNotThrow(() => savePrefs('u1', { view: 'provider', span: 'week' }, broken));
  });
});
