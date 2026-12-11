import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

import { waitDeadline } from './deadline.ts';
import { CdpSession, type PageErrorEntry } from './cdp.ts';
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
const VIEWPORT_TIMEOUT_MS = ACTION_TIMEOUT_MS;
const VIEWPORT_POLL_MS = 25;
const BLANK_OPEN_ATTEMPTS = 3;
const CAPTURE_FETCH_LIMIT = 20;
const TARGET = '[data-ab-target="1"]';
const SESSION_COOKIE = 'session';
export const PERMISSIONS_PROBE = 'globalThis.__abPermissions === true';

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
  private readonly cdp = new CdpSession();
  private started = false;
  private keyboardOnly = false;
  private onOrigin = false;
  private fetchRules: FetchRule[] = [];
  private viewport = { width: 1280, height: 720 };
  private deviceScaleFactor = 1;
  private viewportTimeoutMs = VIEWPORT_TIMEOUT_MS;

  constructor(session: string, baseURL: string) {
    if (baseURL === '') throw new Error(`${session} has no base URL; run npm test`);
    this.session = session;
    this.baseURL = baseURL;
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
    await this.cdp.setCookie(
      { name: SESSION_COOKIE, value: token, url: this.baseURL, httpOnly: true, sameSite: 'Strict' },
      LAUNCH_TIMEOUT_MS,
    );
    return token;
  }

  private async freshStart(): Promise<void> {
    await this.start();
    await this.cdp.clearCookies(LAUNCH_TIMEOUT_MS);
    this.viewport = { width: 1280, height: 720 };
    this.deviceScaleFactor = 1;
    await this.applyViewport();
  }

  private async relaunch(): Promise<void> {
    await this.cdp.close().catch(() => undefined);
    this.started = false;
    this.onOrigin = false;
    await this.freshStart();
  }

  private async clearBrowserState(): Promise<void> {
    await this.cdp.unrouteNetwork(LAUNCH_TIMEOUT_MS);
    if (this.onOrigin) await this.clearOriginStorage();
    await this.openBlankPage();
    this.onOrigin = false;
    await this.cdp.clearCookies(LAUNCH_TIMEOUT_MS);
    this.viewport = { width: 1280, height: 720 };
    this.deviceScaleFactor = 1;
    await this.applyViewport();
    await this.cdp.setMedia('light', ACTION_TIMEOUT_MS);
  }

  private async openBlankPage(): Promise<void> {
    for (let attempt = 0; attempt < BLANK_OPEN_ATTEMPTS; attempt += 1) {
      const current = await this.cdp.open('about:blank', LAUNCH_TIMEOUT_MS);
      if (current === 'about:blank') return;
    }
    throw new Error('browser did not settle on about:blank');
  }

  private async clearOriginStorage(): Promise<void> {
    const origin = new URL(this.baseURL).origin;
    const script = clearStorageScript(origin);
    let result = await this.cdp.eval(script, LAUNCH_TIMEOUT_MS);
    if (result === origin) return;
    await this.cdp.open(origin, LAUNCH_TIMEOUT_MS);
    result = await this.cdp.eval(script, LAUNCH_TIMEOUT_MS);
    if (result !== origin) throw new Error(`storage was not cleared for ${origin}`);
  }

  private async start(): Promise<void> {
    if (this.started) return;
    const began = Date.now();
    try {
      await this.startSession();
      return;
    } catch (first) {
      const firstMessage = first instanceof Error ? first.message : String(first);
      console.error(`session ${this.session} failed to start after ${Date.now() - began}ms, retrying once\n${firstMessage}`);
      await this.cdp.close().catch(() => undefined);
      try {
        await this.startSession();
      } catch (second) {
        const secondMessage = second instanceof Error ? second.message : String(second);
        await this.cdp.close().catch(() => undefined);
        throw new Error(`session start failed twice\nfirst failure (${this.session}):\n${firstMessage}\nsecond failure (${this.session}):\n${secondMessage}`);
      }
    }
  }

  private async startSession(): Promise<void> {
    const initScriptPath = fileURLToPath(new URL('./observe-fetch.js', import.meta.url));
    await this.cdp.open('about:blank', LAUNCH_TIMEOUT_MS, initScriptPath);
    await this.cdp.setMedia('light', ACTION_TIMEOUT_MS);
    this.started = true;
  }

  async transformDayBook(transform: (book: DayBook) => DayBook): Promise<void> {
    await this.cdp.waitForFunction('globalThis.__abDayBook !== undefined', ACTION_TIMEOUT_MS);
    const book = (await this.cdp.eval('globalThis.__abDayBook', ACTION_TIMEOUT_MS)) as DayBook;
    await this.cdp.routeNetwork('**/api/day-book?**', { body: JSON.stringify(transform(book)) }, ACTION_TIMEOUT_MS);
  }

  async waitForPermissions(): Promise<void> {
    await this.cdp.waitForFunction(PERMISSIONS_PROBE, ACTION_TIMEOUT_MS);
  }

  async waitUntilAll(probes: string[], description: string): Promise<void> {
    try {
      await this.cdp.waitForFunction(probes.map((probe) => `(${probe})`).join(' && '), ACTION_TIMEOUT_MS);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(`timed out after ${ACTION_TIMEOUT_MS}ms waiting for ${description}\n${detail}`);
    }
  }

  waitForFunction(expression: string, timeoutMs = ACTION_TIMEOUT_MS): Promise<unknown> {
    return this.cdp.waitForFunction(expression, timeoutMs);
  }

  async close(): Promise<void> {
    await this.cdp.close();
    this.started = false;
    this.onOrigin = false;
  }

  async open(path: string): Promise<void> {
    await this.start();
    if (this.onOrigin) await this.persistFetchRules();
    const url = absolute(path, this.baseURL);
    await this.cdp.open(url, LAUNCH_TIMEOUT_MS);
    this.onOrigin = true;
    await this.applyViewport();
    await this.persistFetchRules();
  }

  async reload(): Promise<void> {
    if (this.onOrigin) await this.persistFetchRules();
    await this.cdp.reload(LAUNCH_TIMEOUT_MS);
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
    await this.cdp.press(key, ACTION_TIMEOUT_MS);
  }

  async keyDown(key: string): Promise<void> {
    await this.cdp.keyDown(key, ACTION_TIMEOUT_MS);
  }

  async keyUp(key: string): Promise<void> {
    await this.cdp.keyUp(key, ACTION_TIMEOUT_MS);
  }

  async insertText(text: string): Promise<void> {
    await this.cdp.insertText(text, ACTION_TIMEOUT_MS);
  }

  async pressUndo(): Promise<void> {
    await this.press('Control+z');
  }

  async pressText(text: string): Promise<void> {
    for (const character of text) {
      await this.press(character === ' ' ? 'Space' : character);
    }
  }

  async setMedia(scheme: 'dark' | 'light'): Promise<void> {
    await this.cdp.setMedia(scheme, ACTION_TIMEOUT_MS);
  }

  async screenshot(path: string, timeoutMs = LAUNCH_TIMEOUT_MS): Promise<string> {
    return this.cdp.screenshot(path, timeoutMs);
  }

  pageErrors(): PageErrorEntry[] {
    return this.cdp.getPageErrors();
  }

  async routeNetwork(pattern: string, action: { body: string } | { abort: true }): Promise<void> {
    await this.cdp.routeNetwork(pattern, action, ACTION_TIMEOUT_MS);
  }

  async unrouteNetwork(): Promise<void> {
    await this.cdp.unrouteNetwork(ACTION_TIMEOUT_MS);
  }

  async rawClick(selector: string): Promise<void> {
    await this.cdp.click(selector, ACTION_TIMEOUT_MS);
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
    await this.cdp.mouseMove(Math.round(x), Math.round(y), steps, ACTION_TIMEOUT_MS);
  }

  async mouseDown(button: 'left' | 'right' | 'middle' = 'left'): Promise<void> {
    this.assertPointerAllowed('mouseDown');
    await this.cdp.mouseDown(button, ACTION_TIMEOUT_MS);
  }

  async mouseUp(button: 'left' | 'right' | 'middle' = 'left'): Promise<void> {
    this.assertPointerAllowed('mouseUp');
    await this.cdp.mouseUp(button, ACTION_TIMEOUT_MS);
  }

  async setViewport(width: number, height: number, deviceScaleFactor = 1): Promise<void> {
    this.viewport = { width, height };
    this.deviceScaleFactor = deviceScaleFactor;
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
    return new Locator(this, this.cdp, [{ kind: 'css', value: selector }], null);
  }

  getByRole(role: string, options: RoleOptions = {}): Locator {
    const name = options.name === undefined ? null : nameQuery(options.name, options.exact === true);
    return new Locator(this, this.cdp, [{ kind: 'role', role, name }], null);
  }

  getByLabel(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this, this.cdp, [{ kind: 'label', name: nameQuery(text, options.exact === true) }], null);
  }

  getByTestId(testId: string): Locator {
    return new Locator(this, this.cdp, [{ kind: 'testid', value: testId }], null);
  }

  getByText(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this, this.cdp, [{ kind: 'text', name: nameQuery(text, options.exact === true) }], null);
  }

  async evaluate<T>(read: () => T): Promise<T> {
    const result = await this.cdp.eval(
      `(() => {\n  const read = ${read.toString()};\n  return read();\n})()`,
      ACTION_TIMEOUT_MS,
    );
    return result as T;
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
      const saved = await this.cdp.screenshot(path, LAUNCH_TIMEOUT_MS);
      lines.push(`screenshot: ${saved}`);
    } catch (error) {
      lines.push(`screenshot failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      lines.push(`console: ${JSON.stringify(this.cdp.getConsoleMessages())}`);
    } catch (error) {
      lines.push(`console failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      lines.push(`page errors: ${JSON.stringify(this.cdp.getPageErrors())}`);
    } catch (error) {
      lines.push(`page errors failed: ${error instanceof Error ? error.message : String(error)}`);
    }
    try {
      const current = await this.cdp.url(LAUNCH_TIMEOUT_MS);
      lines.push(`url: ${current}`);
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

  async evalScript(script: string, timeoutMs = ACTION_TIMEOUT_MS): Promise<{ result: unknown }> {
    return { result: await this.cdp.eval(script, timeoutMs) };
  }

  private async applyViewport(): Promise<void> {
    await this.cdp.setViewport(this.viewport.width, this.viewport.height, this.deviceScaleFactor, LAUNCH_TIMEOUT_MS);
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
    const cookies: CookieRow[] = await this.cdp.getCookies(LAUNCH_TIMEOUT_MS);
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
  private readonly cdp: CdpSession;
  private readonly steps: Step[];
  private readonly index: number | null;

  constructor(browser: Browser, cdp: CdpSession, steps: Step[], index: number | null) {
    this.browser = browser;
    this.cdp = cdp;
    this.steps = steps;
    this.index = index;
  }

  first(): Locator {
    return this.nth(0);
  }

  nth(index: number): Locator {
    return new Locator(this.browser, this.cdp, this.steps, index);
  }

  locator(selector: string): Locator {
    return new Locator(this.browser, this.cdp, [...this.steps, { kind: 'css', value: selector }], null);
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
    await this.cdp.scrollIntoView(TARGET, ACTION_TIMEOUT_MS);
    return this.evaluate((element) => {
      const box = element.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    });
  }

  probe(expression: string): string {
    return predicate(this.spec(false), expression);
  }

  async matches(expression: string): Promise<void> {
    await this.cdp.waitForFunction(predicate(this.spec(false), expression), ACTION_TIMEOUT_MS);
  }

  getByRole(role: string, options: RoleOptions = {}): Locator {
    const name = options.name === undefined ? null : nameQuery(options.name, options.exact === true);
    return new Locator(this.browser, this.cdp, [...this.steps, { kind: 'role', role, name }], null);
  }

  getByLabel(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this.browser, this.cdp, [...this.steps, { kind: 'label', name: nameQuery(text, options.exact === true) }], null);
  }

  getByTestId(testId: string): Locator {
    return new Locator(this.browser, this.cdp, [...this.steps, { kind: 'testid', value: testId }], null);
  }

  getByText(text: string | RegExp, options: { exact?: boolean } = {}): Locator {
    return new Locator(this.browser, this.cdp, [...this.steps, { kind: 'text', name: nameQuery(text, options.exact === true) }], null);
  }

  async count(): Promise<number> {
    const selector = testIdSelector(this.steps);
    if (selector !== null && this.index === null) {
      return this.cdp.count(selector, ACTION_TIMEOUT_MS);
    }
    const info = await this.read(false);
    if (this.index === null) return info.count;
    return this.index >= 0 && this.index < info.count ? 1 : 0;
  }

  async text(): Promise<string> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    return normalize(await this.cdp.text(TARGET, ACTION_TIMEOUT_MS));
  }

  async attribute(name: string): Promise<string | null> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    return this.cdp.attribute(TARGET, name, ACTION_TIMEOUT_MS);
  }

  async value(): Promise<string> {
    await this.waitFor({ state: 'attached' });
    await this.mark();
    return this.cdp.value(TARGET, ACTION_TIMEOUT_MS);
  }

  async visible(): Promise<boolean> {
    await this.waitFor({ state: 'visible' });
    await this.mark();
    return this.cdp.isVisible(TARGET, ACTION_TIMEOUT_MS);
  }

  async click(options: ClickOptions = {}): Promise<void> {
    this.browser.assertPointerAllowed('click');
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.cdp.scrollIntoView(TARGET, ACTION_TIMEOUT_MS);
    const button = options.button ?? 'left';
    const modifiers = options.modifiers ?? [];
    if (modifiers.length === 0) {
      const point = await this.elementCenter();
      const name = button === 'right' ? 'right' : button === 'middle' ? 'middle' : 'left';
      await this.cdp.mouseMove(Math.round(point.x), Math.round(point.y), 1, ACTION_TIMEOUT_MS);
      await this.cdp.mouseDown(name, ACTION_TIMEOUT_MS);
      await this.cdp.mouseUp(name, ACTION_TIMEOUT_MS);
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
    await this.cdp.focus(TARGET, ACTION_TIMEOUT_MS);
  }

  async hover(): Promise<void> {
    this.browser.assertPointerAllowed('hover');
    const point = await this.center();
    await this.cdp.mouseMove(Math.round(point.x), Math.round(point.y), 1, ACTION_TIMEOUT_MS);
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
      await this.cdp.drag('[data-ab-source="1"]', TARGET, ACTION_TIMEOUT_MS);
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
    await this.cdp.scrollIntoView(TARGET, ACTION_TIMEOUT_MS);
    await this.cdp.fill(TARGET, text, ACTION_TIMEOUT_MS);
  }

  async type(text: string): Promise<void> {
    this.browser.assertPointerAllowed('type');
    await this.waitFor({ state: 'visible' });
    await this.mark();
    await this.cdp.scrollIntoView(TARGET, ACTION_TIMEOUT_MS);
    await this.cdp.type(TARGET, text, ACTION_TIMEOUT_MS);
  }

  async press(key: string): Promise<void> {
    this.browser.assertPointerAllowed('press');
    await this.waitFor({ state: 'attached' });
    await this.mark();
    await this.cdp.focus(TARGET, ACTION_TIMEOUT_MS);
    await this.cdp.press(key, ACTION_TIMEOUT_MS);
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
      await this.cdp.waitForFunction(predicate(spec, expression), timeout);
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
