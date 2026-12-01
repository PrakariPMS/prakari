import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  CoreCommandPayload,
  LabPayload,
  NextVisitPayload,
  OfficeProviderPayload,
  ProviderOfRecordPayload,
  SummaryLabCasePayload,
  SummaryPlanItemPayload,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import {
  DUE_REFUSAL,
  LabRefused,
  NOTHING_OUT,
  NOTHING_TO_SEND,
  NO_DENTIST,
  NO_LAB_SET_UP,
  NO_SEAT_VISIT,
  PROMPT_LAB,
  PROMPT_SEAT,
  seatLinkLabel,
  runAtLabCase,
  runLabInvoice,
  runLabPatientContact,
  runLabSeatVisit,
  runLabTryIn,
  runReceiveLabCase,
  runSendLabCase,
  runShippedLabCase,
  type LabFlow,
} from './labCase.ts';
import type { SelectOption } from './model.ts';

type Answer = { input: string } | { select: string | string[] } | { typed: string | null } | { cancel: true };

function item(overrides: Partial<SummaryPlanItemPayload>): SummaryPlanItemPayload {
  return {
    plan_item_id: 'i1',
    code: 'D2740',
    label: 'Crown',
    phase: 1,
    fee_cents: 118000,
    status: 'proposed',
    decision: null,
    estimate: null,
    estimate_basis: null,
    allowed_actions: ['accept', 'decline'],
    completed_on: null,
    target: '14',
    alternative_to: null,
    longevity_note: null,
    counted: true,
    ...overrides,
  };
}

function labCase(overrides: Partial<SummaryLabCasePayload>): SummaryLabCasePayload {
  return {
    id: 'l1',
    items: [{ plan_item_id: 'i1', item_text: '#14 D2740 Crown' }],
    lab_id: 'lab-1',
    lab_name: 'Dental Arts',
    provider_name: 'Dr. Naomi Abernathy',
    material: 'Zirconia',
    shade: null,
    impression_on: '2026-11-04',
    impression_method: 'impression',
    stage: 'sent',
    due_on: '2026-11-20',
    sent_on: '2026-11-05',
    at_lab_on: null,
    shipped_on: null,
    received_on: null,
    cost_cents: null,
    invoice_number: null,
    invoiced_on: null,
    fee_cents: null,
    margin_cents: null,
    visit_date: null,
    visit_date_withheld: false,
    seat_visits: [],
    overdue: false,
    allowed_actions: ['acknowledge', 'ship', 'receive', 'invoice', 'link_visit'],
    ...overrides,
  };
}

const SERVER_SENTENCE = 'That lab case is already out.';
const DENTIST = { id: 'dr-1', name: 'Dr. Naomi Abernathy' };
const LAB_ONE = { select: 'lab-1' };
const DENTIST_ONE = { select: 'dr-1' };
const MATERIAL = { input: 'Zirconia' };
const SHADE = { input: 'A2' };
const IMPRESSION = { select: 'impression' };
const TAKEN_TODAY = { typed: null };
const MADE = 'Dr. Naomi Abernathy, Zirconia A2, impression Nov 11';
const YES = { select: 'confirm' };
const SEND = 'Send #14 D2740 Crown to Dental Arts';
const PATIENT = 'Marisol Vega';

function nextVisit(date: string, appointmentId = 'appt-1'): NextVisitPayload {
  return { appointment_id: appointmentId, office_id: 'office-1', date, starts_local: `${date}T10:00:00` };
}

type Seat = {
  nextVisit?: NextVisitPayload | null;
  nextVisitWithheld?: boolean;
  today?: string;
  labs?: LabPayload[];
  labsFailure?: string;
  providerOfRecord?: ProviderOfRecordPayload | null;
  providers?: OfficeProviderPayload[];
};

function configuredLab(overrides: Partial<LabPayload> = {}): LabPayload {
  return {
    id: 'lab-1',
    name: 'Dental Arts',
    phone: '555-0100',
    turnaround_business_days: 10,
    due_on: '2026-12-07',
    ...overrides,
  };
}

function harness(
  answers: Answer[],
  items: SummaryPlanItemPayload[],
  cases: SummaryLabCasePayload[],
  refuseAttempt?: number,
  readFailure?: string,
  seat: Seat = {},
) {
  const selects: Array<{ prompt: string; options: readonly SelectOption[]; initial?: string; note?: string }> = [];
  const inputs: string[] = [];
  const inputCalls: Array<{ prompt: string; initial?: string }> = [];
  const posts: Array<{ commands: CoreCommandPayload[]; notice: string }> = [];
  const reads: number[] = [];
  const labReads: number[] = [];
  const waited: unknown[] = [];
  let current = {
    items,
    cases,
    providerOfRecord: seat.providerOfRecord === undefined ? DENTIST : seat.providerOfRecord,
    nextVisit: seat.nextVisit ?? null,
    nextVisitWithheld: seat.nextVisitWithheld ?? false,
  };
  const queue = [...answers];
  const next = (): Answer => {
    const answer = queue.shift();
    if (answer === undefined) throw new Error('the flow asked more than the test answered');
    if ('cancel' in answer) throw new MenuCancel();
    return answer;
  };
  const flow: LabFlow = {
    menu: {
      select: async (options, opts) => {
        selects.push({ prompt: opts?.prompt ?? '', options, initial: opts?.initial, note: opts?.note });
        const answer = next();
        if (!('select' in answer)) throw new Error('expected a select answer');
        if (opts?.multiple !== true) return answer.select;
        return Array.isArray(answer.select) ? answer.select : [answer.select];
      },
      input: async (prompt, opts) => {
        inputs.push(prompt);
        inputCalls.push({ prompt, initial: opts?.initial });
        const answer = next();
        if (!('input' in answer)) throw new Error('expected an input answer');
        return answer.input;
      },
      typed: (async () => {
        const answer = next();
        if (!('typed' in answer)) throw new Error('expected a typed answer');
        return answer.typed;
      }) as LabFlow['menu']['typed'],
      wait: <T>(read: Promise<T>): Promise<T> => {
        waited.push(read);
        return read;
      },
    },
    read: async () => {
      reads.push(reads.length);
      if (readFailure !== undefined) throw new Error(readFailure);
      return current;
    },
    readLabs: async () => {
      labReads.push(labReads.length);
      if (seat.labsFailure !== undefined) throw new Error(seat.labsFailure);
      return seat.labs ?? [configuredLab()];
    },
    readProviders: async () => seat.providers ?? [{ ...DENTIST, provider_role: 'dentist' }],
    today: () => seat.today ?? '2026-11-11',
    post: async (commands, notice) => {
      posts.push({ commands, notice });
      if (posts.length === refuseAttempt) throw new Error(SERVER_SENTENCE);
    },
    patientName: 'Marisol Vega',
  };
  const setRead = (next: { items: SummaryPlanItemPayload[]; cases: SummaryLabCasePayload[] }) => {
    current = { ...current, ...next };
  };
  return { flow, selects, inputs, inputCalls, posts, reads, labReads, waited, setRead };
}

describe('sending a lab case', () => {
  it('asks the items, lab, due date, dentist, material, shade, who took it and when, confirms with the sentence and posts the send', async () => {
    const done = item({ plan_item_id: 'done', target: '3', completed_on: '2026-11-01' });
    const { flow, selects, inputs, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, { input: ' Zirconia ' }, { input: ' A2 ' }, { select: 'scan' }, { typed: '2026-11-08' }, YES],
      [done, item({})],
      [],
    );
    await runSendLabCase(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [['i1', '1', '#14 D2740 Crown']],
    );
    assert.deepEqual(selects.map((step) => step.prompt), ['Items to send', 'Lab', 'Dentist', 'Taken by', 'Send']);
    assert.deepEqual(selects[2]?.options.map((option) => [option.id, option.key, option.label]), [['dr-1', '1', 'Dr. Naomi Abernathy']]);
    assert.equal(selects[2]?.initial, 'dr-1');
    assert.deepEqual(
      selects[3]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['impression', 'i', 'Impression'],
        ['scan', 's', 'Scan'],
      ],
    );
    assert.deepEqual(inputs, ['Due date', 'Material', 'Shade']);
    assert.equal(
      selects[4]?.options[0]?.label,
      'Send #14 D2740 Crown to Dental Arts, due Nov 20, Dr. Naomi Abernathy, Zirconia A2, scan Nov 8, for Marisol Vega?',
    );
    assert.deepEqual(posts, [
      {
        commands: [
          {
            command: 'send_lab_case',
            plan_item_ids: ['i1'],
            lab_id: 'lab-1',
            provider_id: 'dr-1',
            material: 'Zirconia',
            shade: 'A2',
            impression_on: '2026-11-08',
            impression_method: 'scan',
            due_on: '2026-11-20',
          },
        ],
        notice: 'Sent #14 D2740 Crown to Dental Arts for Marisol Vega',
      },
    ]);
  });

  it('shows the year in the confirm when the typed due date is not in the current year, so a mistyped year can be caught', async () => {
    const { flow, selects } = harness([{ select: 'i1' }, LAB_ONE, { input: '2062-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES], [item({})], []);
    await runSendLabCase(flow);
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Nov 20, 2062, ${MADE}, for ${PATIENT}?`);
  });

  it('offers no item whose case is out', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [
        item({ plan_item_id: 'i1', target: '14' }),
        item({ plan_item_id: 'out', target: '5' }),
        item({ plan_item_id: 'i2', target: '6' }),
      ],
      [labCase({ items: [{ plan_item_id: 'out', item_text: '#5 D2740 Crown' }] })],
    );
    await runSendLabCase(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['i1', '1', '#14 D2740 Crown'],
        ['i2', '2', '#6 D2740 Crown'],
      ],
    );
  });

  it('offers the items of a case that came back as one remake row and sends them together', async () => {
    const back = labCase({
      id: 'back',
      stage: 'received',
      received_on: '2026-10-10',
      allowed_actions: ['send'],
      items: [
        { plan_item_id: 'i1', item_text: '#12 D6750 Retainer' },
        { plan_item_id: 'i2', item_text: '#13 D6240 Pontic' },
      ],
    });
    const { flow, selects, posts } = harness(
      [{ select: ['back'] }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({ plan_item_id: 'i1', target: '12' }), item({ plan_item_id: 'i2', target: '13' }), item({ plan_item_id: 'i3', target: '30' })],
      [back],
    );
    await runSendLabCase(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.label]),
      [
        ['back', '#12 D6750 Retainer, #13 D6240 Pontic · remake'],
        ['i3', '#30 D2740 Crown'],
      ],
    );
    assert.equal(
      selects.at(-1)?.options[0]?.label,
      `Send #12 D6750 Retainer, #13 D6240 Pontic to Dental Arts, due Nov 20, ${MADE}, for ${PATIENT}?`,
    );
    const command = posts[0]?.commands[0];
    assert.ok(command && command.command === 'send_lab_case');
    assert.deepEqual(command.plan_item_ids, ['i1', 'i2']);
  });

  it('asks the items again with the server sentence when a remake row is ticked beside another row, before any later step', async () => {
    const back = labCase({
      id: 'back',
      stage: 'received',
      received_on: '2026-10-10',
      allowed_actions: ['send'],
      items: [
        { plan_item_id: 'i1', item_text: '#12 D6750 Retainer' },
        { plan_item_id: 'i2', item_text: '#13 D6240 Pontic' },
      ],
    });
    const { flow, selects, posts } = harness(
      [{ select: ['back', 'i3'] }, { select: ['back'] }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({ plan_item_id: 'i1', target: '12' }), item({ plan_item_id: 'i2', target: '13' }), item({ plan_item_id: 'i3', target: '30' })],
      [back],
    );
    await runSendLabCase(flow);
    assert.deepEqual(
      selects.slice(0, 3).map((step) => [step.prompt, step.note]),
      [
        ['Items to send', undefined],
        ['Items to send', 'A remake sends every item of the case again together.'],
        ['Lab', undefined],
      ],
    );
    const command = posts[0]?.commands[0];
    assert.ok(command && command.command === 'send_lab_case');
    assert.deepEqual(command.plan_item_ids, ['i1', 'i2']);
  });

  it('offers no remake row when one item of the case that came back is no longer open', async () => {
    const back = labCase({
      id: 'back',
      stage: 'received',
      allowed_actions: ['send'],
      items: [
        { plan_item_id: 'i1', item_text: '#12 D6750 Retainer' },
        { plan_item_id: 'i2', item_text: '#13 D6240 Pontic' },
      ],
    });
    const { flow, selects } = harness(
      [],
      [item({ plan_item_id: 'i1', target: '12' }), item({ plan_item_id: 'i2', target: '13', completed_on: '2026-11-01' })],
      [back],
    );
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === NOTHING_TO_SEND);
    assert.equal(selects.length, 0);
  });

  it('sends several picked items in the order of the list and names each in the sentence and the toast', async () => {
    const { flow, selects, posts } = harness(
      [{ select: ['i3', 'i1'] }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [
        item({ plan_item_id: 'i1', target: '12', code: 'D6750', label: 'Retainer' }),
        item({ plan_item_id: 'i2', target: '13', code: 'D6240', label: 'Pontic' }),
        item({ plan_item_id: 'i3', target: '14', code: 'D6750', label: 'Retainer' }),
      ],
      [],
    );
    await runSendLabCase(flow);
    assert.equal(
      selects.at(-1)?.options[0]?.label,
      `Send #12 D6750 Retainer, #14 D6750 Retainer to Dental Arts, due Nov 20, ${MADE}, for ${PATIENT}?`,
    );
    const command = posts[0]?.commands[0];
    assert.ok(command && command.command === 'send_lab_case');
    assert.deepEqual(command.plan_item_ids, ['i1', 'i3']);
    assert.equal(posts[0]?.notice, 'Sent #12 D6750 Retainer, #14 D6750 Retainer to Dental Arts for Marisol Vega');
  });

  it('posts no shade for a blank shade', async () => {
    const { flow, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, { input: '  ' }, IMPRESSION, TAKEN_TODAY, YES],
      [item({})],
      [],
    );
    await runSendLabCase(flow);
    const command = posts[0]?.commands[0];
    assert.ok(command && command.command === 'send_lab_case');
    assert.equal('shade' in command, false);
  });

  it('refuses with a sentence when every item is completed, asking nothing', async () => {
    const { flow, selects, posts } = harness([], [item({ completed_on: '2026-11-01' })], []);
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === NOTHING_TO_SEND);
    assert.deepEqual([selects.length, posts.length], [0, 0]);
  });

  it('refuses with a sentence before asking anything when no lab is set up', async () => {
    const { flow, selects, posts } = harness([], [item({})], [], undefined, undefined, { labs: [] });
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === NO_LAB_SET_UP);
    assert.deepEqual([selects.length, posts.length], [0, 0]);
  });

  it('refuses with a sentence before asking anything when the office has no dentist', async () => {
    const { flow, selects, posts } = harness([], [item({})], [], undefined, undefined, {
      providers: [{ id: 'hyg', name: 'Hannah Lee', provider_role: 'hygienist' }],
    });
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === NO_DENTIST);
    assert.deepEqual([selects.length, posts.length], [0, 0]);
  });

  it('refuses a due date that is not a calendar date and posts nothing', async () => {
    const { flow, posts } = harness([{ select: 'i1' }, LAB_ONE, { input: '11/20' }], [item({})], []);
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === DUE_REFUSAL);
    assert.deepEqual(posts, []);
  });

  it('posts nothing when the confirm is cancelled', async () => {
    const { flow, posts } = harness([{ select: 'i1' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { cancel: true }], [item({})], []);
    await assert.rejects(runSendLabCase(flow), MenuCancel);
    assert.deepEqual(posts, []);
  });

  it('lets the server sentence reach the caller', async () => {
    const { flow } = harness([{ select: 'i1' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES], [item({})], [], 1);
    await assert.rejects(runSendLabCase(flow), (error: unknown) => error instanceof Error && error.message === SERVER_SENTENCE);
  });

  it('send offers the next visit as the seat visit and posts its appointment id when linked', async () => {
    const { flow, selects, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-12') },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(selects.filter((step) => step.prompt === PROMPT_SEAT).length, 1);
    assert.deepEqual(
      seat?.options.map((option) => [option.key, option.label]),
      [
        ['y', 'Link the visit on Dec 12'],
        ['n', NO_SEAT_VISIT],
      ],
    );
    assert.equal(seatLinkLabel('Dec 12', 'Dec 9', false), 'Link the visit on Dec 12');
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Dec 9, ${MADE}, seat visit Dec 12, for ${PATIENT}?`);
    assert.deepEqual(posts[0]?.commands, [
      {
        command: 'send_lab_case',
        plan_item_ids: ['i1'],
        lab_id: 'lab-1',
        provider_id: 'dr-1',
        material: 'Zirconia',
        shade: 'A2',
        impression_on: '2026-11-11',
        impression_method: 'impression',
        due_on: '2026-12-09',
        appointment_id: 'appt-1',
      },
    ]);
  });

  it('answering no posts no appointment id', async () => {
    const { flow, selects, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'n' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-12') },
    );
    await runSendLabCase(flow);
    assert.equal(selects.find((step) => step.prompt === PROMPT_SEAT)?.options[1]?.label, NO_SEAT_VISIT);
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Dec 9, ${MADE}, for ${PATIENT}?`);
    const command = posts[0]?.commands[0];
    assert.ok(command);
    assert.equal('appointment_id' in command, false);
  });

  it('no seat visit step when the chart has no next visit', async () => {
    const { flow, selects, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({})],
      [],
    );
    await runSendLabCase(flow);
    assert.deepEqual(selects.map((step) => step.prompt), ['Items to send', 'Lab', 'Dentist', 'Taken by', 'Send']);
    const command = posts[0]?.commands[0];
    assert.ok(command);
    assert.equal('appointment_id' in command, false);
  });

  it('no seat visit step when the next visit is withheld', async () => {
    const { flow, selects, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-12', 'hidden-visit'), nextVisitWithheld: true },
    );
    await runSendLabCase(flow);
    assert.deepEqual(selects.map((step) => step.prompt), ['Items to send', 'Lab', 'Dentist', 'Taken by', 'Send']);
    const command = posts[0]?.commands[0];
    assert.ok(command);
    assert.equal('appointment_id' in command, false);
  });

  it('a seat visit before the due date is named as early on the row and in the confirm sentence', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-03') },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(seat?.options[0]?.label, 'Link the visit on Dec 3 · before the lab is due Dec 9');
    assert.equal(seat?.options[1]?.label, NO_SEAT_VISIT);
    assert.equal(seatLinkLabel('Dec 3', 'Dec 9', true), 'Link the visit on Dec 3 · before the lab is due Dec 9');
    assert.equal(
      selects.at(-1)?.options[0]?.label,
      `${SEND}, due Dec 9, ${MADE}, seat visit Dec 3 (before the due date), for ${PATIENT}?`,
    );
  });

  it('a seat visit on the due date is not early', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-09') },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(seat?.options[0]?.label, 'Link the visit on Dec 9');
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Dec 9, ${MADE}, seat visit Dec 9, for ${PATIENT}?`);
  });

  it('a seat visit after the due date is not early', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-12') },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(seat?.options[0]?.label, 'Link the visit on Dec 12');
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Dec 9, ${MADE}, seat visit Dec 12, for ${PATIENT}?`);
  });

  it('a seat visit in another year prints the year', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2027-01-04'), today: '2026-11-22' },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(seat?.options[0]?.label, 'Link the visit on Jan 4, 2027');
    assert.equal(selects.at(-1)?.options[0]?.label, `${SEND}, due Dec 9, Dr. Naomi Abernathy, Zirconia A2, impression Nov 22, seat visit Jan 4, 2027, for ${PATIENT}?`);
  });

  it('escape at the seat visit step posts nothing', async () => {
    const { flow, selects, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-09' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { cancel: true }],
      [item({})],
      [],
      undefined,
      undefined,
      { nextVisit: nextVisit('2026-12-12') },
    );
    await assert.rejects(runSendLabCase(flow), MenuCancel);
    assert.equal(selects.at(-1)?.prompt, PROMPT_SEAT);
    assert.deepEqual(posts, []);
  });

  it('offers configured labs with turnaround and server due date, prefills due date on pick, and posts that due date', async () => {
    const dentalArts = configuredLab({
      id: 'lab-da',
      name: 'Dental Arts',
      turnaround_business_days: 10,
      due_on: '2026-12-07',
    });
    const rapid = configuredLab({
      id: 'lab-rc',
      name: 'Rapid Crown',
      turnaround_business_days: 1,
      due_on: '2027-01-05',
    });
    const { flow, selects, inputCalls, posts, labReads } = harness(
      [{ select: 'i1' }, { select: 'lab-rc' }, { input: '2027-01-05' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { labs: [dentalArts, rapid] },
    );
    await runSendLabCase(flow);
    assert.equal(labReads.length, 1);
    const labStep = selects.find((step) => step.prompt === PROMPT_LAB);
    assert.deepEqual(
      labStep?.options.map((option) => [option.id, option.key, option.label, option.description]),
      [
        ['lab-da', '1', 'Dental Arts', '10 business days · due Dec 7'],
        ['lab-rc', '2', 'Rapid Crown', '1 business day · due Jan 5, 2027'],
      ],
    );
    assert.deepEqual(inputCalls[0], { prompt: 'Due date', initial: '2027-01-05' });
    assert.equal(selects.at(-1)?.options[0]?.label, `Send #14 D2740 Crown to Rapid Crown, due Jan 5, 2027, ${MADE}, for ${PATIENT}?`);
    assert.deepEqual(posts, [
      {
        commands: [
          {
            command: 'send_lab_case',
            plan_item_ids: ['i1'],
            lab_id: 'lab-rc',
            provider_id: 'dr-1',
            material: 'Zirconia',
            shade: 'A2',
            impression_on: '2026-11-11',
            impression_method: 'impression',
            due_on: '2027-01-05',
          },
        ],
        notice: 'Sent #14 D2740 Crown to Rapid Crown for Marisol Vega',
      },
    ]);
  });

  it('allows overriding the prefilled due date from a configured lab', async () => {
    const { flow, inputCalls, posts } = harness(
      [{ select: 'i1' }, LAB_ONE, { input: '2026-12-15' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { labs: [configuredLab({ due_on: '2026-12-07' })] },
    );
    await runSendLabCase(flow);
    assert.deepEqual(inputCalls[0], { prompt: 'Due date', initial: '2026-12-07' });
    assert.equal(posts[0]?.commands[0]?.command, 'send_lab_case');
    if (posts[0]?.commands[0]?.command === 'send_lab_case') {
      assert.equal(posts[0].commands[0].due_on, '2026-12-15');
    }
  });

  it('warns about an early seat visit using the configured lab prefilled due date', async () => {
    const { flow, selects } = harness(
      [{ select: 'i1' }, { select: 'lab-1' }, { input: '2026-12-07' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, { select: 'y' }, YES],
      [item({})],
      [],
      undefined,
      undefined,
      { labs: [configuredLab({ due_on: '2026-12-07' })], nextVisit: nextVisit('2026-12-03') },
    );
    await runSendLabCase(flow);
    const seat = selects.find((step) => step.prompt === PROMPT_SEAT);
    assert.equal(seat?.options[0]?.label, 'Link the visit on Dec 3 · before the lab is due Dec 7');
    assert.equal(
      selects.at(-1)?.options[0]?.label,
      `${SEND}, due Dec 7, ${MADE}, seat visit Dec 3 (before the due date), for ${PATIENT}?`,
    );
  });

  it('fails the send flow without posting when the lab directory read fails', async () => {
    const failing = harness([], [item({})], [], undefined, undefined, { labsFailure: 'The lab directory could not be read.' });
    await assert.rejects(
      runSendLabCase(failing.flow),
      (error: unknown) => error instanceof Error && error.message === 'The lab directory could not be read.',
    );
    assert.deepEqual([failing.selects.length, failing.posts.length], [0, 0]);
  });
});

describe('the data a lab flow works from', () => {
  it('sends from the items read when the flow starts and receives from the cases read then', async () => {
    const { flow, selects, reads, setRead } = harness(
      [{ select: 'i2' }, LAB_ONE, { input: '2026-11-20' }, DENTIST_ONE, MATERIAL, SHADE, IMPRESSION, TAKEN_TODAY, YES, YES],
      [item({})],
      [],
    );
    setRead({ items: [item({ plan_item_id: 'i2', target: '30' })], cases: [] });
    await runSendLabCase(flow);
    setRead({ items: [], cases: [labCase({ id: 'l9', items: [{ plan_item_id: 'i2', item_text: '#30 D2740 Crown' }] })] });
    await runReceiveLabCase(flow);
    assert.deepEqual(selects[0]?.options.map((option) => option.id), ['i2']);
    assert.equal(selects.at(-1)?.options[0]?.label, 'Mark #30 D2740 Crown from Dental Arts received for Marisol Vega?');
    assert.deepEqual(reads, [0, 1]);
  });

  it('shows the read failure and posts nothing when the read at the start fails', async () => {
    const failing = harness([], [item({})], [labCase({})], undefined, 'The chart could not be read.');
    await assert.rejects(runSendLabCase(failing.flow), (error: unknown) => error instanceof Error && error.message === 'The chart could not be read.');
    await assert.rejects(runReceiveLabCase(failing.flow), (error: unknown) => error instanceof Error && error.message === 'The chart could not be read.');
    assert.deepEqual([failing.selects.length, failing.posts.length], [0, 0]);
  });
});

describe('receiving a lab case', () => {
  const back = (overrides: Partial<SummaryLabCasePayload> = {}) =>
    labCase({ id: 'old', stage: 'received', received_on: '2026-10-10', sent_on: '2026-10-01', allowed_actions: ['send'], ...overrides });

  it('skips the choice when one case is out, confirms naming the lab and posts the receive', async () => {
    const { flow, selects, posts } = harness([YES], [], [back(), labCase({})]);
    await runReceiveLabCase(flow);
    assert.equal(selects.length, 1);
    assert.equal(selects[0]?.options[0]?.label, 'Mark #14 D2740 Crown from Dental Arts received for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [{ command: 'receive_lab_case', lab_case_id: 'l1' }],
        notice: 'Received #14 D2740 Crown from Dental Arts for Marisol Vega',
      },
    ]);
  });

  it('lets the server sentence for a refused receive reach the caller', async () => {
    const { flow } = harness([YES], [], [labCase({})], 1);
    await assert.rejects(runReceiveLabCase(flow), (error: unknown) => error instanceof Error && error.message === SERVER_SENTENCE);
  });

  it('refuses with a sentence when no case is out and posts nothing', async () => {
    const { flow, posts } = harness([], [], [back()]);
    await assert.rejects(runReceiveLabCase(flow), (error: unknown) => error instanceof LabRefused && error.message === NOTHING_OUT);
    assert.deepEqual(posts, []);
  });

  it('posts nothing when the confirm is cancelled', async () => {
    const { flow, posts } = harness([{ cancel: true }], [], [labCase({})]);
    await assert.rejects(runReceiveLabCase(flow), MenuCancel);
    assert.deepEqual(posts, []);
  });
});

describe('lab case reads', () => {
  it('reads the chart through wait for send and for receive', async () => {
    const send = harness([{ cancel: true }], [item({})], []);
    await assert.rejects(runSendLabCase(send.flow), MenuCancel);
    const receive = harness([{ cancel: true }], [], [labCase({})]);
    await assert.rejects(runReceiveLabCase(receive.flow), MenuCancel);
    assert.deepEqual([send.reads.length, send.waited.length, receive.reads.length, receive.waited.length], [1, 1, 1, 1]);
  });
});

describe('held keys stop before a write', () => {
  it('send stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [item({})], []);
    const guard = guardedMenu({}, { Lab: 'Dental Arts', 'Due date': '2026-11-20' });
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runSendLabCase(flow), () => posts, 'Send');
  });

  it('send with configured labs stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [item({})], [], undefined, undefined, { labs: [configuredLab()] });
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runSendLabCase(flow), () => posts, 'Send');
  });

  it('at lab stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [], [labCase({})]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runAtLabCase(flow), () => posts, 'At lab');
  });

  it('shipped stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [], [labCase({})]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runShippedLabCase(flow), () => posts, 'Shipped');
  });

  it('receive stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [], [labCase({})]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runReceiveLabCase(flow), () => posts, 'Received');
  });

  it('invoice stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [], [labCase({})]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runLabInvoice(flow), () => posts, 'Lab invoice');
  });

  it('seat visit stops at its confirm with nothing posted', async () => {
    const seat: NextVisitPayload = {
      appointment_id: 'v2',
      office_id: 'office-1',
      date: '2026-11-25',
      starts_local: '2026-11-25T10:00:00',
    };
    const { flow, posts } = harness([], [], [labCase({ seat_visits: [seat] })]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runLabSeatVisit(flow), () => posts, 'Seat visit');
  });

  it('try-in stops at its confirm with nothing posted', async () => {
    const posts: string[] = [];
    const guard = guardedMenu();
    await assertStopsBeforeWrites(
      guard,
      () =>
        runLabTryIn({
          menu: guard.menu,
          visitTime: '2:30',
          itemsText: '#12 #13 #14',
          convert: async () => {
            posts.push('try_in');
          },
        }),
      () => posts,
      'Try-in',
    );
  });

  it('patient told stops at its choice with nothing posted', async () => {
    const posts: string[] = [];
    const guard = guardedMenu();
    await assertStopsBeforeWrites(
      guard,
      () =>
        runLabPatientContact({
          menu: guard.menu,
          patientName: 'Maren Solberg',
          record: async (outcome) => {
            posts.push(outcome);
          },
        }),
      () => posts,
      'Patient told',
    );
  });
});

describe('lab case seat visit re-link', () => {
  it('links a chosen upcoming seat visit and confirms early warning when before due date', async () => {
    const earlySeat: NextVisitPayload = {
      appointment_id: 'v-early',
      office_id: 'office-1',
      date: '2026-11-18',
      starts_local: '2026-11-18T09:00:00',
    };
    const { flow, posts, selects } = harness([{ select: 'v-early' }, YES], [], [labCase({ seat_visits: [earlySeat] })]);
    await runLabSeatVisit(flow);
    assert.deepEqual(posts, [
      {
        commands: [{ command: 'link_lab_case_visit', lab_case_id: 'l1', appointment_id: 'v-early' }],
        notice: 'Linked #14 D2740 Crown to the seat visit on Nov 18 for Marisol Vega',
      },
    ]);
    assert.equal(selects[1]?.options[0]?.label, 'Link #14 D2740 Crown to the seat visit on Nov 18 (before the due date) for Marisol Vega?');
  });
});
