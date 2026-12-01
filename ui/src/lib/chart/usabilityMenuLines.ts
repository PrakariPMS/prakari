import { chartHandlers, chartQuickLine, chartRegistry, formatChartTeeth, RECORD } from '../menu/chart.ts';
import { rows, type MenuContext } from '../menu/model.ts';

const CHART_RECORD = 'chart.record';
const SURFACE_STEP = /^(?:[A-Z] )+[A-Z]$/;

function inclusiveTeeth(from: number, to: number): number[] {
  const lo = Math.min(from, to);
  const hi = Math.max(from, to);
  const teeth: number[] = [];
  for (let tooth = lo; tooth <= hi; tooth += 1) teeth.push(tooth);
  return teeth;
}

export function usabilityMenuLines(path: readonly string[], options?: { reason?: string }): string[] {
  let teeth: number[] = [];
  let screen = 'chart';
  let surfaces = '';
  let route = RECORD;
  const lines: string[] = [];
  const handlers = chartHandlers();
  const context = (): MenuContext => ({
    permissions: [CHART_RECORD],
    screen,
    teeth,
    selection: teeth.join(' '),
  });
  for (const step of path) {
    const click = /^click #(\d+)$/.exec(step);
    if (click) {
      teeth = [Number(click[1])];
      continue;
    }
    const shift = /^Shift\+click #(\d+)-#(\d+)$/.exec(step);
    if (shift) {
      teeth = inclusiveTeeth(Number(shift[1]), Number(shift[2]));
      continue;
    }
    if (step === 'Perio tab') {
      screen = 'perio';
      continue;
    }
    const range = /^select (\d+)-(\d+)$/.exec(step);
    if (range) {
      teeth = inclusiveTeeth(Number(range[1]), Number(range[2]));
      continue;
    }
    const one = /^#(\d+)$/.exec(step);
    if (one) {
      teeth = [Number(one[1])];
      continue;
    }
    if (step === 'right-click the entry') continue;
    if (SURFACE_STEP.test(step)) {
      surfaces = step.replace(/ /g, '');
      continue;
    }
    if (step === 'type 2 per site') {
      const span = formatChartTeeth(teeth);
      lines.push(`${span} b 2`, `${span} l 2`);
      continue;
    }
    if (step === 'Delete' || step === 'Undo' || step === 'Entered in error') {
      const reason = options?.reason?.trim() ?? '';
      lines.push(reason === '' ? 'delete' : `delete reason ${reason}`);
      continue;
    }
    const listed = rows(chartRegistry, route, context(), handlers);
    const hit = listed.find((row) => row.label === step);
    if (hit === undefined) return [];
    route = hit.id;
  }
  if (lines.length === 0 && route !== RECORD) {
    const built = chartQuickLine(route, teeth, surfaces);
    if ('line' in built) lines.push(built.line);
  }
  return lines;
}
