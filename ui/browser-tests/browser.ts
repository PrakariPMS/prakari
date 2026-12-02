import { spawn } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

import { waitDeadline } from './deadline.ts';
import { CdpSession, findBrowserBinary } from './cdp.ts';
import { commandIsIdempotent, daemonGaveNoResponse, launchNeedsRetry } from './idempotent.ts';
import { otherStartName, removeSessionFile } from './sessions.ts';
import { Timecop } from './timecop.ts';
import {
  CLEAR_POINTER_EVENTS,
  parsePointerEvents,
  pointerHelperMessage,
  pointerReport,
  READ_POINTER_EVENTS,
} from './keyboard-only.ts';

const ACTION_TIMEOUT_MS = waitDeadline();
const LAUNCH_TIMEOUT_MS = 15_000;
const SESSION_TIMEOUT_MS = 15_000;
const DAEMON_RETRY_DELAY_MS = 200;
const READY_TIMEOUT_MS = ACTION_TIMEOUT_MS;
const READY_PROBE_TIMEOUT_MS = 1_000;
const VIEWPORT_TIMEOUT_MS = ACTION_TIMEOUT_MS;
const VIEWPORT_POLL_MS = 25;
const BLANK_OPEN_ATTEMPTS = 3;
const CAPTURE_FETCH_LIMIT = 20;
const TARGET = '[data-ab-target="1"]';
const SESSION_COOKIE = 'session';
export const PERMISSIONS_PROBE = 'globalThis.__abPermissions === true';

const TIMEOUT_FLAG = new Set(['wait']);

const QUERY = `
function normalize(value) {
  return String(value == null ? '' : value).replace(/\\s+/g, ' ').trim();
}
function classText(element) {
  if (!element) return '';
  if (typeof element.className === 'string') return element.className;
  if (element.className && typeof element.className.baseVal === 'string') return element.className.baseVal;
  return element.getAttribute('class') || '';
}
function labelText(label) {
  const copy = label.cloneNode(true);
  copy.querySelectorAll('input, textarea, select, button').forEach((node) => node.remove());
  return copy.innerText || copy.textContent || '';
}
function controlOf(label) {
  const id = label.getAttribute('for');
  if (id) {
    const control = document.getElementById(id);
    if (control) return control;
  }
  return label.querySelector('input, textarea, select, button');
}
function accessibleName(element) {
  const labelledby = element.getAttribute('aria-labelledby');
  if (labelledby) {
    return labelledby.split(/\\s+/).filter(Boolean).map((id) => {
      const node = document.getElementById(id);
      return node ? node.innerText || node.textContent || '' : '';
    }).join(' ');
  }
  const aria = element.getAttribute('aria-label');
  if (aria) return aria;
  if (element.id) {
    const owner = document.querySelector('label[for="' + element.id.replace(/"/g, '') + '"]');
    if (owner) return labelText(owner);
  }
  const wrap = element.closest('label');
  if (wrap && wrap !== element && element.matches('input, textarea, select')) return labelText(wrap);
  return element.innerText || element.textContent || '';
}
function nameMatches(actual, query) {
  if (!query) return true;
  const text = normalize(actual);
  if (query.kind === 'regex') return new RegExp(query.source, query.flags).test(text);
  const expected = String(query.value).toLowerCase();
  const haystack = text.toLowerCase();
  if (query.kind === 'exact') return haystack === expected;
  return haystack.includes(expected);
}
function implicitRole(element) {
  const explicit = element.getAttribute('role');
  if (explicit) return explicit.toLowerCase();
  const tag = element.tagName;
  if (tag === 'BUTTON') return 'button';
  if (tag === 'A' && element.hasAttribute('href')) return 'link';
  if (tag === 'ASIDE') return 'complementary';
  if (tag === 'TEXTAREA') return 'textbox';
  if (tag === 'SELECT') return 'combobox';
  if (tag === 'INPUT') {
    const type = (element.getAttribute('type') || 'text').toLowerCase();
    if (type === 'button' || type === 'submit' || type === 'reset') return 'button';
    if (type === 'checkbox') return 'checkbox';
    if (type === 'radio') return 'radio';
    if (type === 'text' || type === 'password' || type === 'email' || type === 'search' || type === 'tel' || type === 'url' || type === 'number') return 'textbox';
  }
  return '';
}
function shown(element) {
  if (!element || !element.isConnected) return false;
  const style = getComputedStyle(element);
  if (style.display === 'none' || style.visibility === 'hidden') return false;
  if (element.hidden) return false;
  const box = element.getBoundingClientRect();
  return box.width > 0 && box.height > 0;
}
function scopeElements(root) {
  const scope = root === document ? document : root;
  return Array.from(scope.querySelectorAll('*'));
}
function matchStep(root, step) {
  if (step.kind === 'css') return Array.from(root.querySelectorAll(step.value));
  if (step.kind === 'testid') {
    const scope = root === document ? document : root;
    return Array.from(scope.querySelectorAll('[data-testid="' + step.value + '"]'));
  }
  if (step.kind === 'label') {
    return scopeElements(root)
      .filter((element) => element.tagName === 'LABEL' && nameMatches(labelText(element), step.name))
      .map((label) => controlOf(label))
      .filter((element) => element);
  }
  if (step.kind === 'text') {
    const matches = scopeElements(root).filter((element) => nameMatches(element.textContent || '', step.name));
    return matches.filter((element) => !matches.some((other) => other !== element && element.contains(other)));
  }
  if (step.kind === 'role') {
    return scopeElements(root).filter((element) => implicitRole(element) === step.role && nameMatches(accessibleName(element), step.name));
  }
  return [];
}
function run(spec) {
  let nodes = [document];
  for (const step of spec.steps) {
    const next = [];
    for (const node of nodes) next.push(...matchStep(node, step));
    nodes = next;
  }
  const matches = nodes.filter((node) => node && node !== document);
  document.querySelectorAll('[data-ab-target]').forEach((node) => node.removeAttribute('data-ab-target'));
  let chosen = null;
  if (spec.index == null) {
    if (matches.length === 1) chosen = matches[0];
  } else if (spec.index >= 0 && spec.index < matches.length) {
    chosen = matches[spec.index];
  }
  if (spec.mark && chosen) chosen.setAttribute('data-ab-target', '1');
  return {
    nodes: matches,
    node: chosen,
    count: matches.length,
    found: Boolean(chosen),
    visible: chosen ? shown(chosen) : false,
  };
}
`;

type NameQuery =
  | { kind: 'substring'; value: string }
  | { kind: 'exact'; value: string }
  | { kind: 'regex'; source: string; flags: string };

type Step =
  | { kind: 'css'; value: string }
  | { kind: 'testid'; value: string }
  | { kind: 'role'; role: string; name: NameQuery | null }
  | { kind: 'label'; name: NameQuery }
  | { kind: 'text'; name: NameQuery };

type Query = {
  steps: Step[];
  index: number | null;
  mark: boolean;
};

type Envelope = {
  success: boolean;
  data: Record<string, unknown> | null;
  error: string | null;
};

type CookieRow = {
  name?: string;
  value?: string;
};

export type BrowserElement = {
  scrollWidth: number;
  clientWidth: number;
  scrollLeft: number;
  getBoundingClientRect: () => { top: number; bottom: number; x: number; y: number; width: number; height: number };
};

export type FetchRule = {
  urlIncludes: string;
  method?: string;
  holdFirst?: boolean;
  skipBodyIncludes?: string;
  holdMs?: number;
  holdUntilReleased?: boolean;
  rewriteSecondFinding?: boolean;
  dropFirstResponse?: boolean;
  failRequest?: boolean;
  respond?: { status?: number; body: unknown };
  clearCodeEdition?: boolean;
  dropHeldPermission?: string;
  dropBreakGlassGrant?: string;
  clearAppointmentUndo?: boolean;
  clearEntryUndo?: boolean;
};

export type FetchEntry = {
  url: string;
  method: string;
  requestBody: string;
  signalled: boolean;
  done: boolean;
  status: number;
  ok: boolean;
  responseBody: string;
};

type ClickModifier = 'Shift' | 'Control' | 'Alt' | 'Meta' | 'ControlOrMeta';

type ClickOptions = {
  button?: 'left' | 'right' | 'middle';
  modifiers?: ClickModifier[];
};

type RoleOptions = {
  name?: string | RegExp;
  exact?: boolean;
};

function nameQuery(name: string | RegExp, exact = false): NameQuery {
  if (name instanceof RegExp) {
    return { kind: 'regex', source: name.source, flags: name.flags };
  }
  return exact ? { kind: 'exact', value: name } : { kind: 'substring', value: name };
}

function showName(name: NameQuery | null): string {
  if (!name) return '';
  if (name.kind === 'regex') return `/${name.source}/${name.flags}`;
  return JSON.stringify(name.value);
}

function normalize(value: string): string {
  return value.replace(/\s+/g, ' ').trim();
}

function quote(value: string): string {
  if (value === '') return "''";
  if (!/[\s"'$\\]/.test(value)) return value;
  return `'${value.replaceAll("'", "'\\''")}'`;
}

function formatCommand(command: string[]): string {
  return command.map(quote).join(' ');
}

function parseEnvelope(stdout: string): Envelope {
  const trimmed = stdout.trim();
  if (trimmed === '') throw new Error('agent-browser produced no JSON');
  const parsed = JSON.parse(trimmed) as Envelope;
  if (typeof parsed.success !== 'boolean') throw new Error('agent-browser JSON has no success field');
  return parsed;
}

function exec(
  command: string[],
  timeoutMs: number,
  stdin?: string,
): Promise<{ stdout: string; stderr: string; code: number }> {
  return new Promise((resolve, reject) => {
    const child = spawn(command[0] ?? 'agent-browser', command.slice(1), {
      env: { ...process.env, AGENT_BROWSER_DEFAULT_TIMEOUT: String(timeoutMs) },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    const out: Buffer[] = [];
    const err: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => out.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => err.push(chunk));
    const deadline = setTimeout(() => child.kill('SIGKILL'), Math.max(timeoutMs, SESSION_TIMEOUT_MS) + LAUNCH_TIMEOUT_MS);
    child.on('error', (error) => {
      clearTimeout(deadline);
      reject(new Error(`${formatCommand(command)}\n${error.message}`));
    });
    child.on('close', (code) => {
      clearTimeout(deadline);
      resolve({
        stdout: Buffer.concat(out).toString('utf8'),
        stderr: Buffer.concat(err).toString('utf8'),
        code: code ?? 1,
      });
    });
    if (stdin !== undefined) child.stdin.end(stdin);
    else child.stdin.end();
  });
}

class Client {
  private session: string;
  private readonly cdp: CdpSession | null;

  constructor(session: string) {
    this.session = `${session}${process.env.PRAKARI_SESSION_SUFFIX ?? ''}`;
    const forceCli = process.env.PRAKARI_BROWSER_TRANSPORT === 'agent-browser';
    this.cdp = !forceCli && findBrowserBinary() !== null ? new CdpSession() : null;
  }

  get name(): string {
    return this.session;
  }

  useOtherName(): void {
    this.session = otherStartName(this.session);
  }

  async run(args: string[], timeoutMs = ACTION_TIMEOUT_MS, stdin?: string): Promise<Record<string, unknown>> {
    try {
      return await this.execute(args, timeoutMs, stdin);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!daemonGaveNoResponse(message) || !commandIsIdempotent(args, stdin)) throw error;
      await delay(DAEMON_RETRY_DELAY_MS);
      return this.execute(args, timeoutMs, stdin);
    }
  }

  private async execute(args: string[], timeoutMs: number, stdin?: string): Promise<Record<string, unknown>> {
    if (this.cdp !== null) {
      return this.cdp.execute(args, timeoutMs, stdin);
    }
    const command = ['agent-browser', '--json', '--session', this.session, ...args];
    const head = args[0] ?? '';
    if (TIMEOUT_FLAG.has(head)) command.push('--timeout', String(timeoutMs));
    const { stdout, stderr, code } = await exec(command, timeoutMs, stdin);
    let envelope: Envelope;
    try {
      envelope = parseEnvelope(stdout);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(`${formatCommand(command)}\nexit ${code}\n${detail}\n${stderr}\n${stdout}`);
    }
    if (!envelope.success || code !== 0) {
      throw new Error(`${formatCommand(command)}\nexit ${code}\n${envelope.error ?? stdout}\n${stderr}`);
    }
    return envelope.data ?? {};
  }

  eval(script: string, timeoutMs = ACTION_TIMEOUT_MS): Promise<Record<string, unknown>> {
    return this.run(['eval', '--stdin'], timeoutMs, script);
  }
}

function predicate(spec: Query, expression: string): string {
  return `(() => {\n${QUERY}\nconst result = run(${JSON.stringify(spec)});\nreturn ${expression};\n})()`;
}

function sessionToken(setCookies: string[]): string {
  for (const header of setCookies) {
    const pair = header.split(';')[0] ?? '';
    if (pair.startsWith(`${SESSION_COOKIE}=`)) return pair.slice(SESSION_COOKIE.length + 1);
  }
  throw new Error('POST /api/session set no session cookie');
}

function clearStorageScript(origin: string): string {
  return `(async () => {
    if (location.origin !== ${JSON.stringify(origin)}) return location.origin;
    globalThis.__abFetchRules = [];
    globalThis.__abFetchLog = [];
    globalThis.__abHoldUsed = false;
    globalThis.__abDroppedResponse = false;
    localStorage.clear();
    sessionStorage.clear();
    if (indexedDB.databases) {
      for (const database of await indexedDB.databases()) {
        if (database.name) indexedDB.deleteDatabase(database.name);
      }
    }
    return location.origin;
  })()`;
}

type DayBook = { appointments: Array<Record<string, unknown>> };

function modifierFlags(modifiers: ClickModifier[]): { shift: boolean; ctrl: boolean; alt: boolean; meta: boolean } {
  const names = new Set(modifiers);
  return {
    shift: names.has('Shift'),
    ctrl: names.has('Control') || names.has('ControlOrMeta'),
    alt: names.has('Alt'),
    meta: names.has('Meta'),
  };
}

export class Browser {
  readonly session: string;
  readonly baseURL: string;
  readonly timecop: Timecop;
  private readonly client: Client;
  private started = false;
  private keyboardOnly = false;
  private onOrigin = false;
  private fetchRules: FetchRule[] = [];
  private viewport = { width: 1280, height: 720 };
  private viewportTimeoutMs = VIEWPORT_TIMEOUT_MS;

  constructor(session: string, baseURL: string) {
    if (baseURL === '') throw new Error(`${session} has no base URL; run npm test`);
    this.session = session;
    this.baseURL = baseURL;
    this.client = new Client(session);
    this.timecop = new Timecop({
      request: (path, init) => this.request(path, init),
      evalScript: (script) => this.evalScript(script),
      isOnOrigin: () => this.onOrigin,
    });
  }

  request(path: string, init?: RequestInit): Promise<Response> {
    return fetch(new URL(path, this.baseURL), init);
  }

  async reset(): Promise<void> {
    this.fetchRules = [];
    this.keyboardOnly = false;
    await this.timecop.resetIfDirty();
    const mode = await this.request('/api/mode');
    if (!mode.ok) throw new Error(`GET /api/mode returned ${mode.status} from ${this.baseURL}`);
    if (!this.started) {
      await this.freshStart();
      return;
    }
    let cookie: string | null;
    try {
      cookie = await this.readSessionCookie();
    } catch {
      await this.relaunch();
      return;
    }
    try {
      await this.clearBrowserState();
    } catch {
      await this.relaunch();
    } finally {
      if (cookie) await this.deleteServerSession(cookie);
    }
  }

  async signInAs(userId: string): Promise<string> {
    const response = await this.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    if (!response.ok) throw new Error(`POST /api/session returned ${response.status}`);
    const token = sessionToken(response.headers.getSetCookie());
    await this.start();
    await this.client.run(
      ['cookies', 'set', SESSION_COOKIE, token, '--url', this.baseURL, '--http-only', '--same-site', 'Strict'],
      LAUNCH_TIMEOUT_MS,
    );
    return token;
  }

  private async freshStart(): Promise<void> {
    await this.start();
    await this.client.run(['cookies', 'clear'], LAUNCH_TIMEOUT_MS);
    this.viewport = { width: 1280, height: 720 };
    await this.applyViewport();
  }

  private async relaunch(): Promise<void> {
    await this.client.run(['close'], LAUNCH_TIMEOUT_MS).catch(() => undefined);
    this.started = false;
    this.onOrigin = false;
    await this.freshStart();
  }

  private async clearBrowserState(): Promise<void> {
    await this.client.run(['network', 'unroute'], LAUNCH_TIMEOUT_MS);
    if (this.onOrigin) await this.clearOriginStorage();
    await this.openBlankPage();
    this.onOrigin = false;
    await this.client.run(['cookies', 'clear'], LAUNCH_TIMEOUT_MS);
    this.viewport = { width: 1280, height: 720 };
    await this.applyViewport();
    await this.client.run(['set', 'media', 'light']);
  }

  private async openBlankPage(): Promise<void> {
    for (let attempt = 0; attempt < BLANK_OPEN_ATTEMPTS; attempt += 1) {
      const opened = await this.client.run(['open', 'about:blank'], LAUNCH_TIMEOUT_MS);
      const current = typeof opened.url === 'string'
        ? opened.url
        : (await this.client.run(['get', 'url'], LAUNCH_TIMEOUT_MS)).url;
      if (current === 'about:blank') return;
    }
    throw new Error('browser did not settle on about:blank');
  }

  private async clearOriginStorage(): Promise<void> {
    const origin = new URL(this.baseURL).origin;
    const script = clearStorageScript(origin);
    let data = await this.client.eval(script, LAUNCH_TIMEOUT_MS);
    if (data.result === origin) return;
    await this.client.run(['open', origin], LAUNCH_TIMEOUT_MS);
    data = await this.client.eval(script, LAUNCH_TIMEOUT_MS);
    if (data.result !== origin) throw new Error(`storage was not cleared for ${origin}`);
  }

  private async start(): Promise<void> {
    if (this.started) return;
    const began = Date.now();
    try {
      await this.startSession();
      return;
    } catch (first) {
      const firstMessage = first instanceof Error ? first.message : String(first);
      const firstName = this.client.name;
      console.error(`session ${firstName} failed to start after ${Date.now() - began}ms, retrying once with a fresh session\n${firstMessage}`);
      await this.discardSession();
      this.client.useOtherName();
      try {
        await this.startSession();
      } catch (second) {
        const secondMessage = second instanceof Error ? second.message : String(second);
        await this.discardSession();
        throw new Error(`session start failed twice\nfirst failure (session ${firstName}):\n${firstMessage}\nsecond failure (session ${this.client.name}):\n${secondMessage}`);
      }
    }
  }

  private async discardSession(): Promise<void> {
    await this.client.run(['close'], LAUNCH_TIMEOUT_MS).catch(() => undefined);
    removeSessionFile(this.client.name);
  }

  private async startSession(): Promise<void> {
    const path = fileURLToPath(new URL('./observe-fetch.js', import.meta.url));
    const launch = ['--init-script', path, 'open', 'about:blank'];
    let launchError = '';
    try {
      await this.client.run(launch, LAUNCH_TIMEOUT_MS);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!launchNeedsRetry(message)) throw error;
      launchError = message;
    }
    let ready = false;
    try {
      await this.waitUntilReady();
      ready = true;
    } catch (error) {
      if (launchError === '') throw error;
    }
    if (ready) {
      await this.client.run(['set', 'media', 'light']);
      this.started = true;
      return;
    }
    try {
      await this.client.run(launch, LAUNCH_TIMEOUT_MS);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`${message}\n${launchError}`);
    }
    try {
      await this.waitUntilReady();
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      throw new Error(`${message}\n${launchError}`);
    }
    await this.client.run(['set', 'media', 'light']);
    this.started = true;
  }

  private async waitUntilReady(): Promise<void> {
    const deadline = Date.now() + READY_TIMEOUT_MS;
    let last = 'no probe';
    while (Date.now() < deadline) {
      try {
        await this.client.run(['get', 'url'], READY_PROBE_TIMEOUT_MS);
        return;
      } catch (error) {
        last = error instanceof Error ? error.message : String(error);
        const remaining = deadline - Date.now();
        if (remaining <= 0) break;
        await delay(Math.min(DAEMON_RETRY_DELAY_MS, remaining));
      }
    }
    throw new Error(`browser session was not ready within ${READY_TIMEOUT_MS}ms\n${last}`);
  }

  async transformDayBook(transform: (book: DayBook) => DayBook): Promise<void> {
    await this.client.run(['wait', '--fn', 'globalThis.__abDayBook !== undefined']);
    const data = await this.client.eval('globalThis.__abDayBook');
    const book = data.result as DayBook;
    await this.client.run(['network', 'route', '**/api/day-book?**', '--body', JSON.stringify(transform(book))]);
  }

  async waitForPermissions(): Promise<void> {
    await this.client.run(['wait', '--fn', PERMISSIONS_PROBE]);
  }

  async waitUntilAll(probes: string[], description: string): Promise<void> {
    try {
      await this.client.run(['wait', '--fn', probes.map((probe) => `(${probe})`).join(' && ')]);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(`timed out after ${ACTION_TIMEOUT_MS}ms waiting for ${description}\n${detail}`);
    }
  }

  async close(): Promise<void> {
    try {
      await this.client.run(['close'], LAUNCH_TIMEOUT_MS);
    } finally {
      removeSessionFile(this.client.name);
    }
    this.started = false;
    this.onOrigin = false;
  }

  async open(path: string): Promise<void> {
    await this.start();
    if (this.onOrigin) await this.persistFetchRules();
    const url = absolute(path, this.baseURL);
    await this.client.run(['open', url], LAUNCH_TIMEOUT_MS);
    this.onOrigin = true;
    await this.applyViewport();
    await this.persistFetchRules();
  }

  async reload(): Promise<void> {
    if (this.onOrigin) await this.persistFetchRules();
    await this.client.run(['reload'], LAUNCH_TIMEOUT_MS);
    this.onOrigin = true;
    await this.applyViewport();
    await this.persistFetchRules();
  }

  async setFetchRules(rules: FetchRule[]): Promise<void> {
    this.fetchRules = rules;
    if (this.onOrigin) await this.persistFetchRules();
  }

  hasFetchRules(): boolean {
    return this.fetchRules.length > 0;
  }

  async releaseHold(): Promise<void> {
    await this.evalScript('globalThis.__abReleaseHold = true');
  }

  async holdUsed(): Promise<boolean> {
    return (await this.evalScript('globalThis.__abHoldUsed === true')).result === true;
  }

  async fetchLog(): Promise<FetchEntry[]> {
    const data = await this.evalScript('globalThis.__abFetchLog || []');
    return Array.isArray(data.result) ? (data.result as FetchEntry[]) : [];
  }

  async fetchCursor(): Promise<number> {
    return (await this.fetchLog()).length;
  }

  async press(key: string): Promise<void> {
    await this.run(['press', key]);
  }

  async pressUndo(): Promise<void> {
    await this.press('Control+z');
  }

  async pressText(text: string): Promise<void> {
    for (const character of text) {
      await this.press(character === ' ' ? 'Space' : character);
    }
  }

  async sessionCookie(): Promise<string> {
    const value = await this.readSessionCookie();
    if (!value) throw new Error('no session cookie');
    return value;
  }

  async startKeyboardOnly(): Promise<void> {
    await this.evalScript(CLEAR_POINTER_EVENTS);
    this.keyboardOnly = true;
  }

  keyboardOnlyActive(): boolean {
    return this.keyboardOnly;
  }

  async endKeyboardOnly(): Promise<void> {
    this.keyboardOnly = false;
    const data = await this.evalScript(READ_POINTER_EVENTS);
    const report = pointerReport(parsePointerEvents(data.result));
    if (report !== null) throw new Error(report);
  }

  assertPointerAllowed(helper: string): void {
    if (this.keyboardOnly) throw new Error(pointerHelperMessage(helper));
  }

  async mouseMove(x: number, y: number, steps = 12): Promise<void> {
    this.assertPointerAllowed('mouseMove');
    await this.client.run(['mouse', 'move', String(Math.round(x)), String(Math.round(y)), '--steps', String(steps)]);
  }

  async mouseDown(): Promise<void> {
    this.assertPointerAllowed('mouseDown');
    await this.client.run(['mouse', 'down']);
  }

  async mouseUp(): Promise<void> {
    this.assertPointerAllowed('mouseUp');
    await this.client.run(['mouse', 'up']);
  }

  async setViewport(width: number, height: number): Promise<void> {
    this.viewport = { width, height };
    await this.applyViewport();
    if (this.started) await this.waitForViewport();
  }

  private async waitForViewport(): Promise<void> {
    const { width, height } = this.viewport;
    const deadline = Date.now() + this.viewportTimeoutMs;
    for (;;) {
      const size = await this.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight }));
      if (size.width === width && size.height === height) return;
      if (Date.now() >= deadline) {
        throw new Error(
          `the page did not resize to ${width}x${height}px within ${this.viewportTimeoutMs}ms; it is ${size.width}x${size.height}px`,
        );
      }
      await delay(VIEWPORT_POLL_MS);
    }
  }

  locator(selector: string): Locator {
    return new Locator(this, [{ kind: 'css', value: selector }], null);
  }

  getByRole(role: string, options: RoleOptions = {}): Locator {
    const name = options.name === undefined ? null : nameQuery(options.name, options.exact === true);
    return new Locator(this, [{ kind: 'role', role, name }], null);
  }

  getByLabel(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this, [{ kind: 'label', name: nameQuery(text, options.exact === true) }], null);
  }

  getByTestId(testId: string): Locator {
    return new Locator(this, [{ kind: 'testid', value: testId }], null);
  }

  getByText(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this, [{ kind: 'text', name: nameQuery(text, options.exact === true) }], null);
  }

  async evaluate<T>(read: () => T): Promise<T> {
    const data = await this.client.eval(`(() => {\n  const read = ${read.toString()};\n  return read();\n})()`);
    return data.result as T;
  }

  async capture(label: string): Promise<string> {
    const directory = join(import.meta.dirname, '..', 'test-results', 'browser');
    mkdirSync(directory, { recursive: true });
    const slug = label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 80);
    const path = join(directory, `${this.session}-${slug || 'failure'}.png`);
    const lines: string[] = [];
    try {
      const shot = await this.client.run(['screenshot', path], LAUNCH_TIMEOUT_MS);
      lines.push(`screenshot: ${typeof shot.path === 'string' ? shot.path : path}`);
    } catch (error) {
      lines.push(`screenshot failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      const logs = await this.client.run(['console']);
      lines.push(`console: ${JSON.stringify(logs.messages ?? [])}`);
    } catch (error) {
      lines.push(`console failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      const pageErrors = await this.client.run(['errors']);
      lines.push(`page errors: ${JSON.stringify(pageErrors.errors ?? [])}`);
    } catch (error) {
      lines.push(`page errors failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      const current = await this.client.run(['get', 'url'], LAUNCH_TIMEOUT_MS);
      lines.push(`url: ${typeof current.url === 'string' ? current.url : ''}`);
    } catch (error) {
      lines.push(`url failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      const entries = await this.fetchLog();
      const summary = entries.slice(-CAPTURE_FETCH_LIMIT).map((entry) => ({
        method: entry.method,
        url: entry.url,
        status: entry.status,
        done: entry.done,
      }));
      lines.push(`fetches: ${JSON.stringify(summary)}`);
    } catch (error) {
      lines.push(`fetches failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    return lines.join('\n');
  }

  async run(args: string[], timeoutMs = ACTION_TIMEOUT_MS, stdin?: string): Promise<Record<string, unknown>> {
    return this.client.run(args, timeoutMs, stdin);
  }

  async evalScript(script: string, timeoutMs = ACTION_TIMEOUT_MS): Promise<Record<string, unknown>> {
    return this.client.eval(script, timeoutMs);
  }

  private async applyViewport(): Promise<void> {
    await this.client.run(
      ['set', 'viewport', String(this.viewport.width), String(this.viewport.height)],
      LAUNCH_TIMEOUT_MS,
    );
  }

  private async persistFetchRules(): Promise<void> {
    const raw = JSON.stringify(this.fetchRules);
    await this.evalScript(`(() => {
      const raw = ${JSON.stringify(raw)};
      if (raw === '[]') {
        globalThis.__abFetchRules = [];
        try { sessionStorage.removeItem('__abFetchRules'); } catch (error) { return String(error); }
        return true;
      }
      globalThis.__abFetchRules = JSON.parse(raw);
      globalThis.__abReleaseHold = false;
      globalThis.__abHoldUsed = false;
      globalThis.__abDroppedResponse = false;
      try { sessionStorage.setItem('__abFetchRules', raw); } catch (error) { return String(error); }
      return true;
    })()`);
  }

  private async readSessionCookie(): Promise<string | null> {
    const data = await this.client.run(['cookies', 'get'], LAUNCH_TIMEOUT_MS);
    const cookies = Array.isArray(data.cookies) ? (data.cookies as CookieRow[]) : [];
    const session = cookies.find((cookie) => cookie.name === SESSION_COOKIE && typeof cookie.value === 'string');
    return session?.value || null;
  }

  private async deleteServerSession(cookie: string): Promise<void> {
    const response = await this.request('/api/session', {
      method: 'DELETE',
      headers: { cookie: `${SESSION_COOKIE}=${cookie}` },
    });
    if (response.status >= 500) throw new Error(`DELETE /api/session returned ${response.status}`);
  }
}

function absolute(path: string, baseURL: string): string {
  if (path.startsWith('http:') || path.startsWith('https:') || path.startsWith('data:')) return path;
  return new URL(path, baseURL).href;
}

export class Locator {
  private readonly browser: Browser;
  private readonly steps: Step[];
  private readonly index: number | null;

  constructor(browser: Browser, steps: Step[], index: number | null) {
    this.browser = browser;
    this.steps = steps;
    this.index = index;
  }

  first(): Locator {
    return this.nth(0);
  }

  nth(index: number): Locator {
    return new Locator(this.browser, this.steps, index);
  }

  locator(selector: string): Locator {
    return new Locator(this.browser, [...this.steps, { kind: 'css', value: selector }], null);
  }

  async allTextContents(): Promise<string[]> {
    const data = await this.browser.evalScript(predicate(this.spec(false), `result.nodes.map((node) => node.textContent || '')`));
    return data.result as string[];
  }

  async boundingBox(): Promise<{ x: number; y: number; width: number; height: number }> {
    return this.evaluate((element) => {
      const box = element.getBoundingClientRect();
      return { x: box.x, y: box.y, width: box.width, height: box.height };
    });
  }

  async center(): Promise<{ x: number; y: number }> {
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.browser.run(['scrollintoview', TARGET]);
    return this.evaluate((element) => {
      const box = element.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    });
  }

  probe(expression: string): string {
    return predicate(this.spec(false), expression);
  }

  async matches(expression: string): Promise<void> {
    await this.browser.run(['wait', '--fn', predicate(this.spec(false), expression)]);
  }

  getByRole(role: string, options: RoleOptions = {}): Locator {
    const name = options.name === undefined ? null : nameQuery(options.name, options.exact === true);
    return new Locator(this.browser, [...this.steps, { kind: 'role', role, name }], null);
  }

  getByLabel(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this.browser, [...this.steps, { kind: 'label', name: nameQuery(text, options.exact === true) }], null);
  }

  getByTestId(testId: string): Locator {
    return new Locator(this.browser, [...this.steps, { kind: 'testid', value: testId }], null);
  }

  getByText(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this.browser, [...this.steps, { kind: 'text', name: nameQuery(text, options.exact === true) }], null);
  }

  async count(): Promise<number> {
    const selector = testIdSelector(this.steps);
    if (selector !== null && this.index === null) {
      const data = await this.browser.run(['get', 'count', selector]);
      return typeof data.count === 'number' ? data.count : 0;
    }
    const info = await this.read(false);
    if (this.index === null) return info.count;
    return this.index >= 0 && this.index < info.count ? 1 : 0;
  }

  async text(): Promise<string> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    const data = await this.browser.run(['get', 'text', TARGET]);
    return normalize(typeof data.text === 'string' ? data.text : '');
  }

  async attribute(name: string): Promise<string | null> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    const data = await this.browser.run(['get', 'attr', TARGET, name]);
    return typeof data.value === 'string' ? data.value : null;
  }

  async value(): Promise<string> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    const data = await this.browser.run(['get', 'value', TARGET]);
    return typeof data.value === 'string' ? data.value : '';
  }

  async visible(): Promise<boolean> {
    await this.waitFor({ state: 'visible' });
    await this.mark();
    const data = await this.browser.run(['is', 'visible', TARGET]);
    return data.visible === true;
  }

  async click(options: ClickOptions = {}): Promise<void> {
    this.browser.assertPointerAllowed('click');
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.browser.run(['scrollintoview', TARGET]);
    const button = options.button ?? 'left';
    const modifiers = options.modifiers ?? [];
    if (modifiers.length === 0) {
      const point = await this.elementCenter();
      const name = button === 'right' ? 'right' : button === 'middle' ? 'middle' : 'left';
      await this.browser.run(['mouse', 'move', String(Math.round(point.x)), String(Math.round(point.y))]);
      await this.browser.run(['mouse', 'down', name]);
      await this.browser.run(['mouse', 'up', name]);
      if (button !== 'right') return;
    }
    const flags = modifierFlags(modifiers);
    const mouseButton = button === 'right' ? 2 : button === 'middle' ? 1 : 0;
    const buttons = button === 'right' ? 2 : button === 'middle' ? 4 : 1;
    const eventName = button === 'right' ? 'contextmenu' : 'click';
    await this.browser.evalScript(`(() => {
      const element = document.querySelector(${JSON.stringify(TARGET)});
      if (!element) throw new Error('marked element is gone');
      const box = element.getBoundingClientRect();
      const init = {
        bubbles: true,
        cancelable: true,
        view: window,
        clientX: box.x + box.width / 2,
        clientY: box.y + box.height / 2,
        button: ${mouseButton},
        buttons: ${buttons},
        shiftKey: ${flags.shift},
        ctrlKey: ${flags.ctrl},
        altKey: ${flags.alt},
        metaKey: ${flags.meta},
      };
      if (${JSON.stringify(eventName)} === 'click') {
        element.dispatchEvent(new MouseEvent('mousedown', init));
        element.dispatchEvent(new MouseEvent('mouseup', init));
      }
      element.dispatchEvent(new MouseEvent(${JSON.stringify(eventName)}, init));
      return true;
    })()`);
  }

  async focus(): Promise<void> {
    this.browser.assertPointerAllowed('focus');
    await this.waitFor({ state: 'attached' });
    await this.mark();
    await this.browser.run(['focus', TARGET]);
  }

  async hover(): Promise<void> {
    this.browser.assertPointerAllowed('hover');
    const point = await this.center();
    await this.browser.run(['mouse', 'move', String(Math.round(point.x)), String(Math.round(point.y))]);
  }

  async dragTo(target: Locator): Promise<void> {
    this.browser.assertPointerAllowed('dragTo');
    await this.waitFor({ state: 'visible' });
    await target.waitFor({ state: 'visible' });
    await this.mark();
    await this.browser.evalScript(`(() => {
      const element = document.querySelector(${JSON.stringify(TARGET)});
      if (!element) throw new Error('marked element is gone');
      element.setAttribute('data-ab-source', '1');
      return true;
    })()`);
    await target.mark();
    try {
      await this.browser.run(['drag', '[data-ab-source="1"]', TARGET]);
    } finally {
      await this.browser.evalScript(`(() => {
        document.querySelectorAll('[data-ab-source]').forEach((element) => element.removeAttribute('data-ab-source'));
        return true;
      })()`);
    }
  }

  private async elementCenter(): Promise<{ x: number; y: number }> {
    return this.evaluate((element) => {
      const box = element.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    });
  }

  async fill(text: string): Promise<void> {
    this.browser.assertPointerAllowed('fill');
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.browser.run(['scrollintoview', TARGET]);
    await this.browser.run(['fill', TARGET, text]);
  }

  async type(text: string): Promise<void> {
    this.browser.assertPointerAllowed('type');
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.browser.run(['scrollintoview', TARGET]);
    await this.browser.run(['type', TARGET, text]);
  }

  async press(key: string): Promise<void> {
    this.browser.assertPointerAllowed('press');
    await this.waitFor({ state: 'attached' });
    await this.mark();
    await this.browser.run(['focus', TARGET]);
    await this.browser.run(['press', key]);
  }

  async evaluate<T>(read: (element: BrowserElement) => T): Promise<T> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    const data = await this.browser.evalScript(
      `(() => {\n  const element = document.querySelector(${JSON.stringify(TARGET)});\n  if (!element) throw new Error('marked element is gone');\n  const read = ${read.toString()};\n  return read(element);\n})()`,
    );
    return data.result as T;
  }

  async waitFor(options: {
    count?: number;
    state?: 'visible' | 'attached' | 'hidden';
    timeout?: number;
  }): Promise<void> {
    const timeout = options.timeout ?? ACTION_TIMEOUT_MS;
    const spec = this.spec(false);
    let expression = 'result.found';
    if (options.count !== undefined) expression = `result.count === ${options.count}`;
    else if (options.state === 'visible') expression = 'result.found && result.visible';
    else if (options.state === 'hidden') expression = '!result.found || !result.visible';
    else if (options.state === 'attached') {
      expression = this.index === null ? 'result.count >= 1' : `result.count > ${this.index}`;
    }
    try {
      await this.browser.run(['wait', '--fn', predicate(spec, expression)], timeout);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(`timed out after ${timeout}ms waiting for ${this.describe()} (${expression})\n${detail}`);
    }
  }

  private describe(): string {
    const parts = this.steps.map((step) => {
      if (step.kind === 'css') return step.value;
      if (step.kind === 'testid') return `testid=${step.value}`;
      if (step.kind === 'role') return `role=${step.role} ${showName(step.name)}`.trim();
      if (step.kind === 'label') return `label=${showName(step.name)}`;
      return `text=${showName(step.name)}`;
    });
    const position = this.index === null ? '' : ` [${this.index}]`;
    return parts.join(' >> ') + position;
  }

  private spec(mark: boolean): Query {
    return { steps: this.steps, index: this.index, mark };
  }

  private async read(mark: boolean): Promise<{ count: number; found: boolean; visible: boolean }> {
    const data = await this.browser.evalScript(predicate(this.spec(mark), 'result'));
    const result = data.result as { count?: number; found?: boolean; visible?: boolean } | undefined;
    return {
      count: typeof result?.count === 'number' ? result.count : 0,
      found: result?.found === true,
      visible: result?.visible === true,
    };
  }

  private async mark(): Promise<void> {
    const info = await this.read(true);
    if (!info.found) throw new Error(`${this.describe()} matched ${info.count} elements`);
  }
}

function testIdSelector(steps: Step[]): string | null {
  if (!steps.every((step) => step.kind === 'testid')) return null;
  return steps
    .map((step) => {
      if (step.kind !== 'testid') return '';
      if (step.value.includes('"') || step.value.includes('\\')) {
        throw new Error(`unsupported test id ${step.value}`);
      }
      return `[data-testid="${step.value}"]`;
    })
    .join(' ');
}

export async function guard(browser: Browser, label: string, run: () => Promise<void>): Promise<void> {
  try {
    await run();
  } catch (error) {
    const detail = await browser.capture(label).catch((captureError: unknown) => {
      return captureError instanceof Error ? captureError.message : String(captureError);
    });
    const message = error instanceof Error ? error.message : String(error);
    const wrapped = new Error(`${message}\n${detail}`);
    if (error instanceof Error) wrapped.cause = error;
    throw wrapped;
  }
}

export function expectLocator(locator: Locator) {
  function check(read: string, expected: string | RegExp, negate = false): Promise<void> {
    const match = expected instanceof RegExp
      ? `new RegExp(${JSON.stringify(expected.source)}, ${JSON.stringify(expected.flags)}).test(${read})`
      : `${read} === ${JSON.stringify(expected)}`;
    return locator.matches(`result.found && ${negate ? '!' : ''}(${match})`);
  }
  return {
    toHaveCount: (count: number) => locator.waitFor({ count }),
    toBeVisible: () => locator.waitFor({ state: 'visible' }),
    toHaveText: (text: string | RegExp) => check('normalize(result.node.textContent)', text),
    toContainText: (text: string | RegExp) => check('normalize(result.node.textContent)', textPattern(text)),
    toHaveClass: (text: RegExp) => check('classText(result.node)', text),
    toHaveAttribute: (name: string, value: string) => check(`result.node.getAttribute(${JSON.stringify(name)})`, value),
    toHaveValue: (value: string) => check('result.node.value', value),
    toHaveCSS: (name: string, value: string) => check(`getComputedStyle(result.node).getPropertyValue(${JSON.stringify(name)})`, value),
    toBeChecked: () => check('String(result.node.checked)', 'true'),
    toBeFocused: () => check('String(document.activeElement === result.node)', 'true'),
    not: {
      toHaveClass: (text: RegExp) => check('classText(result.node)', text, true),
      toContainText: (text: string | RegExp) => check('normalize(result.node.textContent)', textPattern(text), true),
      toBeChecked: () => check('String(result.node.checked)', 'true', true),
      toBeFocused: () => check('String(document.activeElement === result.node)', 'true', true),
    },
  };
}

function textPattern(text: string | RegExp): RegExp {
  if (text instanceof RegExp) return text;
  return new RegExp(text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
}
