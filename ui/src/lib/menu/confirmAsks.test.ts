import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { describe, it } from 'node:test';
import type { SelectOpts } from './controller.ts';
import { confirm } from './notes.ts';
import { ask, confirmWith } from './register.ts';

const CALL_WITH_ARRAY = /\b(ask|select)\(\s*(?:[\w.]+\s*,\s*)?\[/g;
const CONFIRMING = /\bconfirms:\s*true\b/;
const QUOTES = ["'", '"', '`'];
const OPENERS = ['(', '[', '{'];
const CLOSERS = [')', ']', '}'];

function elementCount(source: string, open: number): number {
  let depth = 0;
  let elements = 0;
  let started = false;
  let quote: string | null = null;
  for (let at = open; at < source.length; at += 1) {
    const char = source.charAt(at);
    if (quote !== null) {
      if (char === '\\') at += 1;
      else if (char === quote) quote = null;
      continue;
    }
    if (QUOTES.includes(char)) quote = char;
    if (OPENERS.includes(char)) depth += 1;
    if (CLOSERS.includes(char)) depth -= 1;
    if (depth === 0) return elements + (started ? 1 : 0);
    if (depth === 1 && char === ',' && started) {
      elements += 1;
      started = false;
    } else if (depth >= 1 && at > open && !/\s/.test(char)) started = true;
  }
  return 0;
}

function callEnd(source: string, from: number): number {
  const start = source.indexOf('(', from);
  let depth = 0;
  let quote: string | null = null;
  for (let at = start; at < source.length; at += 1) {
    const char = source.charAt(at);
    if (quote !== null) {
      if (char === '\\') at += 1;
      else if (char === quote) quote = null;
      continue;
    }
    if (QUOTES.includes(char)) quote = char;
    if (OPENERS.includes(char)) depth += 1;
    if (CLOSERS.includes(char)) depth -= 1;
    if (depth === 0) return at;
  }
  return source.length;
}

function isConfirmingSelect(source: string, match: RegExpMatchArray & { index: number }): boolean {
  return match[1] === 'select' && CONFIRMING.test(source.slice(match.index, callEnd(source, match.index)));
}

export function oneOptionAsks(source: string): string[] {
  const found: string[] = [];
  for (const match of source.matchAll(CALL_WITH_ARRAY)) {
    const open = match.index + match[0].length - 1;
    if (isConfirmingSelect(source, match)) continue;
    if (elementCount(source, open) === 1) found.push(source.slice(match.index, match.index + 60).split('\n')[0] ?? '');
  }
  return found;
}

describe('one-option asks', () => {
  it('finds a one-element array on one line', () => {
    assert.equal(oneOptionAsks("await ask(flow, [{ id: POST, label: 'a, b' }], summary);").length, 1);
  });

  it('finds a one-element array split across lines', () => {
    const source = "await ask(\n  flow,\n  [\n    { id: REGISTER, label: x },\n  ],\n  PROMPT,\n);";
    assert.equal(oneOptionAsks(source).length, 1);
  });

  it('finds a one-element array with a trailing comma', () => {
    assert.equal(oneOptionAsks("await ask(flow, [{ id: POST, label: s, },], s);").length, 1);
  });

  it('finds a one-element array passed to flow.ask', () => {
    assert.equal(oneOptionAsks("await flow.ask([{ id: 'a', label: 'b' }], prompt);").length, 1);
  });

  it('finds a direct one-option select', () => {
    assert.equal(oneOptionAsks("const picked = await flow.menu.select([{ id: 'a', label: 'b' }], { prompt });").length, 1);
  });

  it('finds a one-option select split across lines in a component', () => {
    const source = "const value = await commandMenu.select(\n  [{ id: 'a', label: 'b' }],\n  { prompt: 'Day' },\n);";
    assert.equal(oneOptionAsks(source).length, 1);
  });

  it('leaves a one-option select that confirms alone', () => {
    const source =
      "await flow.menu.select([{ id: 'y', label: 'Save', key: 'y' }], { prompt, confirms: true });\nawait menu.select(\n  [option],\n  { confirms: true, prompt },\n);";
    assert.deepEqual(oneOptionAsks(source), []);
  });

  it('flags a one-option select when only a later call confirms', () => {
    const source = "await menu.select([x], { prompt });\nawait menu.select(options, { prompt, confirms: true });";
    assert.equal(oneOptionAsks(source).length, 1);
  });

  it('leaves selects of two options and built lists alone', () => {
    const source =
      "await menu.select([{ id: A }, { id: B }], { prompt });\nawait commandMenu.select(options, { prompt });\nawait menu.select([...options, { id: T }], { prompt });";
    assert.deepEqual(oneOptionAsks(source), []);
  });

  it('leaves arrays of two options and built lists alone', () => {
    const source = "await ask(flow, [{ id: A }, { id: B }], p);\nawait ask(flow, options, p);\nawait ask(flow, [...options, { id: T }], p);";
    assert.deepEqual(oneOptionAsks(source), []);
  });

  it('is clean in every menu source file', () => {
    const root = new URL('./', import.meta.url);
    const files = readdirSync(root).filter((name) => name.endsWith('.ts') && !name.endsWith('.test.ts'));
    assert.ok(files.length > 20);
    const components = ['../DayBook.svelte', '../../App.svelte'];
    const offenders = [...files, ...components].flatMap((name) =>
      oneOptionAsks(readFileSync(new URL(name, root), 'utf8')).map((text) => `${name}: ${text}`),
    );
    assert.deepEqual(offenders, []);
  });
});

describe('confirming steps', () => {
  const OPTION = { id: 'post', label: 'Post it', key: 'y' };

  function recorder() {
    const seen: Array<SelectOpts | undefined> = [];
    const menu = {
      async select(_options: readonly unknown[], opts?: SelectOpts) {
        seen.push(opts);
        return 'post';
      },
      async input() {
        return '';
      },
      async typed() {
        return null;
      },
    };
    return { seen, flow: { menu } };
  }

  it('flags the step of confirm', async () => {
    const { seen, flow } = recorder();
    await confirm(flow, 'Save', 'Save the note?');
    assert.deepEqual(seen, [{ prompt: 'Save', confirms: true }]);
  });

  it('flags the step of confirmWith', async () => {
    const { seen, flow } = recorder();
    await confirmWith(flow, OPTION, 'Post it?');
    assert.deepEqual(seen, [{ prompt: 'Post it?', confirms: true }]);
  });

  it('leaves an ordinary ask unflagged', async () => {
    const { seen, flow } = recorder();
    await ask(flow, [OPTION, { ...OPTION, id: 'other' }], 'Pick');
    assert.deepEqual(seen, [{ prompt: 'Pick' }]);
  });
});
