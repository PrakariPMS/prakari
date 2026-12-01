import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { usabilityMenuLines } from './usabilityMenuLines.ts';
import { parse } from './quickLine.ts';
import type { CodeInfo, CodeLookup, CoreCommand, EntryRef, ProcedureKey, QuickLineContext, TreatmentArea } from './quickLine.ts';

interface FixtureCode {
  id: string;
  label: string;
  treatment_area: TreatmentArea;
}

interface FixtureStep {
  lines: string[];
  context: Partial<QuickLineContext>;
  payload: CoreCommand;
}

interface FixtureVariant {
  name: string;
  setup: FixtureStep[];
  steps: FixtureStep[];
}

interface FixtureTask {
  number: number;
  title: string;
  menu: { path: string[]; check: string };
  variants: FixtureVariant[];
}

interface Fixture {
  ids: { chart_id: string; provider_id: string; office_id: string; code_edition: string; today: string };
  codes: Partial<Record<ProcedureKey, FixtureCode>>;
  tasks: FixtureTask[];
}

const fixture = JSON.parse(readFileSync(new URL('../../../../tests/fixtures/usability_nine.json', import.meta.url), 'utf8')) as Fixture;

const codes: CodeLookup = {
  forKey(key): CodeInfo | null {
    const code = fixture.codes[key];
    return code ? { id: code.id, label: code.label, treatmentArea: code.treatment_area, surfaceCount: null } : null;
  },
  byNumber: () => null,
};

function contextFor(step: FixtureStep): QuickLineContext {
  return {
    selection: [],
    perioTab: false,
    chartId: fixture.ids.chart_id,
    today: fixture.ids.today,
    providerId: fixture.ids.provider_id,
    officeId: fixture.ids.office_id,
    codeEdition: fixture.ids.code_edition,
    codes,
    ...step.context,
  };
}

function typedReason(lines: readonly string[]): string {
  for (const line of lines) {
    const match = /(?:^|\s)(?:reason|because)\s+(.+)$/.exec(line);
    if (match?.[1]) return match[1];
  }
  return '';
}

function deleteTarget(step: FixtureStep, reason: string): EntryRef | null {
  const entries = step.context.entries ?? [];
  if (reason === '') return entries.find((entry) => entry.isLastByUser) ?? null;
  return entries.find((entry) => entry.isLastByUser === false) ?? null;
}

function assertStepParses(step: FixtureStep): void {
  for (const line of step.lines) {
    const result = parse(line, contextFor(step));
    assert.equal(result.ok, true, `"${line}" should parse, got ${JSON.stringify(result)}`);
    if (!result.ok) return;
    assert.deepEqual(result.commands, [step.payload], `"${line}"`);
  }
}

describe('the usability nine: quick lines produce the fixture payloads', () => {
  for (const task of fixture.tasks) {
    describe(`task ${task.number}: ${task.title}`, () => {
      for (const variant of task.variants) {
        it(`${variant.name}: every setup and task line parses to its expected payload`, () => {
          for (const step of [...variant.setup, ...variant.steps]) assertStepParses(step);
        });
      }
      it('the menu path produces the same payloads as the quick line', () => {
        assert.equal(
          task.menu.check,
          `task ${task.number}: ${task.title} > the menu path produces the same payloads as the quick line`,
        );
        for (const variant of task.variants) {
          const reason = typedReason(variant.steps.flatMap((step) => step.lines));
          const lines = usabilityMenuLines(task.menu.path, { reason });
          assert.equal(lines.length, variant.steps.length, `${task.title}: ${JSON.stringify(lines)}`);
          for (let index = 0; index < variant.steps.length; index += 1) {
            const step = variant.steps[index];
            const menuLine = lines[index] ?? '';
            const quick = step.lines[0] ?? '';
            const menuContext = contextFor(step);
            if (menuLine.startsWith('delete')) menuContext.selectedEntry = deleteTarget(step, reason);
            const menuParsed = parse(menuLine, menuContext);
            const quickParsed = parse(quick, contextFor(step));
            assert.equal(menuParsed.ok, true, `${menuLine} ${JSON.stringify(menuParsed)}`);
            assert.equal(quickParsed.ok, true, `${quick} ${JSON.stringify(quickParsed)}`);
            if (!menuParsed.ok || !quickParsed.ok) return;
            assert.deepEqual(menuParsed.commands, quickParsed.commands, menuLine);
            assert.deepEqual(menuParsed.commands, [step.payload], menuLine);
          }
        }
      });
    });
  }

  it('the fixture holds tasks 1 to 9 once each, every one with a menu path', () => {
    assert.deepEqual(
      fixture.tasks.map((t) => t.number),
      [1, 2, 3, 4, 5, 6, 7, 8, 9],
    );
    for (const task of fixture.tasks) assert.ok(task.menu.path.length > 0, `task ${task.number}`);
  });
});
