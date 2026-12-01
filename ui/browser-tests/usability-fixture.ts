import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

export type FixtureTarget = {
  numbering_system: string | null;
  tooth: string | null;
  surfaces: string | null;
  region_kind: string | null;
  region: string | null;
};

export type FixtureFinding = {
  chart_id: string;
  finding_type: string;
  observed_on: string;
  target: FixtureTarget;
  material: string | null;
  alloy: string | null;
  label: string | null;
  missing_reason: string | null;
};

export type FixturePlanItem = {
  procedure_code_id: string;
  phase: number;
  target: FixtureTarget;
  material: string | null;
  alloy: string | null;
};

type FixtureStep = {
  payload: {
    command: string;
    input?: FixtureFinding;
    items?: FixturePlanItem[];
    reason?: string;
  };
};

type FixtureTask = { number: number; variants: Array<{ name: string; steps: FixtureStep[] }> };

const fixture = JSON.parse(
  readFileSync(new URL('../../tests/fixtures/usability_nine.json', import.meta.url), 'utf8'),
) as { tasks: FixtureTask[] };

function firstStep(number: number): FixtureStep {
  const step = fixture.tasks.find((task) => task.number === number)?.variants[0]?.steps[0];
  if (step === undefined) throw new Error(`fixture task ${number} has no first step`);
  return step;
}

export function fixtureFinding(number: number): FixtureFinding {
  const input = firstStep(number).payload.input;
  if (input === undefined) throw new Error(`fixture task ${number} does not record a finding`);
  return input;
}

export function fixturePlanItems(number: number): FixturePlanItem[] {
  const items = firstStep(number).payload.items;
  if (items === undefined) throw new Error(`fixture task ${number} does not plan items`);
  return items;
}

export function fixtureUndoReason(number: number): string {
  const reason = firstStep(number).payload.reason;
  if (reason === undefined) throw new Error(`fixture task ${number} does not undo`);
  return reason;
}

export function expectFixtureFinding(posted: FixtureFinding, number: number, chartId: string, observedOn: string): void {
  const expected = fixtureFinding(number);
  assert.equal(posted.chart_id, chartId);
  assert.equal(posted.finding_type, expected.finding_type);
  assert.equal(posted.observed_on, observedOn);
  assert.deepEqual(posted.target, expected.target);
  assert.equal(posted.material, expected.material);
  assert.equal(posted.alloy, expected.alloy);
  assert.equal(posted.label, expected.label);
  assert.equal(posted.missing_reason, expected.missing_reason);
}

export function expectFixturePlanCodes(items: FixturePlanItem[], number: number): void {
  const expected = fixturePlanItems(number);
  assert.equal(items.length, expected.length);
  items.forEach((item, index) => {
    const want = expected[index];
    assert.equal(item.phase, want?.phase);
    assert.equal(item.material, want?.material);
    assert.equal(item.alloy, want?.alloy);
    assert.ok(item.procedure_code_id.length > 0);
    assert.notEqual(item.procedure_code_id, want?.procedure_code_id);
  });
  assert.equal(items[2]?.procedure_code_id, items[0]?.procedure_code_id);
  assert.notEqual(items[1]?.procedure_code_id, items[0]?.procedure_code_id);
}
