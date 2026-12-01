import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  BookAppointmentRequest,
  BookingAppointmentTypePayload,
  BookingHistoryPayload,
  BookingOpeningsPayload,
  BookingProvidersPayload,
  BookingSlotPayload,
} from '../api/types.ts';
import {
  BOOK_ANYWAY,
  BookingRefused,
  NO_ACCEPTED_PLAN_ITEMS,
  RESUBMIT_PREDETERMINATION,
  bookableItemLabel,
  bookedMessage,
  chairOptions,
  examApplies,
  examOptions,
  historyNote,
  lengthOptions,
  nextOpeningWindow,
  openingLength,
  openingOptions,
  openingWindow,
  parseLength,
  planItemOptions,
  providerStep,
  runBookAppointment,
  runBookFromPlan,
  runReschedule,
  slotChoice,
  typeOptions,
  visitPlacement,
} from './booking.ts';
import type { BookFlow, OpeningSearch, PlanBookFlow, PlanBookItem, RescheduleFlow, VisitSource } from './booking.ts';
import { MenuCancel } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import type { SelectOption } from './model.ts';
import { ApiError } from '../api/api.ts';

const hannah = { id: 'hannah', name: 'Hannah Brooks, RDH' };
const luis = { id: 'luis', name: 'Luis Ortega, RDH' };
const naomi = { id: 'naomi', name: 'Dr. Naomi Abernathy' };
const mei = { id: 'mei', name: 'Mei Tanaka, RDH' };

const slot: BookingSlotPayload = {
  starts_local: '2026-11-07T15:45:00',
  provider_id: hannah.id,
  operatory_id: 'op1',
  exam_dentist_id: null,
  in_matching_zone: false,
};

function appointmentType(
  over: Partial<BookingAppointmentTypePayload> = {},
): BookingAppointmentTypePayload {
  return {
    id: 'restorative',
    name: 'Restorative',
    color: '#e8eefc',
    provider_role: null,
    default_minutes: 60,
    exam_minutes: null,
    operatory_ids: [],
    ...over,
  };
}

function listed(
  over: Partial<BookingProvidersPayload> = {},
): BookingProvidersPayload {
  return {
    providers: [naomi, hannah, luis, mei],
    dentists: [],
    default_provider_id: hannah.id,
    default_dentist_id: null,
    ...over,
  };
}

type Asked = {
  prompt: string;
  ids: string[];
  labels: string[];
  keys: Array<string | undefined>;
  confirms?: boolean;
  note?: string;
};

function script(input: {
  types?: BookingAppointmentTypePayload[];
  providers?: BookingProvidersPayload;
  openings?: BookingOpeningsPayload | ((search: OpeningSearch) => BookingOpeningsPayload);
  picks: string[];
  texts?: string[];
  dates?: string[];
  times?: string[];
  refusals?: ApiError[];
  planItems?: {
    id: string;
    label: string;
    sentLabDueOn?: string | null;
    expiredPredeterminationOn?: string | null;
  }[];
  planFailure?: unknown;
  history?: BookingHistoryPayload | null;
  historyFailure?: unknown;
  cancelOn?: string;
  onResubmitPredetermination?: () => void;
}) {
  const asks: Asked[] = [];
  const texts: string[] = [];
  const searches: OpeningSearch[] = [];
  const bodies: BookAppointmentRequest[] = [];
  const waited: unknown[] = [];
  const picks = [...input.picks];
  const typed = [...(input.texts ?? [])];
  const dates = [...(input.dates ?? [])];
  const times = [...(input.times ?? [])];
  const stepPrompts: string[] = [];
  const refusals = [...(input.refusals ?? [])];
  let keys = 0;
  let historyCalls = 0;
  const flow: BookFlow = {
    patientId: 'wren',
    patientName: 'Wren Ashdown',
    officeId: 'office',
    date: '2026-11-07',
    chairs: { op1: 'Op 1', op4: 'Op 4' },
    wait: <T>(read: Promise<T>): Promise<T> => {
      waited.push(read);
      return read;
    },
    ask: async (options, prompt, confirms, note) => {
      asks.push({
        prompt,
        ids: options.map((option) => option.id),
        labels: options.map((option) => option.label),
        keys: options.map((option) => option.key),
        confirms,
        note,
      });
      if (input.cancelOn === prompt) throw new MenuCancel();
      const pick = picks.shift();
      if (pick === undefined) throw new Error('no pick for ' + prompt);
      return pick;
    },
    askText: async (prompt) => {
      texts.push(prompt);
      const text = typed.shift();
      if (text === undefined) throw new Error('no text for ' + prompt);
      return text;
    },
    askDate: async (prompt) => {
      stepPrompts.push(prompt);
      const date = dates.shift();
      if (date === undefined) throw new Error('no date for ' + prompt);
      return date;
    },
    askTime: async (prompt) => {
      stepPrompts.push(prompt);
      const time = times.shift();
      if (time === undefined) throw new Error('no time for ' + prompt);
      return time;
    },
    loadTypes: async () => input.types ?? [appointmentType()],
    loadProviders: async () => input.providers ?? listed(),
    loadOpenings: async (search) => {
      searches.push(search);
      const openings = input.openings ?? { slots: [slot], truncated: false };
      return typeof openings === 'function' ? openings(search) : openings;
    },
    loadHistory:
      input.historyFailure !== undefined
        ? async () => {
            historyCalls += 1;
            throw input.historyFailure;
          }
        : input.history === undefined
          ? undefined
          : async () => {
              historyCalls += 1;
              return input.history ?? null;
            },
    loadOpenPlanItems:
      input.planFailure !== undefined
        ? async () => {
            throw input.planFailure;
          }
        : input.planItems === undefined
          ? undefined
          : async () => input.planItems ?? [],
    book: async (body) => {
      bodies.push(body);
      const refusal = refusals.shift();
      if (refusal !== undefined) throw refusal;
      return { appointment_id: 'appt-1', event_id: '01ARZ3NDEKTSV4RRFFQ69G5FA1', warnings: [] };
    },
    onResubmitPredetermination: input.onResubmitPredetermination,
    newKey: () => {
      keys += 1;
      return 'key-' + String(keys);
    },
  };
  return {
    flow,
    asks,
    texts,
    stepPrompts,
    searches,
    bodies,
    waited,
    keys: () => keys,
    historyCalls: () => historyCalls,
  };
}

describe('provider step', () => {
  it('skips the provider list when exactly one provider qualifies', () => {
    assert.deepEqual(providerStep({ providers: [naomi], defaultProviderId: null }), {
      kind: 'skip',
      providerId: naomi.id,
    });
  });

  it('puts Preferred first only when the last-seen provider still qualifies', () => {
    const step = providerStep({
      providers: [naomi, hannah, luis],
      defaultProviderId: hannah.id,
    });
    assert.equal(step.kind, 'choose');
    if (step.kind !== 'choose') return;
    assert.deepEqual(
      step.options.map((option) => option.id),
      ['preferred', 'first_available', naomi.id, hannah.id, luis.id],
    );
    assert.equal(step.options[0]?.label, 'Preferred: Hannah Brooks, RDH');
    assert.equal(step.options[1]?.label, 'First available');
  });

  it('omits Preferred when the patient has no last-seen provider', () => {
    const step = providerStep({
      providers: [naomi, hannah],
      defaultProviderId: null,
    });
    assert.equal(step.kind, 'choose');
    if (step.kind !== 'choose') return;
    assert.deepEqual(
      step.options.map((option) => option.id),
      ['first_available', naomi.id, hannah.id],
    );
  });

  it('omits Preferred when the last-seen provider no longer qualifies', () => {
    const step = providerStep({
      providers: [hannah, luis],
      defaultProviderId: naomi.id,
    });
    assert.equal(step.kind, 'choose');
    if (step.kind !== 'choose') return;
    assert.equal(step.options[0]?.id, 'first_available');
  });

  it('offers only First available when nobody qualifies', () => {
    const step = providerStep({ providers: [], defaultProviderId: null });
    assert.equal(step.kind, 'choose');
    if (step.kind !== 'choose') return;
    assert.deepEqual(
      step.options.map((option) => option.id),
      ['first_available'],
    );
  });
});

describe('exam and length rows', () => {
  it('offers Dentist exam first and No dentist exam second', () => {
    assert.deepEqual(
      examOptions().map((option) => [option.id, option.label, option.key]),
      [
        ['exam', 'Dentist exam', 'e'],
        ['no-exam', 'No dentist exam', 'n'],
      ],
    );
    assert.equal(examApplies(15), true);
    assert.equal(examApplies(null), false);
    assert.equal(examApplies(0), false);
  });

  it('lists the default length first and Other length, and skips the list when there is no default', () => {
    const rows = lengthOptions(60);
    assert.deepEqual(
      rows?.map((option) => [option.id, option.label]),
      [
        ['60', '60 minutes'],
        ['other', 'Other length…'],
      ],
    );
    assert.equal(lengthOptions(null), null);
    assert.equal(lengthOptions(0), null);
    assert.equal(lengthOptions(7), null);
  });

  it('accepts a positive multiple of five and rejects anything else', () => {
    assert.equal(parseLength('60'), 60);
    assert.equal(parseLength(' 5 '), 5);
    assert.equal(parseLength('7'), null);
    assert.equal(parseLength('0'), null);
    assert.equal(parseLength(''), null);
    assert.equal(parseLength('60.5'), null);
    assert.equal(parseLength('05'), null);
    assert.equal(parseLength('-10'), null);
  });
});

describe('opening rows', () => {
  it('searches from the day book date through 14 days later, then the next span starts the day after', () => {
    assert.deepEqual(openingWindow('2026-11-07'), { from: '2026-11-07', through: '2026-11-21' });
    assert.deepEqual(nextOpeningWindow('2026-11-21'), { from: '2026-11-22', through: '2026-12-06' });
  });

  it('shows each slot as date, time, provider and chair, then Later, then First available', () => {
    const rows = openingOptions({
      slots: [
        { starts_local: '2026-11-07T15:45:00', provider_id: 'hannah', operatory_id: 'op1', in_matching_zone: false },
        { starts_local: '2026-11-07T16:00:00', provider_id: 'missing', operatory_id: 'missing-chair', in_matching_zone: false },
      ],
      names: { hannah: 'Hannah Brooks, RDH', op1: 'Op 1' },
      offerFirstAvailable: true,
    });
    assert.deepEqual(
      rows.map((option) => [option.id, option.label]),
      [
        ['slot:0', '2026-11-07 15:45 · Hannah Brooks, RDH · Op 1'],
        ['slot:1', '2026-11-07 16:00 · missing · missing-chair'],
        ['later', 'Later'],
        ['first_available', 'First available'],
        ['choose', 'Choose date and time…'],
      ],
    );
    assert.equal(slotChoice('slot:0'), 0);
    assert.equal(slotChoice('slot:12'), 12);
    assert.equal(slotChoice('later'), null);
    assert.equal(slotChoice('slot:'), null);
  });

  it('marks openings inside a matching zone as Reserved slot and leaves other openings without a description', () => {
    const rows = openingOptions({
      slots: [
        { starts_local: '2026-11-07T16:00:00', provider_id: 'hannah', operatory_id: 'op3', in_matching_zone: true },
        { starts_local: '2026-11-07T08:00:00', provider_id: 'naomi', operatory_id: 'op1', in_matching_zone: false },
      ],
      names: { hannah: 'Hannah Brooks, RDH', naomi: 'Dr. Naomi Abernathy', op1: 'Op 1', op3: 'Op 3' },
      offerFirstAvailable: false,
    });
    assert.deepEqual(
      rows.slice(0, 2).map((option) => [option.id, option.label, option.description]),
      [
        ['slot:0', '2026-11-07 16:00 · Hannah Brooks, RDH · Op 3', 'Reserved slot'],
        ['slot:1', '2026-11-07 08:00 · Dr. Naomi Abernathy · Op 1', undefined],
      ],
    );
    assert.equal('description' in rows[1], false);
  });

  it('hides First available once that choice is already the search', () => {
    const rows = openingOptions({ slots: [], names: {}, offerFirstAvailable: false });
    assert.deepEqual(
      rows.map((option) => option.id),
      ['later', 'choose'],
    );
  });

  it('puts Preferred before Later when a different last-seen provider is named', () => {
    const rows = openingOptions({
      slots: [{ starts_local: '2026-11-07T15:45:00', provider_id: 'hannah', operatory_id: 'op1', in_matching_zone: false }],
      names: { hannah: 'Hannah Brooks, RDH', op1: 'Op 1' },
      offerFirstAvailable: true,
      preferredName: 'Dr. Naomi Abernathy',
    });
    assert.deepEqual(
      rows.map((option) => [option.id, option.label, option.key]),
      [
        ['slot:0', '2026-11-07 15:45 · Hannah Brooks, RDH · Op 1', undefined],
        ['preferred', 'Preferred: Dr. Naomi Abernathy', 'p'],
        ['later', 'Later', 'l'],
        ['first_available', 'First available', 'f'],
        ['choose', 'Choose date and time…', 'c'],
      ],
    );
  });

  it('numbers the chairs from 1 in the order the day book lists them', () => {
    assert.deepEqual(
      chairOptions({ op1: 'Op 1', op4: 'Op 4' }).map((option) => [option.id, option.label, option.key]),
      [
        ['op1', 'Op 1', '1'],
        ['op4', 'Op 4', '2'],
      ],
    );
  });

  it('maps find-opening keys to 30, 60 and 90 minutes', () => {
    assert.equal(openingLength('3'), 30);
    assert.equal(openingLength('6'), 60);
    assert.equal(openingLength('9'), 90);
    assert.equal(openingLength('o'), null);
  });
});

describe('booking toast', () => {
  it('names the patient and lists zone warnings with the resource name', () => {
    assert.equal(bookedMessage('Wren Ashdown', [], {}), 'Booked Wren Ashdown.');
    assert.equal(bookedMessage('   ', [], {}), 'Booked.');
    assert.equal(
      bookedMessage(
        'Wren Ashdown',
        [
          { resource_kind: 'operatory', resource_id: 'op1' },
          { resource_kind: 'provider', resource_id: 'unknown' },
        ],
        { op1: 'Op 1' },
      ),
      'Booked Wren Ashdown. Outside preference zone: operatory Op 1, provider unknown.',
    );
  });
});

describe('appointment type keys', () => {
  it('gives each type its first letter until that letter is taken', () => {
    const options = typeOptions([
      { id: 'crown', name: 'Crown / endo' },
      { id: 'emergency', name: 'Emergency' },
      { id: 'hygiene', name: 'Hygiene / recall' },
      { id: 'new', name: 'New patient / exam' },
      { id: 'restorative', name: 'Restorative' },
      { id: 'seat', name: 'Crown seat' },
    ]);
    assert.deepEqual(
      options.map((option) => option.key),
      ['c', 'e', 'h', 'n', 'r', undefined],
    );
  });
});

describe('plan items on the booking', () => {
  const retainer = { id: 'item-retainer-20', label: '#20 · DEMO-RET Bridge retainer' };
  const extraction = { id: 'item-extraction-32', label: '#32 · DEMO-EXT Extraction' };

  it('asks for plan items after the length and posts the letter that was chosen', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', retainer.id, 'slot:0'],
      planItems: [retainer, extraction],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Plan items for this visit', 'Opening'],
    );
    assert.deepEqual(harness.asks[3]?.ids, [retainer.id, extraction.id, 'all', 'none']);
    assert.deepEqual(harness.asks[3]?.labels, [retainer.label, extraction.label, 'All', 'None']);
    assert.deepEqual(harness.asks[3]?.keys, ['b', 'c', 'a', 'n']);
    assert.deepEqual(harness.bodies[0]?.plan_item_ids, [retainer.id]);
  });

  it('posts every offered plan item in offer order when all is chosen', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', 'all', 'slot:0'],
      planItems: [extraction, retainer],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(harness.bodies[0]?.plan_item_ids, [extraction.id, retainer.id]);
  });

  it('posts an empty plan item list when none is chosen', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', 'none', 'slot:0'],
      planItems: [retainer],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(harness.bodies[0]?.plan_item_ids, []);
  });

  it('skips the plan item step when nothing is open and omits the field', async () => {
    const empty = script({ picks: ['restorative', 'preferred', '60', 'slot:0'], planItems: [] });
    await runBookAppointment(empty.flow);
    assert.deepEqual(
      empty.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening'],
    );
    assert.equal(Object.hasOwn(empty.bodies[0] ?? {}, 'plan_item_ids'), false);

    const omitted = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    await runBookAppointment(omitted.flow);
    assert.equal(Object.hasOwn(omitted.bodies[0] ?? {}, 'plan_item_ids'), false);
  });

  it('books nothing when the plan item step is cancelled', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60'],
      planItems: [retainer],
      cancelOn: 'Plan items for this visit',
    });
    assert.equal(await runBookAppointment(harness.flow), null);
    assert.deepEqual(harness.bodies, []);
  });

  it('books nothing when Esc cancels the plan item read', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60'],
      planFailure: new MenuCancel(),
    });
    assert.equal(await runBookAppointment(harness.flow), null);
    assert.deepEqual(harness.bodies, []);
  });

  it('skips the plan item step when the plan read is refused and still books', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', 'slot:0'],
      planFailure: new ApiError(403, 'forbidden'),
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening'],
    );
    assert.equal(Object.hasOwn(harness.bodies[0] ?? {}, 'plan_item_ids'), false);
  });

  it('skips the plan item step when the plan read throws and still books', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', 'slot:0'],
      planFailure: new Error('network down'),
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening'],
    );
    assert.equal(Object.hasOwn(harness.bodies[0] ?? {}, 'plan_item_ids'), false);
  });

  it('letters the first twenty-four items with b through z skipping all and none', () => {
    const items = Array.from({ length: 25 }, (_, index) => ({
      id: `item-${String(index)}`,
      label: `Tooth ${String(index)} crown`,
    }));
    const options = planItemOptions(items);
    assert.deepEqual(
      options.map((option) => option.id),
      [...items.map((item) => item.id), 'all', 'none'],
    );
    assert.deepEqual(
      options.map((option) => option.label),
      [...items.map((item) => item.label), 'All', 'None'],
    );
    assert.deepEqual(
      options.map((option) => option.key ?? ''),
      [...'bcdefghijklmopqrstuvwxyz'.split(''), '', 'a', 'n'],
    );
  });

  it('labels a bookable item with #N for a numeric tooth, the stored target otherwise, and no tooth when the target is null', () => {
    const retainer = { code: 'DEMO-RET', label: 'Bridge retainer' };
    assert.equal(bookableItemLabel({ ...retainer, target: '20' }), '#20 · DEMO-RET Bridge retainer');
    assert.equal(bookableItemLabel({ ...retainer, target: 'UL' }), 'UL · DEMO-RET Bridge retainer');
    assert.equal(bookableItemLabel({ ...retainer, target: null }), 'DEMO-RET Bridge retainer');
    assert.deepEqual(
      [
        bookableItemLabel({ ...retainer, target: '20' }),
        bookableItemLabel({ ...retainer, target: '22' }),
      ],
      ['#20 · DEMO-RET Bridge retainer', '#22 · DEMO-RET Bridge retainer'],
    );
  });
});

describe('book appointment flow', () => {
  it('reads the types, the providers and each opening search through wait', async () => {
    const harness = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    await runBookAppointment(harness.flow);
    assert.deepEqual([harness.searches.length, harness.waited.length], [1, 3]);
  });

  it('asks for type, preferred provider, default length and an opening, then posts the slot once', async () => {
    const harness = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    const visit = await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening'],
    );
    assert.equal(harness.asks[1]?.ids[0], 'preferred');
    assert.equal(harness.asks[1]?.ids[1], 'first_available');
    assert.equal(harness.asks[2]?.ids[0], '60');
    assert.equal(harness.asks[3]?.labels[0], '2026-11-07 15:45 · Hannah Brooks, RDH · Op 1');
    assert.deepEqual(harness.searches[0], {
      appointmentTypeId: 'restorative',
      patientId: 'wren',
      minutes: 60,
      from: '2026-11-07',
      through: '2026-11-21',
      provider: 'preferred',
      examDentist: 'none',
    });
    assert.equal(harness.keys(), 1);
    assert.deepEqual(harness.bodies[0], {
      idempotency_key: 'key-1',
      patient_id: 'wren',
      office_id: 'office',
      appointment_type_id: 'restorative',
      starts_local: '2026-11-07T15:45:00',
      minutes: 60,
      operatory_id: 'op1',
      provider_id: hannah.id,
      exam_dentist_id: null,
    });
    assert.deepEqual(visit, {
      appointmentId: 'appt-1',
      eventId: '01ARZ3NDEKTSV4RRFFQ69G5FA1',
      date: '2026-11-07',
      message: 'Booked Wren Ashdown.',
    });
  });

  it('books at the typed date, time and chair with the chosen provider and no opening picked', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4'],
      dates: ['2026-11-12'],
      times: ['14:30'],
    });
    const visit = await runBookAppointment(harness.flow);
    assert.deepEqual(harness.stepPrompts, ['Date', 'Time']);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening', 'Chair'],
    );
    assert.deepEqual(harness.asks[4]?.ids, ['op1', 'op4']);
    assert.deepEqual(harness.bodies, [
      {
        idempotency_key: 'key-1',
        patient_id: 'wren',
        office_id: 'office',
        appointment_type_id: 'restorative',
        starts_local: '2026-11-12T14:30:00',
        minutes: 60,
        operatory_id: 'op4',
        provider_id: hannah.id,
        exam_dentist_id: null,
      },
    ]);
    assert.equal(visit?.date, '2026-11-12');
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
  });

  it('resolves Preferred to the default provider and the default dentist when booking at a typed time', async () => {
    const harness = script({
      types: [appointmentType({ exam_minutes: 20 })],
      providers: listed({ dentists: [naomi, mei], default_dentist_id: naomi.id }),
      picks: ['restorative', 'preferred', 'exam', 'preferred', '60', 'choose', 'op1'],
      dates: ['2026-11-12'],
      times: ['09:00'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.bodies[0]?.provider_id, hannah.id);
    assert.equal(harness.bodies[0]?.exam_dentist_id, naomi.id);
  });

  it('asks which dentist does the exam when the exam dentist is First available and a time is typed', async () => {
    const harness = script({
      types: [appointmentType({ exam_minutes: 20 })],
      providers: listed({ dentists: [naomi, mei], default_dentist_id: naomi.id }),
      picks: ['restorative', 'preferred', 'exam', 'first_available', '60', 'choose', 'mei', 'op1'],
      dates: ['2026-11-12'],
      times: ['09:00'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Dentist exam', 'Exam dentist', 'Length', 'Opening', 'Exam dentist', 'Chair'],
    );
    assert.deepEqual(harness.asks[6]?.ids, ['naomi', 'mei']);
    assert.equal(harness.bodies[0]?.exam_dentist_id, mei.id);
  });

  it('refuses a typed time before asking for it when the exam has no dentist to do it', async () => {
    const harness = script({
      types: [appointmentType({ exam_minutes: 20 })],
      providers: listed({ dentists: [], default_dentist_id: null }),
      picks: ['restorative', 'preferred', 'exam', '60', 'choose'],
    });
    await assert.rejects(runBookAppointment(harness.flow), (error: unknown) => {
      assert.ok(error instanceof BookingRefused);
      assert.equal(error.message, 'No dentist is available for the exam. Book without the exam or pick another type.');
      return true;
    });
    assert.deepEqual(harness.stepPrompts, []);
    assert.deepEqual(harness.bodies, []);
  });

  it('asks for a concrete provider when First available is the search and a time is typed', async () => {
    const harness = script({
      picks: ['restorative', 'first_available', '60', 'choose', luis.id, 'op1'],
      dates: ['2026-11-12'],
      times: ['09:00'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening', 'Provider', 'Chair'],
    );
    assert.deepEqual(harness.asks[4]?.ids, ['naomi', 'hannah', 'luis', 'mei']);
    assert.equal(harness.bodies[0]?.provider_id, luis.id);
  });

  it('keeps no booking when the typed date step is cancelled', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose'],
    });
    harness.flow.askDate = async () => {
      throw new MenuCancel();
    };
    assert.equal(await runBookAppointment(harness.flow), null);
    assert.deepEqual(harness.bodies, []);
  });

  it('skips the provider step when one provider qualifies and still uses that provider id', async () => {
    const harness = script({
      types: [appointmentType({ id: 'crown', name: 'Crown / endo', default_minutes: 75 })],
      providers: listed({ providers: [naomi], default_provider_id: null }),
      picks: ['crown', '75', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Length', 'Opening'],
    );
    assert.equal(harness.searches[0]?.provider, naomi.id);
    assert.equal(harness.bodies[0]?.minutes, 75);
  });

  it('does not offer Preferred when the patient has no history', async () => {
    const harness = script({
      providers: listed({ default_provider_id: null }),
      picks: ['restorative', 'first_available', '60', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks[1]?.prompt, 'Provider');
    assert.equal(harness.asks[1]?.ids.includes('preferred'), false);
    assert.equal(harness.asks[1]?.ids[0], 'first_available');
  });

  it('passes First available through and does not offer that row again on the opening list', async () => {
    const harness = script({ picks: ['restorative', 'first_available', '60', 'slot:0'] });
    await runBookAppointment(harness.flow);
    assert.equal(harness.searches[0]?.provider, 'first_available');
    assert.equal(harness.asks[3]?.ids.includes('first_available'), false);
    assert.equal(harness.asks[3]?.ids.includes('later'), true);
  });

  it('asks whether to add a dentist exam before length and skips the dentist list when one dentist qualifies', async () => {
    const harness = script({
      types: [
        appointmentType({
          id: 'hygiene',
          name: 'Hygiene / recall',
          provider_role: 'hygienist',
          exam_minutes: 15,
        }),
      ],
      providers: listed({
        providers: [hannah, luis, mei],
        dentists: [naomi],
        default_dentist_id: naomi.id,
      }),
      openings: {
        slots: [{ ...slot, exam_dentist_id: naomi.id }],
        truncated: false,
      },
      picks: ['hygiene', 'preferred', 'exam', '60', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Dentist exam', 'Length', 'Opening'],
    );
    assert.equal(harness.asks[2]?.ids[0], 'exam');
    assert.equal(harness.searches[0]?.examDentist, naomi.id);
    assert.equal(harness.bodies[0]?.exam_dentist_id, naomi.id);
  });

  it('sends no exam when the type has none and when the exam row is declined', async () => {
    const plain = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    await runBookAppointment(plain.flow);
    assert.equal(plain.asks.some((ask) => ask.prompt === 'Dentist exam'), false);
    assert.equal(plain.searches[0]?.examDentist, 'none');

    const declined = script({
      types: [appointmentType({ exam_minutes: 15 })],
      providers: listed({ dentists: [naomi] }),
      picks: ['restorative', 'preferred', 'no-exam', '60', 'slot:0'],
    });
    await runBookAppointment(declined.flow);
    assert.equal(declined.asks[2]?.prompt, 'Dentist exam');
    assert.equal(declined.searches[0]?.examDentist, 'none');
  });

  it('asks which dentist when several qualify', async () => {
    const harness = script({
      types: [appointmentType({ exam_minutes: 15 })],
      providers: listed({
        dentists: [naomi, { id: 'other', name: 'Dr. Other' }],
        default_dentist_id: naomi.id,
      }),
      picks: ['restorative', 'preferred', 'exam', 'first_available', '60', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks[3]?.prompt, 'Exam dentist');
    assert.equal(harness.asks[3]?.ids[0], 'preferred');
    assert.equal(harness.searches[0]?.examDentist, 'first_available');
  });

  it('keeps the exam request when no dentist qualifies instead of dropping it', async () => {
    const harness = script({
      types: [appointmentType({ exam_minutes: 15 })],
      providers: listed({ dentists: [] }),
      picks: ['restorative', 'preferred', 'exam', '60', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks.some((ask) => ask.prompt === 'Exam dentist'), false);
    assert.equal(harness.searches[0]?.examDentist, 'preferred');
  });

  it('reads another length until it is a positive multiple of five', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', 'other', 'slot:0'],
      texts: ['7', '0', '60'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(harness.texts, ['Length', 'Length', 'Length']);
    assert.equal(harness.bodies[0]?.minutes, 60);
  });

  it('goes straight to the length input when the type has no default', async () => {
    const harness = script({
      types: [appointmentType({ default_minutes: null })],
      picks: ['restorative', 'preferred', 'slot:0'],
      texts: ['45'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks.some((ask) => ask.prompt === 'Length'), false);
    assert.deepEqual(harness.texts, ['Length']);
    assert.equal(harness.bodies[0]?.minutes, 45);
  });

  it('leaves a length shorter than the dentist exam for the server to judge', async () => {
    const harness = script({
      types: [appointmentType({ default_minutes: 60, exam_minutes: 90 })],
      providers: listed({ dentists: [naomi] }),
      picks: ['restorative', 'preferred', 'exam', '60', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.deepEqual(harness.texts, []);
    assert.equal(harness.searches[0]?.minutes, 60);
  });

  it('searches the next 14 days from Later without asking for the type again', async () => {
    const harness = script({ picks: ['restorative', 'preferred', '60', 'later', 'slot:0'] });
    await runBookAppointment(harness.flow);
    assert.deepEqual(
      harness.asks.map((ask) => ask.prompt),
      ['Appointment type', 'Provider', 'Length', 'Opening', 'Opening'],
    );
    assert.equal(harness.searches[0]?.from, '2026-11-07');
    assert.equal(harness.searches[0]?.through, '2026-11-21');
    assert.equal(harness.searches[1]?.from, '2026-11-22');
    assert.equal(harness.searches[1]?.through, '2026-12-06');
    assert.equal(harness.searches[1]?.provider, 'preferred');
    assert.equal(harness.bodies.length, 1);
  });

  it('switches the opening search to First available without restarting the window', async () => {
    const harness = script({
      picks: ['restorative', 'preferred', '60', 'first_available', 'slot:0'],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.searches[0]?.provider, 'preferred');
    assert.equal(harness.searches[1]?.provider, 'first_available');
    assert.equal(harness.searches[1]?.from, harness.searches[0]?.from);
    assert.equal(harness.searches[1]?.through, harness.searches[0]?.through);
    assert.equal(harness.asks[4]?.ids.includes('first_available'), false);
  });

  it('puts zone warnings on the booked visit message', async () => {
    const harness = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    harness.flow.book = async (body) => {
      harness.bodies.push(body);
      return {
        appointment_id: 'appt-1',
        event_id: '01ARZ3NDEKTSV4RRFFQ69G5FA2',
        warnings: [{ resource_kind: 'operatory', resource_id: 'op1' }],
      };
    };
    const visit = await runBookAppointment(harness.flow);
    assert.equal(visit?.message, 'Booked Wren Ashdown. Outside preference zone: operatory Op 1.');
    assert.equal(visit?.eventId, '01ARZ3NDEKTSV4RRFFQ69G5FA2');
  });

  it('returns null when the menu is cancelled and still throws other failures', async () => {
    const cancelled = script({ picks: [] });
    cancelled.flow.ask = async () => {
      throw new MenuCancel();
    };
    assert.equal(await runBookAppointment(cancelled.flow), null);

    const failed = script({ picks: ['restorative', 'preferred', '60', 'slot:0'] });
    failed.flow.book = async () => {
      throw new Error('overlap');
    };
    await assert.rejects(runBookAppointment(failed.flow), /overlap/);
  });
});

const OFFICE_ZONE = 'America/Chicago';

function visitSource(over: Partial<VisitSource> = {}): VisitSource {
  return {
    appointmentId: 'visit-1',
    patientId: 'amara',
    patientName: 'Amara Castellanos',
    appointmentTypeId: 'emergency',
    startsLocal: '2026-11-07T11:20:00',
    endsLocal: '2026-11-07T12:00:00',
    segments: [{ role: 'dentist', providerId: naomi.id }],
    ...over,
  };
}

function moveScript(input: {
  picks: string[];
  providers?: BookingProvidersPayload;
  openings?: BookingOpeningsPayload | ((search: OpeningSearch) => BookingOpeningsPayload);
  warnings?: { resource_kind: string; resource_id: string }[];
  visit?: VisitPlacementInput;
  labDueOn?: string | null;
  cancelOn?: string;
  dates?: string[];
  times?: string[];
  texts?: string[];
  refusals?: ApiError[];
}) {
  const asks: Asked[] = [];
  const stepPrompts: string[] = [];
  const texts = [...(input.texts ?? [])];
  const refusals = [...(input.refusals ?? [])];
  let keys = 0;
  const dates = [...(input.dates ?? [])];
  const times = [...(input.times ?? [])];
  const searches: OpeningSearch[] = [];
  const bodies: {
    idempotency_key: string;
    starts_local: string;
    minutes: number;
    operatory_id: string;
    provider_id: string;
    exam_dentist_id: string | null;
    double_booking_override?: string | null;
  }[] = [];
  const waited: unknown[] = [];
  const picks = [...input.picks];
  const flow: RescheduleFlow = {
    officeId: 'office',
    date: '2026-11-07',
    visit: {
      appointmentId: 'visit-1',
      patientId: 'amara',
      patientName: 'Amara Castellanos',
      appointmentTypeId: 'emergency',
      minutes: 40,
      providerId: naomi.id,
      examDentist: 'none',
      ...input.visit,
    },
    ...(input.labDueOn === undefined ? {} : { labDueOn: input.labDueOn }),
    chairs: { op1: 'Op 1', op2: 'Op 2' },
    wait: <T>(read: Promise<T>): Promise<T> => {
      waited.push(read);
      return read;
    },
    ask: async (options, prompt, confirms) => {
      asks.push({
        prompt,
        ids: options.map((option) => option.id),
        labels: options.map((option) => option.label),
        keys: options.map((option) => option.key),
        confirms,
      });
      if (input.cancelOn === prompt) throw new MenuCancel();
      const pick = picks.shift();
      if (pick === undefined) throw new Error('no pick for ' + prompt);
      return pick;
    },
    askText: async (prompt) => {
      const text = texts.shift();
      if (text === undefined) throw new Error('no text for ' + prompt);
      return text;
    },
    askDate: async (prompt) => {
      stepPrompts.push(prompt);
      const date = dates.shift();
      if (date === undefined) throw new Error('no date for ' + prompt);
      return date;
    },
    askTime: async (prompt) => {
      stepPrompts.push(prompt);
      const time = times.shift();
      if (time === undefined) throw new Error('no time for ' + prompt);
      return time;
    },
    loadProviders: async () => input.providers ?? listed({ default_provider_id: hannah.id }),
    loadOpenings: async (search) => {
      searches.push(search);
      const openings = input.openings ?? { slots: [slot], truncated: false };
      return typeof openings === 'function' ? openings(search) : openings;
    },
    reschedule: async (body) => {
      bodies.push(body);
      const refusal = refusals.shift();
      if (refusal !== undefined) throw refusal;
      return { appointment_id: 'visit-1', event_id: '01ARZ3NDEKTSV4RRFFQ69G5FA3', warnings: input.warnings ?? [] };
    },
    newKey: () => {
      keys += 1;
      return 'move-' + String(keys);
    },
  };
  return { flow, asks, stepPrompts, searches, bodies, waited };
}

type VisitPlacementInput = Partial<RescheduleFlow['visit']>;

describe('visit placement', () => {
  it('uses the hygienist as the provider and keeps a different exam dentist', () => {
    assert.deepEqual(
      visitPlacement(
        visitSource({
          appointmentTypeId: 'hygiene',
          startsLocal: '2026-11-07T09:00:00',
          endsLocal: '2026-11-07T10:00:00',
          segments: [
            { role: 'hygienist', providerId: hannah.id },
            { role: 'dentist', providerId: naomi.id },
          ],
        }),
        OFFICE_ZONE,
      ),
      {
        appointmentId: 'visit-1',
        patientId: 'amara',
        patientName: 'Amara Castellanos',
        appointmentTypeId: 'hygiene',
        minutes: 60,
        providerId: hannah.id,
        examDentist: naomi.id,
      },
    );
  });

  it('uses the dentist for the whole visit when there is no hygienist', () => {
    const placed = visitPlacement(visitSource(), OFFICE_ZONE);
    assert.equal(placed?.providerId, naomi.id);
    assert.equal(placed?.examDentist, 'none');
    assert.equal(placed?.minutes, 40);
  });

  it('returns null when the visit has no type or no provider', () => {
    assert.equal(visitPlacement(visitSource({ appointmentTypeId: null }), OFFICE_ZONE), null);
    assert.equal(visitPlacement(visitSource({ segments: [] }), OFFICE_ZONE), null);
  });

  it('returns null for a visit with no length', () => {
    assert.equal(visitPlacement(visitSource({ endsLocal: '2026-11-07T11:20:00' }), OFFICE_ZONE), null);
  });

  it('counts the real minutes of a visit that crosses midnight', () => {
    assert.equal(
      visitPlacement(visitSource({ startsLocal: '2026-11-07T23:30:00', endsLocal: '2026-11-08T00:10:00' }), OFFICE_ZONE)?.minutes,
      40,
    );
    assert.equal(
      visitPlacement(visitSource({ startsLocal: '2026-11-07T23:55:00', endsLocal: '2026-11-08T00:00:00' }), OFFICE_ZONE)?.minutes,
      5,
    );
  });

  it('counts the real minutes of a visit that crosses midnight on the night the clocks go forward or back', () => {
    assert.equal(
      visitPlacement(visitSource({ startsLocal: '2026-03-07T23:30:00', endsLocal: '2026-03-08T03:30:00' }), OFFICE_ZONE)?.minutes,
      180,
    );
    assert.equal(
      visitPlacement(visitSource({ startsLocal: '2026-10-31T23:30:00', endsLocal: '2026-11-01T02:30:00' }), OFFICE_ZONE)?.minutes,
      240,
    );
  });
});

describe('reschedule flow', () => {
  it('reads the providers and each opening search through wait', async () => {
    const harness = moveScript({ picks: ['slot:0'] });
    await runReschedule(harness.flow);
    assert.deepEqual([harness.searches.length, harness.waited.length], [1, 2]);
  });

  it('moves to the typed date, time and chair keeping the visit provider and length', async () => {
    const harness = moveScript({
      picks: ['choose', 'op2'],
      dates: ['2026-11-09'],
      times: ['13:10'],
      visit: { providerId: naomi.id, examDentist: 'mei' },
    });
    const moved = await runReschedule(harness.flow);
    assert.deepEqual(harness.stepPrompts, ['Date', 'Time']);
    assert.equal(harness.asks.at(-1)?.prompt, 'Chair');
    assert.deepEqual(harness.bodies, [
      {
        idempotency_key: 'move-1',
        starts_local: '2026-11-09T13:10:00',
        minutes: 40,
        operatory_id: 'op2',
        provider_id: naomi.id,
        exam_dentist_id: 'mei',
      },
    ]);
    assert.equal(moved?.date, '2026-11-09');
    assert.equal(moved?.providerId, naomi.id);
  });

  it('searches the current provider for the visit length and posts the chosen opening once', async () => {
    const harness = moveScript({ picks: ['slot:0'] });
    const moved = await runReschedule(harness.flow);
    assert.equal(harness.asks[0]?.prompt, 'Opening');
    assert.equal(harness.asks[0]?.ids.includes('preferred'), true);
    assert.equal(harness.asks[0]?.labels.includes('Preferred: Hannah Brooks, RDH'), true);
    assert.deepEqual(harness.searches[0], {
      appointmentTypeId: 'emergency',
      patientId: 'amara',
      minutes: 40,
      from: '2026-11-07',
      through: '2026-11-21',
      provider: naomi.id,
      examDentist: 'none',
      appointmentId: 'visit-1',
    });
    assert.deepEqual(harness.bodies[0], {
      idempotency_key: 'move-1',
      starts_local: slot.starts_local,
      minutes: 40,
      operatory_id: 'op1',
      provider_id: hannah.id,
      exam_dentist_id: null,
    });
    assert.equal(moved?.eventId, '01ARZ3NDEKTSV4RRFFQ69G5FA3');
    assert.equal(moved?.appointmentId, 'visit-1');
    assert.equal(moved?.providerId, hannah.id);
    assert.equal(moved?.message, 'Rescheduled Amara Castellanos.');
  });

  it('offers Preferred only when last seen differs from the provider being searched', async () => {
    const same = moveScript({
      picks: ['slot:0'],
      providers: listed({ default_provider_id: naomi.id }),
    });
    await runReschedule(same.flow);
    assert.equal(same.asks[0]?.ids.includes('preferred'), false);

    const switched = moveScript({
      picks: ['preferred', 'slot:0'],
      providers: listed({ default_provider_id: hannah.id }),
    });
    await runReschedule(switched.flow);
    assert.equal(switched.searches[0]?.provider, naomi.id);
    assert.equal(switched.searches[1]?.provider, 'preferred');
    assert.equal(switched.searches[1]?.from, switched.searches[0]?.from);
    assert.equal(switched.asks[1]?.ids.includes('preferred'), false);
  });

  it('lists another provider from First available and moves the visit to that provider', async () => {
    const harness = moveScript({
      picks: ['first_available', 'slot:0'],
      openings: (search) => ({
        slots: [
          {
            ...slot,
            provider_id: search.provider === 'first_available' ? luis.id : naomi.id,
          },
        ],
        truncated: false,
      }),
    });
    const moved = await runReschedule(harness.flow);
    assert.equal(harness.searches[1]?.provider, 'first_available');
    assert.equal(harness.searches[1]?.from, harness.searches[0]?.from);
    assert.equal(harness.searches[1]?.through, harness.searches[0]?.through);
    assert.equal(harness.asks[1]?.ids.includes('first_available'), false);
    assert.equal(moved?.providerId, luis.id);
    assert.equal(harness.bodies[0]?.provider_id, luis.id);
  });

  it('sends the moved visit id with every openings search so its own time stays offered', async () => {
    const harness = moveScript({ picks: ['later', 'first_available', 'slot:0'], visit: { appointmentId: 'visit-7' } });
    await runReschedule(harness.flow);
    assert.equal(harness.searches.length, 3);
    assert.deepEqual(
      harness.searches.map((search) => search.appointmentId),
      ['visit-7', 'visit-7', 'visit-7'],
    );
  });

  it('advances Later by 14 days and keeps the visit type and length', async () => {
    const harness = moveScript({ picks: ['later', 'slot:0'] });
    await runReschedule(harness.flow);
    assert.equal(harness.searches[1]?.from, '2026-11-22');
    assert.equal(harness.searches[1]?.through, '2026-12-06');
    assert.equal(harness.searches[1]?.minutes, 40);
    assert.equal(harness.searches[1]?.appointmentTypeId, 'emergency');
    assert.equal(harness.searches[1]?.provider, naomi.id);
    assert.equal(harness.bodies.length, 1);
  });

  it('puts the zone warning and the reschedule event id on the result', async () => {
    const harness = moveScript({
      picks: ['slot:0'],
      warnings: [{ resource_kind: 'operatory', resource_id: 'op1' }],
    });
    const moved = await runReschedule(harness.flow);
    assert.equal(moved?.eventId, '01ARZ3NDEKTSV4RRFFQ69G5FA3');
    assert.equal(
      moved?.message,
      'Rescheduled Amara Castellanos. Outside preference zone: operatory Op 1.',
    );
  });

  it('returns null when reschedule is cancelled and still throws other failures', async () => {
    const cancelled = moveScript({ picks: [] });
    cancelled.flow.ask = async () => {
      throw new MenuCancel();
    };
    assert.equal(await runReschedule(cancelled.flow), null);

    const failed = moveScript({ picks: ['slot:0'] });
    failed.flow.reschedule = async () => {
      throw new Error('overlap');
    };
    await assert.rejects(runReschedule(failed.flow), /overlap/);
  });
});

function reservedRefusal(role: 'dentist' | 'operatory', overrideAllowed: boolean, message: string): ApiError {
  return new ApiError(409, 'resource_already_reserved', {
    error: 'resource_already_reserved',
    message,
    role,
    override_allowed: overrideAllowed,
    conflicts: [],
  });
}

const providerRefusalMessage = 'Hannah Brooks, RDH is already committed.';
const providerRefusal = reservedRefusal('dentist', true, providerRefusalMessage);
const chairRefusal = reservedRefusal('operatory', false, 'Op 4 is already booked.');

function cancelOn<A extends (options: readonly SelectOption[], prompt: string) => Promise<string>>(
  ask: A,
  title: string,
): A {
  return (async (options: readonly SelectOption[], prompt: string) => {
    if (prompt === title) throw new MenuCancel();
    return ask(options, prompt);
  }) as A;
}

describe('double booking override step', () => {
  it('offers pick another time and override with the refusal message as the title', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4', 'pick-another', 'op4'],
      dates: ['2026-11-12'],
      times: ['14:30', '16:00'],
      refusals: [providerRefusal],
    });
    await runBookAppointment(harness.flow);
    const step = harness.asks[5];
    assert.equal(step?.prompt, providerRefusalMessage);
    assert.deepEqual(step?.ids, ['pick-another', 'override']);
    assert.deepEqual(step?.labels, ['Pick another time', 'Override with a reason']);
  });

  it('returns to the time step with the date kept when another time is picked', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4', 'pick-another', 'op1'],
      dates: ['2026-11-12'],
      times: ['14:30', '16:00'],
      refusals: [providerRefusal],
    });
    const visit = await runBookAppointment(harness.flow);
    assert.deepEqual(harness.stepPrompts, ['Date', 'Time', 'Time']);
    assert.deepEqual(
      harness.bodies.map((body) => [body.starts_local, body.operatory_id, body.double_booking_override]),
      [
        ['2026-11-12T14:30:00', 'op4', undefined],
        ['2026-11-12T16:00:00', 'op1', undefined],
      ],
    );
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
  });

  it('retries with the reason and a fresh idempotency key when the override is chosen', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4', 'override'],
      dates: ['2026-11-12'],
      times: ['14:30'],
      texts: ['  Patient insisted  '],
      refusals: [providerRefusal],
    });
    const visit = await runBookAppointment(harness.flow);
    assert.deepEqual(harness.texts, ['Reason for double booking']);
    assert.equal(harness.bodies.length, 2);
    assert.equal(harness.bodies[0]?.idempotency_key, 'key-1');
    assert.equal(harness.bodies[0]?.double_booking_override, undefined);
    assert.equal(harness.bodies[1]?.idempotency_key, 'key-2');
    assert.equal(harness.bodies[1]?.double_booking_override, 'Patient insisted');
    assert.equal(harness.bodies[1]?.starts_local, '2026-11-12T14:30:00');
    assert.equal(harness.bodies[1]?.operatory_id, 'op4');
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
  });

  it('keeps the step open with a reason required when the reason is blank', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4', 'override', 'override'],
      dates: ['2026-11-12'],
      times: ['14:30'],
      texts: ['   ', 'Emergency'],
      refusals: [providerRefusal],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks[6]?.prompt, 'A reason is required');
    assert.deepEqual(harness.asks[6]?.ids, ['pick-another', 'override']);
    assert.equal(harness.bodies.length, 2);
    assert.equal(harness.bodies[1]?.double_booking_override, 'Emergency');
  });

  it('offers only pick another time when the override is not allowed', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4', 'pick-another', 'op1'],
      dates: ['2026-11-12'],
      times: ['14:30', '16:00'],
      refusals: [chairRefusal],
    });
    await runBookAppointment(harness.flow);
    assert.equal(harness.asks[5]?.prompt, 'Op 4 is already booked.');
    assert.deepEqual(harness.asks[5]?.ids, ['pick-another']);
  });

  it('books nothing and ends the flow when the step is cancelled', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4'],
      dates: ['2026-11-12'],
      times: ['14:30'],
      refusals: [providerRefusal],
    });
    harness.flow.ask = cancelOn(harness.flow.ask, providerRefusalMessage);
    assert.equal(await runBookAppointment(harness.flow), null);
    assert.equal(harness.bodies.length, 1);
  });

  it('does not offer the override for other failures', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'choose', 'op4'],
      dates: ['2026-11-12'],
      times: ['14:30'],
      refusals: [new ApiError(409, 'slot_conflict')],
    });
    await assert.rejects(runBookAppointment(harness.flow), /slot_conflict/);
    assert.equal(harness.asks.length, 5);
  });

  it('offers the step again after an opening pick is refused and books on the next pick', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'slot:0', 'pick-another', 'slot:0'],
      refusals: [providerRefusal],
    });
    const visit = await runBookAppointment(harness.flow);
    assert.equal(harness.bodies.length, 2);
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
  });

  it('overrides a refused reschedule with the reason and a fresh key', async () => {
    const harness = moveScript({
      picks: ['choose', 'op2', 'override'],
      dates: ['2026-11-09'],
      times: ['13:10'],
      texts: ['Front desk call'],
      refusals: [providerRefusal],
    });
    const moved = await runReschedule(harness.flow);
    assert.deepEqual(
      harness.bodies.map((body) => [body.idempotency_key, body.double_booking_override]),
      [
        ['move-1', undefined],
        ['move-2', 'Front desk call'],
      ],
    );
    assert.equal(moved?.message, 'Rescheduled Amara Castellanos.');
  });

  it('returns a refused reschedule to the time step and offers only pick another time for a chair', async () => {
    const harness = moveScript({
      picks: ['choose', 'op2', 'pick-another', 'op1'],
      dates: ['2026-11-09'],
      times: ['13:10', '15:00'],
      refusals: [chairRefusal],
    });
    await runReschedule(harness.flow);
    assert.deepEqual(harness.asks[2]?.ids, ['pick-another']);
    assert.deepEqual(harness.stepPrompts, ['Date', 'Time', 'Time']);
    assert.equal(harness.bodies[1]?.starts_local, '2026-11-09T15:00:00');
  });

  it('ends a refused reschedule with nothing moved when the step is cancelled', async () => {
    const harness = moveScript({
      picks: ['choose', 'op2'],
      dates: ['2026-11-09'],
      times: ['13:10'],
      refusals: [providerRefusal],
    });
    harness.flow.ask = cancelOn(harness.flow.ask, providerRefusalMessage);
    assert.equal(await runReschedule(harness.flow), null);
    assert.equal(harness.bodies.length, 1);
  });
});

describe('held keys stop before a write', () => {
  it('book appointment stops at the opening step with nothing posted', async () => {
    const { flow, bodies } = script({ picks: [] });
    const guard = guardedMenu();
    Object.assign(flow, { ask: guard.ask, askText: guard.askText, askDate: guard.askDate, askTime: guard.askTime });
    await assertStopsBeforeWrites(guard, () => runBookAppointment(flow), () => bodies, 'Opening');
  });

  it('reschedule stops at the opening step with nothing posted', async () => {
    const { flow, bodies } = moveScript({ picks: [] });
    const guard = guardedMenu();
    Object.assign(flow, { ask: guard.ask, askText: guard.askText, askDate: guard.askDate, askTime: guard.askTime });
    await assertStopsBeforeWrites(guard, () => runReschedule(flow), () => bodies, 'Opening');
  });
});

describe('booking history note', () => {
  it('formats all three facts, each missing fact, and all missing facts', () => {
    assert.equal(
      historyNote({
        last_visit_on: '2024-09-14',
        last_hygienist: 'Kim Alvarez',
        last_radiograph_on: '2023-03-02',
      }),
      'Last visit Sep 14, 2024 · Hygienist Kim Alvarez · Radiographs Mar 2, 2023',
    );
    assert.equal(
      historyNote({
        last_visit_on: null,
        last_hygienist: 'Kim Alvarez',
        last_radiograph_on: '2023-03-02',
      }),
      'No completed visit · Hygienist Kim Alvarez · Radiographs Mar 2, 2023',
    );
    assert.equal(
      historyNote({
        last_visit_on: '2024-09-14',
        last_hygienist: null,
        last_radiograph_on: '2023-03-02',
      }),
      'Last visit Sep 14, 2024 · No hygienist on record · Radiographs Mar 2, 2023',
    );
    assert.equal(
      historyNote({
        last_visit_on: '2024-09-14',
        last_hygienist: 'Kim Alvarez',
        last_radiograph_on: null,
      }),
      'Last visit Sep 14, 2024 · Hygienist Kim Alvarez · No radiographs',
    );
    assert.equal(
      historyNote({
        last_visit_on: null,
        last_hygienist: null,
        last_radiograph_on: null,
      }),
      'No completed visit · No hygienist on record · No radiographs',
    );
  });

  it('reads history once with appointment types and shows the note on the type and plan item steps only', async () => {
    const harness = script({
      picks: ['restorative', hannah.id, '60', 'item-1', 'slot:0'],
      planItems: [{ id: 'item-1', label: '#4 · DEMO-BLD Core buildup' }],
      history: {
        last_visit_on: '2024-09-14',
        last_hygienist: 'Kim Alvarez',
        last_radiograph_on: '2023-03-02',
      },
    });
    const visit = await runBookAppointment(harness.flow);
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
    assert.equal(harness.historyCalls(), 1);
    const expected = 'Last visit Sep 14, 2024 · Hygienist Kim Alvarez · Radiographs Mar 2, 2023';
    assert.deepEqual(
      harness.asks.map((step) => [step.prompt, step.note]),
      [
        ['Appointment type', expected],
        ['Provider', undefined],
        ['Length', undefined],
        ['Plan items for this visit', expected],
        ['Opening', undefined],
      ],
    );
  });

  it('books with no note when loadHistory rejects or returns null', async () => {
    const forbidden = script({
      picks: ['restorative', hannah.id, '60', 'item-1', 'slot:0'],
      planItems: [{ id: 'item-1', label: '#4 · DEMO-BLD Core buildup' }],
      historyFailure: new ApiError(403, 'forbidden', 'Permission denied'),
    });
    const booked = await runBookAppointment(forbidden.flow);
    assert.equal(booked?.message, 'Booked Wren Ashdown.');
    assert.deepEqual(
      forbidden.asks.map((step) => step.note),
      [undefined, undefined, undefined, undefined, undefined],
    );

    const absent = script({
      picks: ['restorative', hannah.id, '60', 'slot:0'],
      history: null,
    });
    const bookedAbsent = await runBookAppointment(absent.flow);
    assert.equal(bookedAbsent?.message, 'Booked Wren Ashdown.');
    assert.deepEqual(
      absent.asks.map((step) => step.note),
      [undefined, undefined, undefined, undefined],
    );
  });
});

function planScript(input: {
  items: readonly PlanBookItem[];
  types?: BookingAppointmentTypePayload[];
  providers?: BookingProvidersPayload;
  openings?: BookingOpeningsPayload;
  picks: string[];
  history?: BookingHistoryPayload | null;
  cancelOn?: string;
  onResubmitPredetermination?: () => void;
}) {
  const base = script({
    types: input.types,
    providers: input.providers,
    openings: input.openings,
    picks: input.picks,
    history: input.history,
    cancelOn: input.cancelOn,
    onResubmitPredetermination: input.onResubmitPredetermination,
  });
  const flow: PlanBookFlow = {
    ...base.flow,
    loadPlanItems: async () => input.items,
  };
  return { ...base, flow };
}

describe('book from plan', () => {
  const crownType = appointmentType({
    id: 'crown',
    name: 'Crown / endo',
    provider_role: 'dentist',
    default_minutes: 75,
    exam_minutes: null,
  });
  const examType = appointmentType({
    id: 'exam',
    name: 'New patient / exam',
    provider_role: 'dentist',
    default_minutes: 60,
    exam_minutes: null,
  });
  const singleDentist = listed({ providers: [naomi], default_provider_id: naomi.id });
  const dentistSlot: BookingSlotPayload = {
    starts_local: '2026-11-09T09:00:00',
    provider_id: naomi.id,
    operatory_id: 'op1',
    exam_dentist_id: null,
    in_matching_zone: false,
  };
  const crownOne: PlanBookItem = {
    plan_item_id: 'p1-a',
    code: 'DEMO-CRN',
    label: 'Crown',
    phase: 1,
    target: '14',
    appointment_type_id: 'crown',
  };
  const crownTwo: PlanBookItem = {
    plan_item_id: 'p1-b',
    code: 'DEMO-CRN',
    label: 'Crown',
    phase: 1,
    target: '19',
    appointment_type_id: 'crown',
  };
  const examTwo: PlanBookItem = {
    plan_item_id: 'p2-a',
    code: 'D0150',
    label: 'Comprehensive exam',
    phase: 2,
    target: null,
    appointment_type_id: 'exam',
  };

  it('refuses with a clear notice when no accepted plan items exist', async () => {
    const harness = planScript({ items: [], types: [crownType], picks: [] });
    await assert.rejects(
      runBookFromPlan(harness.flow),
      (error: unknown) =>
        error instanceof BookingRefused && error.message === NO_ACCEPTED_PLAN_ITEMS,
    );
    assert.deepEqual(harness.asks, []);
    assert.deepEqual(harness.bodies, []);
  });

  it('books an accepted phase by auto-selecting the matching appointment type and default duration and attaching every phase item', async () => {
    const harness = planScript({
      items: [examTwo, crownOne, crownTwo],
      types: [crownType, examType],
      providers: singleDentist,
      openings: { slots: [dentistSlot], truncated: false },
      picks: ['phase:1', '75', 'slot:0'],
      history: {
        last_visit_on: '2024-09-14',
        last_hygienist: 'Kim Alvarez',
        last_radiograph_on: '2023-03-02',
      },
    });
    const visit = await runBookFromPlan(harness.flow);
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
    assert.equal(harness.historyCalls(), 1);
    const expectedNote = 'Last visit Sep 14, 2024 · Hygienist Kim Alvarez · Radiographs Mar 2, 2023';
    assert.deepEqual(
      harness.asks.map((step) => [step.prompt, step.note]),
      [
        ['Phase or item to book', expectedNote],
        ['Length', undefined],
        ['Opening', undefined],
      ],
    );
    assert.deepEqual(harness.asks[0]?.ids, ['phase:1', 'phase:2', 'p2-a', 'p1-a', 'p1-b']);
    assert.deepEqual(harness.asks[0]?.labels, [
      'Phase 1 · 2 items',
      'Phase 2 · 1 item',
      'D0150 Comprehensive exam',
      '#14 · DEMO-CRN Crown',
      '#19 · DEMO-CRN Crown',
    ]);
    assert.deepEqual(harness.asks[0]?.keys, [undefined, undefined, '1', '2', '3']);
    assert.deepEqual(harness.asks[1]?.labels, ['75 minutes', 'Other length…']);
    assert.equal(harness.searches[0]?.appointmentTypeId, 'crown');
    assert.equal(harness.searches[0]?.minutes, 75);
    assert.deepEqual(harness.bodies, [
      {
        idempotency_key: 'key-1',
        patient_id: 'wren',
        office_id: 'office',
        appointment_type_id: 'crown',
        starts_local: dentistSlot.starts_local,
        minutes: 75,
        operatory_id: 'op1',
        provider_id: naomi.id,
        exam_dentist_id: null,
        plan_item_ids: ['p1-a', 'p1-b'],
      },
    ]);
  });

  it('books a single accepted item with its matched appointment type and default duration', async () => {
    const harness = planScript({
      items: [crownOne, examTwo],
      types: [crownType, examType],
      providers: singleDentist,
      openings: { slots: [dentistSlot], truncated: false },
      picks: ['p2-a', '60', 'slot:0'],
    });
    const visit = await runBookFromPlan(harness.flow);
    assert.equal(visit?.message, 'Booked Wren Ashdown.');
    assert.deepEqual(
      harness.asks.map((step) => step.prompt),
      ['Phase or item to book', 'Length', 'Opening'],
    );
    assert.deepEqual(harness.asks[1]?.labels, ['60 minutes', 'Other length…']);
    assert.equal(harness.bodies[0]?.appointment_type_id, 'exam');
    assert.equal(harness.bodies[0]?.minutes, 60);
    assert.deepEqual(harness.bodies[0]?.plan_item_ids, ['p2-a']);
  });

  it('falls back to asking appointment type when picked items are unlinked, mixed, partially unlinked, or reference an unlisted type', async () => {
    const unlinked: PlanBookItem = {
      plan_item_id: 'u-1',
      code: 'DEMO-BLD',
      label: 'Core buildup',
      phase: 1,
      target: '4',
      appointment_type_id: null,
    };
    const unlisted: PlanBookItem = {
      plan_item_id: 'u-2',
      code: 'DEMO-EXT',
      label: 'Extraction',
      phase: 1,
      target: '32',
      appointment_type_id: 'retired-type',
    };
    const cases: Array<{ items: readonly PlanBookItem[]; expectedIds: string[] }> = [
      { items: [unlinked], expectedIds: ['u-1'] },
      { items: [crownOne, { ...examTwo, phase: 1 }], expectedIds: ['p1-a', 'p2-a'] },
      { items: [crownOne, unlinked], expectedIds: ['p1-a', 'u-1'] },
      { items: [unlisted], expectedIds: ['u-2'] },
    ];
    for (const entry of cases) {
      const harness = planScript({
        items: entry.items,
        types: [crownType, examType],
        providers: singleDentist,
        openings: { slots: [dentistSlot], truncated: false },
        picks: ['phase:1', 'crown', '75', 'slot:0'],
        history: {
          last_visit_on: '2024-09-14',
          last_hygienist: null,
          last_radiograph_on: null,
        },
      });
      const visit = await runBookFromPlan(harness.flow);
      assert.equal(visit?.message, 'Booked Wren Ashdown.');
      assert.deepEqual(
        harness.asks.map((step) => step.prompt),
        ['Phase or item to book', 'Appointment type', 'Length', 'Opening'],
      );
      assert.equal(
        harness.asks[1]?.note,
        'Last visit Sep 14, 2024 · No hygienist on record · No radiographs',
      );
      assert.equal(harness.bodies[0]?.appointment_type_id, 'crown');
      assert.equal(harness.bodies[0]?.minutes, 75);
      assert.deepEqual(harness.bodies[0]?.plan_item_ids, entry.expectedIds);
    }
  });

  it('returns null when cancelled at phase pick and stops held keys before posting at Opening', async () => {
    const cancelled = planScript({
      items: [crownOne],
      types: [crownType],
      picks: [],
      cancelOn: 'Phase or item to book',
    });
    assert.equal(await runBookFromPlan(cancelled.flow), null);
    assert.deepEqual(cancelled.bodies, []);

    const { flow, bodies } = planScript({
      items: [crownOne],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [dentistSlot], truncated: false },
      picks: [],
    });
    const guard = guardedMenu();
    Object.assign(flow, { ask: guard.ask, askText: guard.askText, askDate: guard.askDate, askTime: guard.askTime });
    await assertStopsBeforeWrites(guard, () => runBookFromPlan(flow), () => bodies, 'Opening');
  });
});

describe('early-seat lab warning on reschedule and booking', () => {
  const crownType = appointmentType({
    id: 'crown',
    name: 'Crown / endo',
    provider_role: 'dentist',
    default_minutes: 60,
    exam_minutes: null,
  });
  const singleDentist = listed({ providers: [naomi], default_provider_id: naomi.id });
  const novTenSlot: BookingSlotPayload = {
    starts_local: '2026-11-10T10:00:00',
    provider_id: naomi.id,
    operatory_id: 'op1',
    exam_dentist_id: null,
  };

  it('warns on reschedule when the chosen opening is strictly before labDueOn, posts nothing on cancel, and posts on confirm', async () => {
    const cancelled = moveScript({
      picks: ['slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      labDueOn: '2026-11-12',
      cancelOn: 'Reschedule',
    });
    assert.equal(await runReschedule(cancelled.flow), null);
    assert.deepEqual(cancelled.bodies, []);
    const warning = cancelled.asks.at(-1);
    assert.equal(warning?.prompt, 'Reschedule');
    assert.equal(warning?.confirms, true);
    assert.deepEqual(warning?.keys, ['y']);
    assert.deepEqual(warning?.labels, [
      'Reschedule Amara Castellanos to 2026-11-10 10:00 · Dr. Naomi Abernathy · Op 1? Before lab due Nov 12.',
    ]);

    const confirmed = moveScript({
      picks: ['slot:0', 'confirm'],
      openings: { slots: [novTenSlot], truncated: false },
      labDueOn: '2026-11-12',
    });
    const moved = await runReschedule(confirmed.flow);
    assert.equal(moved?.date, '2026-11-10');
    assert.equal(confirmed.bodies.length, 1);

    const typedEarly = moveScript({
      picks: ['choose', 'op2', 'confirm'],
      dates: ['2026-11-09'],
      times: ['14:00'],
      labDueOn: '2027-01-05',
    });
    await runReschedule(typedEarly.flow);
    assert.deepEqual(typedEarly.asks.at(-1)?.labels, [
      'Reschedule Amara Castellanos to 2026-11-09 14:00 · Dr. Naomi Abernathy · Op 2? Before lab due Jan 5, 2027.',
    ]);
    assert.equal(typedEarly.bodies.length, 1);
  });

  it('shows no early-seat warning on reschedule when the opening is on or after labDueOn or labDueOn is null', async () => {
    const onDue = moveScript({
      picks: ['slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      labDueOn: '2026-11-10',
    });
    await runReschedule(onDue.flow);
    assert.deepEqual(
      onDue.asks.map((step) => step.prompt),
      ['Opening'],
    );
    assert.equal(onDue.bodies.length, 1);

    const afterDue = moveScript({
      picks: ['slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      labDueOn: '2026-11-09',
    });
    await runReschedule(afterDue.flow);
    assert.deepEqual(
      afterDue.asks.map((step) => step.prompt),
      ['Opening'],
    );

    const noLab = moveScript({
      picks: ['slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      labDueOn: null,
    });
    await runReschedule(noLab.flow);
    assert.deepEqual(
      noLab.asks.map((step) => step.prompt),
      ['Opening'],
    );
  });

  it('warns on book appointment using the latest sentLabDueOn of attached items and skips warning when None or on/after due date', async () => {
    const earlier = { id: 'item-1', label: '#14 · DEMO-CRN Crown', sentLabDueOn: '2026-11-11' };
    const later = { id: 'item-2', label: '#15 · DEMO-CRN Crown', sentLabDueOn: '2026-11-15' };
    const cancelled = script({
      picks: ['restorative', 'preferred', '60', 'all', 'slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [earlier, later],
      cancelOn: 'Book',
    });
    assert.equal(await runBookAppointment(cancelled.flow), null);
    assert.deepEqual(cancelled.bodies, []);
    const warning = cancelled.asks.at(-1);
    assert.equal(warning?.prompt, 'Book');
    assert.equal(warning?.confirms, true);
    assert.deepEqual(warning?.keys, ['y']);
    assert.deepEqual(warning?.labels, [
      'Book Wren Ashdown at 2026-11-10 10:00 · Dr. Naomi Abernathy · Op 1? Before lab due Nov 15.',
    ]);

    const confirmed = script({
      picks: ['restorative', 'preferred', '60', earlier.id, 'slot:0', 'confirm'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [earlier, later],
    });
    await runBookAppointment(confirmed.flow);
    assert.deepEqual(confirmed.asks.at(-1)?.labels, [
      'Book Wren Ashdown at 2026-11-10 10:00 · Dr. Naomi Abernathy · Op 1? Before lab due Nov 11.',
    ]);
    assert.equal(confirmed.bodies.length, 1);

    const nonePicked = script({
      picks: ['restorative', 'preferred', '60', 'none', 'slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [later],
    });
    await runBookAppointment(nonePicked.flow);
    assert.equal(nonePicked.asks.some((step) => step.prompt === 'Book'), false);
    assert.equal(nonePicked.bodies.length, 1);

    const onDue = script({
      picks: ['restorative', 'preferred', '60', earlier.id, 'slot:0'],
      openings: { slots: [{ ...novTenSlot, starts_local: '2026-11-11T10:00:00' }], truncated: false },
      planItems: [earlier],
    });
    await runBookAppointment(onDue.flow);
    assert.equal(onDue.asks.some((step) => step.prompt === 'Book'), false);
    assert.equal(onDue.bodies.length, 1);
  });

  it('warns on book from plan when a picked phase has a sent lab case due after the opening date', async () => {
    const phaseItemOne: PlanBookItem = {
      plan_item_id: 'p1-a',
      code: 'DEMO-CRN',
      label: 'Crown',
      phase: 1,
      target: '14',
      appointment_type_id: 'crown',
      sent_lab_due_on: '2026-11-12',
    };
    const phaseItemTwo: PlanBookItem = {
      plan_item_id: 'p1-b',
      code: 'DEMO-CRN',
      label: 'Crown',
      phase: 1,
      target: '19',
      appointment_type_id: 'crown',
      sent_lab_due_on: '2026-11-18',
    };
    const cancelled = planScript({
      items: [phaseItemOne, phaseItemTwo],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [novTenSlot], truncated: false },
      picks: ['phase:1', '60', 'slot:0'],
      cancelOn: 'Book',
    });
    assert.equal(await runBookFromPlan(cancelled.flow), null);
    assert.deepEqual(cancelled.bodies, []);
    assert.equal(cancelled.asks.at(-1)?.prompt, 'Book');
    assert.equal(cancelled.asks.at(-1)?.confirms, true);
    assert.deepEqual(cancelled.asks.at(-1)?.labels, [
      'Book Wren Ashdown at 2026-11-10 10:00 · Dr. Naomi Abernathy · Op 1? Before lab due Nov 18.',
    ]);

    const onDue = planScript({
      items: [phaseItemOne, phaseItemTwo],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [{ ...novTenSlot, starts_local: '2026-11-18T10:00:00' }], truncated: false },
      picks: ['phase:1', '60', 'slot:0'],
    });
    await runBookFromPlan(onDue.flow);
    assert.equal(onDue.asks.some((step) => step.prompt === 'Book'), false);
    assert.equal(onDue.bodies.length, 1);
  });
});

describe('expired predetermination prompt on booking', () => {
  const crownType = appointmentType({
    id: 'crown',
    name: 'Crown / endo',
    provider_role: 'dentist',
    default_minutes: 60,
    exam_minutes: null,
  });
  const singleDentist = listed({ providers: [naomi], default_provider_id: naomi.id });
  const novTenSlot: BookingSlotPayload = {
    starts_local: '2026-11-10T10:00:00',
    provider_id: naomi.id,
    operatory_id: 'op1',
    exam_dentist_id: null,
    in_matching_zone: false,
  };

  it('prompts on book appointment for an expired predetermination, resubmits on r without booking, books on b, cancels on Esc, and skips non-expired or none', async () => {
    const expiredLater = {
      id: 'item-1',
      label: '#14 · DEMO-CRN Crown',
      expiredPredeterminationOn: '2026-10-01',
    };
    const expiredEarlier = {
      id: 'item-2',
      label: '#15 · DEMO-CRN Crown',
      expiredPredeterminationOn: '2025-12-15',
    };
    const currentItem = {
      id: 'item-3',
      label: '#3 · D2391 Filling',
      expiredPredeterminationOn: null,
    };

    let resubmitCalls = 0;
    const resubmitted = script({
      picks: ['restorative', 'preferred', '60', 'all', 'slot:0', RESUBMIT_PREDETERMINATION],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater, expiredEarlier],
      onResubmitPredetermination: () => {
        resubmitCalls += 1;
      },
    });
    assert.equal(await runBookAppointment(resubmitted.flow), null);
    assert.equal(resubmitCalls, 1);
    assert.deepEqual(resubmitted.bodies, []);
    const prompt = resubmitted.asks.at(-1);
    assert.equal(prompt?.prompt, 'Predetermination expired Dec 15, 2025');
    assert.equal(prompt?.confirms, true);
    assert.deepEqual(prompt?.ids, [RESUBMIT_PREDETERMINATION, BOOK_ANYWAY]);
    assert.deepEqual(prompt?.labels, ['Resubmit predetermination', 'Book anyway']);
    assert.deepEqual(prompt?.keys, ['r', 'b']);

    let bookAnywayResubmits = 0;
    const bookedAnyway = script({
      picks: ['restorative', 'preferred', '60', expiredLater.id, 'slot:0', BOOK_ANYWAY],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater, currentItem],
      onResubmitPredetermination: () => {
        bookAnywayResubmits += 1;
      },
    });
    const visit = await runBookAppointment(bookedAnyway.flow);
    assert.notEqual(visit, null);
    assert.equal(bookAnywayResubmits, 0);
    assert.equal(bookedAnyway.asks.at(-1)?.prompt, 'Predetermination expired Oct 1, 2026');
    assert.equal(bookedAnyway.bodies.length, 1);
    assert.deepEqual(bookedAnyway.bodies[0]?.plan_item_ids, [expiredLater.id]);

    let cancelledResubmits = 0;
    const cancelled = script({
      picks: ['restorative', 'preferred', '60', expiredLater.id, 'slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater],
      cancelOn: 'Predetermination expired Oct 1, 2026',
      onResubmitPredetermination: () => {
        cancelledResubmits += 1;
      },
    });
    assert.equal(await runBookAppointment(cancelled.flow), null);
    assert.equal(cancelledResubmits, 0);
    assert.deepEqual(cancelled.bodies, []);

    const typedResubmit = script({
      picks: ['restorative', 'preferred', '60', expiredLater.id, 'choose', 'op1', RESUBMIT_PREDETERMINATION],
      dates: ['2026-11-10'],
      times: ['10:00'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater],
      onResubmitPredetermination: () => {
        resubmitCalls += 1;
      },
    });
    assert.equal(await runBookAppointment(typedResubmit.flow), null);
    assert.equal(resubmitCalls, 2);
    assert.deepEqual(typedResubmit.bodies, []);
    assert.equal(typedResubmit.asks.at(-1)?.prompt, 'Predetermination expired Oct 1, 2026');

    const pickedCurrent = script({
      picks: ['restorative', 'preferred', '60', currentItem.id, 'slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater, currentItem],
    });
    await runBookAppointment(pickedCurrent.flow);
    assert.equal(
      pickedCurrent.asks.some((step) => step.prompt.startsWith('Predetermination expired')),
      false,
    );
    assert.equal(pickedCurrent.bodies.length, 1);

    const pickedNone = script({
      picks: ['restorative', 'preferred', '60', 'none', 'slot:0'],
      openings: { slots: [novTenSlot], truncated: false },
      planItems: [expiredLater],
    });
    await runBookAppointment(pickedNone.flow);
    assert.equal(
      pickedNone.asks.some((step) => step.prompt.startsWith('Predetermination expired')),
      false,
    );
    assert.equal(pickedNone.bodies.length, 1);
  });

  it('prompts on book from plan for an expired predetermination, resubmits on r without booking, books on b, cancels on Esc, and skips non-expired items', async () => {
    const expiredItem: PlanBookItem = {
      plan_item_id: 'p1-expired',
      code: 'DEMO-CRN',
      label: 'Crown',
      phase: 1,
      target: '14',
      appointment_type_id: 'crown',
      expired_predetermination_on: '2026-10-01',
    };
    const validItem: PlanBookItem = {
      plan_item_id: 'p2-valid',
      code: 'DEMO-CRN',
      label: 'Crown',
      phase: 2,
      target: '19',
      appointment_type_id: 'crown',
      expired_predetermination_on: null,
    };

    let resubmitCalls = 0;
    const resubmitted = planScript({
      items: [expiredItem, validItem],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [novTenSlot], truncated: false },
      picks: ['phase:1', '60', 'slot:0', RESUBMIT_PREDETERMINATION],
      onResubmitPredetermination: () => {
        resubmitCalls += 1;
      },
    });
    assert.equal(await runBookFromPlan(resubmitted.flow), null);
    assert.equal(resubmitCalls, 1);
    assert.deepEqual(resubmitted.bodies, []);
    const prompt = resubmitted.asks.at(-1);
    assert.equal(prompt?.prompt, 'Predetermination expired Oct 1, 2026');
    assert.equal(prompt?.confirms, true);
    assert.deepEqual(prompt?.ids, [RESUBMIT_PREDETERMINATION, BOOK_ANYWAY]);
    assert.deepEqual(prompt?.keys, ['r', 'b']);

    let bookedAnywayResubmits = 0;
    const bookedAnyway = planScript({
      items: [expiredItem, validItem],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [novTenSlot], truncated: false },
      picks: [expiredItem.plan_item_id, '60', 'slot:0', BOOK_ANYWAY],
      onResubmitPredetermination: () => {
        bookedAnywayResubmits += 1;
      },
    });
    assert.notEqual(await runBookFromPlan(bookedAnyway.flow), null);
    assert.equal(bookedAnywayResubmits, 0);
    assert.equal(bookedAnyway.bodies.length, 1);
    assert.deepEqual(bookedAnyway.bodies[0]?.plan_item_ids, [expiredItem.plan_item_id]);

    let cancelledResubmits = 0;
    const cancelled = planScript({
      items: [expiredItem],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [novTenSlot], truncated: false },
      picks: [expiredItem.plan_item_id, '60', 'slot:0'],
      cancelOn: 'Predetermination expired Oct 1, 2026',
      onResubmitPredetermination: () => {
        cancelledResubmits += 1;
      },
    });
    assert.equal(await runBookFromPlan(cancelled.flow), null);
    assert.equal(cancelledResubmits, 0);
    assert.deepEqual(cancelled.bodies, []);

    const validOnly = planScript({
      items: [expiredItem, validItem],
      types: [crownType],
      providers: singleDentist,
      openings: { slots: [novTenSlot], truncated: false },
      picks: [validItem.plan_item_id, '60', 'slot:0'],
    });
    await runBookFromPlan(validOnly.flow);
    assert.equal(
      validOnly.asks.some((step) => step.prompt.startsWith('Predetermination expired')),
      false,
    );
    assert.equal(validOnly.bodies.length, 1);
  });
});
