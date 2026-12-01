const MUTATING_CALLS = [
  'setAttribute',
  'removeAttribute',
  'dispatchEvent',
  'fetch',
  'sendBeacon',
  'XMLHttpRequest',
  'setItem',
  'removeItem',
  'addEventListener',
  'removeEventListener',
  'appendChild',
  'removeChild',
  'insertBefore',
  'replaceWith',
  'replaceChildren',
  'insertAdjacentHTML',
  'insertAdjacentElement',
  'requestSubmit',
  'submit',
  'click',
  'focus',
  'blur',
  'assign',
  'pushState',
  'replaceState',
  'postMessage',
  'write',
  'writeln',
  'eval',
  'Function',
  'scrollIntoView',
  'scrollTo',
  'scrollBy',
  'push',
  'pop',
  'shift',
  'unshift',
  'splice',
  'sort',
  'reverse',
  'copyWithin',
  'fill',
];

export function daemonGaveNoResponse(text: string): boolean {
  return (
    text.includes('EOF while parsing a value')
    || text.includes('no response came back')
    || text.includes('Resource temporarily unavailable')
    || text.includes('os error 35')
  );
}

export function launchNeedsRetry(message: string): boolean {
  return daemonGaveNoResponse(message);
}

export function commandIsIdempotent(args: readonly string[], stdin?: string): boolean {
  const { verb, rest } = commandVerb(args);
  if (verb === 'set') return rest[0] === 'viewport';
  if (verb === 'get' || verb === 'is' || verb === 'wait' || verb === 'snapshot') return true;
  if (verb === 'eval') return evalOnlyReads(evalSource(rest, stdin));
  return false;
}

function commandVerb(args: readonly string[]): { verb: string; rest: readonly string[] } {
  const index = args[0] === '--init-script' ? 2 : 0;
  return { verb: args[index] ?? '', rest: args.slice(index + 1) };
}

function evalSource(rest: readonly string[], stdin?: string): string {
  if (rest.includes('--stdin')) return stdin ?? '';
  const parts: string[] = [];
  for (let i = 0; i < rest.length; i += 1) {
    const part = rest[i] ?? '';
    if (part === '--timeout') {
      i += 1;
      continue;
    }
    if (part.startsWith('-')) continue;
    parts.push(part);
  }
  return parts.join(' ');
}

function evalOnlyReads(source: string): boolean {
  const code = codeOutsideLiterals(source);
  if (code === null) return false;
  if (hasMutatingCall(code)) return false;
  const plain = code
    .replaceAll('=>', ' ')
    .replace(/===|!==|==|!=|<=|>=/g, ' ')
    .replace(/\b(?:const|let|var)\s+[A-Za-z_$][\w$]*\s*=/g, ' ');
  return !/[=]|\+\+|--/.test(plain);
}

function hasMutatingCall(code: string): boolean {
  for (const name of MUTATING_CALLS) {
    if (new RegExp(`\\b${name}\\s*\\(`).test(code)) return true;
  }
  if (/\bclassList\s*\.\s*(add|remove|toggle|replace)\s*\(/.test(code)) return true;
  return /\.\s*(remove|append|prepend|before|after)\s*\(/.test(code);
}

function codeOutsideLiterals(source: string): string | null {
  if (source.includes('`')) return null;
  let out = '';
  for (let i = 0; i < source.length;) {
    const ch = source[i];
    if (ch === '"' || ch === "'") {
      const end = endOfString(source, i, ch);
      if (end === null) return null;
      out += '""';
      i = end;
      continue;
    }
    if (ch === '/' && source[i + 1] === '/') {
      const newline = source.indexOf('\n', i);
      i = newline < 0 ? source.length : newline;
      continue;
    }
    if (ch === '/' && source[i + 1] === '*') {
      const end = source.indexOf('*/', i + 2);
      if (end < 0) return null;
      i = end + 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function endOfString(source: string, start: number, quote: string): number | null {
  for (let i = start + 1; i < source.length; i += 1) {
    if (source[i] === '\\') {
      i += 1;
      continue;
    }
    if (source[i] === quote) return i + 1;
  }
  return null;
}
