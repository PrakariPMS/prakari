export type Rgb = { r: number; g: number; b: number };

export type Located = { line: number; literal: string };

export type FontHit = { line: number; literal: string; px: number; isLiteral: boolean };

export type Allowance = { count: number; reason?: string };

export type ThemeName = 'light' | 'dark-chart';

export type ContrastKind = 'text' | 'mark';

export type ContrastException = {
  name: string;
  kind: ContrastKind;
  theme: ThemeName;
  inkTheme?: ThemeName;
  ink: string;
  surface: string;
  ratio: number;
};

const COLOUR_FN = /\b(?:rgba|rgb|hsla|hsl)\(/gi;
const FONT_SIZE = /(?<![\w-])font-size\s*:\s*([^;}"'\n]+)/gi;
const FONT_SHORTHAND = /(?<![\w-])font\s*:\s*([^;}"'\n]+)/gi;
const FONT_DIRECTIVE = /(?<![\w-])style:font-size\s*=\s*(?:"([^"]*)"|'([^']*)'|\{\s*"([^"]*)"\s*\}|\{\s*'([^']*)'\s*\}|\{\s*`([^`]*)`\s*\})/gi;
const READING_FLOOR_PX = 11;
const REGEX_KEYWORDS = new Set(['return', 'typeof', 'case', 'of', 'in', 'delete', 'void', 'throw', 'new', 'else', 'do']);
const LITERAL_LENGTH = /(?<![\w-])[-+]?(?:\d+\.\d+|\d+|\.\d+)(?:px|rem|em)(?![\w-])/i;
const FONT_SIZE_KEYWORD = /^(?:inherit|initial|unset|revert|revert-layer|smaller|larger|xxx-small|math)$/i;
const FONT_SHORTHAND_WITHOUT_SIZE = /^(?:inherit|initial|unset|revert|revert-layer|caption|icon|menu|message-box|small-caption|status-bar)$/i;
const KEYWORD_PX = new Map<string, number>([
  ['xx-small', 9],
  ['x-small', 10],
  ['small', 13],
  ['medium', 16],
  ['large', 18],
  ['x-large', 24],
  ['xx-large', 32],
  ['xxx-large', 48],
]);
const NAMED: Record<string, Rgb> = {
  white: { r: 255, g: 255, b: 255 },
  black: { r: 0, g: 0, b: 0 },
};

function blank(out: string[], from: number, to: number, source: string): void {
  for (let i = from; i < to; i += 1) out[i] = source[i] === '\n' ? '\n' : ' ';
}

function regexAllowed(source: string, slash: number, start: number): boolean {
  let i = slash - 1;
  while (i >= start && /\s/.test(source[i])) i -= 1;
  if (i < start) return true;
  const prev = source[i];
  if (/[\w$]/.test(prev)) {
    let from = i;
    while (from > start && /[\w$]/.test(source[from - 1])) from -= 1;
    return REGEX_KEYWORDS.has(source.slice(from, i + 1));
  }
  return prev !== ')' && prev !== ']';
}

function regexEnd(source: string, slash: number, end: number): number {
  let i = slash + 1;
  let inClass = false;
  while (i < end && source[i] !== '\n') {
    const c = source[i];
    if (c === '\\') {
      i += 2;
      continue;
    }
    if (c === '[') inClass = true;
    else if (c === ']') inClass = false;
    else if (c === '/' && !inClass) {
      i += 1;
      while (i < end && /[a-z]/i.test(source[i])) i += 1;
      return i;
    }
    i += 1;
  }
  return -1;
}

function maskJs(source: string, start: number, end: number, out: string[], stopOnBrace: boolean): number {
  let i = start;
  let depth = stopOnBrace ? 1 : 0;
  while (i < end) {
    const c = source[i];
    const next = source[i + 1];
    if (c === '/' && next === '/') {
      const from = i;
      i += 2;
      while (i < end && source[i] !== '\n') i += 1;
      blank(out, from, i, source);
      continue;
    }
    if (c === '/' && next === '*') {
      const from = i;
      i += 2;
      while (i < end && !(source[i] === '*' && source[i + 1] === '/')) i += 1;
      i = Math.min(end, i + 2);
      blank(out, from, i, source);
      continue;
    }
    if (c === "'" || c === '"') {
      i += 1;
      while (i < end) {
        if (source[i] === '\\') {
          i += 2;
          continue;
        }
        if (source[i] === '\n') break;
        if (source[i] === c) {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    if (c === '/' && regexAllowed(source, i, start)) {
      const close = regexEnd(source, i, end);
      if (close > 0) {
        i = close;
        continue;
      }
    }
    if (c === '`') {
      i += 1;
      while (i < end) {
        if (source[i] === '\\') {
          i += 2;
          continue;
        }
        if (source[i] === '$' && source[i + 1] === '{') {
          i += 2;
          i = maskJs(source, i, end, out, true);
          continue;
        }
        if (source[i] === '`') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    if (c === '{') {
      depth += 1;
      i += 1;
      continue;
    }
    if (c === '}') {
      if (stopOnBrace && depth === 1) return i + 1;
      depth -= 1;
      i += 1;
      continue;
    }
    i += 1;
  }
  return i;
}

export function maskStylesheet(source: string): string {
  const out = new Array<string>(source.length);
  for (let i = 0; i < source.length; i += 1) out[i] = source[i];
  maskCss(source, 0, source.length, out);
  return out.join('');
}

function maskCss(source: string, start: number, end: number, out: string[]): void {
  let i = start;
  while (i < end) {
    const c = source[i];
    const next = source[i + 1];
    if (c === '/' && next === '*') {
      const from = i;
      i += 2;
      while (i < end && !(source[i] === '*' && source[i + 1] === '/')) i += 1;
      i = Math.min(end, i + 2);
      blank(out, from, i, source);
      continue;
    }
    if (c === "'" || c === '"') {
      i += 1;
      while (i < end) {
        if (source[i] === '\\') {
          i += 2;
          continue;
        }
        if (source[i] === '\n') break;
        if (source[i] === c) {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    i += 1;
  }
}

function maskTemplate(source: string, start: number, end: number, out: string[]): void {
  let i = start;
  while (i < end) {
    if (source.startsWith('<!--', i)) {
      const from = i;
      const close = source.indexOf('-->', i + 4);
      i = close < 0 || close > end ? end : close + 3;
      blank(out, from, i, source);
      continue;
    }
    if (source[i] === '/' && source[i + 1] === '*') {
      const from = i;
      i += 2;
      while (i < end && !(source[i] === '*' && source[i + 1] === '/')) i += 1;
      i = Math.min(end, i + 2);
      blank(out, from, i, source);
      continue;
    }
    if (source[i] === '{') {
      i += 1;
      i = maskJs(source, i, end, out, true);
      continue;
    }
    i += 1;
  }
}

export function maskSource(source: string, extension: 'ts' | 'svelte'): string {
  const out = new Array<string>(source.length);
  for (let i = 0; i < source.length; i += 1) out[i] = source[i];
  if (extension === 'ts') {
    maskJs(source, 0, source.length, out, false);
    return out.join('');
  }
  const re = /<script\b[^>]*>[\s\S]*?<\/script>|<style\b[^>]*>[\s\S]*?<\/style>/gi;
  let last = 0;
  for (const match of source.matchAll(re)) {
    const index = match.index ?? 0;
    if (index > last) maskTemplate(source, last, index, out);
    const block = match[0];
    const openEnd = block.indexOf('>') + 1;
    const kind = block.slice(0, 6).toLowerCase() === '<style' ? 'css' : 'js';
    const closeTag = kind === 'css' ? '</style>' : '</script>';
    const close = block.lastIndexOf(closeTag);
    const innerFrom = index + openEnd;
    const innerTo = index + close;
    if (kind === 'css') maskCss(source, innerFrom, innerTo, out);
    else maskJs(source, innerFrom, innerTo, out, false);
    last = index + block.length;
  }
  if (last < source.length) maskTemplate(source, last, source.length, out);
  return out.join('');
}

function lineAt(source: string, index: number): number {
  let line = 1;
  for (let i = 0; i < index; i += 1) if (source[i] === '\n') line += 1;
  return line;
}

function numericColourArguments(args: string): boolean {
  const stripped = args.replace(/\d*\.?\d+/g, '').replace(/%|deg|turn|rad|grad/gi, '').replace(/[,/\s]/g, '');
  if (stripped !== '') return false;
  const numbers = args.match(/\d*\.?\d+/g) ?? [];
  return numbers.length >= 3 && numbers.length <= 4;
}

function callEnd(source: string, openParen: number): number {
  let depth = 1;
  let i = openParen + 1;
  while (i < source.length && depth > 0) {
    if (source[i] === '(') depth += 1;
    else if (source[i] === ')') depth -= 1;
    i += 1;
  }
  return i;
}

function hexAt(source: string, index: number): string | null {
  if (source[index] !== '#') return null;
  const prev = index > 0 ? source[index - 1] : '';
  if (/[A-Za-z0-9_&-]/.test(prev)) return null;
  let end = index + 1;
  while (end < source.length && /[0-9a-fA-F]/.test(source[end])) end += 1;
  const length = end - index - 1;
  if (length !== 3 && length !== 4 && length !== 6 && length !== 8) return null;
  const next = end < source.length ? source[end] : '';
  if (/[A-Za-z0-9_-]/.test(next)) return null;
  return source.slice(index, end);
}

export function colourLiterals(source: string, extension: 'ts' | 'svelte'): Located[] {
  const masked = maskSource(source, extension);
  const hits: Located[] = [];
  for (let index = 0; index < masked.length; index += 1) {
    const literal = hexAt(masked, index);
    if (literal === null) continue;
    hits.push({ line: lineAt(source, index), literal });
    index += literal.length - 1;
  }
  for (const match of masked.matchAll(COLOUR_FN)) {
    const index = match.index ?? 0;
    const open = index + match[0].length - 1;
    const end = callEnd(masked, open);
    const args = masked.slice(open + 1, end - 1);
    if (!numericColourArguments(args)) continue;
    hits.push({ line: lineAt(source, index), literal: source.slice(index, end) });
  }
  hits.sort((left, right) => left.line - right.line || left.literal.localeCompare(right.literal));
  return hits;
}

export function lengthPx(literal: string, rootPx: number): number | null {
  const match = literal.trim().match(/^(-?(?:\d+\.\d+|\d+|\.\d+))(px|rem|em|%)$/i);
  if (!match) return null;
  const value = Number(match[1]);
  const unit = match[2].toLowerCase();
  if (unit === 'px') return value;
  return unit === '%' ? (value / 100) * rootPx : value * rootPx;
}

const MAX_TOKEN_DEPTH = 8;

function smallestBound(
  name: string,
  args: string,
  rootPx: number,
  tokens: Map<string, string>,
  depth: number,
  fail: () => never,
): number {
  const values: Array<number | null> = splitCommas(args).map((arg) => {
    try {
      return evaluateLength(arg, rootPx, tokens, depth + 1);
    } catch {
      return null;
    }
  });
  const known = values.filter((value): value is number => value !== null);
  if (known.length === 0) return fail();
  if (name === 'min' && known.length !== values.length) return fail();
  if (name === 'clamp') return values[0] ?? fail();
  return name === 'min' ? Math.min(...known) : Math.max(...known);
}

function evaluateLength(expression: string, rootPx: number, tokens: Map<string, string>, depth = 0): number {
  if (depth > MAX_TOKEN_DEPTH) throw new Error(`font-size token chain too deep in ${expression}`);
  let at = 0;
  const fail = (): never => {
    throw new Error(`unresolved font-size ${expression}`);
  };
  const skip = (): void => {
    while (at < expression.length && /\s/.test(expression[at])) at += 1;
  };
  const sum = (): number => {
    let value = product();
    for (skip(); expression[at] === '+' || expression[at] === '-'; skip()) {
      const operator = expression[at];
      at += 1;
      const right = product();
      value = operator === '+' ? value + right : value - right;
    }
    return value;
  };
  const product = (): number => {
    let value = factor();
    for (skip(); expression[at] === '*' || expression[at] === '/'; skip()) {
      const operator = expression[at];
      at += 1;
      const right = factor();
      value = operator === '*' ? value * right : value / right;
    }
    return value;
  };
  const group = (): number => {
    const value = sum();
    skip();
    if (expression[at] !== ')') return fail();
    at += 1;
    return value;
  };
  const factor = (): number => {
    skip();
    const rest = expression.slice(at);
    if (rest.startsWith('(')) {
      at += 1;
      return group();
    }
    if (/^calc\(/i.test(rest)) {
      at += 5;
      return group();
    }
    const bounded = rest.match(/^(min|max|clamp)\(/i);
    if (bounded) {
      const open = at + bounded[0].length;
      let nesting = 1;
      let close = open;
      while (close < expression.length && nesting > 0) {
        if (expression[close] === '(') nesting += 1;
        else if (expression[close] === ')') nesting -= 1;
        close += 1;
      }
      if (nesting > 0) return fail();
      at = close;
      return smallestBound(bounded[1].toLowerCase(), expression.slice(open, close - 1), rootPx, tokens, depth, fail);
    }
    const variable = rest.match(/^var\(\s*--([a-z0-9-]+)\s*\)/);
    if (variable) {
      at += variable[0].length;
      const raw = tokens.get(variable[1]);
      if (raw === undefined) return fail();
      return evaluateLength(raw, rootPx, tokens, depth + 1);
    }
    const number = rest.match(/^-?(?:\d+\.\d+|\d+|\.\d+)(px|rem|em)?/i);
    if (!number) return fail();
    at += number[0].length;
    return number[1] === undefined ? Number(number[0]) : (lengthPx(number[0], rootPx) ?? fail());
  };
  const result = sum();
  skip();
  if (at !== expression.length) return fail();
  return result;
}

type FontSize = { px: number; isLiteral: boolean };

function classifyFontSize(raw: string, rootPx: number, tokens: Map<string, string>): FontSize | null {
  const value = raw.trim().replace(/\s*!important\s*$/i, '').trim();
  if (/^var\(\s*--text-[a-z0-9-]+\s*\)$/.test(value) || /^(?:calc|min|max|clamp)\(/i.test(value)) {
    return { px: evaluateLength(value, rootPx, tokens), isLiteral: LITERAL_LENGTH.test(value) };
  }
  const px = lengthPx(value, rootPx);
  if (px !== null) return { px, isLiteral: true };
  const keywordPx = KEYWORD_PX.get(value.toLowerCase());
  if (keywordPx !== undefined) return { px: keywordPx, isLiteral: false };
  if (FONT_SIZE_KEYWORD.test(value)) return null;
  throw new Error(`unresolved font-size ${value}`);
}

function shorthandSize(value: string): string | null {
  const parts: string[] = [];
  let depth = 0;
  let current = '';
  for (const c of value) {
    if (c === '(') depth += 1;
    if (c === ')') depth -= 1;
    if (/\s/.test(c) && depth === 0) {
      if (current !== '') parts.push(current);
      current = '';
    } else current += c;
  }
  if (current !== '') parts.push(current);
  const size = parts.find((part) => /^(?:[-+]?(?:\d+\.\d+|\d+|\.\d+)(?:[a-z]+|%)(?:\/.*)?$|calc\(|min\(|max\(|clamp\(|var\(\s*--text-)/i.test(part));
  if (size !== undefined) return size.replace(/\/.*$/, '');
  const keyword = parts.find((part) => KEYWORD_PX.has(part.toLowerCase()));
  if (keyword !== undefined) return keyword;
  if (parts.length === 1 && FONT_SHORTHAND_WITHOUT_SIZE.test(parts[0])) return null;
  throw new Error(`unresolved font-size ${value.trim()}`);
}

export function fontSizeHits(source: string, extension: 'ts' | 'svelte', rootPx: number, tokens: Map<string, string>): FontHit[] {
  const masked = maskSource(source, extension);
  const found: Array<{ index: number; raw: string | null }> = [];
  for (const match of masked.matchAll(FONT_SIZE)) found.push({ index: match.index ?? 0, raw: match[1] });
  for (const match of masked.matchAll(FONT_SHORTHAND)) found.push({ index: match.index ?? 0, raw: shorthandSize(match[1]) });
  for (const match of masked.matchAll(FONT_DIRECTIVE)) found.push({ index: match.index ?? 0, raw: match[1] ?? match[2] ?? match[3] ?? match[4] ?? match[5] });
  const hits: FontHit[] = [];
  for (const { index, raw } of found) {
    const size = raw === null ? null : classifyFontSize(raw, rootPx, tokens);
    if (size === null || raw === null) continue;
    if (!size.isLiteral && size.px >= READING_FLOOR_PX) continue;
    const literal = raw.trim().replace(/\s*!important\s*$/i, '').trim();
    hits.push({ line: lineAt(source, index), literal, px: size.px, isLiteral: size.isLiteral });
  }
  return hits.sort((left, right) => left.line - right.line);
}

export function rootFontPx(css: string): number {
  const masked = maskStylesheet(css);
  const block = masked.match(/html\s*,\s*body\s*\{([^}]*)\}/);
  const size = block?.[1].match(/font-size\s*:\s*(\d+(?:\.\d+)?)px/);
  if (!size) throw new Error('html, body font-size in px is missing from app.css');
  return Number(size[1]);
}

export function colourRatchet(file: string, found: Located[], allowance: number): string[] {
  if (found.length > allowance) {
    return found.map(
      (hit) =>
        `${file}:${hit.line} ${hit.literal}: use a token in ui/src/app.css (${found.length} raw colours, allowance ${allowance})`,
    );
  }
  if (found.length < allowance) {
    return [`${file}: lower the allowance (${found.length} raw colours, allowance ${allowance})`];
  }
  return [];
}

export function fontSizeRatchet(file: string, hits: FontHit[], allowance: number): string[] {
  const found = hits.filter((hit) => hit.isLiteral);
  if (found.length > allowance) {
    return found.map(
      (hit) =>
        `${file}:${hit.line} ${hit.literal}: literal font-size; use var(--text-*) (${found.length} literal font sizes, allowance ${allowance})`,
    );
  }
  if (found.length < allowance) {
    return [`${file}: lower the allowance (${found.length} literal font sizes, allowance ${allowance})`];
  }
  return [];
}

export function readingFloorRatchet(file: string, found: FontHit[], allowance: number): string[] {
  const below = found.filter((hit) => hit.px < READING_FLOOR_PX);
  if (below.length > allowance) {
    return below.map(
      (hit) =>
        `${file}:${hit.line} ${hit.literal}: text below ${READING_FLOOR_PX}px (${below.length} below the reading floor, allowance ${allowance})`,
    );
  }
  if (below.length < allowance) {
    return [`${file}: lower the allowance (${below.length} font sizes below ${READING_FLOOR_PX}px, allowance ${allowance})`];
  }
  return [];
}

export function ratchetAll(
  files: string[],
  allowance: Record<string, Allowance>,
  report: (file: string, allowance: number) => string[],
): string[] {
  const names = [...new Set([...files, ...Object.keys(allowance)])].sort();
  return names.flatMap((file) => report(file, allowance[file]?.count ?? 0));
}

function channel(value: number): number {
  const unit = value / 255;
  return unit <= 0.04045 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4;
}

export function luminance(colour: Rgb): number {
  return 0.2126 * channel(colour.r) + 0.7152 * channel(colour.g) + 0.0722 * channel(colour.b);
}

export function contrastRatio(foreground: Rgb, background: Rgb): number {
  const lighter = Math.max(luminance(foreground), luminance(background));
  const darker = Math.min(luminance(foreground), luminance(background));
  return (lighter + 0.05) / (darker + 0.05);
}

export function roundRatio(ratio: number): number {
  return Number(ratio.toFixed(2));
}

export function parseHex(hex: string): Rgb {
  const body = hex.slice(1);
  const expanded =
    body.length === 3 || body.length === 4
      ? body
          .split('')
          .map((digit) => digit + digit)
          .join('')
      : body;
  return {
    r: Number.parseInt(expanded.slice(0, 2), 16),
    g: Number.parseInt(expanded.slice(2, 4), 16),
    b: Number.parseInt(expanded.slice(4, 6), 16),
  };
}

function splitCommas(value: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < value.length; i += 1) {
    const c = value[i];
    if (c === '(') depth += 1;
    else if (c === ')') depth -= 1;
    else if (c === ',' && depth === 0) {
      parts.push(value.slice(start, i).trim());
      start = i + 1;
    }
  }
  parts.push(value.slice(start).trim());
  return parts;
}

function mixWeight(part: string): { colour: string; percent: number | null } {
  const match = part.match(/^(.*)\s+(\d+(?:\.\d+)?)%$/);
  if (!match) return { colour: part.trim(), percent: null };
  return { colour: match[1].trim(), percent: Number(match[2]) };
}

function mixSrgb(left: Rgb, right: Rgb, leftWeight: number, rightWeight: number): Rgb {
  const sum = leftWeight + rightWeight;
  if (sum <= 0) throw new Error('color-mix percentages sum to 0');
  const leftShare = leftWeight / sum;
  const rightShare = rightWeight / sum;
  return {
    r: left.r * leftShare + right.r * rightShare,
    g: left.g * leftShare + right.g * rightShare,
    b: left.b * leftShare + right.b * rightShare,
  };
}

export function resolveColour(value: string, tokens: Map<string, string>, seen = new Set<string>()): Rgb {
  const trimmed = value.trim();
  if (trimmed.startsWith('#')) return parseHex(trimmed);
  const named = NAMED[trimmed.toLowerCase()];
  if (named) return named;
  const variable = trimmed.match(/^var\(\s*--([a-z0-9-]+)\s*\)$/);
  if (variable) {
    const name = variable[1];
    if (seen.has(name)) throw new Error(`cycle in --${name}`);
    const raw = tokens.get(name);
    if (raw === undefined) throw new Error(`missing token --${name}`);
    seen.add(name);
    return resolveColour(raw, tokens, seen);
  }
  const mixed = trimmed.match(/^color-mix\(\s*in\s+srgb\s*,\s*([\s\S]*)\)$/);
  if (!mixed) throw new Error(`unresolved colour ${trimmed}`);
  const parts = splitCommas(mixed[1]);
  if (parts.length !== 2) throw new Error(`unresolved colour ${trimmed}`);
  const left = mixWeight(parts[0]);
  const right = mixWeight(parts[1]);
  const leftPercent = left.percent;
  const rightPercent = right.percent;
  const p1 = leftPercent === null ? (rightPercent === null ? 50 : Math.max(0, 100 - rightPercent)) : leftPercent;
  const p2 = rightPercent === null ? Math.max(0, 100 - p1) : rightPercent;
  return mixSrgb(resolveColour(left.colour, tokens, new Set(seen)), resolveColour(right.colour, tokens, new Set(seen)), p1, p2);
}

function blockEnd(source: string, openBrace: number): number {
  let depth = 1;
  let i = openBrace + 1;
  while (i < source.length && depth > 0) {
    if (source[i] === '{') depth += 1;
    else if (source[i] === '}') depth -= 1;
    i += 1;
  }
  return i;
}

function declarations(block: string): Map<string, string> {
  const values = new Map<string, string>();
  for (const match of block.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)) values.set(match[1].slice(2), match[2].trim());
  return values;
}

function overlay(base: Map<string, string>, extra: Map<string, string>): Map<string, string> {
  const next = new Map(base);
  for (const [name, value] of extra) next.set(name, value);
  return next;
}

export function themeTokens(css: string): { light: Map<string, string>; darkChart: Map<string, string> } {
  const masked = maskStylesheet(css);
  const darkAt = masked.search(/@media\s*\(\s*prefers-color-scheme\s*:\s*dark\s*\)\s*\{/);
  if (darkAt < 0) throw new Error('dark chart theme is missing from app.css');
  const darkOpen = masked.indexOf('{', darkAt);
  const darkClose = blockEnd(masked, darkOpen);
  const darkBody = masked.slice(darkOpen + 1, darkClose - 1);
  const outside = masked.slice(0, darkAt) + masked.slice(darkClose);
  const roots = (text: string) => {
    const values = new Map<string, string>();
    for (const match of text.matchAll(/(?:^|[^\w-]):root\s*\{/g)) {
      const open = (match.index ?? 0) + match[0].length - 1;
      const close = blockEnd(text, open);
      for (const [name, value] of declarations(text.slice(open + 1, close - 1))) values.set(name, value);
    }
    return values;
  };
  const chart = darkBody.match(/\.chart-theme\s*\{/);
  if (!chart || chart.index === undefined) throw new Error('.chart-theme block is missing from app.css');
  const chartOpen = chart.index + chart[0].length - 1;
  const chartClose = blockEnd(darkBody, chartOpen);
  const light = roots(outside);
  const darkRoot = roots(darkBody);
  const chartTokens = declarations(darkBody.slice(chartOpen + 1, chartClose - 1));
  return { light, darkChart: overlay(overlay(light, darkRoot), chartTokens) };
}

export function contrastOf(ink: string, surface: string, tokens: Map<string, string>, inkTokens = tokens): number {
  return contrastRatio(resolveColour(ink, inkTokens), resolveColour(surface, tokens));
}

type MeasuredPair = {
  name: string;
  kind: ContrastKind;
  theme: ThemeName;
  inkTheme?: ThemeName;
  ink: string;
  surface: string;
  ratio: number;
};

function sameTarget(left: Omit<MeasuredPair, 'name' | 'ratio'>, right: Omit<MeasuredPair, 'name' | 'ratio'>): boolean {
  return (
    left.kind === right.kind &&
    left.theme === right.theme &&
    (left.inkTheme ?? left.theme) === (right.inkTheme ?? right.theme) &&
    left.ink === right.ink &&
    left.surface === right.surface
  );
}

const TEXT_RATIO = 4.5;
const MARK_RATIO = 3;

export function contrastProblems(
  measured: MeasuredPair[],
  exceptions: ContrastException[],
): string[] {
  const problems: string[] = [];
  for (const pair of measured) {
    const threshold = pair.kind === 'text' ? TEXT_RATIO : MARK_RATIO;
    const rounded = roundRatio(pair.ratio);
    const exception = exceptions.find((item) => sameTarget(item, pair));
    if (pair.ratio + 1e-9 >= threshold) {
      if (exception) problems.push(`${exception.name}: ratio ${rounded} meets ${threshold}; remove the exception`);
      continue;
    }
    if (!exception) {
      const inherited = pair.inkTheme === undefined || pair.inkTheme === pair.theme ? '' : ` (ink from ${pair.inkTheme})`;
      problems.push(`${pair.theme} ${pair.ink}${inherited} on ${pair.surface} is ${rounded}:1, below ${threshold}`);
      continue;
    }
    if (exception.ratio !== rounded) problems.push(`${exception.name}: measured ${rounded}, exception says ${exception.ratio}`);
  }
  for (const exception of exceptions) {
    const matched = measured.some((pair) => sameTarget(pair, exception));
    if (!matched) problems.push(`${exception.name}: matches no checked pair`);
    if (exception.name.trim() === '') problems.push('a contrast exception has no name');
  }
  const names = exceptions.map((item) => item.name);
  for (const name of names) if (names.indexOf(name) !== names.lastIndexOf(name)) problems.push(`${name}: exception name is duplicated`);
  return [...new Set(problems)];
}

export function minimumRatio(kind: ContrastKind): number {
  return kind === 'text' ? TEXT_RATIO : MARK_RATIO;
}
