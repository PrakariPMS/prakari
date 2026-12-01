import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { toothContextRows } from '../chart/contextRows.ts';
import { allowedActions, type ProbeQueue } from '../chart/probeQueue.ts';
import { parse, type CodeInfo, type CodeLookup, type QuickLineContext } from '../chart/quickLine.ts';
import { lint, rows } from './model.ts';
import {
  chartHandlers,
  chartLeaves,
  chartMenuSteps,
  chartQuickLine,
  chartRegistry,
  chartViewRegistry,
  HISTORY,
  FLOW_ROWS,
  NOTE,
  LAB,
  PLAN_ACCEPT,
  IMAGE,
  PERIO_CARRY,
  PERIO_EXAM_ERROR,
  PERIO_FINISH,
  PERIO_REVISE,
  PERIO_STAGE,
  PLAN_DECLINE,
  PLAN_REFER,
  PROBE_DISCARD,
  PROBE_SEND,
  PROBE_SIGN_IN,
  PROBE_UNSAVED,
  RECORD,
} from './chart.ts';

const codes: CodeLookup = {
  forKey(key): CodeInfo {
    if (key === 'amalgam' || key === 'resin') {
      return { id: `ph-${key}`, label: key, treatmentArea: 'surface', surfaceCount: null };
    }
    return { id: `ph-${key}`, label: key, treatmentArea: 'tooth', surfaceCount: null };
  },
  byNumber: () => null,
};

function lineOf(route: string, teeth: readonly number[], surfaces: string, grade = ''): string {
  const built = chartQuickLine(route, teeth, surfaces, grade);
  assert.ok('line' in built, JSON.stringify(built));
  return built.line;
}

function lineContext(perioTab: boolean): QuickLineContext {
  return {
    selection: [],
    perioTab,
    chartId: 'chart-1',
    today: '2026-11-03',
    providerId: 'prov-1',
    officeId: 'office-1',
    codeEdition: 'ph-edition',
    codes,
  };
}

describe('chart command menu', () => {
  it('the chart registry passes lint', () => {
    assert.deepEqual(lint(chartRegistry, chartHandlers(), []), []);
  });

  it('a selected tooth skips the tooth target and missing is one step', () => {
    assert.deepEqual(chartMenuSteps('record.missing', [28]), ['Missing']);
    assert.equal(lineOf('record.missing', [28], ''), '28 missing');
    assert.deepEqual(chartMenuSteps('record.missing', []), ['Missing', 'Tooth']);
    assert.deepEqual(chartQuickLine('record.missing', [], ''), { reason: 'Select a tooth or type its number.' });
    assert.deepEqual(chartMenuSteps('record.condition.caries', [2]), ['Condition', 'Caries', 'Surfaces']);
    assert.deepEqual(chartMenuSteps('record.condition.caries', []), ['Condition', 'Caries', 'Surfaces', 'Tooth']);
  });

  it('chart rows dim without chart.record', () => {
    const open = rows(chartRegistry, RECORD, { permissions: ['chart.record', 'chart.view', 'plan.write', 'schedule.view'], screen: 'chart', hasPerioExam: true }, chartHandlers());
    const shut = rows(chartRegistry, RECORD, { permissions: [], screen: 'chart' }, chartHandlers());
    assert.ok(open.length > 0);
    assert.ok(open.every((row) => row.dimmed === false));
    assert.deepEqual(
      shut.map((row) => row.id),
      open.map((row) => row.id),
    );
    assert.ok(shut.filter((row) => !FLOW_ROWS.has(row.id)).every((row) => row.dimmed === true && row.permission === 'chart.record'));
  });

  it('the note rows are w Write, s Sign and c Correct and each names the permission it needs', () => {
    const open = rows(chartRegistry, NOTE, { permissions: ['note.write', 'note.sign'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      open.map((row) => [row.key, row.label, row.dimmed]),
      [
        ['w', 'Write', false],
        ['s', 'Sign', false],
        ['c', 'Correct', false],
      ],
    );
    const writer = rows(chartRegistry, NOTE, { permissions: ['note.write'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      writer.map((row) => [row.label, row.dimmed, row.permission]),
      [
        ['Write', false, undefined],
        ['Sign', true, 'note.sign'],
        ['Correct', false, undefined],
      ],
    );
  });

  it('a user without note.write sees Write and Correct disabled and naming note.write, and Sign naming note.sign', () => {
    const none = rows(chartRegistry, NOTE, { permissions: [], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      none.map((row) => [row.label, row.dimmed, row.permission]),
      [
        ['Write', true, 'note.write'],
        ['Sign', true, 'note.sign'],
        ['Correct', true, 'note.write'],
      ],
    );
    const signer = rows(chartRegistry, NOTE, { permissions: ['note.sign'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      signer.map((row) => [row.label, row.dimmed]),
      [
        ['Write', true],
        ['Sign', false],
        ['Correct', true],
      ],
    );
  });

  it('r a Accept and r d Decline sit under Record, need plan.write and dim without it', () => {
    const held = rows(chartRegistry, RECORD, { permissions: ['plan.write'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      held.filter((row) => row.id === PLAN_ACCEPT || row.id === PLAN_DECLINE).map((row) => [row.key, row.label, row.dimmed]),
      [
        ['a', 'Accept', false],
        ['d', 'Decline', false],
      ],
    );
    const recorder = rows(chartRegistry, RECORD, { permissions: ['chart.record'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      recorder.filter((row) => row.id === PLAN_ACCEPT || row.id === PLAN_DECLINE).map((row) => [row.label, row.dimmed, row.permission]),
      [
        ['Accept', true, 'plan.write'],
        ['Decline', true, 'plan.write'],
      ],
    );
  });

  it('r k Lab case holds s Send, a At lab, h Shipped, r Received, i Lab invoice and v Seat visit, all need chart.record and dim without it, and the menu is hidden on the perio chart', () => {
    const recorder = { permissions: ['chart.record'], screen: 'chart' };
    const open = rows(chartRegistry, LAB, recorder, chartHandlers());
    assert.deepEqual(
      open.map((row) => [row.key, row.label, row.dimmed]),
      [
        ['s', 'Send', false],
        ['a', 'At lab', false],
        ['h', 'Shipped', false],
        ['r', 'Received', false],
        ['i', 'Lab invoice', false],
        ['v', 'Seat visit', false],
      ],
    );
    const shut = rows(chartRegistry, LAB, { permissions: [], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      shut.map((row) => [row.label, row.dimmed, row.permission]),
      [
        ['Send', true, 'chart.record'],
        ['At lab', true, 'chart.record'],
        ['Shipped', true, 'chart.record'],
        ['Received', true, 'chart.record'],
        ['Lab invoice', true, 'chart.record'],
        ['Seat visit', true, 'chart.record'],
      ],
    );
    const top = (screen: string) => rows(chartRegistry, RECORD, { permissions: ['chart.record'], screen }, chartHandlers());
    assert.equal(top('chart').find((row) => row.id === LAB)?.key, 'k');
    assert.equal(top('perio').some((row) => row.id === LAB), false);
  });

  it('the history rows are a Allergy, m Medication, n No known allergies, r Reviewed, s Patient acknowledgment, v Vitals, f Risk flag, t Premed taken, e Ended, c Correct and x Entered in error', () => {
    const open = rows(chartRegistry, HISTORY, { permissions: ['chart.record'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      open.map((row) => [row.key, row.label, row.dimmed]),
      [
        ['a', 'Allergy', false],
        ['m', 'Medication', false],
        ['n', 'No known allergies', false],
        ['r', 'Reviewed', false],
        ['s', 'Patient acknowledgment', false],
        ['v', 'Vitals', false],
        ['f', 'Risk flag', false],
        ['t', 'Premed taken', false],
        ['e', 'Ended', false],
        ['c', 'Correct', false],
        ['x', 'Entered in error', false],
      ],
    );
  });

  it('a user without chart.record sees every history row disabled and naming chart.record', () => {
    const none = rows(chartRegistry, HISTORY, { permissions: ['note.write'], screen: 'chart' }, chartHandlers());
    assert.deepEqual(
      none.map((row) => [row.label, row.dimmed, row.permission]),
      [
        ['Allergy', true, 'chart.record'],
        ['Medication', true, 'chart.record'],
        ['No known allergies', true, 'chart.record'],
        ['Reviewed', true, 'chart.record'],
        ['Patient acknowledgment', true, 'chart.record'],
        ['Vitals', true, 'chart.record'],
        ['Risk flag', true, 'chart.record'],
        ['Premed taken', true, 'chart.record'],
        ['Ended', true, 'chart.record'],
        ['Correct', true, 'chart.record'],
        ['Entered in error', true, 'chart.record'],
      ],
    );
  });

  it('r j Refer sits under Record, needs plan.write and dims without it, and the tooth menu leaves it out', () => {
    const offered = { screen: 'chart', planItemActions: [['refer']] };
    const held = rows(chartRegistry, RECORD, { permissions: ['plan.write'], ...offered }, chartHandlers());
    assert.deepEqual(
      held.filter((row) => row.id === PLAN_REFER).map((row) => [row.key, row.label, row.dimmed]),
      [['j', 'Refer', false]],
    );
    const recorder = rows(chartRegistry, RECORD, { permissions: ['chart.record'], ...offered }, chartHandlers());
    assert.deepEqual(
      recorder.filter((row) => row.id === PLAN_REFER).map((row) => [row.key, row.label, row.dimmed, row.permission]),
      [['j', 'Refer', true, 'plan.write']],
    );
    const tooth = toothContextRows('28', ['chart.record', 'plan.write'], () => true).map((row) => row.id);
    assert.equal(tooth.includes(PLAN_REFER), false);
  });

  it('the Refer row is absent from the Record menu when no plan item offers refer or unrefer, and the tooth menu leaves it out', () => {
    const decisions = (planItemActions?: readonly (readonly string[])[]) =>
      rows(
        chartRegistry,
        RECORD,
        { permissions: ['plan.write', 'chart.record'], screen: 'chart', ...(planItemActions === undefined ? {} : { planItemActions }) },
        chartHandlers(),
      ).filter((row) => row.id === PLAN_ACCEPT || row.id === PLAN_DECLINE || row.id === PLAN_REFER);
    const acceptAndDecline = [
      ['a', 'Accept', PLAN_ACCEPT],
      ['d', 'Decline', PLAN_DECLINE],
    ];
    for (const planItemActions of [undefined, [], [[]], [['accept', 'decline'], []]] as const) {
      const listed = decisions(planItemActions);
      assert.deepEqual(
        listed.map((row) => [row.key, row.label, row.id]),
        acceptAndDecline,
        JSON.stringify(planItemActions ?? null),
      );
      assert.equal(listed.some((row) => row.key === 'j' || row.label === 'Refer'), false);
    }
    const tooth = toothContextRows('14', ['chart.record', 'plan.write'], () => true);
    assert.equal(tooth.some((row) => row.id === PLAN_REFER || row.label === 'Refer'), false);
    assert.equal(tooth.length > 0, true);
  });

  it('the Record menu shows j Refer when a plan item offers refer or unrefer', () => {
    const shown = (planItemActions: readonly (readonly string[])[], permissions = ['plan.write']) => {
      const listed = rows(chartRegistry, RECORD, { permissions, screen: 'chart', planItemActions }, chartHandlers());
      return {
        refer: listed.filter((row) => row.id === PLAN_REFER).map((row) => [row.key, row.label, row.dimmed, row.permission ?? null]),
        jCount: listed.filter((row) => row.key === 'j').length,
        decisions: listed.filter((row) => row.id === PLAN_ACCEPT || row.id === PLAN_DECLINE).map((row) => [row.key, row.label]),
      };
    };
    assert.deepEqual(shown([['refer']]).refer, [['j', 'Refer', false, null]]);
    assert.equal(shown([['refer']]).jCount, 1);
    assert.deepEqual(shown([['refer']]).decisions, [
      ['a', 'Accept'],
      ['d', 'Decline'],
    ]);
    assert.deepEqual(shown([['unrefer']]).refer, [['j', 'Refer', false, null]]);
    assert.equal(shown([['unrefer']]).jCount, 1);
    assert.deepEqual(shown([[], ['accept', 'decline'], ['refer', 'unrefer']]).refer, [['j', 'Refer', false, null]]);
    assert.deepEqual(shown([['unrefer']], ['chart.record']).refer, [['j', 'Refer', true, 'plan.write']]);
    const tooth = toothContextRows('20', ['chart.record', 'plan.write'], () => true);
    assert.equal(tooth.some((row) => row.id === PLAN_REFER || row.label === 'Refer'), false);
  });

  it('the tooth menu lists the same rows as the chart menu', () => {
    const menuRows = rows(
      chartRegistry,
      RECORD,
      { permissions: ['chart.record'], screen: 'chart', teeth: [28], planItemActions: [['refer']] },
      chartHandlers(),
    );
    assert.deepEqual(
      toothContextRows('28', ['chart.record'], () => true).map((row) => ({ id: row.id, label: row.label })),
      menuRows.filter((row) => !FLOW_ROWS.has(row.id)).map((row) => ({ id: row.id, label: row.label })),
    );
    assert.deepEqual(
      menuRows.map((row) => row.label),
      ['Missing', 'Missing reason', 'Condition', 'Existing', 'Plan', 'Note', 'History', 'Accept', 'Decline', 'Refer', 'Phase date', 'Alternatives', 'Lab case', 'Specialist referral', 'Stage and grade', 'Image', 'Prescription'],
    );
  });

  it('the tooth context menu never lists the accept and decline rows', () => {
    const listed = toothContextRows('28', ['chart.record', 'plan.write'], () => true).map((row) => row.id);
    assert.equal(listed.includes(PLAN_ACCEPT), false);
    assert.equal(listed.includes(PLAN_DECLINE), false);
    assert.equal(listed.length > 0, true);
  });

  it('r o Mobility and r f Furcation show on the perio tab only, ask for the grade and build the typed line', () => {
    const perio = rows(chartRegistry, RECORD, { permissions: ['chart.record'], screen: 'perio', teeth: [30] }, chartHandlers());
    assert.deepEqual(
      perio.filter((row) => row.label === 'Mobility' || row.label === 'Furcation').map((row) => [row.key, row.label, row.dimmed]),
      [
        ['o', 'Mobility', false],
        ['f', 'Furcation', false],
      ],
    );
    const chart = rows(chartRegistry, RECORD, { permissions: ['chart.record'], screen: 'chart', teeth: [30] }, chartHandlers());
    assert.equal(chart.some((row) => row.label === 'Mobility' || row.label === 'Furcation'), false);
    assert.equal(lineOf('record.mobility', [30, 31], '', '1'), '30-31 mob 1');
    assert.equal(lineOf('record.furcation', [30], '', '3'), '30 bm furc 3');
    assert.deepEqual(chartMenuSteps('record.mobility', [30]), ['Mobility', 'Mobility']);
    assert.deepEqual(chartMenuSteps('record.furcation', []), ['Furcation', 'Furcation', 'Tooth']);
    assert.deepEqual(chartQuickLine('record.mobility', [30], ''), { reason: 'Choose the grade.' });
  });

  it('r g Stage and grade needs chart.record and chart.view, is disabled with the no-exam sentence, and shows on both tabs', () => {
    const stage = (permissions: string[], hasPerioExam: boolean, screen = 'chart') =>
      rows(chartRegistry, RECORD, { permissions, screen, hasPerioExam }, chartHandlers()).find((row) => row.id === PERIO_STAGE);
    const open = stage(['chart.record', 'chart.view'], true);
    assert.deepEqual([open?.key, open?.label, open?.dimmed, open?.disabled], ['g', 'Stage and grade', false, undefined]);
    assert.equal(stage(['chart.record', 'chart.view'], true, 'perio')?.dimmed, false);
    const noExam = stage(['chart.record', 'chart.view'], false);
    assert.deepEqual([noExam?.disabled, noExam?.reason], [true, 'No perio exam to stage.']);
    const newExam = rows(chartRegistry, RECORD, { permissions: ['chart.record', 'chart.view'], screen: 'perio', hasPerioExam: true, perioNewExam: true }, chartHandlers()).find((row) => row.id === PERIO_STAGE);
    assert.deepEqual([newExam?.key, newExam?.disabled, newExam?.reason], ['g', undefined, undefined]);
    const chartWhileNew = rows(chartRegistry, RECORD, { permissions: ['chart.record', 'chart.view'], screen: 'chart', hasPerioExam: true, perioNewExam: true }, chartHandlers()).find((row) => row.id === PERIO_STAGE);
    assert.equal(chartWhileNew?.disabled, undefined);
    assert.equal(stage(['chart.record'], true)?.dimmed, true);
    assert.equal(stage(['chart.view'], true)?.dimmed, true);
  });

  it('r s Finish exam shows on the perio tab only, needs chart.record and chart.view, and is disabled with the no-exam sentence', () => {
    const finish = (permissions: string[], hasPerioExam: boolean, screen = 'perio') =>
      rows(chartRegistry, RECORD, { permissions, screen, hasPerioExam }, chartHandlers()).find((row) => row.id === PERIO_FINISH);
    const held = ['chart.record', 'chart.view'];
    const open = finish(held, true);
    assert.deepEqual([open?.key, open?.label, open?.dimmed, open?.disabled], ['s', 'Finish exam', false, undefined]);
    assert.equal(finish(held, true, 'chart'), undefined);
    const firstExam = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: false, perioNewExam: true }, chartHandlers()).find((row) => row.id === PERIO_FINISH);
    assert.deepEqual([firstExam?.disabled, firstExam?.reason], [true, 'No perio exam to finish.']);
    const newExam = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: true, perioNewExam: true }, chartHandlers()).find((row) => row.id === PERIO_FINISH);
    assert.deepEqual([newExam?.disabled, newExam?.reason], [true, 'No perio exam to finish.']);
    const shown = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: true, perioNewExam: false }, chartHandlers()).find((row) => row.id === PERIO_FINISH);
    assert.equal(shown?.disabled, undefined);
    const lacksRecord = finish(['chart.view'], true);
    assert.deepEqual([lacksRecord?.dimmed, lacksRecord?.permission], [true, 'chart.record']);
    const lacksView = finish(['chart.record'], true);
    assert.deepEqual([lacksView?.dimmed, lacksView?.permission], [true, 'chart.view']);
  });

  it('r u Unsaved readings lists only the rows the probe queue allows in its state, on both tabs, and nothing while idle or sending', () => {
    const entry = { key: 'k', preview: 'p', commands: [] };
    const queues: Record<string, ProbeQueue> = {
      idle: { state: 'idle', entries: [] },
      sending: { state: 'sending', entries: [entry] },
      held_no_answer: { state: 'held_no_answer', entries: [entry] },
      held_signed_out: { state: 'held_signed_out', entries: [entry] },
    };
    const listed = (queue: ProbeQueue, screen: string) => {
      const ctx = { permissions: ['chart.record'], screen, probeActions: allowedActions(queue) };
      return {
        root: rows(chartRegistry, RECORD, ctx, chartHandlers()).find((row) => row.id === PROBE_UNSAVED),
        children: rows(chartRegistry, PROBE_UNSAVED, ctx, chartHandlers()).map((row) => [row.id, row.key, row.label]),
      };
    };
    for (const screen of ['chart', 'perio']) {
      assert.equal(listed(queues.idle, screen).root, undefined);
      assert.equal(listed(queues.sending, screen).root, undefined);
      const noAnswer = listed(queues.held_no_answer, screen);
      assert.deepEqual([noAnswer.root?.key, noAnswer.root?.label], ['u', 'Unsaved readings']);
      assert.deepEqual(noAnswer.children, [
        [PROBE_SEND, 's', 'Send again'],
        [PROBE_DISCARD, 'd', 'Discard'],
      ]);
      const signedOut = listed(queues.held_signed_out, screen);
      assert.deepEqual([signedOut.root?.key, signedOut.root?.label], ['u', 'Unsaved readings']);
      assert.deepEqual(signedOut.children, [[PROBE_SIGN_IN, 'i', 'Sign in again']]);
    }
  });

  it('r t Carry forward last exam shows on the perio tab on New exam only, needs chart.record and chart.view, and is disabled with the no-earlier-exam sentence', () => {
    const carry = (permissions: string[], context: { perioNewExam?: boolean; perioCarryable?: boolean }, screen = 'perio') =>
      rows(chartRegistry, RECORD, { permissions, screen, ...context }, chartHandlers()).find((row) => row.id === PERIO_CARRY);
    const held = ['chart.record', 'chart.view'];
    const open = carry(held, { perioNewExam: true, perioCarryable: true });
    assert.deepEqual([open?.key, open?.label, open?.dimmed, open?.disabled], ['t', 'Carry forward last exam', false, undefined]);
    assert.equal(carry(held, { perioNewExam: true, perioCarryable: true }, 'chart'), undefined);
    assert.equal(carry(held, { perioNewExam: false, perioCarryable: true }), undefined);
    assert.equal(carry(held, { perioCarryable: true }), undefined);
    const noEarlier = carry(held, { perioNewExam: true, perioCarryable: false });
    assert.deepEqual([noEarlier?.disabled, noEarlier?.reason], [true, 'No earlier exam to carry forward.']);
    const lacksRecord = carry(['chart.view'], { perioNewExam: true, perioCarryable: true });
    assert.deepEqual([lacksRecord?.dimmed, lacksRecord?.permission], [true, 'chart.record']);
    const lacksView = carry(['chart.record'], { perioNewExam: true, perioCarryable: true });
    assert.deepEqual([lacksView?.dimmed, lacksView?.permission], [true, 'chart.view']);
  });

  it('r v Revise perio values and r x Exam entered in error show on the perio tab only, need chart.correct_own and chart.view, and are disabled with no exam', () => {
    const row = (id: string, permissions: string[], hasPerioExam: boolean, screen = 'perio') =>
      rows(chartRegistry, RECORD, { permissions, screen, hasPerioExam }, chartHandlers()).find((item) => item.id === id);
    const held = ['chart.correct_own', 'chart.view'];
    for (const [id, key, label, reason] of [
      [PERIO_REVISE, 'v', 'Revise perio values', 'No perio exam to revise.'],
      [PERIO_EXAM_ERROR, 'x', 'Exam entered in error', 'No perio exam to mark.'],
    ]) {
      const open = row(id, held, true);
      assert.deepEqual([open?.key, open?.label, open?.dimmed, open?.disabled], [key, label, false, undefined]);
      assert.equal(row(id, held, true, 'chart'), undefined);
      const firstExam = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: false, perioNewExam: true }, chartHandlers()).find((item) => item.id === id);
      assert.deepEqual([firstExam?.disabled, firstExam?.reason], [true, reason]);
      const newExam = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: true, perioNewExam: true }, chartHandlers()).find((item) => item.id === id);
      assert.deepEqual([newExam?.disabled, newExam?.reason], [true, reason]);
      const shown = rows(chartRegistry, RECORD, { permissions: held, screen: 'perio', hasPerioExam: true, perioNewExam: false }, chartHandlers()).find((item) => item.id === id);
      assert.equal(shown?.disabled, undefined);
      const lacksCorrect = row(id, ['chart.view'], true);
      assert.deepEqual([lacksCorrect?.dimmed, lacksCorrect?.permission], [true, 'chart.correct_own']);
      const lacksView = row(id, ['chart.correct_own'], true);
      assert.deepEqual([lacksView?.dimmed, lacksView?.permission], [true, 'chart.view']);
    }
  });

  it('r i Image needs chart.record and chart.view anywhere and schedule.view at the office, naming the first one missing', () => {
    const image = (permissions: string[], officePermissions: string[] = permissions, screen = 'chart') =>
      rows(chartRegistry, RECORD, { permissions, officePermissions, screen }, chartHandlers()).find((row) => row.id === IMAGE);
    const all = ['chart.record', 'chart.view', 'schedule.view'];
    const open = image(all);
    assert.deepEqual([open?.key, open?.label, open?.dimmed], ['i', 'Image', false]);
    assert.equal(image(all, all, 'perio')?.dimmed, false);
    assert.deepEqual([image(['chart.view', 'schedule.view'])?.dimmed, image(['chart.view', 'schedule.view'])?.permission], [true, 'chart.record']);
    assert.deepEqual([image(['chart.record', 'schedule.view'])?.dimmed, image(['chart.record', 'schedule.view'])?.permission], [true, 'chart.view']);
    const elsewhere = image(all, ['chart.record', 'chart.view']);
    assert.deepEqual([elsewhere?.dimmed, elsewhere?.permission], [true, 'schedule.view']);
  });

  it('the tooth context menu never lists the stage row', () => {
    const listed = toothContextRows('28', ['chart.record', 'chart.view'], () => true).map((row) => row.id);
    assert.equal(listed.includes(PERIO_STAGE), false);
  });

  it('every chart leaf builds a quick line the parser accepts', () => {
    for (const [route, leaf] of Object.entries(chartLeaves)) {
      const teeth = leaf.span ? [20, 21, 22] : leaf.grade !== null ? [30] : [28];
      const surfaces = leaf.surfaces ? 'MOD' : '';
      const line = lineOf(route, teeth, surfaces, leaf.grade !== null ? '2' : '');
      const result = parse(line, lineContext(leaf.perio));
      assert.equal(result.ok, true, `${route} ${line} ${JSON.stringify(result)}`);
    }
  });

  it('selecting teeth 20 and 22 and the typed span plan the same bridge', () => {
    const teeth = [20, 22];
    const handlers = chartHandlers();
    const menuContext = { permissions: ['chart.record'], screen: 'chart', teeth };
    let route = RECORD;
    for (const label of ['Plan', 'Bridge', 'PFM', 'High noble']) {
      const listed = rows(chartRegistry, route, menuContext, handlers);
      const hit = listed.find((row) => row.label === label);
      assert.ok(hit, label);
      route = hit.id;
    }
    const line = lineOf(route, teeth, '');
    assert.equal(line, '20-22 b pfm high-noble');
    const menu = parse(line, lineContext(false));
    const typed = parse('20-22 b pfm high-noble', lineContext(false));
    const selected = parse('b pfm high-noble', { ...lineContext(false), selection: teeth });
    assert.equal(menu.ok, true, JSON.stringify(menu));
    assert.equal(typed.ok, true, JSON.stringify(typed));
    assert.equal(selected.ok, true, JSON.stringify(selected));
    if (!menu.ok || !typed.ok || !selected.ok) return;
    assert.deepEqual(menu.commands, typed.commands);
    assert.deepEqual(menu.commands, selected.commands);
  });

  it('missing on teeth 20 and 22 records those two teeth', () => {
    const line = lineOf('record.missing', [20, 22], '');
    assert.equal(line, '20 22 missing');
    const result = parse(line, lineContext(false));
    assert.equal(result.ok, true, JSON.stringify(result));
  });

  it('a gapped or cross-arch bridge selection explains why it cannot be planned', () => {
    assert.deepEqual(chartQuickLine('record.plan.bridge.gold', [20, 22, 24], ''), {
      reason: 'A bridge takes a span like 3-7.',
    });
    assert.deepEqual(chartQuickLine('record.plan.bridge.gold', [16, 18], ''), {
      reason: 'A bridge spans one arch.',
    });
    assert.deepEqual(chartQuickLine('record.plan.bridge.gold', [20], ''), {
      reason: 'A bridge needs a span, for example 3-5.',
    });
    assert.deepEqual(chartQuickLine('record.plan.bridge.gold', [20, 21], ''), {
      reason: 'A bridge needs at least one pontic between its retainers.',
    });
    assert.deepEqual(chartQuickLine('record.condition.caries', [2], ''), { reason: 'Choose the surfaces.' });
  });
});


it('missing reason rows match their typed payloads', () => {
  for (const [reason, word] of [
    ['extracted', 'extracted'],
    ['congenital', 'congenital'],
    ['exfoliated', 'exfoliated'],
    ['unknown', 'unknown'],
    ['periodontal', 'perio'],
    ['caries', 'decay'],
    ['trauma', 'trauma'],
  ]) {
    const menu = parse(lineOf(`record.missing_reason.${reason}`, [28], ''), lineContext(false));
    const typed = parse(`m 28 ${word}`, lineContext(false));
    assert.ok(menu.ok && typed.ok);
    assert.deepEqual(menu.commands, typed.commands);
  }
});

it('r m r lists each reason on its key and records the reason it names', () => {
  const listed = rows(chartRegistry, 'record.missing_reason', { permissions: ['chart.record'], screen: 'chart' }, chartHandlers());
  assert.deepEqual(
    listed.map((row) => [row.key, row.label]),
    [
      ['e', 'Extracted'],
      ['c', 'Congenital'],
      ['x', 'Exfoliated'],
      ['u', 'Unknown'],
      ['p', 'Periodontal'],
      ['d', 'Decay'],
      ['t', 'Trauma'],
    ],
  );
  for (const [reason, expected] of [
    ['periodontal', 'periodontal'],
    ['caries', 'caries'],
    ['trauma', 'trauma'],
  ]) {
    const parsed = parse(lineOf(`record.missing_reason.${reason}`, [28], ''), lineContext(false));
    assert.ok(parsed.ok);
    const [command] = parsed.commands;
    assert.ok(command?.command === 'record_finding');
    assert.equal(command.input.missing_reason, expected);
    assert.equal(command.input.finding_type, 'missing');
  }
});

describe('staging evidence row', () => {
  const registry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const rowOf = (context: { screen: string; permissions: string[]; hasPerioExam?: boolean; perioNewExam?: boolean }) =>
    rows(registry, 'view', context, chartHandlers()).find((row) => row.id === 'view.staging_evidence');

  it('v g is listed on both tabs with its label and needs chart.view', () => {
    for (const screen of ['chart', 'perio']) {
      const open = rowOf({ screen, permissions: ['chart.view'], hasPerioExam: true });
      assert.deepEqual([open?.key, open?.label, open?.dimmed, open?.disabled], ['g', 'Staging evidence', false, undefined], screen);
    }
    const lacks = rowOf({ screen: 'chart', permissions: [], hasPerioExam: true });
    assert.deepEqual([lacks?.dimmed, lacks?.permission], [true, 'chart.view']);
  });

  it('is disabled with the no-exam sentence when the chart has no perio exam', () => {
    for (const screen of ['chart', 'perio']) {
      const none = rowOf({ screen, permissions: ['chart.view'], hasPerioExam: false });
      assert.deepEqual([none?.disabled, none?.reason], [true, 'No perio exam.'], screen);
    }
    const newExam = rowOf({ screen: 'perio', permissions: ['chart.view'], hasPerioExam: true, perioNewExam: true });
    assert.deepEqual([newExam?.disabled, newExam?.reason], [undefined, undefined]);
    const chartWhileNew = rowOf({ screen: 'chart', permissions: ['chart.view'], hasPerioExam: true, perioNewExam: true });
    assert.equal(chartWhileNew?.disabled, undefined);
  });
});

it('region rows skip teeth and match their typed payloads', () => {
  for (const token of ['ur', 'ul', 'll', 'lr', 'upper', 'lower', 's1', 's2', 's3', 's4', 's5', 's6']) {
    const route = `record.plan.scaling.${token}`;
    assert.deepEqual(chartMenuSteps(route, []), ['Plan', 'Scaling', chartRegistry[route]?.label]);
    const menu = parse(lineOf(route, [], ''), lineContext(false));
    const typed = parse(`p ${token} scal`, lineContext(false));
    assert.ok(menu.ok && typed.ok);
    assert.deepEqual(menu.commands, typed.commands);
  }
});

describe('tooth card row', () => {
  const registry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const listed = (ctx: { screen: string; teeth?: number[]; permissions?: string[] }) =>
    rows(registry, 'view', { permissions: ['chart.view'], ...ctx }, chartHandlers()).map((row) => row.id);

  it('is listed on the chart when exactly one tooth is selected', () => {
    assert.ok(listed({ screen: 'chart', teeth: [14] }).includes('view.tooth'));
    assert.equal(chartViewRegistry['view.tooth']?.key, 'c');
    assert.equal(chartViewRegistry['view.tooth']?.label, 'Tooth card');
  });

  it('is hidden with no tooth, with two teeth, and on the perio tab', () => {
    assert.equal(listed({ screen: 'chart', teeth: [] }).includes('view.tooth'), false);
    assert.equal(listed({ screen: 'chart' }).includes('view.tooth'), false);
    assert.equal(listed({ screen: 'chart', teeth: [14, 15] }).includes('view.tooth'), false);
    assert.equal(listed({ screen: 'perio', teeth: [14] }).includes('view.tooth'), false);
  });

  it('is dimmed naming chart.view when the user lacks it', () => {
    const [row] = rows(registry, 'view', { permissions: [], screen: 'chart', teeth: [14] }, chartHandlers()).filter(
      (candidate) => candidate.id === 'view.tooth',
    );
    assert.deepEqual([row?.dimmed, row?.permission], [true, 'chart.view']);
  });
});

describe('perio probe preference rows', () => {
  type Context = { screen: string; perioSkipImplants?: boolean; perioAlternateRecession?: boolean };
  const registry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const rowOf = (id: string, context: Context) =>
    rows(registry, 'view', { permissions: [], ...context }, chartHandlers()).find((row) => row.id === id);

  it('v i and v r are listed on the perio tab only, with their labels, and need no permission', () => {
    const skip = rowOf('view.skip_implants', { screen: 'perio' });
    const alternate = rowOf('view.alternate_recession', { screen: 'perio' });
    assert.deepEqual([skip?.key, skip?.label, skip?.dimmed], ['i', 'Skip implants when probing', false]);
    assert.deepEqual([alternate?.key, alternate?.label, alternate?.dimmed], ['r', 'Alternate depth and recession', false]);
    assert.equal(rowOf('view.skip_implants', { screen: 'chart' }), undefined);
    assert.equal(rowOf('view.alternate_recession', { screen: 'chart' }), undefined);
  });

  it('each row is checked by its own preference only', () => {
    const state = (context: Context) => [
      rowOf('view.skip_implants', context)?.checked,
      rowOf('view.alternate_recession', context)?.checked,
    ];
    assert.deepEqual(state({ screen: 'perio' }), [false, false]);
    assert.deepEqual(state({ screen: 'perio', perioSkipImplants: true }), [true, false]);
    assert.deepEqual(state({ screen: 'perio', perioAlternateRecession: true }), [false, true]);
  });
});

describe('compare with previous exam row', () => {
  type Context = { screen: string; permissions?: string[]; hasPerioExam?: boolean; perioNewExam?: boolean; perioComparing?: boolean };
  const registry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const viewRows = (context: Context) =>
    rows(registry, 'view', { permissions: ['chart.view'], ...context }, chartHandlers());
  const rowOf = (context: Context) => viewRows(context).find((row) => row.id === 'view.compare');

  it('answers every context with its own listing, dimming, disabling, reason and checked state', () => {
    const table: Array<[string, Context, unknown[] | undefined]> = [
      ['perio tab, exam, off', { screen: 'perio', hasPerioExam: true, perioNewExam: false }, ['m', 'Compare with previous exam', false, undefined, undefined, false]],
      ['perio tab, exam, on', { screen: 'perio', hasPerioExam: true, perioComparing: true }, ['m', 'Compare with previous exam', false, undefined, undefined, true]],
      ['perio tab, first exam', { screen: 'perio', hasPerioExam: false, perioNewExam: true }, ['m', 'Compare with previous exam', false, true, 'No perio exam to compare.', false]],
      ['perio tab, New exam, summary has an exam', { screen: 'perio', hasPerioExam: true, perioNewExam: true }, ['m', 'Compare with previous exam', false, true, 'No perio exam to compare.', false]],
      ['perio tab, no chart.view', { screen: 'perio', hasPerioExam: true, permissions: [] }, ['m', 'Compare with previous exam', true, undefined, undefined, false]],
      ['odontogram tab', { screen: 'chart', hasPerioExam: true }, undefined],
    ];
    for (const [name, context, expected] of table) {
      const row = rowOf(context);
      const actual = row && [row.key, row.label, row.dimmed, row.disabled, row.reason, row.checked];
      assert.deepEqual(actual, expected, name);
    }
  });

  it('names chart.view as the permission it dims on', () => {
    assert.equal(rowOf({ screen: 'perio', hasPerioExam: true, permissions: [] })?.permission, 'chart.view');
  });

  it('takes a View key no other perio-tab row takes', () => {
    const keys = viewRows({ screen: 'perio', hasPerioExam: true, perioComparing: false }).map((row) => row.key);
    assert.equal(keys.filter((key) => key === 'm').length, 1);
    assert.equal(new Set(keys).size, keys.length);
  });
});

describe('print exam report row', () => {
  type Context = { screen: string; permissions?: string[]; hasPerioExam?: boolean; perioNewExam?: boolean };
  const registry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const viewRows = (context: Context) =>
    rows(registry, 'view', { permissions: ['chart.view'], ...context }, chartHandlers());
  const rowOf = (context: Context) => viewRows(context).find((row) => row.id === 'view.print_exam');

  it('answers every context with its own listing, dimming, disabling and reason', () => {
    const table: Array<[string, Context, unknown[] | undefined]> = [
      ['perio tab, exam', { screen: 'perio', hasPerioExam: true, perioNewExam: false }, ['x', 'Print exam report', false, undefined, undefined, 'view_print_exam']],
      ['perio tab, first exam', { screen: 'perio', hasPerioExam: false, perioNewExam: true }, ['x', 'Print exam report', false, true, 'No perio exam to print.', 'view_print_exam']],
      ['perio tab, New exam, summary has an exam', { screen: 'perio', hasPerioExam: true, perioNewExam: true }, ['x', 'Print exam report', false, true, 'No perio exam to print.', 'view_print_exam']],
      ['perio tab, no chart.view', { screen: 'perio', hasPerioExam: true, permissions: [] }, ['x', 'Print exam report', true, undefined, undefined, 'view_print_exam']],
      ['odontogram tab', { screen: 'chart', hasPerioExam: true }, undefined],
    ];
    for (const [name, context, expected] of table) {
      const row = rowOf(context);
      const actual = row && [row.key, row.label, row.dimmed, row.disabled, row.reason, chartViewRegistry['view.print_exam']?.run];
      assert.deepEqual(actual, expected, name);
    }
  });

  it('names chart.view as the permission it dims on and takes a View key no other perio-tab row takes', () => {
    assert.equal(rowOf({ screen: 'perio', hasPerioExam: true, permissions: [] })?.permission, 'chart.view');
    const keys = viewRows({ screen: 'perio', hasPerioExam: true }).map((row) => row.key);
    assert.equal(keys.filter((key) => key === 'x').length, 1);
    assert.equal(new Set(keys).size, keys.length);
  });
});

describe('shown-exam perio rows while a reading is held', () => {
  const permissions = ['chart.record', 'chart.view', 'chart.correct_own'];
  const viewRegistry = { view: { key: 'v', glyph: 'eye', label: 'View' }, ...chartViewRegistry };
  const heldNoAnswer = ['retry', 'discard'];
  const heldSignedOut = ['sign_in'];
  const recordRows = [
    [PERIO_FINISH, 's', 'Finish exam', 'No perio exam to finish.'],
    [PERIO_REVISE, 'v', 'Revise perio values', 'No perio exam to revise.'],
    [PERIO_EXAM_ERROR, 'x', 'Exam entered in error', 'No perio exam to mark.'],
  ] as const;
  const viewRows = [
    ['view.compare', 'm', 'Compare with previous exam', 'No perio exam to compare.'],
    ['view.print_exam', 'x', 'Print exam report', 'No perio exam to print.'],
  ] as const;

  function listed(id: string, context: { hasPerioExam: boolean; perioNewExam: boolean; probeActions?: readonly string[] }) {
    const menu = id.startsWith('view.') ? rows(viewRegistry, 'view', { permissions, screen: 'perio', ...context }, chartHandlers()) : rows(chartRegistry, RECORD, { permissions, screen: 'perio', ...context }, chartHandlers());
    return menu.find((row) => row.id === id);
  }

  function expectDisabled(id: string, key: string, label: string, reason: string, context: { hasPerioExam: boolean; perioNewExam: boolean; probeActions?: readonly string[] }, name: string) {
    const row = listed(id, context);
    assert.deepEqual([row?.key, row?.label, row?.disabled, row?.reason], [key, label, true, reason], name);
  }

  function expectEnabled(id: string, key: string, label: string, context: { hasPerioExam: boolean; perioNewExam: boolean; probeActions?: readonly string[] }, name: string) {
    const row = listed(id, context);
    assert.deepEqual([row?.key, row?.label, row?.disabled, row?.reason], [key, label, undefined, undefined], name);
  }

  it('enables Finish, Revise and Exam entered in error when a reading is held on a first exam or the New exam view, disables them with their reasons when nothing is held, and keeps Compare and Print disabled whenever no exam is shown', () => {
    const firstHeld = { hasPerioExam: false, perioNewExam: true, probeActions: heldNoAnswer };
    const firstSignedOut = { hasPerioExam: false, perioNewExam: true, probeActions: heldSignedOut };
    const firstIdle = { hasPerioExam: false, perioNewExam: true, probeActions: [] as string[] };
    const newExamHeld = { hasPerioExam: true, perioNewExam: true, probeActions: heldNoAnswer };
    const newExamSignedOut = { hasPerioExam: true, perioNewExam: true, probeActions: heldSignedOut };
    const newExamIdle = { hasPerioExam: true, perioNewExam: true, probeActions: [] as string[] };
    const shownHeld = { hasPerioExam: true, perioNewExam: false, probeActions: heldNoAnswer };
    const shownIdle = { hasPerioExam: true, perioNewExam: false, probeActions: [] as string[] };
    for (const [id, key, label, reason] of recordRows) {
      expectDisabled(id, key, label, reason, firstIdle, `${id} first exam idle`);
      expectEnabled(id, key, label, firstHeld, `${id} first exam held`);
      expectEnabled(id, key, label, firstSignedOut, `${id} first exam signed out`);
      expectDisabled(id, key, label, reason, newExamIdle, `${id} new exam idle`);
      expectEnabled(id, key, label, newExamHeld, `${id} new exam held`);
      expectEnabled(id, key, label, newExamSignedOut, `${id} new exam signed out`);
      expectEnabled(id, key, label, shownHeld, `${id} shown held`);
      expectEnabled(id, key, label, shownIdle, `${id} shown idle`);
    }
    for (const [id, key, label, reason] of viewRows) {
      expectDisabled(id, key, label, reason, firstIdle, `${id} first exam idle`);
      expectDisabled(id, key, label, reason, firstHeld, `${id} first exam held`);
      expectDisabled(id, key, label, reason, firstSignedOut, `${id} first exam signed out`);
      expectDisabled(id, key, label, reason, newExamIdle, `${id} new exam idle`);
      expectDisabled(id, key, label, reason, newExamHeld, `${id} new exam held`);
      expectDisabled(id, key, label, reason, newExamSignedOut, `${id} new exam signed out`);
      expectEnabled(id, key, label, shownHeld, `${id} shown held`);
      expectEnabled(id, key, label, shownIdle, `${id} shown idle`);
    }
  });
});
