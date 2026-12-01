import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { CoreCommandPayload, SummaryPlanItemPayload, SummaryPlanPhasePayload } from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import type { SelectOption } from './model.ts';
import {
  FOLLOW_UP_REFUSAL,
  NOTHING_TO_ACCEPT,
  NOTHING_TO_DATE,
  NOTHING_TO_DECLINE,
  NOTHING_TO_REFER,
  PROMPT_PHASE_DATE,
  PROMPT_PHASE_TARGET,
  PROMPT_PICK_PHASE,
  PROMPT_PICK_TO_REFER,
  PROMPT_REFER,
  PlanRefused,
  TARGET_DATE_REFUSAL,
  runAcceptItems,
  runDeclineItem,
  runPhaseTarget,
  runReferItem,
  type PlanFlow,
} from './planDecision.ts';

type Answer = { input: string } | { select: string } | { cancel: true };

function item(overrides: Partial<SummaryPlanItemPayload>): SummaryPlanItemPayload {
  return {
    plan_item_id: 'i1',
    code: 'D2740',
    label: 'Crown',
    phase: 1,
    fee_cents: 118000,
    status: 'proposed',
    decision: null,
    estimate: { writeoff_cents: 0, insurer_cents: 94400, patient_cents: 23600 },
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

function harness(
  answers: Answer[],
  items: SummaryPlanItemPayload[],
  refuseAttempt?: number,
  readFailure?: string,
  phases: SummaryPlanPhasePayload[] = [],
) {
  const selects: Array<{ prompt: string; options: readonly SelectOption[] }> = [];
  const inputs: string[] = [];
  const posts: Array<{ commands: CoreCommandPayload[]; notice: string }> = [];
  const reads: number[] = [];
  const waited: unknown[] = [];
  let current = items;
  let deciding: SummaryPlanItemPayload[] | null = null;
  const queue = [...answers];
  const next = (): Answer => {
    const answer = queue.shift();
    if (answer === undefined) throw new Error('the flow asked more than the test answered');
    if ('cancel' in answer) throw new MenuCancel();
    return answer;
  };
  const flow: PlanFlow = {
    menu: {
      select: async (options, opts) => {
        selects.push({ prompt: opts?.prompt ?? '', options });
        const answer = next();
        if (!('select' in answer)) throw new Error('expected a select answer');
        return answer.select;
      },
      input: async (prompt) => {
        inputs.push(prompt);
        const answer = next();
        if (!('input' in answer)) throw new Error('expected an input answer');
        return answer.input;
      },
      wait: <T>(read: Promise<T>): Promise<T> => {
        waited.push(read);
        return read;
      },
    },
    readItems: async (ids) => {
      reads.push(reads.length);
      if (readFailure !== undefined) throw new Error(readFailure);
      return ids !== undefined && ids.length > 0 && deciding !== null ? deciding : current;
    },
    readPhases: async () => phases,
    post: async (commands, notice) => {
      posts.push({ commands, notice });
      if (posts.length === refuseAttempt) throw new Error(SERVER_SENTENCE);
    },
    patientName: 'Marisol Vega',
  };
  return {
    flow,
    selects,
    inputs,
    posts,
    reads,
    waited,
    setItems: (next: SummaryPlanItemPayload[]) => (current = next),
    setDeciding: (next: SummaryPlanItemPayload[]) => (deciding = next),
  };
}

const YES = { select: 'confirm' };
const SERVER_SENTENCE = 'That plan item cannot be accepted.';
const SECOND = item({ plan_item_id: 'i2', target: '30', code: 'D6010', label: 'Implant', fee_cents: 234000, estimate: null });

describe('accepting plan items', () => {
  it('offers only the items whose allowed_actions include accept, numbered, with phase rows and a for all', async () => {
    const done = item({ plan_item_id: 'done', allowed_actions: [], completed_on: '2026-11-01' });
    const accepted = item({ plan_item_id: 'acc', allowed_actions: ['decline'] });
    const { flow, selects } = harness([{ select: 'i1' }, YES], [done, item({}), accepted, SECOND]);
    await runAcceptItems(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['i1', '1', '#14 · D2740 Crown · $1,180 · patient $236'],
        ['i2', '2', '#30 · D6010 Implant · $2,340'],
        ['phase:1', undefined, 'Phase 1 · 2 items · $3,520'],
        ['all', 'a', 'All 2 items'],
      ],
    );
  });

  it('omits phase and all rows when only one item in one phase is offered', async () => {
    const { flow, selects } = harness([{ select: 'i1' }, YES], [item({})]);
    await runAcceptItems(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [['i1', '1', '#14 · D2740 Crown · $1,180 · patient $236']],
    );
  });

  it('orders phase rows by phase number and accepts one phase as one atomic batch with each item shown figures', async () => {
    const ph3 = item({ plan_item_id: 'p3', phase: 3, target: '30', code: 'D6010', label: 'Implant', fee_cents: 269000, estimate: null });
    const ph1a = item({
      plan_item_id: 'p1a',
      phase: 1,
      target: 'UR',
      code: 'D4341',
      label: 'Scaling',
      fee_cents: 24000,
      estimate: { writeoff_cents: 0, insurer_cents: 19200, patient_cents: 4800 },
    });
    const ph1b = item({
      plan_item_id: 'p1b',
      phase: 1,
      target: 'UL',
      code: 'D4341',
      label: 'Scaling',
      fee_cents: 24000,
      estimate: null,
    });
    const ph2 = item({ plan_item_id: 'p2', phase: 2, target: '14', code: 'D2740', label: 'Crown', fee_cents: 145000, estimate: null });
    const { flow, selects, posts } = harness([{ select: 'phase:1' }, YES], [ph3, ph1a, ph2, ph1b]);
    await runAcceptItems(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['p3', '1', '#30 · D6010 Implant · $2,690'],
        ['p1a', '2', 'UR · D4341 Scaling · $240 · patient $48'],
        ['p2', '3', '#14 · D2740 Crown · $1,450'],
        ['p1b', '4', 'UL · D4341 Scaling · $240'],
        ['phase:1', undefined, 'Phase 1 · 2 items · $480'],
        ['phase:2', undefined, 'Phase 2 · 1 item · $1,450'],
        ['phase:3', undefined, 'Phase 3 · 1 item · $2,690'],
        ['all', 'a', 'All 4 items'],
      ],
    );
    assert.equal(selects[1]?.options[0]?.label, 'Accept Phase 1 (2 items, $480, patient $48) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [
          { command: 'accept_plan_item', plan_item_id: 'p1a', expected_fee_cents: 24000, expected_patient_cents: 4800 },
          { command: 'accept_plan_item', plan_item_id: 'p1b', expected_fee_cents: 24000 },
        ],
        notice: 'Accepted Phase 1 (2 items) for Marisol Vega',
      },
    ]);
  });

  it('uses singular item wording when accepting a single-item phase and leaves out patient portion when unestimated', async () => {
    const ph1 = item({ plan_item_id: 'p1', phase: 1, fee_cents: 24000, estimate: null });
    const ph2 = item({ plan_item_id: 'p2', phase: 2, fee_cents: 145000, estimate: null });
    const { flow, selects, posts } = harness([{ select: 'phase:2' }, YES], [ph1, ph2]);
    await runAcceptItems(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Accept Phase 2 (1 item, $1,450) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [{ command: 'accept_plan_item', plan_item_id: 'p2', expected_fee_cents: 145000 }],
        notice: 'Accepted Phase 2 (1 item) for Marisol Vega',
      },
    ]);
  });

  it('posts nothing when confirming a phase accept is cancelled', async () => {
    const ph1 = item({ plan_item_id: 'p1', phase: 1, fee_cents: 24000, estimate: null });
    const ph2 = item({ plan_item_id: 'p2', phase: 2, fee_cents: 145000, estimate: null });
    const { flow, selects, posts } = harness([{ select: 'phase:1' }, { cancel: true }], [ph1, ph2]);
    await assert.rejects(runAcceptItems(flow), MenuCancel);
    assert.equal(selects.length, 2);
    assert.deepEqual(posts, []);
  });

  it('confirms one item with its price and the patient portion, names the patient and posts the accept', async () => {
    const { flow, selects, posts } = harness([{ select: 'i1' }, YES], [item({}), SECOND]);
    await runAcceptItems(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Accept #14 D2740 Crown ($1,180, patient $236) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [{ command: 'accept_plan_item', plan_item_id: 'i1', expected_fee_cents: 118000, expected_patient_cents: 23600 }],
        notice: 'Accepted #14 D2740 Crown for Marisol Vega',
      },
    ]);
  });

  it('leaves the patient portion out of the sentence when the estimate is null', async () => {
    const { flow, selects } = harness([{ select: 'i2' }, YES], [item({}), SECOND]);
    await runAcceptItems(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Accept #30 D6010 Implant ($2,340) for Marisol Vega?');
  });

  it('accepts every offered item after one confirm that totals the price and the portions, in one batch', async () => {
    const { flow, selects, posts } = harness([{ select: 'all' }, YES], [item({}), SECOND]);
    await runAcceptItems(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Accept 2 items ($3,520, patient $236) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [
          { command: 'accept_plan_item', plan_item_id: 'i1', expected_fee_cents: 118000, expected_patient_cents: 23600 },
          { command: 'accept_plan_item', plan_item_id: 'i2', expected_fee_cents: 234000 },
        ],
        notice: 'Accepted 2 items for Marisol Vega',
      },
    ]);
  });

  it('sends no expected figure for an item shown without a fee or an estimate', async () => {
    const unpriced = item({ plan_item_id: 'i4', fee_cents: null, estimate: null });
    const { flow, posts } = harness([{ select: 'all' }, YES], [unpriced, item({})]);
    await runAcceptItems(flow);
    assert.deepEqual(posts[0]?.commands[0], { command: 'accept_plan_item', plan_item_id: 'i4' });
  });

  it('sends only the expected fee when the estimate is null and only the patient portion when the fee is null', async () => {
    const portionOnly = item({ plan_item_id: 'i5', fee_cents: null });
    const { flow, posts } = harness([{ select: 'all' }, YES], [portionOnly, SECOND]);
    await runAcceptItems(flow);
    assert.deepEqual(posts[0]?.commands, [
      { command: 'accept_plan_item', plan_item_id: 'i5', expected_patient_cents: 23600 },
      { command: 'accept_plan_item', plan_item_id: 'i2', expected_fee_cents: 234000 },
    ]);
  });

  it('lets the server refusal of the whole batch reach the caller after exactly one post', async () => {
    const third = item({ plan_item_id: 'i3', target: '22', estimate: null });
    const { flow, posts } = harness([{ select: 'all' }, YES], [item({}), SECOND, third], 1);
    await assert.rejects(runAcceptItems(flow), (error: unknown) => error instanceof Error && error.message === SERVER_SENTENCE);
    assert.equal(posts.length, 1);
    assert.deepEqual(
      posts[0]?.commands.map((command) => command.command === 'accept_plan_item' && command.plan_item_id),
      ['i1', 'i2', 'i3'],
    );
  });

  it('builds the options and the confirm total from a read made when the flow starts, not from an earlier one', async () => {
    const stale = [item({}), SECOND, item({ plan_item_id: 'i3', target: '22', fee_cents: 50000, estimate: null })];
    const fresh = [SECOND, stale[2]];
    const { flow, selects, reads, setItems } = harness([{ select: 'all' }, YES, { select: 'all' }, YES], stale);
    await runAcceptItems(flow);
    setItems(fresh);
    await runAcceptItems(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Accept 3 items ($4,020, patient $236) for Marisol Vega?');
    assert.deepEqual(selects[2]?.options.map((option) => option.label), [
      '#30 · D6010 Implant · $2,340',
      '#22 · D2740 Crown · $500',
      'Phase 1 · 2 items · $2,840',
      'All 2 items',
    ]);
    assert.equal(selects[3]?.options[0]?.label, 'Accept 2 items ($2,840) for Marisol Vega?');
    assert.deepEqual(reads, [0, 1, 2, 3]);
  });

  it('shows the read failure and posts nothing when the read at the start fails', async () => {
    const { flow, selects, posts } = harness([], [item({})], undefined, 'The plan could not be read.');
    await assert.rejects(runAcceptItems(flow), (error: unknown) => error instanceof Error && error.message === 'The plan could not be read.');
    assert.deepEqual(selects, []);
    assert.deepEqual(posts, []);
  });

  it('refuses with a sentence when nothing is offered and posts nothing', async () => {
    const { flow, posts } = harness([], [item({ allowed_actions: [], completed_on: '2026-11-01' })]);
    await assert.rejects(runAcceptItems(flow), (error: unknown) => error instanceof PlanRefused && error.message === NOTHING_TO_ACCEPT);
    assert.deepEqual(posts, []);
  });

  it('posts nothing when the confirm is cancelled', async () => {
    const { flow, posts } = harness([{ select: 'i1' }, { cancel: true }], [item({}), SECOND]);
    await assert.rejects(runAcceptItems(flow), MenuCancel);
    assert.deepEqual(posts, []);
  });
});

describe('declining a plan item', () => {
  it('asks the item, the reason and the follow-up, confirms with the price and posts them', async () => {
    const { flow, selects, inputs, posts } = harness(
      [{ select: 'i1' }, { input: ' finances ' }, { input: '2027-03-15' }, YES],
      [item({}), SECOND],
    );
    await runDeclineItem(flow);
    assert.deepEqual(inputs, ['Reason', 'Follow up']);
    assert.equal(selects[1]?.options[0]?.label, 'Decline #14 D2740 Crown ($1,180, patient $236) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [
          {
            command: 'decline_plan_item',
            plan_item_id: 'i1',
            reason: 'finances',
            follow_up_on: '2027-03-15',
            expected_fee_cents: 118000, expected_patient_cents: 23600,
          },
        ],
        notice: 'Declined #14 D2740 Crown for Marisol Vega',
      },
    ]);
  });

  it('sends neither reason nor follow-up when Enter skips both', async () => {
    const { flow, posts } = harness([{ select: 'i2' }, { input: '' }, { input: '' }, YES], [SECOND]);
    await runDeclineItem(flow);
    assert.deepEqual(posts.map((post) => post.commands), [[{ command: 'decline_plan_item', plan_item_id: 'i2', expected_fee_cents: 234000 }]]);
  });

  it('refuses a follow-up that is not a date before the confirm and posts nothing', async () => {
    const { flow, posts } = harness([{ select: 'i2' }, { input: '' }, { input: 'March' }], [SECOND]);
    await assert.rejects(runDeclineItem(flow), (error: unknown) => error instanceof PlanRefused && error.message === FOLLOW_UP_REFUSAL);
    assert.deepEqual(posts, []);
  });

  it('shows the read failure and posts nothing when the read at the start fails', async () => {
    const { flow, selects, posts } = harness([], [SECOND], undefined, 'The plan could not be read.');
    await assert.rejects(runDeclineItem(flow), (error: unknown) => error instanceof Error && error.message === 'The plan could not be read.');
    assert.deepEqual(selects, []);
    assert.deepEqual(posts, []);
  });

  it('does not offer an item whose allowed_actions lack decline', async () => {
    const { flow } = harness([], [item({ allowed_actions: ['accept'] })]);
    await assert.rejects(runDeclineItem(flow), (error: unknown) => error instanceof PlanRefused && error.message === NOTHING_TO_DECLINE);
  });

  it('offers phase rows ordered by phase number and all, asks reason and follow-up once, and declines a phase atomically', async () => {
    const ph1 = item({ plan_item_id: 'p1', phase: 1, fee_cents: 48000, estimate: null });
    const ph3a = item({
      plan_item_id: 'p3a',
      phase: 3,
      target: '30',
      code: 'DEMO-EXT',
      label: 'Extraction',
      fee_cents: 21000,
      estimate: { writeoff_cents: 0, insurer_cents: 16000, patient_cents: 5000 },
    });
    const ph3b = item({
      plan_item_id: 'p3b',
      phase: 3,
      target: '31',
      code: 'DEMO-RCT',
      label: 'Root canal',
      fee_cents: 73250,
      estimate: null,
    });
    const { flow, selects, inputs, posts } = harness(
      [{ select: 'phase:3' }, { input: ' budget next year ' }, { input: '2027-06-15' }, YES],
      [ph3a, ph1, ph3b],
    );
    await runDeclineItem(flow);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['p3a', '1', '#30 · DEMO-EXT Extraction · $210 · patient $50'],
        ['p1', '2', '#14 · D2740 Crown · $480'],
        ['p3b', '3', '#31 · DEMO-RCT Root canal · $732.50'],
        ['phase:1', undefined, 'Phase 1 · 1 item · $480'],
        ['phase:3', undefined, 'Phase 3 · 2 items · $942.50'],
        ['all', 'a', 'All 3 items'],
      ],
    );
    assert.deepEqual(inputs, ['Reason', 'Follow up']);
    assert.equal(selects[1]?.options[0]?.label, 'Decline Phase 3 (2 items, $942.50, patient $50) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [
          {
            command: 'decline_plan_item',
            plan_item_id: 'p3a',
            reason: 'budget next year',
            follow_up_on: '2027-06-15',
            expected_fee_cents: 21000,
            expected_patient_cents: 5000,
          },
          {
            command: 'decline_plan_item',
            plan_item_id: 'p3b',
            reason: 'budget next year',
            follow_up_on: '2027-06-15',
            expected_fee_cents: 73250,
          },
        ],
        notice: 'Declined Phase 3 (2 items) for Marisol Vega',
      },
    ]);
  });

  it('declines every offered item atomically when all is chosen', async () => {
    const { flow, selects, inputs, posts } = harness(
      [{ select: 'all' }, { input: '' }, { input: '' }, YES],
      [item({}), SECOND],
    );
    await runDeclineItem(flow);
    assert.deepEqual(inputs, ['Reason', 'Follow up']);
    assert.equal(selects[1]?.options[0]?.label, 'Decline 2 items ($3,520, patient $236) for Marisol Vega?');
    assert.deepEqual(posts, [
      {
        commands: [
          { command: 'decline_plan_item', plan_item_id: 'i1', expected_fee_cents: 118000, expected_patient_cents: 23600 },
          { command: 'decline_plan_item', plan_item_id: 'i2', expected_fee_cents: 234000 },
        ],
        notice: 'Declined 2 items for Marisol Vega',
      },
    ]);
  });

  it('refuses an invalid follow-up date when declining a phase before confirm and posts nothing', async () => {
    const ph1 = item({ plan_item_id: 'p1', phase: 1, fee_cents: 48000, estimate: null });
    const ph2 = item({ plan_item_id: 'p2', phase: 2, fee_cents: 145000, estimate: null });
    const { flow, selects, posts } = harness(
      [{ select: 'phase:2' }, { input: 'later' }, { input: 'next-june' }],
      [ph1, ph2],
    );
    await assert.rejects(runDeclineItem(flow), (error: unknown) => error instanceof PlanRefused && error.message === FOLLOW_UP_REFUSAL);
    assert.equal(selects.length, 1);
    assert.deepEqual(posts, []);
  });

  it('posts nothing when cancelling confirm on a phase decline', async () => {
    const ph1 = item({ plan_item_id: 'p1', phase: 1, fee_cents: 48000, estimate: null });
    const ph2 = item({ plan_item_id: 'p2', phase: 2, fee_cents: 145000, estimate: null });
    const { flow, selects, posts } = harness(
      [{ select: 'phase:2' }, { input: 'later' }, { input: '2027-06-15' }, { cancel: true }],
      [ph1, ph2],
    );
    await assert.rejects(runDeclineItem(flow), MenuCancel);
    assert.equal(selects.length, 2);
    assert.deepEqual(posts, []);
  });
});

describe('plan decision reads', () => {
  it('reads the items through wait for accept and for decline', async () => {
    const accept = harness([{ cancel: true }], [item({})]);
    await assert.rejects(runAcceptItems(accept.flow), MenuCancel);
    const decline = harness([{ cancel: true }], [item({})]);
    await assert.rejects(runDeclineItem(decline.flow), MenuCancel);
    assert.deepEqual([accept.reads.length, accept.waited.length, decline.reads.length, decline.waited.length], [1, 1, 1, 1]);
  });
});

const RETAINER = item({
  plan_item_id: 'i-retainer',
  target: '20',
  code: 'DEMO-RET',
  label: 'Bridge retainer',
  fee_cents: 105000,
  estimate: { writeoff_cents: 0, insurer_cents: 80000, patient_cents: 25000 },
  allowed_actions: ['accept', 'decline', 'refer'],
});
const EXTRACTION = item({
  plan_item_id: 'i-extract',
  target: '32',
  code: 'DEMO-EXT',
  label: 'Extraction',
  fee_cents: 21000,
  estimate: null,
  allowed_actions: ['accept', 'decline', 'unrefer'],
});
const COMPLETED = item({
  plan_item_id: 'i-done',
  target: '21',
  code: 'DEMO-PON',
  label: 'Pontic',
  fee_cents: 98000,
  estimate: { writeoff_cents: 0, insurer_cents: 74400, patient_cents: 23600 },
  allowed_actions: [],
  completed_on: '2026-11-03',
  status: 'accepted',
});
const DECLINED_ONLY = item({
  plan_item_id: 'i-declined',
  target: '22',
  code: 'DEMO-RET',
  label: 'Bridge retainer',
  fee_cents: 105000,
  estimate: { writeoff_cents: 0, insurer_cents: 80000, patient_cents: 25000 },
  allowed_actions: ['decline'],
  status: 'accepted',
});
const BOTH = item({
  plan_item_id: 'i-both',
  target: '19',
  code: 'DEMO-BOTH',
  label: 'Both actions',
  fee_cents: 50000,
  estimate: null,
  allowed_actions: ['refer', 'unrefer'],
});
const COMPLETED_SENTENCE = 'That plan item is already completed.';

describe('referring a plan item', () => {
  it('offers only items whose allowed_actions include refer or unrefer, numbered, with no all row', async () => {
    const { flow, selects } = harness([{ cancel: true }], [RETAINER, DECLINED_ONLY, EXTRACTION, COMPLETED]);
    await assert.rejects(runReferItem(flow), MenuCancel);
    assert.deepEqual(selects, [{
      prompt: PROMPT_PICK_TO_REFER,
      options: [
        { id: 'i-retainer', label: '#20 · DEMO-RET Bridge retainer · $1,050 · patient $250', key: '1', glyph: 'rows' },
        { id: 'i-extract', label: '#32 · DEMO-EXT Extraction · $210', key: '2', glyph: 'rows' },
      ],
    }]);
  });

  it('marks the chosen item referred and names it in the confirm and the toast', async () => {
    const { flow, selects, posts } = harness([{ select: 'i-retainer' }, YES], [EXTRACTION, RETAINER, COMPLETED]);
    await runReferItem(flow);
    assert.equal(selects[1]?.prompt, PROMPT_REFER);
    assert.equal(selects[1]?.options[0]?.label, 'Mark #20 DEMO-RET Bridge retainer ($1,050, patient $250) referred for Marisol Vega?');
    assert.deepEqual(posts, [{
      commands: [{ command: 'set_plan_item_referred', plan_item_id: 'i-retainer', referred: true }],
      notice: 'Marked #20 DEMO-RET Bridge retainer referred for Marisol Vega',
    }]);
  });

  it('clears the referred mark when the item offers unrefer', async () => {
    const { flow, selects, posts } = harness([{ select: 'i-extract' }, YES], [RETAINER, EXTRACTION]);
    await runReferItem(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Clear the referred mark on #32 DEMO-EXT Extraction ($210) for Marisol Vega?');
    assert.deepEqual(posts, [{
      commands: [{ command: 'set_plan_item_referred', plan_item_id: 'i-extract', referred: false }],
      notice: 'Cleared the referred mark on #32 DEMO-EXT Extraction for Marisol Vega',
    }]);
  });

  it('clears the mark when an item lists both refer and unrefer', async () => {
    const { flow, posts } = harness([{ select: 'i-both' }, YES], [BOTH, RETAINER]);
    await runReferItem(flow);
    assert.deepEqual(posts[0]?.commands, [{ command: 'set_plan_item_referred', plan_item_id: 'i-both', referred: false }]);
  });

  it('shows the server sentence when the item was completed after it was offered', async () => {
    const { flow } = harness([{ select: 'i-retainer' }, YES], [RETAINER], 1);
    flow.post = async () => {
      throw new Error(COMPLETED_SENTENCE);
    };
    await assert.rejects(runReferItem(flow), (error: unknown) => error instanceof Error && error.message === COMPLETED_SENTENCE);
  });

  it('ends with the empty sentence and posts nothing when no item can be referred', async () => {
    const { flow, posts } = harness([], [DECLINED_ONLY, COMPLETED]);
    await assert.rejects(runReferItem(flow), (error: unknown) => error instanceof PlanRefused && error.message === NOTHING_TO_REFER);
    assert.deepEqual(posts, []);
  });

  it('reads the items through wait', async () => {
    const { flow, reads, waited } = harness([{ cancel: true }], [RETAINER]);
    await assert.rejects(runReferItem(flow), MenuCancel);
    assert.deepEqual([reads.length, waited.length], [1, 1]);
  });

  it('stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [RETAINER, EXTRACTION]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runReferItem(flow), () => posts, 'Refer');
  });
});

describe('held keys stop before a write', () => {
  it('accept stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [item({}), SECOND]);
    const guard = guardedMenu();
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runAcceptItems(flow), () => posts, 'Accept');
  });

  it('decline stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [item({}), SECOND]);
    const guard = guardedMenu({}, { 'Follow up': '2026-12-01' });
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runDeclineItem(flow), () => posts, 'Decline');
  });
});

describe('the confirm sentence on the figures of the items the request does not decide', () => {
  const BASIS = { kind: 'estimate', note: '' } as const;
  const figure = (patient_cents: number) => ({ writeoff_cents: 0, insurer_cents: 0, patient_cents });
  const picked = (patient: number) => item({ plan_item_id: 'pick', target: '20', estimate: figure(patient), estimate_basis: BASIS });
  const other = (id: string, patient: number, overrides: Partial<SummaryPlanItemPayload> = {}) =>
    item({ plan_item_id: id, target: id, estimate: figure(patient), estimate_basis: BASIS, ...overrides });
  const sentenceOf = async (run: typeof runAcceptItems, before: SummaryPlanItemPayload[], after: SummaryPlanItemPayload[]) => {
    const reasons = run === runDeclineItem ? [{ input: '' }, { input: '' }] : [];
    const { flow, selects, setDeciding } = harness([{ select: 'pick' }, ...reasons, YES], before);
    setDeciding(after);
    await run(flow);
    return selects.at(-1)?.options[0]?.label;
  };

  it('says the others rise by the summed change of the open items the request does not decide on an accept', async () => {
    const before = [picked(25000), other('a', 23600), other('b', 29400)];
    const after = [picked(25000), other('a', 28000), other('b', 105000)];
    assert.equal(
      await sentenceOf(runAcceptItems, before, after),
      'Accept #20 D2740 Crown ($1,180, patient $250) for Marisol Vega? Other items rise by $800.',
    );
  });

  it('adds nothing when rises and falls among the others cancel out', async () => {
    const before = [picked(25000), other('a', 10000), other('b', 10000)];
    const after = [picked(25000), other('a', 15000), other('b', 5000)];
    assert.equal(await sentenceOf(runAcceptItems, before, after), 'Accept #20 D2740 Crown ($1,180, patient $250) for Marisol Vega?');
  });

  it('counts only open items that the request does not decide', async () => {
    const closed = [
      other('declined', 1000, { status: 'declined', decision: { decision: 'declined', reason: null, follow_up_on: null, decided_on: '2026-11-01' } }),
      other('referred', 1000, { allowed_actions: ['accept', 'unrefer'] }),
      other('completed', 1000, { completed_on: '2026-11-01', allowed_actions: [] }),
    ];
    const moved = [
      picked(25000),
      ...closed.map((entry) => ({ ...entry, estimate: figure(9000) })),
    ];
    assert.equal(
      await sentenceOf(runAcceptItems, [picked(10000), ...closed], moved),
      'Accept #20 D2740 Crown ($1,180, patient $250) for Marisol Vega?',
    );
  });

  it('adds nothing when any other open item has its figure withheld in either read', async () => {
    const shown = [picked(25000), other('a', 10000), other('b', 10000)];
    const movedAfter = [picked(25000), other('a', 15000), other('b', 20000)];
    const withheldBefore = [picked(25000), other('a', 10000), other('b', 10000, { estimate_basis: null })];
    const withheldAfter = [picked(25000), other('a', 15000), other('b', 20000, { estimate_basis: null })];
    const sentence = 'Accept #20 D2740 Crown ($1,180, patient $250) for Marisol Vega?';
    assert.equal(await sentenceOf(runAcceptItems, withheldBefore, movedAfter), sentence);
    assert.equal(await sentenceOf(runAcceptItems, shown, withheldAfter), sentence);
  });

  it('skips an item that is missing from the read before the pick', async () => {
    const before = [picked(25000), other('a', 10000)];
    const after = [picked(25000), other('a', 12000), other('new', 5000)];
    assert.equal(
      await sentenceOf(runAcceptItems, before, after),
      'Accept #20 D2740 Crown ($1,180, patient $250) for Marisol Vega? Other items rise by $20.',
    );
  });

  it('says the same on a batch and counts none of the picked items as others', async () => {
    const first = item({ plan_item_id: 'p1', target: '20', estimate: figure(25000), estimate_basis: BASIS });
    const second = item({ plan_item_id: 'p2', target: '22', estimate: figure(29400), estimate_basis: BASIS });
    const bystander = other('a', 23600, { allowed_actions: ['decline'] });
    const { flow, selects, setDeciding } = harness([{ select: 'all' }, YES], [first, second, bystander]);
    setDeciding([
      { ...first, estimate: figure(25000) },
      { ...second, estimate: figure(105000) },
      { ...bystander, estimate: figure(28000) },
    ]);
    await runAcceptItems(flow);
    assert.equal(
      selects[1]?.options[0]?.label,
      'Accept 2 items ($2,360, patient $1,300) for Marisol Vega? Other items rise by $44.',
    );
  });
});

describe('dating plan phases', () => {
  const PHASES: SummaryPlanPhasePayload[] = [
    { phase: 1, fee_cents: 98000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null },
    { phase: 2, fee_cents: 118000, target_on: '2027-03-01', writeoff_cents: null, insurer_cents: null, patient_cents: null },
    { phase: 10, fee_cents: 5000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null },
  ];

  it('offers each plan phase keyed by its number up to 9, with its heading and current target', async () => {
    const { flow, selects } = harness([{ select: '2' }, { input: '2027-01-15' }, YES], [], undefined, undefined, PHASES);
    await runPhaseTarget(flow);
    assert.equal(selects[0]?.prompt, PROMPT_PICK_PHASE);
    assert.deepEqual(
      selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['1', '1', 'Phase 1 · $980'],
        ['2', '2', 'Phase 2 · $1,180 · target Mar 1, 2027'],
        ['10', undefined, 'Phase 10 · $50'],
      ],
    );
  });

  it('sets the typed date on the chosen phase and names it in the confirm and the toast', async () => {
    const { flow, selects, inputs, posts } = harness([{ select: '2' }, { input: ' 2027-01-15 ' }, YES], [], undefined, undefined, PHASES);
    await runPhaseTarget(flow);
    assert.deepEqual(inputs, [PROMPT_PHASE_TARGET]);
    assert.equal(selects[1]?.prompt, PROMPT_PHASE_DATE);
    assert.equal(selects[1]?.options[0]?.label, 'Set the phase 2 target to Jan 15, 2027 for Marisol Vega?');
    assert.deepEqual(posts, [{
      commands: [{ command: 'set_plan_phase_target', phase: 2, target_on: '2027-01-15' }],
      notice: 'Set the phase 2 target to Jan 15, 2027 for Marisol Vega',
    }]);
  });

  it('clears the target of the chosen phase when the date is left empty', async () => {
    const { flow, selects, posts } = harness([{ select: '2' }, { input: '' }, YES], [], undefined, undefined, PHASES);
    await runPhaseTarget(flow);
    assert.equal(selects[1]?.options[0]?.label, 'Clear the phase 2 target for Marisol Vega?');
    assert.deepEqual(posts, [{
      commands: [{ command: 'set_plan_phase_target', phase: 2 }],
      notice: 'Cleared the phase 2 target for Marisol Vega',
    }]);
  });

  it('refuses a date that is not YYYY-MM-DD before the confirm and posts nothing', async () => {
    const { flow, selects, posts } = harness([{ select: '1' }, { input: '2027-02-30' }], [], undefined, undefined, PHASES);
    await assert.rejects(runPhaseTarget(flow), (error: unknown) => error instanceof PlanRefused && error.message === TARGET_DATE_REFUSAL);
    assert.equal(selects.length, 1);
    assert.deepEqual(posts, []);
  });

  it('stops at its confirm with nothing posted', async () => {
    const { flow, posts } = harness([], [], undefined, undefined, PHASES);
    const guard = guardedMenu({}, { [PROMPT_PHASE_TARGET]: '2027-01-15' });
    Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
    await assertStopsBeforeWrites(guard, () => runPhaseTarget(flow), () => posts, PROMPT_PHASE_DATE);
  });

  it('says there is no phase to date when the chart has no plan phase', async () => {
    const { flow, selects } = harness([], [], undefined, undefined, []);
    await assert.rejects(runPhaseTarget(flow), (error: unknown) => error instanceof PlanRefused && error.message === NOTHING_TO_DATE);
    assert.deepEqual(selects, []);
  });
});
