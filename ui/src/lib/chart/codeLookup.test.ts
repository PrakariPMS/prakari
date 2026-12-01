import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { codeLookup, prophyDentition, type CatalogCode, type ProphyDentition } from './codeLookup.ts';
import { parse } from './quickLine.ts';
import { chartQuickLine } from '../menu/chart.ts';

function row(over: Partial<CatalogCode> & Pick<CatalogCode, 'id' | 'code'>): CatalogCode {
  return {
    label: over.code,
    treatmentArea: null,
    surfaceCount: null,
    chartEffect: null,
    ...over,
  };
}

const catalog: CatalogCode[] = [
  row({ id: 'ext', code: 'DEMO-EXT', chartEffect: 'extraction' }),
  row({ id: 'rest-a', code: 'D2140', label: 'amalgam one surface', chartEffect: 'restoration', surfaceCount: 1 }),
  row({ id: 'rest-r', code: 'D2330', label: 'resin one surface', chartEffect: 'restoration', surfaceCount: 1 }),
  row({ id: 'rest-bare', code: 'T3001', label: 'T3001', chartEffect: 'restoration' }),
  row({ id: 'quad', code: 'DEMO-QUAD' }),
  row({ id: 'crown', code: 'D2750', label: 'crown', chartEffect: 'crown', treatmentArea: 'tooth' }),
  row({ id: 'odd', code: 'X1', treatmentArea: 'not-a-real-area' }),
];

describe('codeLookup', () => {
  it('resolves a procedure key from chart effect', () => {
    const found = codeLookup(catalog).forKey('extraction', {
      surfaceCount: 0,
      toothClass: 'molar',
      material: null,
    });
    assert.deepEqual(found, {
      id: 'ext',
      label: 'DEMO-EXT',
      treatmentArea: null,
      surfaceCount: null,
    });
  });

  it('prefers the restoration whose name matches resin or amalgam', () => {
    const shape = { surfaceCount: 1, toothClass: 'molar' as const, material: null };
    assert.equal(codeLookup(catalog).forKey('resin', shape)?.id, 'rest-r');
    assert.equal(codeLookup(catalog).forKey('amalgam', shape)?.id, 'rest-a');
  });

  it('uses the first restoration in code order when none names resin or amalgam', () => {
    const bare = catalog.filter((code) => code.id === 'rest-bare' || code.id === 'ext');
    const found = codeLookup(bare).forKey('resin', {
      surfaceCount: 1,
      toothClass: null,
      material: null,
    });
    assert.equal(found?.id, 'rest-bare');
  });

  it('matches a code number without caring about case', () => {
    const found = codeLookup(catalog).byNumber('demo-ext');
    assert.equal(found?.id, 'ext');
    assert.equal(codeLookup(catalog).byNumber('missing'), null);
  });

  it('drops a treatment area the parser does not know', () => {
    const found = codeLookup(catalog).byNumber('X1');
    assert.equal(found?.treatmentArea, null);
  });

  it('returns null when no code has that effect', () => {
    assert.equal(
      codeLookup(catalog).forKey('sealant', { surfaceCount: 0, toothClass: null, material: null }),
      null,
    );
  });
});

it('the quadrant menu and typed scaling resolve the quadrant scaling catalog code', () => {
  const context = {
    selection: [], perioTab: false, chartId: 'chart', today: '2026-11-08',
    providerId: 'provider', officeId: 'office', codeEdition: '2026',
    codes: codeLookup([row({ id: 'quad', code: 'DEMO-SCAL', label: 'Scaling and root planing', treatmentArea: 'quadrant' })]),
  };
  const line = chartQuickLine('record.plan.scaling.ur', [], '');
  assert.ok('line' in line);
  const menu = parse(line.line, context);
  const typed = parse('p ur scal', context);
  assert.ok(menu.ok && typed.ok);
  assert.deepEqual(menu.commands, typed.commands);
  assert.deepEqual(menu.commands, [{ command: 'plan_items', items: [{
    procedure_code_id: 'quad', phase: 1, material: null, alloy: null,
    target: { numbering_system: null, tooth: null, surfaces: null, region_kind: 'quadrant', region: 'upper_right' },
  }] }]);
});

describe('prophyDentition', () => {
  it('returns child for patients under 14 years old and adult starting on the 14th birthday', () => {
    const cases: Array<[boolean, string | null, string, ProphyDentition]> = [
      [false, '2017-11-03', '2026-11-03', 'child'],
      [false, '2013-11-03', '2026-11-03', 'child'],
      [false, '2012-11-04', '2026-11-03', 'child'],
      [false, '2012-11-03', '2026-11-03', 'adult'],
      [false, '2012-11-02', '2026-11-03', 'adult'],
      [false, '2012-03-15', '2026-11-03', 'adult'],
      [false, '2012-12-01', '2026-11-03', 'child'],
      [false, '1988-05-10', '2026-11-03', 'adult'],
    ];
    for (const [showPrimary, birthDate, today, expected] of cases) {
      assert.equal(prophyDentition(showPrimary, birthDate, today), expected);
    }
  });

  it('returns child whenever showPrimaryTeeth is true regardless of age or missing birth date', () => {
    assert.equal(prophyDentition(true, '2012-11-03', '2026-11-03'), 'child');
    assert.equal(prophyDentition(true, '1988-05-10', '2026-11-03'), 'child');
    assert.equal(prophyDentition(true, null, '2026-11-03'), 'child');
  });

  it('returns adult when showPrimaryTeeth is false and birth date is null or malformed', () => {
    assert.equal(prophyDentition(false, null, '2026-11-03'), 'adult');
    assert.equal(prophyDentition(false, 'not-a-date', '2026-11-03'), 'adult');
    assert.equal(prophyDentition(false, '2017-11-03', 'bad-today'), 'adult');
  });
});

describe('codeLookup prophylaxis dentition resolution', () => {
  const shape = { surfaceCount: 0, toothClass: null, material: null };

  const demoOrder: CatalogCode[] = [
    row({ id: 'child-prophy', code: 'D1120', label: 'Prophylaxis, child', treatmentArea: 'mouth' }),
    row({ id: 'sealant', code: 'D1351', label: 'Sealant - per tooth', chartEffect: 'sealant', treatmentArea: 'tooth' }),
    row({ id: 'generic-prophy', code: 'DEMO-PROPHY', label: 'Prophylaxis', treatmentArea: 'mouth' }),
  ];

  const fullCdt: CatalogCode[] = [
    row({ id: 'child-prophy', code: 'D1120', label: 'Prophylaxis, child', treatmentArea: 'mouth' }),
    row({ id: 'generic-prophy', code: 'DEMO-PROPHY', label: 'Prophylaxis', treatmentArea: 'mouth' }),
    row({ id: 'adult-prophy', code: 'D1110', label: 'Prophylaxis, adult', treatmentArea: 'mouth' }),
  ];

  it('prefers child/D1120 for child dentition and non-child prophy for adult dentition even when child sorts first', () => {
    assert.equal(codeLookup(demoOrder, 'child').forKey('prophy', shape)?.id, 'child-prophy');
    assert.equal(codeLookup(demoOrder, 'adult').forKey('prophy', shape)?.id, 'generic-prophy');
    assert.equal(codeLookup(demoOrder).forKey('prophy', shape)?.id, 'generic-prophy');
  });

  it('prefers explicit adult/D1110 over generic prophy for adult dentition', () => {
    assert.equal(codeLookup(fullCdt, 'adult').forKey('prophy', shape)?.id, 'adult-prophy');
    assert.equal(codeLookup(fullCdt, 'child').forKey('prophy', shape)?.id, 'child-prophy');
  });

  it('matches child and adult case-insensitively in either code or label', () => {
    const byLabel: CatalogCode[] = [
      row({ id: 'kid', code: 'P-01', label: 'Prophylaxis - CHILD', treatmentArea: 'mouth' }),
      row({ id: 'grown', code: 'P-02', label: 'Prophylaxis - ADULT', treatmentArea: 'mouth' }),
    ];
    assert.equal(codeLookup(byLabel, 'child').forKey('prophy', shape)?.id, 'kid');
    assert.equal(codeLookup(byLabel, 'adult').forKey('prophy', shape)?.id, 'grown');

    const byCodeOnly: CatalogCode[] = [
      row({ id: 'c1120', code: 'd1120', label: 'd1120', treatmentArea: 'mouth' }),
      row({ id: 'c1110', code: 'd1110', label: 'd1110', treatmentArea: 'mouth' }),
    ];
    assert.equal(codeLookup(byCodeOnly, 'child').forKey('prophy', shape)?.id, 'c1120');
    assert.equal(codeLookup(byCodeOnly, 'adult').forKey('prophy', shape)?.id, 'c1110');
  });

  it('falls back to the prophy pool when the preferred dentition code is absent', () => {
    const onlyGeneric = [row({ id: 'generic-prophy', code: 'DEMO-PROPHY', label: 'Prophylaxis', treatmentArea: 'mouth' })];
    assert.equal(codeLookup(onlyGeneric, 'child').forKey('prophy', shape)?.id, 'generic-prophy');
    assert.equal(codeLookup(onlyGeneric, 'adult').forKey('prophy', shape)?.id, 'generic-prophy');

    const onlyChild = [row({ id: 'child-prophy', code: 'D1120', label: 'Prophylaxis, child', treatmentArea: 'mouth' })];
    assert.equal(codeLookup(onlyChild, 'adult').forKey('prophy', shape)?.id, 'child-prophy');
  });

  it('keeps explicit byNumber override regardless of dentition', () => {
    const childLookup = codeLookup(fullCdt, 'child');
    assert.equal(childLookup.byNumber('D1110')?.id, 'adult-prophy');
    assert.equal(childLookup.byNumber('demo-prophy')?.id, 'generic-prophy');
    const adultLookup = codeLookup(fullCdt, 'adult');
    assert.equal(adultLookup.byNumber('d1120')?.id, 'child-prophy');
  });

  it('resolves quick line prophy by dentition, allows explicit code override, and posts D1351 sealants on permanent first molars', () => {
    const baseContext = {
      selection: [],
      perioTab: false,
      chartId: 'chart',
      today: '2026-11-08',
      providerId: 'provider',
      officeId: 'office',
      codeEdition: '2026',
    };
    const childProphy = parse('d prophy', { ...baseContext, codes: codeLookup(fullCdt, 'child') });
    assert.ok(childProphy.ok);
    assert.deepEqual(childProphy.commands, [{
      command: 'record_completed_procedure',
      input: {
        chart_id: 'chart',
        procedure_code_id: 'child-prophy',
        service_date: '2026-11-08',
        provider_id: 'provider',
        office_id: 'office',
        target: { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null },
        plan_item_id: null,
        material: null,
        alloy: null,
      },
    }]);

    const adultOverride = parse('d D1110', { ...baseContext, codes: codeLookup(fullCdt, 'child') });
    assert.ok(adultOverride.ok);
    assert.equal(
      adultOverride.commands[0]?.command === 'record_completed_procedure'
        ? adultOverride.commands[0].input.procedure_code_id
        : null,
      'adult-prophy',
    );

    const adultProphy = parse('p prophy', { ...baseContext, codes: codeLookup(demoOrder, 'adult') });
    assert.ok(adultProphy.ok);
    assert.deepEqual(adultProphy.commands, [{
      command: 'plan_items',
      items: [{
        procedure_code_id: 'generic-prophy',
        phase: 1,
        target: { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null },
        material: null,
        alloy: null,
      }],
    }]);

    const sealants = parse('d 3 14 19 30 s', { ...baseContext, codes: codeLookup(demoOrder, 'child') });
    assert.ok(sealants.ok);
    assert.deepEqual(sealants.warnings, []);
    assert.deepEqual(
      sealants.commands.map((command) =>
        command.command === 'record_completed_procedure'
          ? [command.input.procedure_code_id, command.input.target.tooth]
          : null,
      ),
      [
        ['sealant', '3'],
        ['sealant', '14'],
        ['sealant', '19'],
        ['sealant', '30'],
      ],
    );
  });
});
