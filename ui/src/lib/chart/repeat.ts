import { parse, type ParseResult, type QuickLineContext } from './quickLine.ts';

const TOOTH = /^(\d+)(?:-(\d+))?$/;
const FIRST_TOOTH = 1;
const LAST_TOOTH = 32;

function isToothToken(token: string): boolean {
  const match = TOOTH.exec(token);
  if (!match) return false;
  const first = Number(match[1]);
  const last = match[2] === undefined ? first : Number(match[2]);
  return first >= FIRST_TOOTH && last <= LAST_TOOTH && first <= last;
}

export function repeatedInput(lastInput: string): string {
  return lastInput
    .trim()
    .split(/[\s,]+/)
    .filter((token) => token !== '' && !isToothToken(token))
    .join(' ');
}

export function repeatOnSelection(lastInput: string, ctx: QuickLineContext): ParseResult {
  return parse(repeatedInput(lastInput), ctx);
}
