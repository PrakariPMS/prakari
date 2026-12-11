import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

type PendingCall = {
  resolve: (value: Record<string, unknown>) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
};

type EventListener = (params: Record<string, unknown>) => void;

export type ConsoleEntry = { type: string; text: string };
export type PageErrorEntry = { text: string; line: number; column: number; url: string | null };
type RouteRule = { regex: RegExp; abort?: boolean; body?: string };

type KeySpec = {
  key: string;
  code: string;
  keyCode: number;
  text?: string;
  unmodifiedText?: string;
  shift?: boolean;
};

const NAMED_KEYS: Record<string, KeySpec> = {
  Enter: { key: 'Enter', code: 'Enter', keyCode: 13, text: '\r', unmodifiedText: '\r' },
  Escape: { key: 'Escape', code: 'Escape', keyCode: 27 },
  Backspace: { key: 'Backspace', code: 'Backspace', keyCode: 8 },
  Tab: { key: 'Tab', code: 'Tab', keyCode: 9 },
  Space: { key: ' ', code: 'Space', keyCode: 32, text: ' ', unmodifiedText: ' ' },
  ' ': { key: ' ', code: 'Space', keyCode: 32, text: ' ', unmodifiedText: ' ' },
  ArrowUp: { key: 'ArrowUp', code: 'ArrowUp', keyCode: 38 },
  ArrowDown: { key: 'ArrowDown', code: 'ArrowDown', keyCode: 40 },
  ArrowLeft: { key: 'ArrowLeft', code: 'ArrowLeft', keyCode: 37 },
  ArrowRight: { key: 'ArrowRight', code: 'ArrowRight', keyCode: 39 },
  Delete: { key: 'Delete', code: 'Delete', keyCode: 46 },
  Home: { key: 'Home', code: 'Home', keyCode: 36 },
  End: { key: 'End', code: 'End', keyCode: 35 },
  PageUp: { key: 'PageUp', code: 'PageUp', keyCode: 33 },
  PageDown: { key: 'PageDown', code: 'PageDown', keyCode: 34 },
  Alt: { key: 'Alt', code: 'AltLeft', keyCode: 18 },
  Control: { key: 'Control', code: 'ControlLeft', keyCode: 17 },
  Shift: { key: 'Shift', code: 'ShiftLeft', keyCode: 16 },
  Meta: { key: 'Meta', code: 'MetaLeft', keyCode: 91 },
};

const PUNCTUATION_KEYS: Record<string, KeySpec> = {
  '-': { key: '-', code: 'Minus', keyCode: 189, text: '-', unmodifiedText: '-' },
  '_': { key: '_', code: 'Minus', keyCode: 189, text: '_', unmodifiedText: '-', shift: true },
  '=': { key: '=', code: 'Equal', keyCode: 187, text: '=', unmodifiedText: '=' },
  '+': { key: '+', code: 'Equal', keyCode: 187, text: '+', unmodifiedText: '=', shift: true },
  '[': { key: '[', code: 'BracketLeft', keyCode: 219, text: '[', unmodifiedText: '[' },
  '{': { key: '{', code: 'BracketLeft', keyCode: 219, text: '{', unmodifiedText: '[', shift: true },
  ']': { key: ']', code: 'BracketRight', keyCode: 221, text: ']', unmodifiedText: ']' },
  '}': { key: '}', code: 'BracketRight', keyCode: 221, text: '}', unmodifiedText: ']', shift: true },
  '\\': { key: '\\', code: 'Backslash', keyCode: 220, text: '\\', unmodifiedText: '\\' },
  '|': { key: '|', code: 'Backslash', keyCode: 220, text: '|', unmodifiedText: '\\', shift: true },
  ';': { key: ';', code: 'Semicolon', keyCode: 186, text: ';', unmodifiedText: ';' },
  ':': { key: ':', code: 'Semicolon', keyCode: 186, text: ':', unmodifiedText: ';', shift: true },
  "'": { key: "'", code: 'Quote', keyCode: 222, text: "'", unmodifiedText: "'" },
  '"': { key: '"', code: 'Quote', keyCode: 222, text: '"', unmodifiedText: "'", shift: true },
  ',': { key: ',', code: 'Comma', keyCode: 188, text: ',', unmodifiedText: ',' },
  '<': { key: '<', code: 'Comma', keyCode: 188, text: '<', unmodifiedText: ',', shift: true },
  '.': { key: '.', code: 'Period', keyCode: 190, text: '.', unmodifiedText: '.' },
  '>': { key: '>', code: 'Period', keyCode: 190, text: '>', unmodifiedText: '.', shift: true },
  '/': { key: '/', code: 'Slash', keyCode: 191, text: '/', unmodifiedText: '/' },
  '?': { key: '?', code: 'Slash', keyCode: 191, text: '?', unmodifiedText: '/', shift: true },
  '`': { key: '`', code: 'Backquote', keyCode: 192, text: '`', unmodifiedText: '`' },
  '~': { key: '~', code: 'Backquote', keyCode: 192, text: '~', unmodifiedText: '`', shift: true },
  '!': { key: '!', code: 'Digit1', keyCode: 49, text: '!', unmodifiedText: '1', shift: true },
  '@': { key: '@', code: 'Digit2', keyCode: 50, text: '@', unmodifiedText: '2', shift: true },
  '#': { key: '#', code: 'Digit3', keyCode: 51, text: '#', unmodifiedText: '3', shift: true },
  '$': { key: '$', code: 'Digit4', keyCode: 52, text: '$', unmodifiedText: '4', shift: true },
  '%': { key: '%', code: 'Digit5', keyCode: 53, text: '%', unmodifiedText: '5', shift: true },
  '^': { key: '^', code: 'Digit6', keyCode: 54, text: '^', unmodifiedText: '6', shift: true },
  '&': { key: '&', code: 'Digit7', keyCode: 55, text: '&', unmodifiedText: '7', shift: true },
  '*': { key: '*', code: 'Digit8', keyCode: 56, text: '*', unmodifiedText: '8', shift: true },
  '(': { key: '(', code: 'Digit9', keyCode: 57, text: '(', unmodifiedText: '9', shift: true },
  ')': { key: ')', code: 'Digit0', keyCode: 48, text: ')', unmodifiedText: '0', shift: true },
};

function keySpecFor(token: string): KeySpec {
  const named = NAMED_KEYS[token];
  if (named) return named;
  const punct = PUNCTUATION_KEYS[token];
  if (punct) return punct;
  if (token.length === 1) {
    const code = token.charCodeAt(0);
    if (code >= 97 && code <= 122) {
      return {
        key: token,
        code: `Key${token.toUpperCase()}`,
        keyCode: code - 32,
        text: token,
        unmodifiedText: token,
      };
    }
    if (code >= 65 && code <= 90) {
      return {
        key: token,
        code: `Key${token}`,
        keyCode: code,
        text: token,
        unmodifiedText: token.toLowerCase(),
        shift: true,
      };
    }
    if (code >= 48 && code <= 57) {
      return {
        key: token,
        code: `Digit${token}`,
        keyCode: code,
        text: token,
        unmodifiedText: token,
      };
    }
    return { key: token, code: '', keyCode: code, text: token, unmodifiedText: token };
  }
  return { key: token, code: token, keyCode: 0 };
}

function parseKeyChord(chord: string): { modifiers: number; spec: KeySpec } {
  const parts = chord === '+' ? ['+'] : chord.split('+');
  let modifiers = 0;
  const keyToken = parts[parts.length - 1] ?? '';
  for (let index = 0; index < parts.length - 1; index += 1) {
    const part = parts[index];
    if (part === 'Alt') modifiers |= 1;
    else if (part === 'Control' || part === 'ControlOrMeta') modifiers |= 2;
    else if (part === 'Meta') modifiers |= 4;
    else if (part === 'Shift') modifiers |= 8;
  }
  const spec = keySpecFor(keyToken);
  if (spec.shift) modifiers |= 8;
  return { modifiers, spec };
}

function globToRegex(glob: string): RegExp {
  let out = '^';
  let index = 0;
  while (index < glob.length) {
    const ch = glob[index] ?? '';
    if (ch === '*' && glob[index + 1] === '*') {
      out += '.*';
      index += 2;
    } else if (ch === '*') {
      out += '[^/]*';
      index += 1;
    } else if (ch === '?') {
      out += '.';
      index += 1;
    } else {
      out += ch.replace(/[.+^${}()|[\]\\]/g, '\\$&');
      index += 1;
    }
  }
  out += '$';
  return new RegExp(out);
}

let cachedBinary: { path: string; isHeadlessShell: boolean } | null | undefined;

export function findBrowserBinary(): { path: string; isHeadlessShell: boolean } | null {
  if (cachedBinary !== undefined) return cachedBinary;
  const envBin = process.env.PRAKARI_BROWSER_BIN;
  if (envBin && existsSync(envBin)) {
    cachedBinary = { path: envBin, isHeadlessShell: envBin.includes('headless_shell') || envBin.includes('headless-shell') };
    return cachedBinary;
  }
  const home = homedir();
  const playwrightDirs = [
    join(home, 'Library', 'Caches', 'ms-playwright'),
    join(home, '.cache', 'ms-playwright'),
  ];
  for (const base of playwrightDirs) {
    if (!existsSync(base)) continue;
    const entries = readdirSync(base).filter((name) => name.startsWith('chromium_headless_shell-')).sort().reverse();
    for (const entry of entries) {
      const candidates = [
        join(base, entry, 'chrome-headless-shell-mac-arm64', 'chrome-headless-shell'),
        join(base, entry, 'chrome-headless-shell-mac-x64', 'chrome-headless-shell'),
        join(base, entry, 'chrome-linux', 'headless_shell'),
        join(base, entry, 'chrome-headless-shell-linux64', 'chrome-headless-shell'),
      ];
      for (const candidate of candidates) {
        if (existsSync(candidate)) {
          cachedBinary = { path: candidate, isHeadlessShell: true };
          return cachedBinary;
        }
      }
    }
  }
  const agentBrowserDir = join(home, '.agent-browser', 'browsers');
  if (existsSync(agentBrowserDir)) {
    const entries = readdirSync(agentBrowserDir).filter((name) => name.startsWith('chrome-')).sort().reverse();
    for (const entry of entries) {
      const candidates = [
        join(agentBrowserDir, entry, 'Google Chrome for Testing.app', 'Contents', 'MacOS', 'Google Chrome for Testing'),
        join(agentBrowserDir, entry, 'chrome-mac-arm64', 'Google Chrome for Testing.app', 'Contents', 'MacOS', 'Google Chrome for Testing'),
        join(agentBrowserDir, entry, 'chrome-linux64', 'chrome'),
        join(agentBrowserDir, entry, 'chrome'),
      ];
      for (const candidate of candidates) {
        if (existsSync(candidate)) {
          cachedBinary = { path: candidate, isHeadlessShell: false };
          return cachedBinary;
        }
      }
    }
  }
  const systemCandidates = [
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome',
  ];
  for (const candidate of systemCandidates) {
    if (existsSync(candidate)) {
      cachedBinary = { path: candidate, isHeadlessShell: false };
      return cachedBinary;
    }
  }
  cachedBinary = null;
  return null;
}

const activeKillables = new Set<{ killSync(): void }>();
let exitHookRegistered = false;

function registerExitHook(): void {
  if (exitHookRegistered) return;
  exitHookRegistered = true;
  process.on('exit', () => {
    for (const item of activeKillables) item.killSync();
  });
}

function browserLaunchArgs(binary: { path: string; isHeadlessShell: boolean }, profileDir: string): string[] {
  const args = [
    '--remote-debugging-port=0',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-background-networking',
    '--disable-default-apps',
    '--disable-extensions',
    '--disable-sync',
    '--disable-gpu',
    '--disable-dev-shm-usage',
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    '--disable-backgrounding-occluded-windows',
    '--mute-audio',
    '--hide-scrollbars',
    '--window-size=1280,720',
    `--user-data-dir=${profileDir}`,
  ];
  if (!binary.isHeadlessShell) args.push('--headless=new');
  args.push('about:blank');
  return args;
}

async function spawnChromium(
  timeoutMs: number,
  env: NodeJS.ProcessEnv = process.env,
): Promise<{ child: ChildProcess; profileDir: string; browserWsUrl: string }> {
  const binary = findBrowserBinary();
  if (!binary) throw new Error('no Chromium binary found for CDP session');
  registerExitHook();
  const profileDir = mkdtempSync(join(tmpdir(), 'prakari-cdp-'));
  const child = spawn(binary.path, browserLaunchArgs(binary, profileDir), {
    env,
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  const browserWsUrl = await new Promise<string>((resolve, reject) => {
    let stderrText = '';
    const timer = setTimeout(() => {
      reject(new Error(`browser did not emit DevTools URL within ${timeoutMs}ms\n${stderrText}`));
    }, timeoutMs);
    child.stderr.on('data', (chunk: Buffer) => {
      stderrText += chunk.toString('utf8');
      const match = stderrText.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (match?.[1]) {
        clearTimeout(timer);
        resolve(match[1]);
      }
    });
    child.on('error', (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`browser exited (${code}) before DevTools was ready\n${stderrText}`));
    });
  });
  return { child, profileDir, browserWsUrl };
}

async function sendBrowserRpc(
  browserWsUrl: string,
  calls: Array<{ method: string; params: Record<string, unknown> }>,
  timeoutMs: number,
): Promise<Array<Record<string, unknown>>> {
  const ws = new WebSocket(browserWsUrl);
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('browser CDP socket open timed out')), timeoutMs);
    ws.addEventListener('open', () => {
      clearTimeout(timer);
      resolve();
    });
    ws.addEventListener('error', () => {
      clearTimeout(timer);
      reject(new Error('browser CDP socket failed to connect'));
    });
  });
  try {
    const results: Array<Record<string, unknown>> = [];
    for (let index = 0; index < calls.length; index += 1) {
      const id = index + 1;
      const call = calls[index];
      const result = await new Promise<Record<string, unknown>>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`browser CDP ${call.method} timed out`)), timeoutMs);
        const onMessage = (event: MessageEvent) => {
          let parsed: { id?: number; result?: Record<string, unknown>; error?: { message?: string } };
          try {
            parsed = JSON.parse(String(event.data)) as typeof parsed;
          } catch {
            return;
          }
          if (parsed.id !== id) return;
          ws.removeEventListener('message', onMessage);
          clearTimeout(timer);
          if (parsed.error) reject(new Error(parsed.error.message ?? `browser CDP ${call.method} failed`));
          else resolve(parsed.result ?? {});
        };
        ws.addEventListener('message', onMessage);
        ws.send(JSON.stringify({ id, method: call.method, params: call.params }));
      });
      results.push(result);
    }
    return results;
  } finally {
    try {
      ws.close();
    } catch {
    }
  }
}

export class CdpBrowserHost {
  readonly wsUrl: string;
  private child: ChildProcess | null;
  private profileDir: string | null;

  private constructor(child: ChildProcess, profileDir: string, wsUrl: string) {
    this.child = child;
    this.profileDir = profileDir;
    this.wsUrl = wsUrl;
    activeKillables.add(this);
  }

  static async start(timeoutMs = 15_000, env: NodeJS.ProcessEnv = process.env): Promise<CdpBrowserHost> {
    const { child, profileDir, browserWsUrl } = await spawnChromium(timeoutMs, env);
    return new CdpBrowserHost(child, profileDir, browserWsUrl);
  }

  killSync(): void {
    if (this.child && !this.child.killed) {
      try {
        this.child.kill('SIGKILL');
      } catch {
      }
    }
    this.child = null;
    if (this.profileDir) {
      try {
        rmSync(this.profileDir, { recursive: true, force: true });
      } catch {
      }
      this.profileDir = null;
    }
  }

  async close(): Promise<void> {
    activeKillables.delete(this);
    const child = this.child;
    this.child = null;
    if (child && child.exitCode === null) {
      await new Promise<void>((resolve) => {
        const killTimer = setTimeout(() => {
          try {
            child.kill('SIGKILL');
          } catch {
          }
          resolve();
        }, 1500);
        child.once('exit', () => {
          clearTimeout(killTimer);
          resolve();
        });
        try {
          child.kill('SIGTERM');
        } catch {
          clearTimeout(killTimer);
          resolve();
        }
      });
    }
    const profileDir = this.profileDir;
    this.profileDir = null;
    if (profileDir) rmSync(profileDir, { recursive: true, force: true });
  }
}

export class CdpSession {
  private child: ChildProcess | null = null;
  private profileDir: string | null = null;
  private sharedBrowserWsUrl: string | null = null;
  private browserContextId: string | null = null;
  private ws: WebSocket | null = null;
  private nextId = 1;
  private readonly pending = new Map<number, PendingCall>();
  private readonly listeners = new Map<string, Set<EventListener>>();
  private consoleMessages: ConsoleEntry[] = [];
  private pageErrors: PageErrorEntry[] = [];
  private routes: RouteRule[] = [];
  private fetchEnabled = false;
  private acceptBeforeUnload = false;
  private mouseX = 0;
  private mouseY = 0;

  isOpen(): boolean {
    return this.ws !== null && this.ws.readyState === WebSocket.OPEN;
  }

  killSync(): void {
    try {
      this.ws?.close();
    } catch {
    }
    this.ws = null;
    if (this.child && !this.child.killed) {
      try {
        this.child.kill('SIGKILL');
      } catch {
      }
    }
    this.child = null;
    if (this.profileDir) {
      try {
        rmSync(this.profileDir, { recursive: true, force: true });
      } catch {
      }
      this.profileDir = null;
    }
  }

  async launch(initScriptPath: string | null, timeoutMs: number): Promise<void> {
    if (this.isOpen()) return;
    await this.close();

    let pageWsUrl: string | null = null;
    const sharedUrl = process.env.PRAKARI_CDP_BROWSER_URL ?? '';
    if (sharedUrl !== '') {
      const [createdContext] = await sendBrowserRpc(
        sharedUrl,
        [{ method: 'Target.createBrowserContext', params: {} }],
        timeoutMs,
      );
      const browserContextId = String(createdContext?.browserContextId ?? '');
      if (!browserContextId) throw new Error('Target.createBrowserContext returned no id');
      const [createdTarget] = await sendBrowserRpc(
        sharedUrl,
        [{ method: 'Target.createTarget', params: { url: 'about:blank', browserContextId } }],
        timeoutMs,
      );
      const targetId = String(createdTarget?.targetId ?? '');
      if (!targetId) throw new Error('Target.createTarget returned no id');
      this.sharedBrowserWsUrl = sharedUrl;
      this.browserContextId = browserContextId;
      const parsed = new URL(sharedUrl);
      pageWsUrl = `ws://${parsed.host}/devtools/page/${targetId}`;
    } else {
      const { child, profileDir, browserWsUrl } = await spawnChromium(timeoutMs);
      this.child = child;
      this.profileDir = profileDir;
      activeKillables.add(this);
      const parsed = new URL(browserWsUrl);
      const listUrl = `http://${parsed.host}/json/list`;
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const response = await fetch(listUrl);
        if (response.ok) {
          const targets = (await response.json()) as Array<{ type?: string; webSocketDebuggerUrl?: string }>;
          const page = targets.find((item) => item.type === 'page' && typeof item.webSocketDebuggerUrl === 'string');
          if (page?.webSocketDebuggerUrl) {
            pageWsUrl = page.webSocketDebuggerUrl;
            break;
          }
        }
        await delay(25);
      }
    }
    if (!pageWsUrl) throw new Error('no page target found in Chromium DevTools');

    const ws = new WebSocket(pageWsUrl);
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('CDP WebSocket open timed out')), timeoutMs);
      ws.addEventListener('open', () => {
        clearTimeout(timer);
        resolve();
      });
      ws.addEventListener('error', () => {
        clearTimeout(timer);
        reject(new Error('CDP WebSocket failed to connect'));
      });
    });
    this.ws = ws;
    ws.addEventListener('message', (event) => this.handleMessage(String(event.data)));
    ws.addEventListener('close', () => this.rejectAll(new Error('CDP WebSocket closed')));

    this.on('Runtime.consoleAPICalled', (params) => {
      const argsList = Array.isArray(params.args) ? (params.args as Array<{ value?: unknown; description?: string }>) : [];
      const text = argsList
        .map((item) => (item.value !== undefined ? String(item.value) : item.description ?? ''))
        .join(' ');
      this.consoleMessages.push({ type: String(params.type ?? 'log'), text });
    });
    this.on('Runtime.exceptionThrown', (params) => {
      const details = (params.exceptionDetails ?? {}) as {
        text?: string;
        lineNumber?: number;
        columnNumber?: number;
        url?: string;
        exception?: { description?: string };
      };
      const text = details.exception?.description ?? details.text ?? 'Uncaught exception';
      this.pageErrors.push({
        text,
        line: details.lineNumber ?? 0,
        column: details.columnNumber ?? 0,
        url: details.url ?? null,
      });
    });
    this.on('Fetch.requestPaused', (params) => {
      void this.handlePausedRequest(params);
    });
    this.on('Page.javascriptDialogOpening', (params) => {
      const accept = params.type === 'beforeunload' ? this.acceptBeforeUnload : false;
      void this.send('Page.handleJavaScriptDialog', { accept }, 5000).catch(() => undefined);
    });

    await Promise.all([
      this.send('Page.enable', {}, timeoutMs),
      this.send('Runtime.enable', {}, timeoutMs),
      this.send('Network.enable', {}, timeoutMs),
    ]);
    if (initScriptPath) {
      const source = readFileSync(initScriptPath, 'utf8');
      await this.send('Page.addScriptToEvaluateOnNewDocument', { source }, timeoutMs);
    }
  }

  async close(): Promise<void> {
    activeKillables.delete(this);
    const ws = this.ws;
    this.ws = null;
    this.rejectAll(new Error('CDP session closed'));
    if (ws && ws.readyState === WebSocket.OPEN) {
      try {
        ws.close();
      } catch {
      }
    }
    const sharedUrl = this.sharedBrowserWsUrl;
    const contextId = this.browserContextId;
    this.sharedBrowserWsUrl = null;
    this.browserContextId = null;
    if (sharedUrl && contextId) {
      await sendBrowserRpc(
        sharedUrl,
        [{ method: 'Target.disposeBrowserContext', params: { browserContextId: contextId } }],
        3000,
      ).catch(() => undefined);
    }
    const child = this.child;
    this.child = null;
    if (child && child.exitCode === null) {
      await new Promise<void>((resolve) => {
        const killTimer = setTimeout(() => {
          try {
            child.kill('SIGKILL');
          } catch {
          }
          resolve();
        }, 1500);
        child.once('exit', () => {
          clearTimeout(killTimer);
          resolve();
        });
        try {
          child.kill('SIGTERM');
        } catch {
          clearTimeout(killTimer);
          resolve();
        }
      });
    }
    const profileDir = this.profileDir;
    this.profileDir = null;
    if (profileDir) {
      rmSync(profileDir, { recursive: true, force: true });
    }
    this.consoleMessages = [];
    this.pageErrors = [];
    this.routes = [];
    this.fetchEnabled = false;
    this.acceptBeforeUnload = false;
  }

  private rejectAll(error: Error): void {
    for (const call of this.pending.values()) {
      clearTimeout(call.timer);
      call.reject(error);
    }
    this.pending.clear();
  }

  private handleMessage(raw: string): void {
    let message: { id?: number; result?: Record<string, unknown>; error?: { message?: string }; method?: string; params?: Record<string, unknown> };
    try {
      message = JSON.parse(raw) as typeof message;
    } catch {
      return;
    }
    if (typeof message.id === 'number') {
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      clearTimeout(pending.timer);
      if (message.error) pending.reject(new Error(message.error.message ?? 'CDP error'));
      else pending.resolve(message.result ?? {});
      return;
    }
    if (typeof message.method === 'string') {
      const handlers = this.listeners.get(message.method);
      if (!handlers) return;
      for (const handler of handlers) handler(message.params ?? {});
    }
  }

  private on(method: string, handler: EventListener): () => void {
    let set = this.listeners.get(method);
    if (!set) {
      set = new Set();
      this.listeners.set(method, set);
    }
    set.add(handler);
    return () => {
      set?.delete(handler);
    };
  }

  private send(method: string, params: Record<string, unknown>, timeoutMs: number): Promise<Record<string, unknown>> {
    const ws = this.ws;
    if (!ws || ws.readyState !== WebSocket.OPEN) {
      return Promise.reject(new Error(`CDP socket is not open for ${method}`));
    }
    const id = this.nextId;
    this.nextId += 1;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`CDP ${method} timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  private async handlePausedRequest(params: Record<string, unknown>): Promise<void> {
    const requestId = String(params.requestId ?? '');
    const request = (params.request ?? {}) as { url?: string };
    const url = request.url ?? '';
    if (!requestId) return;
    const match = this.routes.find((rule) => rule.regex.test(url));
    try {
      if (match) {
        if (match.abort) {
          await this.send('Fetch.failRequest', { requestId, errorReason: 'Failed' }, 5000);
        } else {
          await this.send(
            'Fetch.fulfillRequest',
            {
              requestId,
              responseCode: 200,
              responseHeaders: [{ name: 'content-type', value: 'application/json' }],
              body: Buffer.from(match.body ?? '', 'utf8').toString('base64'),
            },
            5000,
          );
        }
      } else {
        await this.send('Fetch.continueRequest', { requestId }, 5000);
      }
    } catch {
    }
  }

  private async evalRaw(expression: string, timeoutMs: number): Promise<unknown> {
    const response = await this.send(
      'Runtime.evaluate',
      {
        expression,
        awaitPromise: true,
        returnByValue: true,
      },
      timeoutMs,
    );
    if (response.exceptionDetails) {
      const details = response.exceptionDetails as { text?: string; exception?: { description?: string } };
      throw new Error(details.exception?.description ?? details.text ?? 'evaluation threw');
    }
    const result = response.result as { value?: unknown; type?: string } | undefined;
    return result?.value;
  }

  private async waitForLoad(
    action: () => Promise<Record<string, unknown>>,
    timeoutMs: number,
    expectLoaderId: boolean,
  ): Promise<void> {
    let settled = false;
    let resolveLoad!: () => void;
    let rejectLoad!: (error: Error) => void;
    const loadPromise = new Promise<void>((resolve, reject) => {
      resolveLoad = resolve;
      rejectLoad = reject;
    });
    const finish = (): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      offLoad();
      offSameDoc();
      resolveLoad();
    };
    const timer = setTimeout(() => {
      if (!settled) {
        settled = true;
        offLoad();
        offSameDoc();
        rejectLoad(new Error(`navigation load timed out after ${timeoutMs}ms`));
      }
    }, timeoutMs);
    const offLoad = this.on('Page.loadEventFired', finish);
    const offSameDoc = this.on('Page.navigatedWithinDocument', finish);
    try {
      const result = await action();
      if (result.errorText) {
        settled = true;
        clearTimeout(timer);
        offLoad();
        offSameDoc();
        throw new Error(String(result.errorText));
      }
      if (expectLoaderId && !result.loaderId) {
        finish();
        return;
      }
      await loadPromise;
    } catch (error) {
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        offLoad();
        offSameDoc();
      }
      throw error;
    }
  }

  private requireOpen(action: string): void {
    if (!this.isOpen()) throw new Error(`CDP session not started before ${action}`);
  }

  private async navigate(url: string, timeoutMs: number): Promise<string> {
    const leaving = url === 'about:blank';
    if (leaving) {
      this.consoleMessages = [];
      this.pageErrors = [];
      this.acceptBeforeUnload = true;
    }
    try {
      await this.waitForLoad(() => this.send('Page.navigate', { url }, timeoutMs), timeoutMs, true);
    } finally {
      if (leaving) this.acceptBeforeUnload = false;
    }
    const current = await this.evalRaw('location.href', timeoutMs);
    return typeof current === 'string' ? current : url;
  }

  private modifierBitFor(key: string): number {
    if (key === 'Alt') return 1;
    if (key === 'Control') return 2;
    if (key === 'Meta') return 4;
    if (key === 'Shift') return 8;
    return 0;
  }

  async open(url: string, timeoutMs: number, initScriptPath: string | null = null): Promise<string> {
    if (!this.isOpen()) {
      await this.launch(initScriptPath, timeoutMs);
    }
    return this.navigate(url, timeoutMs);
  }

  async reload(timeoutMs: number): Promise<void> {
    this.requireOpen('reload');
    await this.waitForLoad(() => this.send('Page.reload', {}, timeoutMs), timeoutMs, false);
  }

  async eval(script: string, timeoutMs: number): Promise<unknown> {
    this.requireOpen('eval');
    return this.evalRaw(script, timeoutMs);
  }

  async waitForFunction(expr: string, timeoutMs: number): Promise<unknown> {
    this.requireOpen('waitForFunction');
    const deadline = Date.now() + timeoutMs;
    let lastError: unknown = null;
    while (Date.now() < deadline) {
      try {
        const value = await this.evalRaw(expr, Math.max(500, deadline - Date.now()));
        if (value) return value;
        lastError = null;
      } catch (error) {
        lastError = error;
      }
      const remaining = deadline - Date.now();
      if (remaining <= 0) break;
      await delay(Math.min(15, remaining));
    }
    const suffix = lastError instanceof Error ? `\n${lastError.message}` : '';
    throw new Error(`Wait timed out after ${timeoutMs}ms${suffix}`);
  }

  async press(chord: string, timeoutMs: number): Promise<void> {
    this.requireOpen('press');
    await this.dispatchKey(chord, timeoutMs);
  }

  async keyDown(chord: string, timeoutMs: number): Promise<void> {
    this.requireOpen('keyDown');
    const { modifiers, spec } = parseKeyChord(chord);
    const downModifiers = modifiers | this.modifierBitFor(spec.key);
    const hasControl = (downModifiers & 2) !== 0 || (downModifiers & 4) !== 0 || (downModifiers & 1) !== 0;
    const printable = !hasControl && typeof spec.text === 'string' && spec.text.length > 0;
    await this.send(
      'Input.dispatchKeyEvent',
      {
        type: printable ? 'keyDown' : 'rawKeyDown',
        modifiers: downModifiers,
        key: spec.key,
        code: spec.code,
        windowsVirtualKeyCode: spec.keyCode,
        nativeVirtualKeyCode: spec.keyCode,
        ...(printable ? { text: spec.text, unmodifiedText: spec.unmodifiedText ?? spec.text } : {}),
      },
      timeoutMs,
    );
  }

  async keyUp(chord: string, timeoutMs: number): Promise<void> {
    this.requireOpen('keyUp');
    const { modifiers, spec } = parseKeyChord(chord);
    await this.send(
      'Input.dispatchKeyEvent',
      {
        type: 'keyUp',
        modifiers: modifiers & ~this.modifierBitFor(spec.key),
        key: spec.key,
        code: spec.code,
        windowsVirtualKeyCode: spec.keyCode,
        nativeVirtualKeyCode: spec.keyCode,
      },
      timeoutMs,
    );
  }

  async insertText(text: string, timeoutMs: number): Promise<void> {
    this.requireOpen('insertText');
    await this.send('Input.insertText', { text }, timeoutMs);
  }

  async getCookies(timeoutMs: number): Promise<Array<{ name?: string; value?: string }>> {
    this.requireOpen('getCookies');
    const res = await this.send('Network.getAllCookies', {}, timeoutMs);
    return Array.isArray(res.cookies) ? (res.cookies as Array<{ name?: string; value?: string }>) : [];
  }

  async clearCookies(timeoutMs: number): Promise<void> {
    this.requireOpen('clearCookies');
    await this.send('Network.clearBrowserCookies', {}, timeoutMs);
  }

  async setCookie(
    cookie: { name: string; value: string; url?: string; httpOnly?: boolean; sameSite?: string },
    timeoutMs: number,
  ): Promise<void> {
    this.requireOpen('setCookie');
    await this.send(
      'Network.setCookie',
      {
        name: cookie.name,
        value: cookie.value,
        ...(cookie.url ? { url: cookie.url } : {}),
        httpOnly: cookie.httpOnly === true,
        ...(cookie.sameSite ? { sameSite: cookie.sameSite } : {}),
      },
      timeoutMs,
    );
  }

  async setViewport(width: number, height: number, deviceScaleFactor: number, timeoutMs: number): Promise<void> {
    this.requireOpen('setViewport');
    await this.send(
      'Emulation.setDeviceMetricsOverride',
      { width, height, deviceScaleFactor, mobile: false },
      timeoutMs,
    );
  }

  async setMedia(scheme: 'dark' | 'light', timeoutMs: number): Promise<void> {
    this.requireOpen('setMedia');
    await this.send(
      'Emulation.setEmulatedMedia',
      { features: [{ name: 'prefers-color-scheme', value: scheme }] },
      timeoutMs,
    );
  }

  async url(timeoutMs: number): Promise<string> {
    this.requireOpen('url');
    const current = await this.evalRaw('location.href', timeoutMs);
    return typeof current === 'string' ? current : '';
  }

  async count(selector: string, timeoutMs: number): Promise<number> {
    this.requireOpen('count');
    const found = await this.evalRaw(`document.querySelectorAll(${JSON.stringify(selector)}).length`, timeoutMs);
    return typeof found === 'number' ? found : 0;
  }

  async text(selector: string, timeoutMs: number): Promise<string> {
    this.requireOpen('text');
    const found = await this.evalRaw(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? ''`, timeoutMs);
    return typeof found === 'string' ? found : '';
  }

  async attribute(selector: string, attr: string, timeoutMs: number): Promise<string | null> {
    this.requireOpen('attribute');
    const found = await this.evalRaw(
      `document.querySelector(${JSON.stringify(selector)})?.getAttribute(${JSON.stringify(attr)}) ?? null`,
      timeoutMs,
    );
    return typeof found === 'string' ? found : null;
  }

  async value(selector: string, timeoutMs: number): Promise<string> {
    this.requireOpen('value');
    const found = await this.evalRaw(
      `(() => { const el = document.querySelector(${JSON.stringify(selector)}); return el && 'value' in el ? String(el.value ?? '') : ''; })()`,
      timeoutMs,
    );
    return typeof found === 'string' ? found : '';
  }

  async isVisible(selector: string, timeoutMs: number): Promise<boolean> {
    this.requireOpen('isVisible');
    const visible = await this.evalRaw(
      `(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el || !el.isConnected) return false;
        const style = getComputedStyle(el);
        if (style.display === 'none' || style.visibility === 'hidden') return false;
        if (el.hidden) return false;
        const box = el.getBoundingClientRect();
        return box.width > 0 && box.height > 0;
      })()`,
      timeoutMs,
    );
    return visible === true;
  }

  async scrollIntoView(selector: string, timeoutMs: number): Promise<void> {
    this.requireOpen('scrollIntoView');
    await this.evalRaw(
      `document.querySelector(${JSON.stringify(selector)})?.scrollIntoView({ block: 'center', inline: 'center' })`,
      timeoutMs,
    );
  }

  async focus(selector: string, timeoutMs: number): Promise<void> {
    this.requireOpen('focus');
    await this.evalRaw(`document.querySelector(${JSON.stringify(selector)})?.focus()`, timeoutMs);
  }

  async click(selector: string, timeoutMs: number): Promise<void> {
    this.requireOpen('click');
    const point = await this.elementCenter(selector, timeoutMs);
    await this.moveMouse(point.x, point.y, 1, timeoutMs);
    await this.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: point.x, y: point.y, button: 'left', clickCount: 1 }, timeoutMs);
    await this.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: point.x, y: point.y, button: 'left', clickCount: 1 }, timeoutMs);
  }

  async mouseMove(x: number, y: number, steps: number, timeoutMs: number): Promise<void> {
    this.requireOpen('mouseMove');
    await this.moveMouse(x, y, steps, timeoutMs);
  }

  async mouseDown(button: 'left' | 'right' | 'middle', timeoutMs: number): Promise<void> {
    this.requireOpen('mouseDown');
    await this.send(
      'Input.dispatchMouseEvent',
      { type: 'mousePressed', x: this.mouseX, y: this.mouseY, button, clickCount: 1 },
      timeoutMs,
    );
  }

  async mouseUp(button: 'left' | 'right' | 'middle', timeoutMs: number): Promise<void> {
    this.requireOpen('mouseUp');
    await this.send(
      'Input.dispatchMouseEvent',
      { type: 'mouseReleased', x: this.mouseX, y: this.mouseY, button, clickCount: 1 },
      timeoutMs,
    );
  }

  async drag(sourceSelector: string, targetSelector: string, timeoutMs: number): Promise<void> {
    this.requireOpen('drag');
    const src = await this.elementCenter(sourceSelector, timeoutMs);
    const dst = await this.elementCenter(targetSelector, timeoutMs);
    await this.moveMouse(src.x, src.y, 1, timeoutMs);
    await this.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: src.x, y: src.y, button: 'left', clickCount: 1 }, timeoutMs);
    await this.moveMouse(dst.x, dst.y, 8, timeoutMs);
    await this.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: dst.x, y: dst.y, button: 'left', clickCount: 1 }, timeoutMs);
  }

  async fill(selector: string, text: string, timeoutMs: number): Promise<void> {
    this.requireOpen('fill');
    await this.evalRaw(
      `(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) throw new Error('element not found');
        el.focus();
        const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
        if (setter) setter.call(el, ${JSON.stringify(text)});
        else el.value = ${JSON.stringify(text)};
        el.dispatchEvent(new Event('input', { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
        return true;
      })()`,
      timeoutMs,
    );
  }

  async type(selector: string, text: string, timeoutMs: number): Promise<void> {
    this.requireOpen('type');
    await this.evalRaw(`document.querySelector(${JSON.stringify(selector)})?.focus()`, timeoutMs);
    for (const ch of text) {
      await this.dispatchKey(ch === ' ' ? 'Space' : ch, timeoutMs);
    }
  }

  async routeNetwork(pattern: string, action: { body: string } | { abort: true }, timeoutMs: number): Promise<void> {
    this.requireOpen('routeNetwork');
    this.routes.push({
      regex: globToRegex(pattern),
      ...('abort' in action ? { abort: true } : { body: action.body }),
    });
    if (!this.fetchEnabled) {
      await this.send('Fetch.enable', { patterns: [{ urlPattern: '*' }] }, timeoutMs);
      this.fetchEnabled = true;
    }
  }

  async unrouteNetwork(timeoutMs: number): Promise<void> {
    this.requireOpen('unrouteNetwork');
    this.routes = [];
    if (this.fetchEnabled) {
      await this.send('Fetch.disable', {}, timeoutMs);
      this.fetchEnabled = false;
    }
  }

  async screenshot(path: string, timeoutMs: number): Promise<string> {
    this.requireOpen('screenshot');
    const res = await this.send('Page.captureScreenshot', { format: 'png' }, timeoutMs);
    const data = typeof res.data === 'string' ? res.data : '';
    if (path && data) {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, Buffer.from(data, 'base64'));
    }
    return path;
  }

  getConsoleMessages(): ConsoleEntry[] {
    return [...this.consoleMessages];
  }

  getPageErrors(): PageErrorEntry[] {
    return [...this.pageErrors];
  }

  private async dispatchKey(chord: string, timeoutMs: number): Promise<void> {
    const { modifiers, spec } = parseKeyChord(chord);
    const hasControl = (modifiers & 2) !== 0 || (modifiers & 4) !== 0 || (modifiers & 1) !== 0;
    const printable = !hasControl && typeof spec.text === 'string' && spec.text.length > 0;
    if (spec.key === 'Enter') {
      await this.send(
        'Input.dispatchKeyEvent',
        {
          type: 'rawKeyDown',
          modifiers,
          key: 'Enter',
          code: 'Enter',
          windowsVirtualKeyCode: 13,
          nativeVirtualKeyCode: 13,
        },
        timeoutMs,
      );
      await this.send(
        'Input.dispatchKeyEvent',
        {
          type: 'char',
          modifiers,
          key: 'Enter',
          code: 'Enter',
          text: '\r',
          unmodifiedText: '\r',
          windowsVirtualKeyCode: 13,
          nativeVirtualKeyCode: 13,
        },
        timeoutMs,
      );
      await this.send(
        'Input.dispatchKeyEvent',
        {
          type: 'keyUp',
          modifiers,
          key: 'Enter',
          code: 'Enter',
          windowsVirtualKeyCode: 13,
          nativeVirtualKeyCode: 13,
        },
        timeoutMs,
      );
      return;
    }
    await this.send(
      'Input.dispatchKeyEvent',
      {
        type: printable ? 'keyDown' : 'rawKeyDown',
        modifiers,
        key: spec.key,
        code: spec.code,
        windowsVirtualKeyCode: spec.keyCode,
        nativeVirtualKeyCode: spec.keyCode,
        ...(printable ? { text: spec.text, unmodifiedText: spec.unmodifiedText ?? spec.text } : {}),
      },
      timeoutMs,
    );
    await this.send(
      'Input.dispatchKeyEvent',
      {
        type: 'keyUp',
        modifiers,
        key: spec.key,
        code: spec.code,
        windowsVirtualKeyCode: spec.keyCode,
        nativeVirtualKeyCode: spec.keyCode,
      },
      timeoutMs,
    );
  }

  private async moveMouse(x: number, y: number, steps: number, timeoutMs: number): Promise<void> {
    const count = Math.max(1, steps);
    const startX = this.mouseX;
    const startY = this.mouseY;
    for (let step = 1; step <= count; step += 1) {
      const nextX = startX + ((x - startX) * step) / count;
      const nextY = startY + ((y - startY) * step) / count;
      await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: nextX, y: nextY }, timeoutMs);
    }
    this.mouseX = x;
    this.mouseY = y;
  }

  private async elementCenter(selector: string, timeoutMs: number): Promise<{ x: number; y: number }> {
    const box = (await this.evalRaw(
      `(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) throw new Error('element not found: ' + ${JSON.stringify(selector)});
        el.scrollIntoView({ block: 'center', inline: 'center' });
        const rect = el.getBoundingClientRect();
        return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
      })()`,
      timeoutMs,
    )) as { x: number; y: number };
    return box;
  }
}
