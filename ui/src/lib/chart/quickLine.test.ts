import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { CODE_NOT_IN_FORCE_MESSAGE, carriesVisitLink, codeNotInForceBlock, firstEffectiveByCode, missingToothHint, parse, perioReportPreview, presenceMarkCodeIds, probeJumpOf } from './quickLine.ts';
import { repeatOnSelection } from './repeat.ts';
import type {
  AnatomicalTargetInput,
  CodeInfo,
  CodeLookup,
  CoreCommand,
  EntryRef,
  Material,
  AlloyGrade,
  ParseResult,
  PerioEntry,
  PerioSite,
  PlannedItem,
  QuickLineContext,
  RecordedFinding,
} from './quickLine.ts';

const codes: CodeLookup = {
  forKey(key, shape) {
    const n = Math.min(Math.max(shape.surfaceCount, 1), 4);
    const tooth = (id: string, label: string): CodeInfo => ({ id, label, treatmentArea: 'tooth', surfaceCount: null });
    switch (key) {
      case 'resin':
        return { id: `ph-resin-${n}`, label: `resin ${n}`, treatmentArea: 'surface', surfaceCount: n };
      case 'amalgam':
        return { id: `ph-amalgam-${n}`, label: `amalgam ${n}`, treatmentArea: 'surface', surfaceCount: n };
      case 'crown':
        return tooth('ph-crown', 'crown');
      case 'root_canal':
        return tooth(`ph-rc-${shape.toothClass ?? 'molar'}`, 'root canal');
      case 'extraction':
        return tooth('ph-extraction', 'extraction');
      case 'sealant':
        return tooth('ph-sealant', 'sealant');
      case 'implant':
        return tooth('ph-implant', 'implant');
      case 'bridge_retainer':
        return tooth('ph-retainer', 'retainer');
      case 'bridge_pontic':
        return tooth('ph-pontic', 'pontic');
      case 'scaling':
        return { id: 'ph-scaling', label: 'scaling', treatmentArea: 'quadrant', surfaceCount: null };
      case 'prophy':
        return { id: 'ph-prophy', label: 'prophy', treatmentArea: 'mouth', surfaceCount: null };
    }
  },
  byNumber(word) {
    return word === 'x9999' ? { id: 'ph-x9999', label: 'x9999', treatmentArea: 'tooth', surfaceCount: null } : null;
  },
};

const CHART = 'chart-1';
const TODAY = '2026-11-06';

function ctx(over: Partial<QuickLineContext> = {}): QuickLineContext {
  return {
    selection: [],
    perioTab: false,
    chartId: CHART,
    today: TODAY,
    providerId: 'prov-1',
    officeId: 'office-1',
    codeEdition: 'ph-edition',
    codes,
    ...over,
  };
}

const tooth = (n: number, surfaces: string | null = null): AnatomicalTargetInput => ({
  numbering_system: 'universal',
  tooth: String(n),
  surfaces,
  region_kind: null,
  region: null,
});

const region = (kind: string, name: string | null): AnatomicalTargetInput => ({
  numbering_system: null,
  tooth: null,
  surfaces: null,
  region_kind: kind,
  region: name,
});

function finding(type: RecordedFinding['finding_type'], target: AnatomicalTargetInput, extra: Partial<RecordedFinding> = {}): CoreCommand {
  return {
    command: 'record_finding',
    input: { chart_id: CHART, finding_type: type, observed_on: TODAY, target, material: null, alloy: null, label: null, missing_reason: null, ...extra },
  };
}

function planItems(...items: Array<Partial<PlannedItem> & { procedure_code_id: string; target: AnatomicalTargetInput | null }>): CoreCommand {
  return { command: 'plan_items', items: items.map((i) => ({ phase: 1, material: null, alloy: null, ...i })) };
}

function ok(input: string, c: QuickLineContext = ctx()) {
  const r = parse(input, c);
  assert.equal(r.ok, true, `expected "${input}" to parse, got ${JSON.stringify(r)}`);
  if (!r.ok) throw new Error('unreachable');
  return r;
}

function errors(input: string, c: QuickLineContext = ctx()): string[] {
  const r = parse(input, c);
  assert.equal(r.ok, false, `expected "${input}" to fail, got ${JSON.stringify(r)}`);
  if (r.ok) throw new Error('unreachable');
  return r.errors.map((e) => e.code);
}

function stripWarn(r: ParseResult) {
  return r.ok ? { state: r.state, commands: r.commands, preview: r.preview } : r;
}

describe('chart entry table', () => {
  it('14 mod r: plan resin MOD on #14, and a different surface count picks a different code', () => {
    const r = ok('14 mod r');
    assert.equal(r.state, 'plan');
    assert.equal(r.preview, 'Plan resin MOD #14');
    assert.deepEqual(r.commands, [planItems({ procedure_code_id: 'ph-resin-3', target: tooth(14, 'MOD') })]);
    assert.deepEqual(r.warnings, []);
    assert.deepEqual(ok('14 mo r').commands, [planItems({ procedure_code_id: 'ph-resin-2', target: tooth(14, 'MO') })]);
  });

  it('28 missing is the same result as m 28', () => {
    assert.deepEqual(stripWarn(parse('28 missing', ctx())), stripWarn(parse('m 28', ctx())));
    assert.deepEqual(ok('m 28').commands, [finding('missing', tooth(28))]);
    assert.equal(ok('m 28').preview, 'Missing #28');
  });

  it('3-5 b: plan bridge, retainers 3 and 5, pontic 4, as one command', () => {
    const r = ok('3-5 b');
    assert.equal(r.commands.length, 1);
    assert.deepEqual(r.commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(3) },
        { procedure_code_id: 'ph-pontic', target: tooth(4) },
        { procedure_code_id: 'ph-retainer', target: tooth(5) },
      ),
    ]);
    assert.equal(r.preview, 'Plan bridge: retainers #3, #5, pontic #4');
  });

  it('3,5,7 b is refused because a bridge takes a span', () => {
    for (const line of ['3,5,7 b', 'e 3,5,7 b']) {
      const r = parse(line, ctx());
      assert.equal(r.ok, false, line);
      if (r.ok) return;
      assert.deepEqual(
        r.errors.map((e) => [e.code, e.message]),
        [['bridge_takes_span', 'A bridge takes a span like 3-7.']],
        line,
      );
    }
  });

  it('3-7 b plans one bridge, retainers at the ends and a pontic on every tooth between', () => {
    const r = ok('3-7 b');
    assert.equal(r.commands.length, 1);
    assert.deepEqual(r.commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(3) },
        { procedure_code_id: 'ph-pontic', target: tooth(4) },
        { procedure_code_id: 'ph-pontic', target: tooth(5) },
        { procedure_code_id: 'ph-pontic', target: tooth(6) },
        { procedure_code_id: 'ph-retainer', target: tooth(7) },
      ),
    ]);
  });

  it('a bare b on a selection of 3, 5 and 7 is refused because a bridge takes a span', () => {
    const r = parse('b', ctx({ selection: [3, 5, 7] }));
    assert.equal(r.ok, false);
    if (r.ok) return;
    assert.deepEqual(
      r.errors.map((e) => [e.code, e.message]),
      [['bridge_takes_span', 'A bridge takes a span like 3-7.']],
    );
  });

  it('a bare b on a contiguous selection of 3 through 7 plans one bridge, retainers on 3 and 7 and pontics on 4 to 6', () => {
    const r = ok('b', ctx({ selection: [3, 4, 5, 6, 7] }));
    assert.equal(r.commands.length, 1);
    assert.deepEqual(r.commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(3) },
        { procedure_code_id: 'ph-pontic', target: tooth(4) },
        { procedure_code_id: 'ph-pontic', target: tooth(5) },
        { procedure_code_id: 'ph-pontic', target: tooth(6) },
        { procedure_code_id: 'ph-retainer', target: tooth(7) },
      ),
    ]);
  });

  it('a selection of 3 and 7 plus b plans one bridge, retainers on the ends and pontics on 4, 5 and 6', () => {
    const r = ok('b', ctx({ selection: [3, 7] }));
    assert.equal(r.commands.length, 1);
    assert.deepEqual(r.commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(3) },
        { procedure_code_id: 'ph-pontic', target: tooth(4) },
        { procedure_code_id: 'ph-pontic', target: tooth(5) },
        { procedure_code_id: 'ph-pontic', target: tooth(6) },
        { procedure_code_id: 'ph-retainer', target: tooth(7) },
      ),
    ]);
  });

  it('a selection of 19 and 22 plus b plans one lower-arch bridge between those ends', () => {
    const r = ok('b', ctx({ selection: [22, 19] }));
    assert.equal(r.commands.length, 1);
    assert.deepEqual(r.commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(19) },
        { procedure_code_id: 'ph-pontic', target: tooth(20) },
        { procedure_code_id: 'ph-pontic', target: tooth(21) },
        { procedure_code_id: 'ph-retainer', target: tooth(22) },
      ),
    ]);
  });

  it('a selection of 3 and 30 plus b is refused because the bridge crosses arches', () => {
    const r = parse('b', ctx({ selection: [3, 30] }));
    assert.equal(r.ok, false);
    if (r.ok) return;
    assert.deepEqual(
      r.errors.map((e) => [e.code, e.message]),
      [['bridge_one_arch', 'A bridge spans one arch.']],
    );
  });

  it('a selection of adjacent teeth 3 and 4 plus b still needs a pontic', () => {
    assert.deepEqual(errors('b', ctx({ selection: [3, 4] })), ['bridge_needs_pontic']);
  });

  it('typed 3,7 b is still refused because a bridge takes a span', () => {
    assert.deepEqual(errors('3,7 b'), ['bridge_takes_span']);
    assert.deepEqual(errors('3, 7 b'), ['bridge_takes_span']);
  });

  it('e b on a selection of 3 and 7 records an existing bridge with retainers on the ends and pontics between', () => {
    assert.deepEqual(ok('e b', ctx({ selection: [7, 3] })).commands, [
      finding('existing_bridge_retainer', tooth(3)),
      finding('existing_pontic', tooth(4)),
      finding('existing_pontic', tooth(5)),
      finding('existing_pontic', tooth(6)),
      finding('existing_bridge_retainer', tooth(7)),
    ]);
  });

  it('e 19 crown gold: existing gold crown on #19', () => {
    const r = ok('e 19 crown gold');
    assert.deepEqual(r.commands, [finding('existing_crown', tooth(19), { material: 'gold' })]);
    assert.equal(r.preview, 'Existing gold crown #19');
  });

  it('c 30 do caries: caries OD on #30', () => {
    const r = ok('c 30 do caries');
    assert.deepEqual(r.commands, [finding('caries', tooth(30, 'OD'))]);
    assert.equal(r.preview, 'Caries OD #30');
  });

  it('m 1 2 16 17: four teeth missing, one record each, with an optional reason', () => {
    const r = ok('m 1 2 16 17');
    assert.deepEqual(r.commands, [1, 2, 16, 17].map((n) => finding('missing', tooth(n))));
    for (const reason of ['extracted', 'congenital', 'unknown'] as const) {
      assert.deepEqual(ok(`m 1 2 16 17 ${reason}`).commands, [1, 2, 16, 17].map((n) => finding('missing', tooth(n), { missing_reason: reason })));
    }
  });

  it('d 8 mi r: resin done today on #8, MI, with no plan', () => {
    const r = ok('d 8 mi r');
    assert.equal(r.state, 'done');
    assert.equal(r.confirm, false);
    assert.deepEqual(r.commands, [
      {
        command: 'record_completed_procedure',
        input: {
          chart_id: CHART,
          procedure_code_id: 'ph-resin-2',
          service_date: TODAY,
          provider_id: 'prov-1',
          office_id: 'office-1',
          target: tooth(8, 'MI'),
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      },
    ]);
  });

  it('d 14: completes the planned item on #14 and asks for a confirm row', () => {
    const planned = { planItemId: 'pi-1', procedureCodeId: 'ph-resin-2', target: tooth(14, 'MO'), label: 'resin MO' };
    const r = ok('d 14', ctx({ plannedItems: [planned, { ...planned, planItemId: 'pi-2', target: tooth(3, 'O') }] }));
    assert.equal(r.confirm, true);
    assert.deepEqual(r.commands, [
      {
        command: 'complete_procedure',
        input: {
          chart_id: CHART,
          procedure_code_id: 'ph-resin-2',
          service_date: TODAY,
          provider_id: 'prov-1',
          office_id: 'office-1',
          target: tooth(14, 'MO'),
          plan_item_id: 'pi-1',
          material: null,
          alloy: null,
        },
      },
    ]);
    assert.deepEqual(errors('d 14'), ['no_planned_item']);
    assert.deepEqual(errors('d 14', ctx({ plannedItems: [planned, { ...planned, planItemId: 'pi-3' }] })), ['several_planned_items']);
  });

  it('p ur scal: plan quadrant scaling, UR', () => {
    const r = ok('p ur scal');
    assert.deepEqual(r.commands, [planItems({ procedure_code_id: 'ph-scaling', target: region('quadrant', 'upper_right') })]);
    assert.equal(r.preview, 'Plan scaling UR');
  });
});

describe('grammar pieces', () => {
  it('procedure keys r a c rc x s b i', () => {
    const plan = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items.map((i) => i.procedure_code_id);
    assert.deepEqual(plan('14 mo r'), ['ph-resin-2']);
    assert.deepEqual(plan('14 mo a'), ['ph-amalgam-2']);
    assert.deepEqual(plan('14 c'), ['ph-crown']);
    assert.deepEqual(plan('14 rc'), ['ph-rc-molar']);
    assert.deepEqual(plan('14 x'), ['ph-extraction']);
    assert.deepEqual(plan('14 s'), ['ph-sealant']);
    assert.deepEqual(plan('3-5 b'), ['ph-retainer', 'ph-pontic', 'ph-retainer']);
    assert.deepEqual(plan('14 i'), ['ph-implant']);
  });

  it('root canal code follows the tooth type', () => {
    const rc = (n: number) => (ok(`${n} rc`).commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items[0].procedure_code_id;
    assert.equal(rc(8), 'ph-rc-anterior');
    assert.equal(rc(12), 'ph-rc-premolar');
    assert.equal(rc(30), 'ph-rc-molar');
  });

  it('any other code by number word', () => {
    assert.deepEqual(ok('p 5 x9999').commands, [planItems({ procedure_code_id: 'ph-x9999', target: tooth(5) })]);
  });

  it('teeth: 14, 3-5, 3,5,7 and several numbers', () => {
    const teeth = (line: string) => ok(line).commands.map((c) => (c.command === 'record_finding' ? c.input.target?.tooth : null));
    assert.deepEqual(teeth('m 14'), ['14']);
    assert.deepEqual(teeth('m 3-5'), ['3', '4', '5']);
    assert.deepEqual(teeth('m 3,5,7'), ['3', '5', '7']);
    assert.deepEqual(teeth('m 3 5 7'), ['3', '5', '7']);
  });

  it('with no teeth typed the selection is used; typed teeth win', () => {
    assert.deepEqual(ok('m', ctx({ selection: [9, 10] })).commands, [finding('missing', tooth(9)), finding('missing', tooth(10))]);
    assert.deepEqual(ok('m 4', ctx({ selection: [9, 10] })).commands, [finding('missing', tooth(4))]);
    assert.deepEqual(errors('m'), ['tooth_required']);
    assert.deepEqual(errors('m 33'), ['bad_tooth']);
  });

  it('several teeth make one record per tooth', () => {
    const c = ok('p 14 15 c').commands[0] as Extract<CoreCommand, { command: 'plan_items' }>;
    assert.deepEqual(c.items.map((i) => i.target?.tooth), ['14', '15']);
  });

  it('surfaces are stored in canonical order M, O/I, D, B/F, L', () => {
    assert.equal((ok('c 14 ldbom caries').commands[0] as Extract<CoreCommand, { command: 'record_finding' }>).input.target?.surfaces, 'MODBL');
    assert.equal((ok('c 8 ldfim caries').commands[0] as Extract<CoreCommand, { command: 'record_finding' }>).input.target?.surfaces, 'MIDFL');
  });

  it('a lone trailing b or i is a procedure key (bridge error on one tooth, implant); before another word it is a surface (buccal, incisal)', () => {
    assert.deepEqual(errors('14 b'), ['bridge_needs_span']);
    assert.deepEqual(ok('14 b r').commands, [planItems({ procedure_code_id: 'ph-resin-1', target: tooth(14, 'B') })]);
    assert.deepEqual(ok('14 i').commands, [planItems({ procedure_code_id: 'ph-implant', target: tooth(14) })]);
    assert.deepEqual(ok('8 i r').commands, [planItems({ procedure_code_id: 'ph-resin-1', target: tooth(8, 'I') })]);
    assert.equal(ok('3-5 b gold').commands.length, 1);
  });

  it('region targets: ur ul ll lr, q1-q4, s1-s6, upper, lower; an arch region on a whole-mouth code warns', () => {
    const target = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items[0].target;
    for (const [word, name] of [['ur', 'upper_right'], ['ul', 'upper_left'], ['ll', 'lower_left'], ['lr', 'lower_right'], ['q1', 'upper_right'], ['q2', 'upper_left'], ['q3', 'lower_left'], ['q4', 'lower_right']]) {
      assert.deepEqual(target(`p ${word} scal`), region('quadrant', name), word);
    }
    const sextants = ['upper_right', 'upper_anterior', 'upper_left', 'lower_left', 'lower_anterior', 'lower_right'];
    sextants.forEach((name, i) => assert.deepEqual(target(`p s${i + 1} scal`), region('sextant', name)));
    assert.deepEqual(target('p upper scal'), region('arch', 'upper'));
    assert.ok(ok('p upper scal').warnings.some((w) => w.code === 'target_not_for_treatment_area'));
  });

  it('a quadrant code with teeth takes its quadrant from the tooth', () => {
    const target = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items.map((i) => i.target);
    assert.deepEqual(target('p 14 scal'), [region('quadrant', 'upper_left')]);
    assert.deepEqual(target('p 14 15 scal'), [region('quadrant', 'upper_left')]);
    assert.deepEqual(target('p 14 30 scal'), [region('quadrant', 'upper_left'), region('quadrant', 'lower_right')]);
  });

  it('a whole-mouth code needs no tooth', () => {
    const r = ok('p prophy');
    assert.deepEqual(r.commands, [planItems({ procedure_code_id: 'ph-prophy', target: region('whole_mouth', null) })]);
  });

  it('code anatomy mismatches only warn and still parse', () => {
    const r = ok('14 mo x');
    assert.deepEqual(r.warnings.map((w) => w.code), ['surfaces_not_expected']);
    assert.equal(r.commands.length, 1);
  });

  it('existing bridge is a retainer, pontic, retainer record set', () => {
    assert.deepEqual(ok('e 3-5 b').commands, [
      finding('existing_bridge_retainer', tooth(3)),
      finding('existing_pontic', tooth(4)),
      finding('existing_bridge_retainer', tooth(5)),
    ]);
  });
});

describe('decision: rc is root canal, e is only existing', () => {
  it('18 rc plans a root canal', () => {
    assert.deepEqual(ok('18 rc').commands, [planItems({ procedure_code_id: 'ph-rc-molar', target: tooth(18) })]);
  });
  it('e 18 rc records an existing root canal (e leads, rc is the type)', () => {
    assert.deepEqual(ok('e 18 rc').commands, [finding('existing_root_canal', tooth(18))]);
  });
  it('e is not a procedure key anywhere but the lead: 18 e is an unknown word', () => {
    assert.deepEqual(errors('18 e'), ['unknown_word']);
    assert.deepEqual(errors('p 18 e'), ['unknown_word']);
  });
  it('e leading means existing and nothing else', () => {
    assert.equal(ok('e 19 crown').state, 'existing');
  });
});

describe('decision: state words parse anywhere', () => {
  it('missing, existing, condition, plan and done work at any position', () => {
    assert.deepEqual(stripWarn(parse('28 missing', ctx())), stripWarn(parse('m 28', ctx())));
    assert.deepEqual(stripWarn(parse('missing 28', ctx())), stripWarn(parse('m 28', ctx())));
    assert.deepEqual(stripWarn(parse('14 mo amalgam existing', ctx())), stripWarn(parse('e 14 mo amalgam', ctx())));
    assert.deepEqual(stripWarn(parse('2 mod caries condition', ctx())), stripWarn(parse('c 2 mod caries', ctx())));
    assert.deepEqual(stripWarn(parse('8 mi r done', ctx())), stripWarn(parse('d 8 mi r', ctx())));
    assert.deepEqual(stripWarn(parse('14 mo r plan', ctx())), stripWarn(parse('p 14 mo r', ctx())));
    assert.deepEqual(stripWarn(parse('crown existing 19 gold', ctx())), stripWarn(parse('e 19 crown gold', ctx())));
    assert.equal(ok('19 crown gold existing').state, 'existing');
  });
  it('two different states are an error', () => {
    assert.deepEqual(errors('m 28 existing'), ['conflicting_states']);
    assert.deepEqual(errors('28 missing plan'), ['conflicting_states']);
  });
  it('the same state twice is fine', () => {
    assert.equal(ok('m 28 missing').state, 'missing');
  });
});

describe('decision: extracted is missing, x is still a planned extraction', () => {
  it('28 extracted records #28 missing with reason extracted', () => {
    assert.deepEqual(ok('28 extracted').commands, [finding('missing', tooth(28), { missing_reason: 'extracted' })]);
    assert.deepEqual(ok('m 28 extracted').commands, ok('28 extracted').commands);
    assert.deepEqual(ok('extracted 28').commands, ok('28 extracted').commands);
  });
  it('28 x (near miss) plans an extraction, and says so', () => {
    const r = ok('28 x');
    assert.equal(r.state, 'plan');
    assert.equal(r.preview, 'Plan extraction #28');
    assert.deepEqual(r.commands, [planItems({ procedure_code_id: 'ph-extraction', target: tooth(28) })]);
  });
  it('extracted never plans and x never records missing', () => {
    assert.equal(ok('28 extracted').commands[0].command, 'record_finding');
    assert.equal(ok('28 x').commands[0].command, 'plan_items');
  });
  it('extracted contradicts an explicit plan state', () => {
    assert.deepEqual(errors('p 28 extracted'), ['conflicting_states']);
  });
  it('x does not record an existing extraction; it points to missing', () => {
    assert.deepEqual(errors('e 28 x'), ['extraction_is_a_plan']);
  });
});

describe('decision: perio, decay and trauma are the causes of a missing tooth', () => {
  it('each word records the tooth missing with its own reason', () => {
    for (const [word, reason] of [
      ['perio', 'periodontal'],
      ['decay', 'caries'],
      ['trauma', 'trauma'],
    ] as const) {
      assert.deepEqual(ok(`m 12 ${word}`).commands, [finding('missing', tooth(12), { missing_reason: reason })], word);
    }
  });
  it('perio and trauma imply missing as extracted does, and decay and caries need an explicit missing line', () => {
    assert.deepEqual(ok('12 perio').commands, ok('m 12 perio').commands);
    assert.deepEqual(ok('trauma 12').commands, ok('m 12 trauma').commands);
    assert.deepEqual(ok('missing 12 caries').commands, [finding('missing', tooth(12), { missing_reason: 'caries' })]);
    assert.deepEqual(ok('12 missing decay').commands, ok('m 12 decay').commands);
  });
  it('decay and caries stay the condition word when the line does not say missing', () => {
    assert.deepEqual(ok('c 30 do caries').commands, [finding('caries', tooth(30, 'OD'))]);
    assert.deepEqual(ok('c 30 do decay').commands, [finding('caries', tooth(30, 'OD'))]);
  });
  it('other is a cause only on a line that says missing', () => {
    assert.deepEqual(ok('m 12 other').commands, [finding('missing', tooth(12), { missing_reason: 'other' })]);
    assert.deepEqual(ok('12 missing other').commands, ok('m 12 other').commands);
    assert.equal(ok('m 12 other').preview, 'Missing #12 (other)');
  });
  it('other stays the label word of an other finding when the line does not say missing', () => {
    assert.deepEqual(errors('c 5 other'), ['label_required']);
    assert.deepEqual(ok('c 5 other cracked cusp').commands, [finding('condition_other', tooth(5), { label: 'cracked cusp' })]);
  });
  it('a cause word contradicts an explicit plan state like extracted does', () => {
    assert.deepEqual(errors('p 28 perio'), ['conflicting_states']);
    assert.deepEqual(errors('p 28 trauma'), ['conflicting_states']);
  });
  it('the preview names the reason', () => {
    assert.equal(ok('m 12 perio').preview, 'Missing #12 (periodontal)');
    assert.equal(ok('m 12 decay').preview, 'Missing #12 (caries)');
  });
});

describe('decision: pfm and alloy words', () => {
  it('pfm is porcelain_fused_to_metal', () => {
    assert.deepEqual(ok('e 19 crown pfm').commands, [finding('existing_crown', tooth(19), { material: 'porcelain_fused_to_metal' })]);
  });
  it('alloy words map high-noble, noble and base on a planned crown', () => {
    const alloy = (word: string) => (ok(`18 c pfm ${word}`).commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items[0].alloy;
    assert.equal(alloy('high-noble'), 'high_noble');
    assert.equal(alloy('noble'), 'noble');
    assert.equal(alloy('base'), 'base');
  });
  it('gold takes an alloy too', () => {
    const items = (ok('18 c gold noble').commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items;
    assert.deepEqual([items[0].material, items[0].alloy], ['gold', 'noble']);
  });
  it('an alloy on a non-metal material is an error', () => {
    assert.deepEqual(errors('18 c composite noble'), ['alloy_needs_metal']);
    assert.deepEqual(errors('e 14 mo composite high-noble'), ['alloy_needs_metal']);
    assert.deepEqual(errors('18 c porcelain base'), ['alloy_needs_metal']);
    assert.deepEqual(errors('14 mo a high-noble'), ['alloy_needs_metal']);
    assert.deepEqual(errors('18 c noble'), ['alloy_needs_metal']);
  });
  it('e 19 crown pfm high-noble records the finding with material and alloy', () => {
    const r = ok('e 19 crown pfm high-noble');
    assert.deepEqual(r.commands, [finding('existing_crown', tooth(19), { material: 'porcelain_fused_to_metal', alloy: 'high_noble' })]);
    assert.equal(r.preview, 'Existing PFM high noble crown #19');
  });
  it('alloy rides on existing restorations and veneers too, and only with a metal', () => {
    assert.deepEqual(ok('e 14 mo restoration gold noble').commands, [finding('existing_restoration', tooth(14, 'MO'), { material: 'gold', alloy: 'noble' })]);
    assert.deepEqual(ok('e 8 veneer pfm base').commands, [finding('existing_veneer', tooth(8), { material: 'porcelain_fused_to_metal', alloy: 'base' })]);
    assert.deepEqual(ok('e 19 crown gold').commands, [finding('existing_crown', tooth(19), { material: 'gold' })]);
  });
  it('e 8 crown composite high-noble is an error: composite takes no alloy', () => {
    assert.deepEqual(errors('e 8 crown composite high-noble'), ['alloy_needs_metal']);
    assert.deepEqual(errors('e 8 crown noble'), ['alloy_needs_metal']);
  });
  it('a planned bridge puts the same material and alloy on every item, pontic included', () => {
    const items = (ok('20-22 b pfm high-noble').commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items;
    assert.equal(items.length, 3);
    for (const i of items) assert.deepEqual([i.material, i.alloy], ['porcelain_fused_to_metal', 'high_noble']);
    assert.deepEqual(items.map((i) => i.procedure_code_id), ['ph-retainer', 'ph-pontic', 'ph-retainer']);
  });
  it('a bridge without a material carries none on any item', () => {
    const items = (ok('3-5 b').commands[0] as Extract<CoreCommand, { command: 'plan_items' }>).items;
    for (const i of items) assert.deepEqual([i.material, i.alloy], [null, null]);
  });
});

describe('FP-130: material and alloy on done lines', () => {
  const done = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'record_completed_procedure' }>).input;
  it('d 19 crown pfm high-noble records material and alloy on the completed procedure', () => {
    const r = ok('d 19 crown pfm high-noble');
    assert.deepEqual(r.commands, [
      {
        command: 'record_completed_procedure',
        input: {
          chart_id: CHART,
          procedure_code_id: 'ph-crown',
          service_date: TODAY,
          provider_id: 'prov-1',
          office_id: 'office-1',
          target: tooth(19),
          plan_item_id: null,
          material: 'porcelain_fused_to_metal',
          alloy: 'high_noble',
        },
      },
    ]);
    assert.equal(r.preview, 'Done PFM high noble crown #19');
  });
  it('the alloy follows takes_alloy: porcelain and composite crowns carry a material but never an alloy', () => {
    assert.deepEqual([done('d 19 c porcelain').material, done('d 19 c porcelain').alloy], ['porcelain_ceramic', null]);
    assert.deepEqual(done('d 19 c gold base').alloy, 'base');
  });
  const planned = { planItemId: 'pi-14', procedureCodeId: 'ph-crown', target: tooth(14), label: 'crown' };
  it('d 14 pfm against a planned item on #14 is an error: the material comes from the plan item', () => {
    assert.deepEqual(errors('d 14 pfm', ctx({ plannedItems: [planned] })), ['material_comes_from_plan_item']);
    assert.deepEqual(errors('d 14 gold', ctx({ plannedItems: [planned] })), ['material_comes_from_plan_item']);
  });
  it('d 14 pfm with no planned item needs a procedure type', () => {
    const r = parse('d 14 pfm', ctx());
    assert.equal(r.ok, false);
    if (r.ok) return;
    assert.deepEqual(
      r.errors.map((e) => [e.code, e.message]),
      [['done_needs_procedure', 'A done line needs a procedure type: d 14 crown pfm.']],
    );
  });
  it('d 14 pfm with a planned item still reports that the material comes from the plan item', () => {
    assert.deepEqual(errors('d 14 pfm', ctx({ plannedItems: [planned] })), ['material_comes_from_plan_item']);
  });
  it('completing a planned item sends no material or alloy of its own', () => {
    const c = ok('d 14', ctx({ plannedItems: [planned] })).commands[0];
    assert.equal(c.command, 'complete_procedure');
    if (c.command !== 'complete_procedure') return;
    assert.deepEqual([c.input.plan_item_id, c.input.material, c.input.alloy], ['pi-14', null, null]);
  });
});

describe('decision: delete and remove', () => {
  const amalgam = (over: Partial<EntryRef> = {}): EntryRef => ({
    stream: { finding: 'F-amalgam' },
    commandId: 'C-amalgam',
    tooth: '14',
    surfaces: 'MO',
    kind: 'existing_restoration',
    material: 'amalgam',
    label: 'amalgam restoration MO #14',
    isLastByUser: true,
    ...over,
  });
  const decoy: EntryRef = {
    stream: { finding: 'F-caries' },
    commandId: 'C-caries',
    tooth: '14',
    surfaces: 'DO',
    kind: 'caries',
    material: null,
    label: 'caries DO #14',
    isLastByUser: false,
  };

  it('maps to undo when the selected entry is the last one', () => {
    const e = amalgam();
    const r = ok('delete', ctx({ selectedEntry: e }));
    assert.deepEqual(r.commands, [{ command: 'undo', undone_command_id: 'C-amalgam', reason: 'Undone from the chart quick line' }]);
  });
  it('maps to entered-in-error for an older entry, and needs a reason', () => {
    const e = amalgam({ isLastByUser: false });
    assert.deepEqual(errors('delete', ctx({ selectedEntry: e })), ['reason_required']);
    const r = ok('remove reason wrong tooth', ctx({ selectedEntry: e }));
    assert.deepEqual(r.commands, [{ command: 'enter_in_error', stream: { finding: 'F-amalgam' }, reason: 'wrong tooth' }]);
  });
  it('the last-entry decision comes from the context flag alone', () => {
    const line = 'delete because duplicate';
    assert.equal(ok(line, ctx({ selectedEntry: amalgam({ isLastByUser: true }) })).commands[0].command, 'undo');
    assert.equal(ok(line, ctx({ selectedEntry: amalgam({ isLastByUser: false }) })).commands[0].command, 'enter_in_error');
  });
  it('a typed reason is passed to undo as well', () => {
    const r = ok('delete reason typo', ctx({ selectedEntry: amalgam() }));
    assert.deepEqual(r.commands, [{ command: 'undo', undone_command_id: 'C-amalgam', reason: 'typo' }]);
  });
  it('delete 14 mo amalgam finds the entry by description (task 9)', () => {
    const c = ctx({ entries: [decoy, amalgam()] });
    assert.deepEqual(ok('delete 14 mo amalgam', c).commands, [{ command: 'undo', undone_command_id: 'C-amalgam', reason: 'Undone from the chart quick line' }]);
    const old = ctx({ entries: [decoy, amalgam({ isLastByUser: false })] });
    assert.deepEqual(ok('delete 14 mo amalgam reason entered on the wrong patient', old).commands, [
      { command: 'enter_in_error', stream: { finding: 'F-amalgam' }, reason: 'entered on the wrong patient' },
    ]);
  });
  it('a description that matches nothing, or a bare delete with no selection, is an error', () => {
    assert.deepEqual(errors('delete 14 mod amalgam', ctx({ entries: [decoy, amalgam()] })), ['no_matching_entry']);
    assert.deepEqual(errors('delete'), ['no_entry_selected']);
    assert.deepEqual(errors('delete 14', ctx({ entries: [decoy, amalgam()] })), ['ambiguous_entry']);
  });
});

describe('the nine study tasks', () => {
  it('1: record tooth 28 as missing (m 28 and 28 missing)', () => {
    for (const line of ['m 28', '28 missing']) assert.deepEqual(ok(line).commands, [finding('missing', tooth(28))], line);
  });
  it('2: MOD caries on #2 (c 2 mod caries)', () => {
    assert.deepEqual(ok('c 2 mod caries').commands, [finding('caries', tooth(2, 'MOD'))]);
  });
  it('3: existing MO amalgam on #14 (e 14 mo amalgam and e 14 mo a)', () => {
    for (const line of ['e 14 mo amalgam', 'e 14 mo a']) {
      assert.deepEqual(ok(line).commands, [finding('existing_restoration', tooth(14, 'MO'), { material: 'amalgam' })], line);
    }
  });
  it('4: existing PFM crown on #19 (e 19 crown pfm)', () => {
    assert.deepEqual(ok('e 19 crown pfm').commands, [finding('existing_crown', tooth(19), { material: 'porcelain_fused_to_metal' })]);
  });
  it('5: proposed root canal on #18 (18 rc)', () => {
    assert.deepEqual(ok('18 rc').commands, [planItems({ procedure_code_id: 'ph-rc-molar', target: tooth(18) })]);
  });
  it('6: proposed PFM bridge, pontic #21, abutments #20 and #22 (20-22 b pfm high-noble)', () => {
    const pfm: Material = 'porcelain_fused_to_metal';
    const alloy: AlloyGrade = 'high_noble';
    assert.deepEqual(ok('20-22 b pfm high-noble').commands, [
      planItems(
        { procedure_code_id: 'ph-retainer', target: tooth(20), material: pfm, alloy },
        { procedure_code_id: 'ph-pontic', target: tooth(21), material: pfm, alloy },
        { procedure_code_id: 'ph-retainer', target: tooth(22), material: pfm, alloy },
      ),
    ]);
  });
  const perio = (line: string, over: Partial<QuickLineContext> = {}) => ok(line, ctx({ perioTab: true, ...over }));
  const entry = (first: number, last: number, sites: PerioSite[], depth_mm: number | null, bleeding: boolean | null): PerioEntry => ({
    teeth: { first, last },
    sites,
    depth_mm,
    bleeding,
  });
  const band = (first: number, last: number, sites: PerioSite[], depth_mm: number | null, bleeding: boolean | null): PerioEntry => ({
    ...entry(first, last, sites, depth_mm, bleeding),
    fill_empty_only: true,
  });
  it('7: 2 mm pocket depths for teeth 1-8 (1-8 b 2 and 1-8 l 2: 48 site values)', () => {
    const b = perio('1-8 b 2');
    const l = perio('1-8 l 2');
    assert.deepEqual(b.commands, [{ command: 'record_perio_readings', input: { chart_id: CHART, exam_on: TODAY, entries: [band(1, 8, ['DB', 'B', 'MB'], 2, null)] } }]);
    assert.deepEqual(l.commands, [{ command: 'record_perio_readings', input: { chart_id: CHART, exam_on: TODAY, entries: [band(1, 8, ['DL', 'L', 'ML'], 2, null)] } }]);
    const values = [b, l].flatMap((r) => r.commands).flatMap((c) => (c.command === 'record_perio_readings' ? c.input.entries : []));
    const count = values.reduce((n, e) => n + (e.teeth.last - e.teeth.first + 1) * e.sites.length, 0);
    assert.equal(count, 48);
  });
  it('8: bleeding on #12 buccal (12 b bop flags DB, B and MB)', () => {
    assert.deepEqual(perio('12 b bop').commands, [
      { command: 'record_perio_readings', input: { chart_id: CHART, exam_on: TODAY, entries: [band(12, 12, ['DB', 'B', 'MB'], null, true)] } },
    ]);
  });
  it('8 near miss: 12 bm bop flags only the B site', () => {
    assert.deepEqual(perio('12 bm bop').commands, [
      { command: 'record_perio_readings', input: { chart_id: CHART, exam_on: TODAY, entries: [entry(12, 12, ['B'], null, true)] } },
    ]);
  });
  it('9: delete the MO amalgam on #14 (undo if last, entered in error otherwise)', () => {
    const e: EntryRef = {
      stream: { finding: 'F1' },
      commandId: 'C1',
      tooth: '14',
      surfaces: 'MO',
      kind: 'existing_restoration',
      material: 'amalgam',
      label: 'amalgam restoration MO #14',
      isLastByUser: true,
    };
    assert.deepEqual(ok('delete 14 mo amalgam', ctx({ entries: [e] })).commands, [{ command: 'undo', undone_command_id: 'C1', reason: 'Undone from the chart quick line' }]);
    assert.deepEqual(ok('delete 14 mo amalgam reason wrong tooth', ctx({ entries: [{ ...e, isLastByUser: false }] })).commands, [
      { command: 'enter_in_error', stream: { finding: 'F1' }, reason: 'wrong tooth' },
    ]);
  });
});

describe('perio tab', () => {
  const sites = (line: string, over: Partial<QuickLineContext> = {}): PerioSite[] => {
    const r = ok(line, ctx({ perioTab: true, ...over }));
    const c = r.commands[0];
    const entries = c.command === 'record_perio_readings' ? c.input.entries : [];
    return entries[0].sites;
  };
  it('b is the three buccal sites, l the three lingual sites', () => {
    assert.deepEqual(sites('3 b 2'), ['DB', 'B', 'MB']);
    assert.deepEqual(sites('3 l 2'), ['DL', 'L', 'ML']);
    assert.deepEqual(sites('3 b l 2'), ['DB', 'B', 'MB', 'DL', 'L', 'ML']);
  });
  it('single sites db mb dl ml, mid sites bm and lm', () => {
    assert.deepEqual(sites('3 db 2'), ['DB']);
    assert.deepEqual(sites('3 mb 2'), ['MB']);
    assert.deepEqual(sites('3 dl 2'), ['DL']);
    assert.deepEqual(sites('3 ml 2'), ['ML']);
    assert.deepEqual(sites('3 bm 2'), ['B']);
    assert.deepEqual(sites('3 lm 2'), ['L']);
    assert.deepEqual(sites('3 lm mb 2'), ['MB', 'L']);
  });
  it('a band sends fill_empty_only and a single named site does not', () => {
    const only = (line: string) => posted(line).map((e) => [e.sites, e.fill_empty_only]);
    assert.deepEqual(only('9 b 4'), [[['DB', 'B', 'MB'], true]]);
    assert.deepEqual(only('9 l 4'), [[['DL', 'L', 'ML'], true]]);
    assert.deepEqual(only('9 mb 4'), [[['MB'], undefined]]);
    assert.deepEqual(only('9 bm 4'), [[['B'], undefined]]);
    assert.deepEqual(only('9 b l 4'), [[['DB', 'B', 'MB', 'DL', 'L', 'ML'], true]]);
  });
  it('a band beside a named site sends two entries and the named site is not skipped', () => {
    assert.deepEqual(
      posted('9 b mb 4').map((e) => [e.sites, e.fill_empty_only]),
      [
        [['DB', 'B'], true],
        [['MB'], undefined],
      ],
    );
    assert.deepEqual(
      posted('9 b mb 4').map((e) => [e.depth_mm, e.bleeding]),
      [
        [4, null],
        [4, null],
      ],
    );
  });
  it('a band keeps the previewed sites of the whole line', () => {
    assert.equal(ok('9 b mb 4', ctx({ perioTab: true })).preview, 'Perio #9 DB/B/MB: depth 4 mm');
  });
  it('depth and bleeding can share a line', () => {
    const c = ok('5 b 3 bop', ctx({ perioTab: true })).commands[0];
    assert.equal(c.command === 'record_perio_readings' && c.input.entries[0].depth_mm, 3);
    assert.equal(c.command === 'record_perio_readings' && c.input.entries[0].bleeding, true);
  });
  it('separate runs of teeth make separate entries; the selection fills in missing teeth', () => {
    const c = ok('1-3 5 b 2', ctx({ perioTab: true })).commands[0];
    assert.deepEqual(c.command === 'record_perio_readings' && c.input.entries.map((e) => [e.teeth.first, e.teeth.last]), [[1, 3], [5, 5]]);
    assert.deepEqual(sites('b 2', { selection: [12] }), ['DB', 'B', 'MB']);
  });
  it('every line names the chart and the day and leaves the exam to the core', () => {
    const lines = ['12 b bop', '1-8 l 2'];
    const posted = lines.flatMap((line) => ok(line, ctx({ perioTab: true })).commands);
    assert.deepEqual(
      posted.map((c) => c.command === 'record_perio_readings' && [c.command, c.input.chart_id, c.input.exam_on]),
      lines.map(() => ['record_perio_readings', CHART, TODAY]),
    );
  });
  it('errors: no site, nothing to set, depth above 15, tooth out of range, unknown word, several depths', () => {
    const e = (line: string) => errors(line, ctx({ perioTab: true }));
    assert.deepEqual(e('3 2'), ['no_sites']);
    assert.deepEqual(e('3 b'), ['nothing_to_set']);
    assert.deepEqual(e('3 b 16'), ['depth_out_of_range']);
    assert.deepEqual(e('40 b 2'), ['bad_tooth', 'tooth_required']);
    assert.deepEqual(e('3 b 2 wibble'), ['unknown_word']);
    assert.deepEqual(e('3 b 2 3'), ['several_depths']);
    assert.deepEqual(e('b 2'), ['tooth_required']);
  });
  const posted = (line: string): PerioEntry[] => {
    const c = ok(line, ctx({ perioTab: true })).commands[0];
    return c.command === 'record_perio_readings' ? c.input.entries : [];
  };
  it('sup sets suppuration and posts no depth, bleeding or recession', () => {
    assert.deepEqual(posted('12 b sup'), [
      { teeth: { first: 12, last: 12 }, sites: ['DB', 'B', 'MB'], depth_mm: null, bleeding: null, suppuration: true, fill_empty_only: true },
    ]);
    assert.deepEqual(posted('12 bm suppuration')[0].suppuration, true);
  });
  it('rec N sets recession and a negative value is overgrowth', () => {
    assert.deepEqual(posted('12 bm rec 2'), [
      { teeth: { first: 12, last: 12 }, sites: ['B'], depth_mm: null, bleeding: null, recession_mm: 2 },
    ]);
    assert.equal(posted('12 bm rec -1')[0].recession_mm, -1);
    assert.equal(posted('12 bm recession 0')[0].recession_mm, 0);
    assert.equal(posted('12 bm recession -15')[0].recession_mm, -15);
  });
  const refusal = (line: string) => {
    const r = parse(line, ctx({ perioTab: true }));
    assert.equal(r.ok, false, `expected "${line}" to fail`);
    if (r.ok) throw new Error('unreachable');
    return r.errors.map((e) => [e.code, e.message]);
  };
  it('a depth of 15 mm is accepted and 16 mm is refused with the range 0 to 15', () => {
    assert.equal(posted('3 mb 15')[0].depth_mm, 15);
    assert.deepEqual(refusal('3 mb 16'), [['depth_out_of_range', 'Depth 16 mm is outside 0 to 15.']]);
  });
  it('a depth of 0 mm is accepted and -1 mm is refused with the range 0 to 15', () => {
    assert.equal(posted('3 mb 0')[0].depth_mm, 0);
    assert.deepEqual(refusal('3 mb -1'), [['depth_out_of_range', 'Depth -1 mm is outside 0 to 15.']]);
  });
  it('a minus before a zero depth is the unknown word, as on main, and posts nothing', () => {
    assert.deepEqual(refusal('3 mb -0'), [
      ['unknown_word', '"-0" is not a state, tooth, surface, procedure, finding type or material.'],
      ['nothing_to_set', 'Give a depth in mm, under, bop, sup, rec N, furc N, mob N, mgj N or mgd.'],
    ]);
  });
  it('a minus before a double-zero depth is the unknown word, as on main, and posts nothing', () => {
    assert.deepEqual(refusal('3 mb -00'), [
      ['unknown_word', '"-00" is not a state, tooth, surface, procedure, finding type or material.'],
      ['nothing_to_set', 'Give a depth in mm, under, bop, sup, rec N, furc N, mob N, mgj N or mgd.'],
    ]);
  });
  it('a minus before zero with the selected tooth is the unknown word, as on main, and posts nothing', () => {
    const r = parse('-0 mb', ctx({ perioTab: true, selection: [12] }));
    assert.equal(r.ok, false);
    if (r.ok) throw new Error('unreachable');
    assert.deepEqual(r.errors.map((e) => [e.code, e.message]), [
      ['unknown_word', '"-0" is not a state, tooth, surface, procedure, finding type or material.'],
      ['nothing_to_set', 'Give a depth in mm, under, bop, sup, rec N, furc N, mob N, mgj N or mgd.'],
    ]);
  });
  it('a minus before 01 is a depth of -1 mm and is refused with the range 0 to 15', () => {
    assert.deepEqual(refusal('3 mb -01'), [['depth_out_of_range', 'Depth -1 mm is outside 0 to 15.']]);
  });
  it('rec -2 stays a recession of -2, 3-5 stays a tooth range, and a non-number stays an unknown word', () => {
    const overgrowth = posted('3 mb rec -2')[0];
    assert.equal(overgrowth.recession_mm, -2);
    assert.equal(overgrowth.depth_mm, null);
    const range = posted('3-5 mb 4')[0];
    assert.deepEqual(range.teeth, { first: 3, last: 5 });
    assert.deepEqual(range.sites, ['MB']);
    assert.equal(range.depth_mm, 4);
    assert.deepEqual(refusal('3 mb 4 wibble'), [['unknown_word', '"wibble" is not a state, tooth, surface, procedure, finding type or material.']]);
  });
  it('depth, bleeding, suppuration and recession share a line in any order', () => {
    const expected = {
      teeth: { first: 12, last: 12 },
      sites: ['DB', 'B', 'MB'],
      depth_mm: 4,
      bleeding: true,
      suppuration: true,
      recession_mm: 2,
      fill_empty_only: true,
    };
    assert.deepEqual(posted('12 b 4 rec 2 sup bop'), [expected]);
    assert.deepEqual(posted('12 rec 2 bop b sup 4'), [expected]);
  });
  it('a band line without suppuration or recession words posts the four fields and the band flag only', () => {
    for (const entry of [...posted('1-8 b 2'), ...posted('12 b bop'), ...posted('5 b 3 bop')]) {
      assert.deepEqual(Object.keys(entry), ['teeth', 'sites', 'depth_mm', 'bleeding', 'fill_empty_only']);
    }
  });
  it('a single named site line posts exactly the four fields', () => {
    for (const entry of [...posted('12 mb 2'), ...posted('12 bm bop'), ...posted('5 db 3 bop')]) {
      assert.deepEqual(Object.keys(entry), ['teeth', 'sites', 'depth_mm', 'bleeding']);
    }
  });
  it('recession errors: no value, not an integer, a second recession, out of range', () => {
    const e = (line: string) => errors(line, ctx({ perioTab: true }));
    assert.deepEqual(e('3 b rec'), ['recession_required']);
    assert.deepEqual(e('3 b rec bop'), ['recession_required']);
    assert.deepEqual(e('3 b rec 1.5'), ['recession_required']);
    assert.deepEqual(e('3 b rec 1 rec 2'), ['several_recessions']);
    assert.deepEqual(e('3 b rec 16'), ['recession_out_of_range']);
    assert.deepEqual(e('3 b rec -16'), ['recession_out_of_range']);
  });
  it('the value after rec is not read as a depth', () => {
    assert.deepEqual(posted('3 b 4 rec 2').map((entry) => [entry.depth_mm, entry.recession_mm]), [[4, 2]]);
    assert.deepEqual(posted('3 b rec 2 3').map((entry) => [entry.depth_mm, entry.recession_mm]), [[3, 2]]);
  });
  it('under on a band posts a filling entry that carries the mark and no depth', () => {
    assert.deepEqual(posted('3 b under'), [
      { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB'], depth_mm: null, bleeding: null, under_threshold: true, fill_empty_only: true },
    ]);
  });
  it('u on one named site posts a replacing entry and combines with bleeding', () => {
    assert.deepEqual(posted('3 bm u bop'), [
      { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: null, bleeding: true, under_threshold: true },
    ]);
  });
  it('an entry without under carries no under_threshold key', () => {
    assert.deepEqual(Object.keys(posted('3 bm 4')[0]), ['teeth', 'sites', 'depth_mm', 'bleeding']);
  });
  it('under with a depth is refused with the core sentence and under alone needs a site', () => {
    const r = parse('3 b under 4', ctx({ perioTab: true }));
    assert.equal(r.ok, false);
    assert.deepEqual(r.ok ? [] : r.errors.map((e) => [e.code, e.message]), [['under_with_depth', 'Give a depth or under, not both.']]);
    assert.deepEqual(errors('3 u 4', ctx({ perioTab: true })), ['no_sites', 'under_with_depth']);
    assert.deepEqual(errors('3 under', ctx({ perioTab: true })), ['no_sites']);
    assert.deepEqual(errors('3 mob 2 under', ctx({ perioTab: true })), ['no_sites']);
  });
  it('the under preview says under threshold and never a number', () => {
    assert.equal(ok('3 b under', ctx({ perioTab: true })).preview, 'Perio #3 DB/B/MB: under threshold');
    assert.equal(ok('3 bm u bop', ctx({ perioTab: true })).preview, 'Perio #3 B: under threshold, bleeding');
  });
  it('off the perio tab, b is not a site', () => {
    assert.equal(ok('3-5 b').commands[0].command, 'plan_items');
  });
});

describe('perio mobility and furcation', () => {
  const entries = (line: string): PerioEntry[] => {
    const c = ok(line, ctx({ perioTab: true })).commands[0];
    return c.command === 'record_perio_readings' ? c.input.entries : [];
  };
  const refusal = (line: string) => {
    const r = parse(line, ctx({ perioTab: true }));
    assert.equal(r.ok, false, `expected "${line}" to fail`);
    if (r.ok) throw new Error('unreachable');
    return r.errors.map((e) => [e.code, e.message]);
  };
  it('mob N needs no sites and posts a sites-empty entry', () => {
    assert.deepEqual(entries('30 mob 2'), [{ teeth: { first: 30, last: 30 }, sites: [], depth_mm: null, bleeding: null, mobility: 2 }]);
    assert.deepEqual(entries('30-31 mobility 1')[0].teeth, { first: 30, last: 31 });
  });
  it('a band reading and mobility on one line post a band entry and a mobility entry', () => {
    assert.deepEqual(entries('30 b 4 mob 2'), [
      { teeth: { first: 30, last: 30 }, sites: ['DB', 'B', 'MB'], depth_mm: 4, bleeding: null, fill_empty_only: true },
      { teeth: { first: 30, last: 30 }, sites: [], depth_mm: null, bleeding: null, mobility: 2 },
    ]);
  });
  it('mobility 0 is posted as a recorded zero', () => {
    assert.equal(entries('30 mob 0')[0].mobility, 0);
  });
  it('furcation on a band resolves to the one furcation site in it', () => {
    assert.deepEqual(entries('30 b furc 2'), [
      { teeth: { first: 30, last: 30 }, sites: ['B'], depth_mm: null, bleeding: null, furcation: 2 },
    ]);
    assert.deepEqual(entries('30 l furcation 1')[0].sites, ['L']);
  });
  it('a furcation named with a single site rides on that site entry with its other parts', () => {
    assert.deepEqual(entries('30 bm 5 bop furc 2'), [
      { teeth: { first: 30, last: 30 }, sites: ['B'], depth_mm: 5, bleeding: true, furcation: 2 },
    ]);
  });
  it('a band reading beside a resolved furcation keeps the band fill-only and posts the furcation on its own', () => {
    assert.deepEqual(entries('30 b 4 furc 2'), [
      { teeth: { first: 30, last: 30 }, sites: ['DB', 'B', 'MB'], depth_mm: 4, bleeding: null, fill_empty_only: true },
      { teeth: { first: 30, last: 30 }, sites: ['B'], depth_mm: null, bleeding: null, furcation: 2 },
    ]);
  });
  it('a band with two furcation sites is refused with the sites named', () => {
    assert.deepEqual(refusal('3 l furc 2'), [['furcation_site_ambiguous', 'Name one site: #3 has furcations at ML and DL.']]);
    assert.deepEqual(refusal('5 b furc 1'), [['furcation_site_ambiguous', 'Name one site: #5 has furcations at MB and DB.']]);
  });
  it('furcation on a tooth without furcations is refused before anything is posted', () => {
    assert.deepEqual(refusal('8 b furc 1'), [['no_furcation', 'Tooth 8 has no furcation.']]);
    assert.deepEqual(refusal('8 bm furc 1'), [['no_furcation', 'Tooth 8 has no furcation.']]);
    assert.deepEqual(refusal('30 ml furc 1'), [['no_furcation', 'Tooth 30 has no furcation at ML.']]);
  });
  it('every tooth of the range must have the furcation site', () => {
    assert.deepEqual(refusal('29-30 b furc 1'), [['no_furcation', 'Tooth 29 has no furcation.']]);
    assert.deepEqual(entries('30-31 b furc 1')[0].teeth, { first: 30, last: 31 });
  });
  it('furcation needs a site and a value, mobility needs a value, and both stop at 3', () => {
    const codes = (line: string) => refusal(line).map((e) => e[0]);
    assert.deepEqual(codes('30 furc 2'), ['no_sites']);
    assert.deepEqual(codes('30 bm furc'), ['furcation_required']);
    assert.deepEqual(codes('30 mob'), ['mobility_required']);
    assert.deepEqual(codes('30 bm furc 4'), ['furcation_out_of_range']);
    assert.deepEqual(codes('30 mob 4'), ['mobility_out_of_range']);
    assert.deepEqual(codes('30 mob 1 mob 2'), ['several_mobilities']);
    assert.deepEqual(codes('30 bm furc 1 furc 2'), ['several_furcations']);
  });
  it('a mobility grade of 3 is accepted and a grade of 4 is refused with the range 0 to 3, and a negative grade too', () => {
    assert.deepEqual(entries('30 mob 3'), [{ teeth: { first: 30, last: 30 }, sites: [], depth_mm: null, bleeding: null, mobility: 3 }]);
    assert.deepEqual(refusal('30 mob 4'), [['mobility_out_of_range', 'Mobility 4 is outside 0 to 3.']]);
    assert.deepEqual(refusal('30 mob -1'), [['mobility_out_of_range', 'Mobility -1 is outside 0 to 3.']]);
  });
  it('a furcation grade of 3 is accepted and a grade of 4 is refused with the range 0 to 3, and a negative grade too', () => {
    assert.deepEqual(entries('30 bm furc 3'), [
      { teeth: { first: 30, last: 30 }, sites: ['B'], depth_mm: null, bleeding: null, furcation: 3 },
    ]);
    assert.deepEqual(refusal('30 bm furc 4'), [['furcation_out_of_range', 'Furcation 4 is outside 0 to 3.']]);
    assert.deepEqual(refusal('30 bm furc -1'), [['furcation_out_of_range', 'Furcation -1 is outside 0 to 3.']]);
  });
  it('a minus before a zero mobility grade is a missing grade, as on main, and posts nothing', () => {
    assert.deepEqual(refusal('30 mob -0'), [['mobility_required', 'Give the mobility 0 to 3 after mob, for example mob 2.']]);
  });
  it('a minus before a zero furcation grade is a missing grade, as on main, and posts nothing', () => {
    assert.deepEqual(refusal('30 bm furc -0'), [['furcation_required', 'Give the furcation 0 to 3 after furc, for example furc 2.']]);
  });
  it('a minus before a zero furcation grade beside a depth is a missing grade, as on main, and posts nothing', () => {
    assert.deepEqual(refusal('30 b furc -0 4'), [['furcation_required', 'Give the furcation 0 to 3 after furc, for example furc 2.']]);
  });
  it('a minus before 01 is a mobility grade outside 0 to 3 and the sentence shows the token', () => {
    assert.deepEqual(refusal('30 mob -01'), [['mobility_out_of_range', 'Mobility -01 is outside 0 to 3.']]);
  });
  it('a minus before 01 is a furcation grade outside 0 to 3 and the sentence shows the token', () => {
    assert.deepEqual(refusal('30 bm furc -01'), [['furcation_out_of_range', 'Furcation -01 is outside 0 to 3.']]);
  });
  it('mobility with no value stays a missing grade', () => {
    assert.deepEqual(refusal('30 mob'), [['mobility_required', 'Give the mobility 0 to 3 after mob, for example mob 2.']]);
  });
  it('a lone dash or a decimal stays a missing mobility grade', () => {
    assert.deepEqual(refusal('30 mob -'), [['mobility_required', 'Give the mobility 0 to 3 after mob, for example mob 2.']]);
    assert.deepEqual(refusal('30 mob -1.5'), [['mobility_required', 'Give the mobility 0 to 3 after mob, for example mob 2.']]);
  });
  it('a site with no reading still says what to give, now including furc and mob', () => {
    assert.deepEqual(refusal('3 b'), [['nothing_to_set', 'Give a depth in mm, under, bop, sup, rec N, furc N, mob N, mgj N or mgd.']]);
  });
  it('mobility with a depth but no site is still missing a site', () => {
    assert.deepEqual(refusal('30 mob 2 4').map((e) => e[0]), ['no_sites']);
  });
  it('the preview names the site, the readings, the furcation and the mobility', () => {
    assert.equal(ok('30 bm 5 bop furc 2 mob 2', ctx({ perioTab: true })).preview, 'Perio #30 B: depth 5 mm, bleeding, furcation 2; mobility 2');
    assert.equal(ok('30 mob 2', ctx({ perioTab: true })).preview, 'Perio #30: mobility 2');
    assert.equal(ok('30 b furc 2', ctx({ perioTab: true })).preview, 'Perio #30 B: furcation 2');
  });
});

describe('errors and warnings', () => {
  it('an alloy on composite is an error', () => {
    assert.deepEqual(errors('e 19 crown composite noble'), ['alloy_needs_metal']);
  });
  it('a surface-scope finding without surfaces blocks', () => {
    assert.deepEqual(errors('c 30 caries'), ['surfaces_required']);
    assert.deepEqual(errors('e 14 amalgam'), ['surfaces_required']);
    assert.deepEqual(errors('e 14 sealant'), ['surfaces_required']);
  });
  it('a whole-tooth finding with surfaces blocks', () => {
    assert.deepEqual(errors('e 19 mo crown'), ['surfaces_not_allowed']);
    assert.deepEqual(errors('m 28 mo'), ['surfaces_not_allowed']);
    assert.deepEqual(errors('c 4 d impacted'), ['surfaces_not_allowed']);
  });
  it('either-scope findings take surfaces or not', () => {
    assert.ok(ok('c 5 fracture').commands.length === 1);
    assert.ok(ok('c 5 mo fracture').commands.length === 1);
  });
  it('other needs a label, and takes the words after it', () => {
    assert.deepEqual(errors('c 5 other'), ['label_required']);
    assert.deepEqual(ok('c 5 other cracked cusp').commands, [finding('condition_other', tooth(5), { label: 'cracked cusp' })]);
  });
  it('a material on a type that takes none is an error', () => {
    assert.deepEqual(errors('c 30 do caries gold'), ['material_not_allowed']);
    assert.deepEqual(errors('e 18 rc gold'), ['material_not_allowed']);
    assert.deepEqual(errors('m 28 gold'), ['material_not_allowed']);
  });
  it('an existing crown with no material is recorded as unknown, with a warning', () => {
    const r = ok('e 19 crown');
    assert.deepEqual(r.commands, [finding('existing_crown', tooth(19), { material: 'unknown' })]);
    assert.deepEqual(r.warnings.map((w) => w.code), ['material_unknown']);
  });
  it('denture findings sit on an arch, not a tooth', () => {
    assert.deepEqual(ok('e upper denture').commands, [finding('existing_denture_full', region('arch', 'upper'))]);
    assert.deepEqual(errors('e denture'), ['arch_target_required']);
    assert.deepEqual(errors('e 5 upper denture'), ['arch_target_required']);
  });
  it('an unknown word is an error that names the word', () => {
    const r = parse('14 mod wibble', ctx());
    assert.equal(r.ok, false);
    if (!r.ok) {
      assert.deepEqual(r.errors.map((e) => [e.code, e.token]), [['unknown_word', 'wibble']]);
    }
    assert.deepEqual(errors('c 30 do carries'), ['unknown_word']);
  });
  it('empty, bad tooth numbers, conflicting types, missing type', () => {
    assert.deepEqual(errors('   '), ['empty']);
    assert.deepEqual(errors('p 0 r'), ['bad_tooth']);
    assert.deepEqual(errors('14 mo r a'), ['conflicting_types']);
    assert.deepEqual(errors('e 14'), ['type_required']);
    assert.deepEqual(errors('14 mo'), ['type_required']);
  });
  it('a procedure with no tooth, and a type that does not fit the state', () => {
    assert.deepEqual(errors('c'), ['type_required']);
    assert.deepEqual(errors('r'), ['tooth_required']);
    assert.deepEqual(errors('c 14 crown'), ['type_not_for_state']);
    assert.deepEqual(errors('p 14 caries'), ['type_not_for_state']);
  });
  it('bridge needs a same-arch span with a pontic; a done bridge is refused', () => {
    assert.deepEqual(errors('3-4 b'), ['bridge_needs_pontic']);
    assert.deepEqual(errors('14 18 b'), ['bridge_one_arch']);
    assert.deepEqual(errors('d 3-5 b'), ['bridge_not_done']);
  });
  it('a done line with a plan-less crown records its material (FP-130)', () => {
    const done = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'record_completed_procedure' }>).input;
    const i = done('d 19 c gold');
    assert.deepEqual([i.material, i.alloy, i.plan_item_id], ['gold', null, null]);
    assert.deepEqual([done('d 19 c').material, done('d 19 c').alloy], [null, null]);
    assert.deepEqual(ok('d 14 mo a').commands.length, 1);
  });
  it('resin and amalgam keep the implied material off the done line, as plan items do', () => {
    const done = (line: string) => (ok(line).commands[0] as Extract<CoreCommand, { command: 'record_completed_procedure' }>).input;
    for (const line of ['d 14 mo r', 'd 14 mo a', 'd 14 mo r composite', 'd 14 mo amalgam']) {
      assert.deepEqual([done(line).material, done(line).alloy], [null, null], line);
    }
  });
  it('a done line refuses a material on a type that takes none, and an alloy off a metal', () => {
    assert.deepEqual(errors('d 19 x gold'), ['material_not_allowed']);
    assert.deepEqual(errors('d 14 mo r gold'), ['material_conflict']);
    assert.deepEqual(errors('d 19 c composite noble'), ['alloy_needs_metal']);
    assert.deepEqual(errors('d 14 mo a high-noble'), ['alloy_needs_metal']);
  });
  it('material on a plan item only for crown and bridge', () => {
    assert.deepEqual(errors('14 x gold'), ['material_not_allowed']);
    assert.deepEqual(errors('14 mo r gold'), ['material_conflict']);
  });
});


describe('entry date', () => {
  it('sends the entry date for findings and direct completions', () => {
    for (const line of ['m 28', 'e 19 crown gold', 'c 30 do caries', 'd 14 mod r']) {
      const result = parse(line, ctx({ entryDate: '2025-10-20' }));
      assert.ok(result.ok, JSON.stringify(result));
      for (const command of result.commands) {
        assert.ok('input' in command);
        assert.equal('observed_on' in command.input ? command.input.observed_on : 'service_date' in command.input ? command.input.service_date : null, '2025-10-20');
      }
    }
  });

  it('sends the entry date when completing a planned item', () => {
    const result = parse('d 14', ctx({ entryDate: '2025-10-20', plannedItems: [{ planItemId: 'item-1', procedureCodeId: 'ph-crown', target: tooth(14), label: 'crown' }] }));
    assert.ok(result.ok, JSON.stringify(result));
    assert.equal(result.commands[0].command, 'complete_procedure');
    assert.ok('input' in result.commands[0] && 'service_date' in result.commands[0].input);
    assert.equal(result.commands[0].input.service_date, '2025-10-20');
  });

  it('sends the unset date for a cleared date control so the core refuses it', () => {
    const result = parse('m 28', ctx({ entryDate: '' }));
    assert.ok(result.ok, JSON.stringify(result));
    assert.ok('input' in result.commands[0] && 'observed_on' in result.commands[0].input);
    assert.equal(result.commands[0].input.observed_on, '0001-01-01');
  });
});

describe('phase token', () => {
  function planned(input: string) {
    const result = ok(input);
    assert.equal(result.commands.length, 1);
    const command = result.commands[0];
    assert.equal(command.command, 'plan_items');
    if (command.command !== 'plan_items') throw new Error('unreachable');
    return { preview: result.preview, items: command.items };
  }

  function refused(input: string) {
    const result = parse(input, ctx());
    assert.equal(result.ok, false, JSON.stringify(result));
    if (result.ok) throw new Error('unreachable');
    return result.errors.map((error) => [error.code, error.message]);
  }

  it('a typed phase is posted on an ordinary planned item and on every bridge unit', () => {
    const crown = planned('14 ph2 crown');
    assert.equal(crown.preview, 'Plan crown #14 · phase 2');
    assert.deepEqual(
      crown.items.map((item) => item.phase),
      [2],
    );
    const bridge = planned('20-22 b ph2');
    assert.equal(bridge.preview, 'Plan bridge: retainers #20, #22, pontic #21 · phase 2');
    assert.deepEqual(
      bridge.items.map((item) => item.phase),
      [2, 2, 2],
    );
    assert.deepEqual(
      bridge.items.map((item) => item.target.tooth),
      ['20', '21', '22'],
    );
  });

  it('a plan line without a phase token stays on phase 1 and the preview does not name a phase', () => {
    const crown = planned('14 crown');
    assert.equal(crown.preview, 'Plan crown #14');
    assert.deepEqual(
      crown.items.map((item) => item.phase),
      [1],
    );
    const bridge = planned('20-22 b');
    assert.equal(bridge.preview, 'Plan bridge: retainers #20, #22, pontic #21');
    assert.deepEqual(
      bridge.items.map((item) => item.phase),
      [1, 1, 1],
    );
  });

  it('a repeated phase token is one phase', () => {
    const crown = planned('14 crown ph2 ph2');
    assert.equal(crown.preview, 'Plan crown #14 · phase 2');
    assert.deepEqual(
      crown.items.map((item) => item.phase),
      [2],
    );
  });

  it('two phase tokens are refused and post nothing', () => {
    assert.deepEqual(refused('14 crown ph2 ph3'), [['conflicting_phases', 'The line names more than one phase.']]);
  });

  it('a phase token on a done, existing, condition or missing line is refused and posts nothing', () => {
    const message = 'A phase applies to a planned item only.';
    for (const line of ['d 14 crown pfm ph2', 'e 14 crown pfm ph2', 'c 14 crown pfm ph2', 'm 14 ph2']) {
      assert.deepEqual(refused(line), [['phase_needs_plan', message]], line);
    }
  });

  it('ph0 and ph10 are unknown words and not phases', () => {
    for (const token of ['ph0', 'ph10']) {
      assert.deepEqual(refused(`14 crown ${token}`), [
        ['unknown_word', `"${token}" is not a state, tooth, surface, procedure, finding type or material.`],
      ]);
    }
  });
});

describe('perio band report', () => {
  const line = (text: string): { preview: string; commands: CoreCommand[] } => {
    const result = parse(text, ctx({ perioTab: true }));
    assert.ok(result.ok, JSON.stringify(result));
    return { preview: result.preview, commands: result.commands };
  };
  it('groups sites by written parts and names only requested kept parts', () => {
    const { preview, commands } = line('16 b 5 bop');
    assert.equal(perioReportPreview(preview, commands, [
      { tooth: 16, site: 'DB', depth_mm: null, under_threshold: false, bleeding: true, suppuration: null, recession_mm: null },
      { tooth: 16, site: 'B', depth_mm: 5, under_threshold: false, bleeding: true, suppuration: null, recession_mm: null },
      { tooth: 16, site: 'MB', depth_mm: 5, under_threshold: false, bleeding: true, suppuration: null, recession_mm: null },
    ]), 'Perio #16 B, MB: depth 5 mm, bleeding; DB: bleeding (depth kept)');
  });
  it('leaves identical written parts without grouping noise', () => {
    const { preview, commands } = line('16 b 5 bop');
    assert.equal(perioReportPreview(preview, commands, ['DB', 'B', 'MB'].map((site) => ({
      tooth: 16, site: site as 'DB' | 'B' | 'MB', depth_mm: 5, under_threshold: false, bleeding: true, suppuration: null, recession_mm: null,
    }))), 'Perio #16 DB/B/MB: depth 5 mm, bleeding');
  });
  it('reports an under mark written, and an under mark kept where a depth already stood', () => {
    const { preview, commands } = line('9 b under');
    const row = (site: 'DB' | 'B' | 'MB', under: boolean) => ({ tooth: 9, site, depth_mm: null, under_threshold: under, bleeding: null, suppuration: null, recession_mm: null });
    assert.equal(
      perioReportPreview(preview, commands, [row('DB', true), row('MB', true)]),
      'Perio #9 DB, MB: under threshold; B: depth kept',
    );
  });
  it('names the recorded sites and the kept site', () => {
    const { preview, commands } = line('9 b 4');
    assert.equal(perioReportPreview(preview, commands, [...['DB', 'B'].map((site) => ({ tooth: 9, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null }))]), 'Perio #9 DB, B: depth 4 mm; MB: depth kept');
  });
  it('names the replaced named site when the band part was all kept', () => {
    const { preview, commands } = line('13 b mb 4');
    assert.equal(perioReportPreview(preview, commands, [...['MB'].map((site) => ({ tooth: 13, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null }))]), 'Perio #13 MB: depth 4 mm; DB, B: depth kept');
  });
  it('leaves the preview alone when every band site was recorded', () => {
    const { preview, commands } = line('9 b 4');
    assert.equal(perioReportPreview(preview, commands, [...['DB', 'B', 'MB'].map((site) => ({ tooth: 9, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null }))]), 'Perio #9 DB/B/MB: depth 4 mm');
  });
  it('leaves a single named site alone', () => {
    const { preview, commands } = line('9 mb 4');
    assert.equal(perioReportPreview(preview, commands, [...['MB'].map((site) => ({ tooth: 9, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null }))]), 'Perio #9 MB: depth 4 mm');
  });
  it('names the tooth with each kept site when a range skips different sites', () => {
    const { preview, commands } = line('9-10 b 4');
    assert.equal(
      perioReportPreview(preview, commands, [
        ...['DB', 'B'].map((site) => ({ tooth: 9, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null })),
        ...['DB', 'B', 'MB'].map((site) => ({ tooth: 10, site: site as 'DB' | 'B' | 'MB', depth_mm: 4, under_threshold: false, bleeding: null, suppuration: null, recession_mm: null })),
      ]),
      'Perio #9 DB, B: depth 4 mm; MB: depth kept; #10 DB, B, MB: depth 4 mm',
    );
  });
});

describe('PK-278: a reason on an entry line is the missing-tooth override', () => {
  it('d 16 crown reason lost filling history sends the reason on the completed procedure', () => {
    const r = ok('d 16 crown reason lost filling history');
    assert.deepEqual(r.commands, [
      {
        command: 'record_completed_procedure',
        input: {
          chart_id: CHART,
          procedure_code_id: 'ph-crown',
          service_date: TODAY,
          provider_id: 'prov-1',
          office_id: 'office-1',
          target: tooth(16),
          plan_item_id: null,
          material: null,
          alloy: null,
          missing_tooth_override: 'lost filling history',
        },
      },
    ]);
  });
  it('because works like reason', () => {
    const r = ok('d 16 crown because patient insists');
    assert.equal((r.commands[0] as Extract<CoreCommand, { command: 'record_completed_procedure' }>).input.missing_tooth_override, 'patient insists');
  });
  it('a condition line sends the reason on the finding', () => {
    assert.deepEqual(ok('c 16 o caries reason old record shows it').commands, [
      finding('caries', tooth(16, 'O'), { missing_tooth_override: 'old record shows it' }),
    ]);
  });
  it('the words after the cut are free text and never parsed as line words', () => {
    const r = ok('c 16 o caries reason m 28 x crown');
    assert.deepEqual(r.commands, [finding('caries', tooth(16, 'O'), { missing_tooth_override: 'm 28 x crown' })]);
  });
  it('every command of a multi-tooth line carries the reason', () => {
    const r = ok('c 14 16 o caries reason chart was wrong');
    assert.deepEqual(r.commands, [
      finding('caries', tooth(14, 'O'), { missing_tooth_override: 'chart was wrong' }),
      finding('caries', tooth(16, 'O'), { missing_tooth_override: 'chart was wrong' }),
    ]);
  });
  it('the preview shows the reason', () => {
    assert.equal(ok('d 16 crown reason lost filling history').preview.endsWith('(reason: lost filling history)'), true);
  });
  it('a line without a reason carries no override field', () => {
    const r = ok('d 16 crown');
    assert.equal('missing_tooth_override' in (r.commands[0] as { input: object }).input, false);
  });
  it('reason on a plan line is refused as reason_not_allowed', () => {
    assert.deepEqual(errors('16 crown reason lost filling history'), ['reason_not_allowed']);
  });
  it('a reason word with no text after it says what to type', () => {
    const r = parse('d 16 crown reason', ctx());
    assert.equal(r.ok, false);
    if (r.ok) throw new Error('unreachable');
    assert.deepEqual(r.errors.map((e) => e.code), ['reason_text_required']);
    assert.equal(r.errors[0].message, 'Type the reason after reason, for example d 16 crown reason lost filling history.');
  });
});

describe('PK-278: the preview says when a typed tooth is shown missing', () => {
  const missing = new Set([16, 19]);
  const presenceCodes = presenceMarkCodeIds([
    { id: 'ph-extraction', chartEffect: 'extraction' },
    { id: 'ph-implant', chartEffect: 'implant' },
    { id: 'ph-pontic', chartEffect: 'pontic' },
    { id: 'ph-crown', chartEffect: 'crown' },
    { id: 'ph-x9999', chartEffect: null },
  ]);
  const hint = (line: string) => missingToothHint(ok(line).commands, missing, presenceCodes);
  it('names the missing tooth and says to add a reason', () => {
    assert.equal(hint('d 16 crown'), 'Tooth #16 is shown missing. Add reason <why> to chart on it anyway.');
  });
  it('names every missing tooth of a multi-tooth line and no other', () => {
    assert.equal(hint('c 14 16 19 o caries'), 'Teeth #16, #19 are shown missing. Add reason <why> to chart on them anyway.');
  });
  it('is empty for a tooth that is not missing', () => {
    assert.equal(hint('d 14 crown'), '');
  });
  it('is empty once the line carries a reason', () => {
    assert.equal(hint('d 16 crown reason lost filling history'), '');
  });
  it('is empty for a plan line and for a finding that is itself a presence mark', () => {
    assert.equal(hint('16 crown'), '');
    assert.equal(hint('m 16'), '');
  });
  it('is empty for a procedure whose code is an extraction or an implant', () => {
    assert.equal(hint('d 16 x'), '');
    assert.equal(hint('d 16 implant'), '');
  });
  it('still shows for a code with no chart effect and for a painting code', () => {
    assert.equal(hint('d 16 x9999'), 'Tooth #16 is shown missing. Add reason <why> to chart on it anyway.');
    assert.equal(hint('d 16 crown'), 'Tooth #16 is shown missing. Add reason <why> to chart on it anyway.');
  });
  it('presenceMarkCodeIds picks exactly the implant, pontic and extraction codes', () => {
    assert.deepEqual([...presenceCodes].sort(), ['ph-extraction', 'ph-implant', 'ph-pontic']);
  });
});

describe('PK-383: the preview refuses a procedure whose code is not in force on its date', () => {
  const firstEffective = firstEffectiveByCode([
    { id: 'ph-crown', firstEffectiveFrom: '2027-01-01' },
    { id: 'ph-x9999', firstEffectiveFrom: '2026-11-06' },
    { id: 'ph-extraction', firstEffectiveFrom: null },
    { id: 'ph-implant', firstEffectiveFrom: '2025-01-01' },
  ]);
  const block = (line: string, c: QuickLineContext = ctx()) => codeNotInForceBlock(ok(line, c).commands, firstEffective);
  it('says what the server says for a code whose first revision is after the entry date', () => {
    assert.equal(block('d 14 crown'), 'That code was not valid on the date of service. Choose a code that was.');
    assert.equal(CODE_NOT_IN_FORCE_MESSAGE, 'That code was not valid on the date of service. Choose a code that was.');
  });
  it('says it for a code with no revision at all', () => {
    assert.equal(block('d 14 x'), CODE_NOT_IN_FORCE_MESSAGE);
  });
  it('allows a code whose first revision is the entry date or earlier', () => {
    assert.equal(block('d 14 x9999'), '');
    assert.equal(block('d 14 implant'), '');
  });
  it('judges the line by its entry date, not by today', () => {
    assert.equal(block('d 14 crown', ctx({ entryDate: '2027-01-01' })), '');
    assert.equal(block('d 14 x9999', ctx({ entryDate: '2026-11-05' })), CODE_NOT_IN_FORCE_MESSAGE);
  });
  it('refuses completing a planned item whose code is not in force on the entry date', () => {
    const planned = { planItemId: 'pi-1', procedureCodeId: 'ph-crown', target: tooth(14, null), label: 'crown' };
    const result = ok('d 14', ctx({ plannedItems: [planned] }));
    assert.equal(result.commands[0].command, 'complete_procedure');
    assert.equal(codeNotInForceBlock(result.commands, firstEffective), CODE_NOT_IN_FORCE_MESSAGE);
    assert.equal(
      codeNotInForceBlock(ok('d 14', ctx({ plannedItems: [planned], entryDate: '2027-01-01' })).commands, firstEffective),
      '',
    );
  });
  it('does not block a plan line', () => {
    assert.equal(block('14 crown'), '');
  });
  it('ignores a code missing from the catalog so the server decides', () => {
    assert.equal(block('d 14 r'), '');
  });
});

describe('probe jump line', () => {
  it('names one tooth and exactly one site, using the same site words as an entry', () => {
    assert.deepEqual(probeJumpOf('6 dl'), { tooth: 6, site: 'DL' });
    assert.deepEqual(probeJumpOf('14 MB'), { tooth: 14, site: 'MB' });
    assert.deepEqual(probeJumpOf('3 bm'), { tooth: 3, site: 'B' });
    assert.deepEqual(probeJumpOf('3 lm'), { tooth: 3, site: 'L' });
    assert.deepEqual(probeJumpOf('3 db'), { tooth: 3, site: 'DB' });
    assert.deepEqual(probeJumpOf('3 ml'), { tooth: 3, site: 'ML' });
  });

  it('is not a jump once a part, a band, a range or a second site is named', () => {
    for (const line of ['6 dl 4', '6 dl bop', '6 dl under', '6 b', '6 l', '6 mb dl', '6-8 dl', '6 7 dl', 'dl', '6', '', '6 dl rec 2', '0 dl', '33 dl']) {
      assert.equal(probeJumpOf(line), null, line);
    }
  });
});

describe('the visit a completion is recorded against', () => {
  const VISIT = 'visit-7';
  const planned = { planItemId: 'pi-1', procedureCodeId: 'ph-resin-2', target: tooth(14, 'MO'), label: 'resin MO' };
  const bodies = (input: string, over: Partial<QuickLineContext>) =>
    ok(input, ctx({ plannedItems: [planned], ...over })).commands.map((command) => JSON.stringify(command));

  it('an unplanned completion carries the visit id when the chart has a visit and the date is today', () => {
    const [command] = ok('d 8 mi r', ctx({ visitAppointmentId: VISIT })).commands;
    assert.equal(command.command, 'record_completed_procedure');
    if (command.command !== 'record_completed_procedure') return;
    assert.equal(command.input.appointment_id, VISIT);
    assert.equal(carriesVisitLink(command), true);
  });

  it('completing a planned item carries the visit id', () => {
    const [command] = ok('d 14', ctx({ plannedItems: [planned], visitAppointmentId: VISIT })).commands;
    assert.equal(command.command, 'complete_procedure');
    if (command.command !== 'complete_procedure') return;
    assert.equal(command.input.appointment_id, VISIT);
  });

  it('a repeated completion carries the visit id', () => {
    const repeated = repeatOnSelection('d 8 mi r', ctx({ visitAppointmentId: VISIT, selection: [9] }));
    assert.equal(repeated.ok, true);
    if (!repeated.ok) return;
    assert.equal(repeated.commands.length, 1);
    assert.equal(repeated.commands[0].command, 'record_completed_procedure');
    assert.equal(carriesVisitLink(repeated.commands[0]), true);
    const bare = repeatOnSelection('d 8 mi r', ctx({ selection: [9] }));
    assert.equal(bare.ok && JSON.stringify(bare.commands).includes('appointment_id'), false);
  });

  it('without a visit the body has no appointment_id key at all', () => {
    for (const visitAppointmentId of [undefined, null]) {
      const unplanned = ok('d 8 mi r', ctx({ visitAppointmentId })).commands[0];
      const done = ok('d 14', ctx({ plannedItems: [planned], visitAppointmentId })).commands[0];
      for (const command of [unplanned, done]) {
        assert.equal(JSON.stringify(command).includes('appointment_id'), false);
        assert.equal(carriesVisitLink(command), false);
      }
    }
  });

  it('a back-dated completion carries no visit id, planned or not', () => {
    const entryDate = '2026-11-02';
    for (const body of [...bodies('d 8 mi r', { visitAppointmentId: VISIT, entryDate }), ...bodies('d 14', { visitAppointmentId: VISIT, entryDate })]) {
      assert.equal(body.includes('appointment_id'), false);
      assert.equal(body.includes(`"service_date":"${entryDate}"`), true);
    }
  });

  it('a completion with no date carries no visit id', () => {
    const [body] = bodies('d 8 mi r', { visitAppointmentId: VISIT, entryDate: '' });
    assert.equal(body.includes('appointment_id'), false);
  });

  it('an entry date equal to today still carries the visit id', () => {
    const [body] = bodies('d 8 mi r', { visitAppointmentId: VISIT, entryDate: TODAY });
    assert.equal(body.includes(`"appointment_id":"${VISIT}"`), true);
  });

  it('findings and plan lines never carry a visit id', () => {
    for (const line of ['m 28', 'x 16', 'p 8 mi r']) {
      const result = ok(line, ctx({ visitAppointmentId: VISIT }));
      assert.equal(JSON.stringify(result.commands).includes('appointment_id'), false, line);
    }
  });
});
