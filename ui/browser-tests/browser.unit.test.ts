import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { it, mock } from 'node:test';
import { fileURLToPath } from 'node:url';
import { createContext, runInContext } from 'node:vm';

import { Browser } from './browser.ts';
import { withHome } from './fake-home.ts';

type Harness = {
  client: {
    run: (args: string[], timeout?: number, stdin?: string) => Promise<Record<string, unknown>>;
    execute: (args: string[], timeout?: number, stdin?: string) => Promise<Record<string, unknown>>;
  };
  onOrigin: boolean;
  viewportTimeoutMs: number;
  start: () => Promise<void>;
  waitUntilReady: () => Promise<void>;
};

type Sandbox = Record<string, unknown>;

const ORIGIN = 'http://unit.invalid';
const OBSERVER = readFileSync(fileURLToPath(new URL('./observe-fetch.js', import.meta.url)), 'utf8');

function harness(): { browser: Browser; internal: Harness } {
  const browser = new Browser('pk244-unit', ORIGIN);
  return { browser, internal: browser as unknown as Harness };
}

function fakeStorage() {
  const map = new Map<string, string>([['kept', 'value']]);
  return {
    map,
    clear: () => map.clear(),
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => map.set(key, value),
    removeItem: (key: string) => map.delete(key),
  };
}

function page() {
  const local = fakeStorage();
  const session = fakeStorage();
  const deleted: string[] = [];
  const sandbox: Sandbox = {
    location: { origin: ORIGIN },
    innerWidth: 1280,
    innerHeight: 720,
    localStorage: local,
    sessionStorage: session,
    indexedDB: {
      databases: async () => [{ name: 'chart-cache' }, {}],
      deleteDatabase: (name: string) => deleted.push(name),
    },
    URL,
    Request: class {},
    Response,
    setTimeout,
    fetch: async () => new Response('{}'),
  };
  sandbox.window = sandbox;
  createContext(sandbox);
  return { sandbox, local, session, deleted };
}

function runInPage(script: string, sandbox: Sandbox): unknown {
  return runInContext(script, sandbox as object);
}

function browserOnPage(sandbox: Sandbox, commands: string[][] = []): { browser: Browser; internal: Harness } {
  const made = harness();
  made.browser.request = async () => new Response('{}');
  made.internal.client.execute = async (args, _timeout, stdin) => {
    commands.push(args);
    if (args[0] === 'eval' && stdin !== undefined) return { result: await runInPage(stdin, sandbox) };
    if (args[0] === 'open') return { url: args[1] };
    if (args[0] === 'set' && args[1] === 'viewport') {
      sandbox.innerWidth = Number(args[2]);
      sandbox.innerHeight = Number(args[3]);
    }
    return {};
  };
  return made;
}

function laggingPage(applyAfterReads: number | null) {
  const { sandbox } = page();
  const { browser, internal } = browserOnPage(sandbox);
  const run = internal.client.execute;
  const lag = { armed: false, requested: null as string[] | null, reads: 0 };
  internal.client.execute = async (args, timeout, stdin) => {
    if (lag.armed && args[0] === 'set' && args[1] === 'viewport') {
      lag.requested = args;
      return {};
    }
    if (lag.armed && args[0] === 'eval' && stdin !== undefined && lag.requested !== null) {
      lag.reads += 1;
      if (applyAfterReads !== null && lag.reads > applyAfterReads) {
        sandbox.innerWidth = Number(lag.requested[2]);
        sandbox.innerHeight = Number(lag.requested[3]);
      }
    }
    return run(args, timeout, stdin);
  };
  return { browser, internal, sandbox, lag };
}

it('first reset launches before reading cookies or closing a session', async () => {
  const { browser, internal } = harness();
  const commands: string[][] = [];
  const requests: string[] = [];
  browser.request = async (path) => {
    requests.push(path);
    return new Response('{}');
  };
  internal.client.execute = async (args) => {
    commands.push(args);
    return {};
  };
  await browser.reset();
  assert.equal(commands[0]?.[0], '--init-script');
  assert.deepEqual(requests, ['/api/mode']);
  assert.equal(commands.some((args) => args[0] === 'close'), false);
  assert.equal(commands.some((args) => args[0] === 'cookies' && args[1] === 'get'), false);
});

it('a started session reset leaves the app for about:blank before clearing cookies and deleting the server session', async () => {
  const { browser, internal } = harness();
  const events: string[] = [];
  browser.request = async (path, init) => {
    events.push(`${init?.method ?? 'GET'} ${path}`);
    return new Response('{}');
  };
  internal.client.execute = async (args) => {
    events.push(`ab ${args.join(' ')}`);
    if (args[0] === 'open') return { url: args[1] };
    return { cookies: [{ name: 'session', value: 'owned-session' }] };
  };
  await browser.reset();
  events.length = 0;
  await browser.reset();
  assert.deepEqual(events, [
    'GET /api/mode',
    'ab cookies get',
    'ab network unroute',
    'ab open about:blank',
    'ab cookies clear',
    'ab set viewport 1280 720',
    'ab set media light',
    'DELETE /api/session',
  ]);
});

it('a started session reset retries open about:blank when a reload supersedes it before clearing cookies or deleting the session', async () => {
  const { browser, internal } = harness();
  const events: string[] = [];
  let blankAttempts = 0;
  browser.request = async (path, init) => {
    events.push(`${init?.method ?? 'GET'} ${path}`);
    return new Response('{}');
  };
  internal.client.execute = async (args) => {
    events.push(`ab ${args.join(' ')}`);
    if (args[0] === 'open' && args[1] === 'about:blank') {
      blankAttempts += 1;
      return { url: blankAttempts === 1 ? `${ORIGIN}/` : 'about:blank' };
    }
    return { cookies: [{ name: 'session', value: 'owned-session' }] };
  };
  await browser.reset();
  events.length = 0;
  blankAttempts = 0;
  await browser.reset();
  assert.deepEqual(events, [
    'GET /api/mode',
    'ab cookies get',
    'ab network unroute',
    'ab open about:blank',
    'ab open about:blank',
    'ab cookies clear',
    'ab set viewport 1280 720',
    'ab set media light',
    'DELETE /api/session',
  ]);
});

it('a started session reset relaunches and still deletes the server session when about:blank never settles', () => withHome(async () => {
  const { browser, internal } = harness();
  const events: string[] = [];
  browser.request = async (path, init) => {
    events.push(`${init?.method ?? 'GET'} ${path}`);
    return new Response('{}');
  };
  internal.client.execute = async (args) => {
    events.push(`ab ${args[0] === '--init-script' ? 'launch' : args.join(' ')}`);
    if (args[0] === 'open' && args[1] === 'about:blank') return { url: `${ORIGIN}/` };
    return { cookies: [{ name: 'session', value: 'owned-session' }] };
  };
  await browser.reset();
  events.length = 0;
  await browser.reset();
  assert.deepEqual(events, [
    'GET /api/mode',
    'ab cookies get',
    'ab network unroute',
    'ab open about:blank',
    'ab open about:blank',
    'ab open about:blank',
    'ab close',
    'ab launch',
    'ab get url',
    'ab set media light',
    'ab cookies clear',
    'ab set viewport 1280 720',
    'DELETE /api/session',
  ]);
}));

it('Browser.capture records url and fetch statuses without leaking request or response bodies', async () => {
  const { browser, internal } = harness();
  internal.client.execute = async (args) => {
    if (args[0] === 'screenshot') return { path: '/tmp/shot.png' };
    if (args[0] === 'console') return { messages: [] };
    if (args[0] === 'errors') return { errors: [] };
    if (args[0] === 'get' && args[1] === 'url') return { url: `${ORIGIN}/#chart=chart-1` };
    if (args[0] === 'eval') {
      return {
        result: [
          {
            method: 'GET',
            url: '/api/session',
            requestBody: '{"secret":"req-secret"}',
            signalled: false,
            done: true,
            status: 401,
            ok: false,
            responseBody: '{"secret":"res-secret"}',
          },
        ],
      };
    }
    return {};
  };
  const detail = await browser.capture('chart timeout');
  assert.match(detail, /^screenshot: \/tmp\/shot\.png\nconsole: \[\]\npage errors: \[\]\nurl: http:\/\/unit\.invalid\/#chart=chart-1\nfetches: \[\{"method":"GET","url":"\/api\/session","status":401,"done":true\}\]$/);
  assert.equal(detail.includes('req-secret'), false);
  assert.equal(detail.includes('res-secret'), false);
});

it('a started session reset restores the default viewport after a test resized it', async () => {
  const commands: string[][] = [];
  const { browser } = browserOnPage(page().sandbox, commands);
  await browser.reset();
  await browser.setViewport(390, 700);
  commands.length = 0;
  await browser.reset();
  assert.deepEqual(commands.filter((args) => args[1] === 'viewport'), [['set', 'viewport', '1280', '720']]);
});

it('a started session reset clears local, session and indexed storage of the app origin', async () => {
  const { sandbox, local, session, deleted } = page();
  const { browser } = browserOnPage(sandbox);
  await browser.reset();
  await browser.open('/');
  await browser.reset();
  assert.deepEqual([...local.map], []);
  assert.deepEqual([...session.map], []);
  assert.deepEqual(deleted, ['chart-cache']);
});

it('a started session reset leaves the page with no fetch rules and an empty fetch log', async () => {
  const { sandbox } = page();
  runInPage(OBSERVER, sandbox);
  const { browser } = browserOnPage(sandbox);
  await browser.reset();
  await browser.open('/');
  await browser.setFetchRules([{ urlIncludes: '/y' }]);
  (sandbox.__abFetchLog as unknown[]).push({ url: '/old' });
  await browser.reset();
  assert.equal(JSON.stringify(sandbox.__abFetchRules), '[]');
  assert.equal(JSON.stringify(sandbox.__abFetchLog), '[]');
});

it('the fetch observer keeps recording after a reset cleared the page', async () => {
  const { sandbox } = page();
  runInPage(OBSERVER, sandbox);
  const { browser } = browserOnPage(sandbox);
  await browser.reset();
  await browser.open('/');
  await browser.reset();
  await (sandbox.fetch as (url: string) => Promise<unknown>)('/api/after-reset');
  const log = sandbox.__abFetchLog as Array<{ url: string; done: boolean; ok: boolean }>;
  assert.equal(JSON.stringify(log.map((entry) => [entry.url, entry.done, entry.ok])), '[["/api/after-reset",true,true]]');
});

it('a reset on a page of another origin opens the app origin before clearing its storage', async () => {
  const { sandbox, local } = page();
  sandbox.location = { origin: 'null' };
  const commands: string[][] = [];
  const { browser, internal } = browserOnPage(sandbox, commands);
  const execute = internal.client.execute;
  internal.client.execute = async (args, timeout, stdin) => {
    if (args[0] === 'open' && args[1] === ORIGIN) sandbox.location = { origin: ORIGIN };
    return execute(args, timeout, stdin);
  };
  await browser.reset();
  await browser.open('data:text/html,x');
  await browser.reset();
  assert.deepEqual(
    commands.filter((args) => args[0] === 'open').map((args) => args[1]),
    ['data:text/html,x', ORIGIN, 'about:blank'],
  );
  assert.deepEqual([...local.map], []);
});

it('a reset that cannot clear the page relaunches the browser and fails loudly when that fails too', (context) => withHome(async () => {
  context.mock.method(console, 'error', () => undefined);
  const { browser, internal } = harness();
  const commands: string[][] = [];
  browser.request = async () => new Response('{}');
  internal.client.execute = async () => ({});
  await browser.reset();
  internal.onOrigin = true;
  internal.client.execute = async (args) => {
    commands.push(args);
    if (args[0] === 'eval') throw new Error('page crashed');
    return {};
  };
  await browser.reset();
  assert.equal(commands.filter((args) => args[0] === '--init-script').length, 1);
  assert.equal(commands.filter((args) => args[0] === 'close').length, 1);
  internal.onOrigin = true;
  internal.client.execute = async (args) => {
    if (args[0] === 'eval' || args[0] === 'close') throw new Error('page crashed');
    if (args[0] === '--init-script') throw new Error('browser executable missing');
    return {};
  };
  await assert.rejects(browser.reset(), /browser executable missing/);
}));

it('signing in as a user posts the user and sets the returned token as the session cookie', async () => {
  const { browser, internal } = harness();
  const commands: string[][] = [];
  const posts: unknown[] = [];
  browser.request = async (_path, init) => {
    if (init?.method !== 'POST') return new Response('{}');
    posts.push(init.body);
    return new Response('{}', { headers: { 'set-cookie': 'session=abc123; HttpOnly; SameSite=Strict; Path=/' } });
  };
  internal.client.execute = async (args) => {
    commands.push(args);
    return {};
  };
  await browser.reset();
  commands.length = 0;
  assert.equal(await browser.signInAs('user-1'), 'abc123');
  assert.deepEqual(posts, ['{"user_id":"user-1"}']);
  assert.deepEqual(commands, [
    ['cookies', 'set', 'session', 'abc123', '--url', ORIGIN, '--http-only', '--same-site', 'Strict'],
  ]);
});

it('Client.run retries a read once when the daemon gives no response', async () => {
  const { browser, internal } = harness();
  let calls = 0;
  internal.client.execute = async () => {
    if (++calls === 1) throw new Error('no response came back');
    return { url: 'about:blank' };
  };
  assert.deepEqual(await browser.run(['get', 'url']), { url: 'about:blank' });
  assert.equal(calls, 2);
});

it('Client.run rejects a mutation without retrying a missing response', async () => {
  const { browser, internal } = harness();
  let calls = 0;
  internal.client.execute = async () => {
    calls += 1;
    throw new Error('no response came back');
  };
  await assert.rejects(browser.run(['press', 'Enter']), /no response came back/);
  assert.equal(calls, 1);
});

it('Client.run rejects a real read error without retrying', async () => {
  const { browser, internal } = harness();
  let calls = 0;
  internal.client.execute = async () => {
    calls += 1;
    throw new Error('invalid command');
  };
  await assert.rejects(browser.run(['get', 'url']), /invalid command/);
  assert.equal(calls, 1);
});

it('Browser.start probes readiness after a launch with no response', async () => {
  const { internal } = harness();
  const commands: string[][] = [];
  internal.client.run = async (args) => {
    commands.push(args);
    if (args[0] === '--init-script') throw new Error('no response came back');
    return {};
  };
  await internal.start();
  assert.equal(commands.length, 3);
  assert.equal(commands[0]?.[0], '--init-script');
  assert.deepEqual(commands[1], ['get', 'url']);
  assert.deepEqual(commands[2], ['set', 'media', 'light']);
});

it('Browser.start fails with both errors when the retry with a fresh session fails too', (context) => withHome(async () => {
  context.mock.method(console, 'error', () => undefined);
  const { internal } = harness();
  const calls: string[] = [];
  internal.client.run = async (args) => {
    calls.push(`${internal.client.name}: ${args[0] === '--init-script' ? 'launch' : args.join(' ')}`);
    if (args[0] === '--init-script') throw new Error(`browser executable missing in ${internal.client.name}`);
    return {};
  };
  await assert.rejects(internal.start(), (error: Error) => {
    assert.match(error.message, /^session start failed twice\n/);
    assert.match(error.message, /first failure \(session pk244-unit\):\nbrowser executable missing in pk244-unit\n/);
    assert.match(error.message, /second failure \(session pk244-unit-retry\):\nbrowser executable missing in pk244-unit-retry$/);
    return true;
  });
  assert.deepEqual(calls, [
    'pk244-unit: launch',
    'pk244-unit: close',
    'pk244-unit-retry: launch',
    'pk244-unit-retry: close',
  ]);
}));

it('Browser.start prints the first failure and starts again on a fresh session', () => withHome(async () => {
  const { internal } = harness();
  const calls: string[] = [];
  const printed: string[] = [];
  const error = mock.method(console, 'error', (line: string) => printed.push(line));
  internal.client.run = async (args) => {
    calls.push(`${internal.client.name}: ${args[0] === '--init-script' ? 'launch' : args.join(' ')}`);
    if (args[0] === '--init-script' && internal.client.name === 'pk244-unit') {
      throw new Error('agent-browser --json open\nexit 1\nagent-browser produced no JSON\nstderr text');
    }
    return {};
  };
  try {
    await internal.start();
  } finally {
    error.mock.restore();
  }
  assert.deepEqual(calls, [
    'pk244-unit: launch',
    'pk244-unit: close',
    'pk244-unit-retry: launch',
    'pk244-unit-retry: get url',
    'pk244-unit-retry: set media light',
  ]);
  assert.equal(printed.length, 1);
  assert.match(printed[0] ?? '', /^session pk244-unit failed to start after \d+ms, retrying once with a fresh session\nagent-browser --json open\nexit 1\nagent-browser produced no JSON\nstderr text$/);
  await internal.start();
  assert.equal(calls.length, 5);
}));

it('Browser.start does not retry or close anything when the first start succeeds', async () => {
  const { internal } = harness();
  const calls: string[] = [];
  internal.client.run = async (args) => {
    calls.push(`${internal.client.name}: ${args[0] === '--init-script' ? 'launch' : args.join(' ')}`);
    return {};
  };
  await internal.start();
  assert.deepEqual(calls, ['pk244-unit: launch', 'pk244-unit: get url', 'pk244-unit: set media light']);
});

for (const relaunch of [false, true]) {
  it(`Browser.start pins light after readiness${relaunch ? ' after relaunch' : ''}`, async () => {
    const { internal } = harness();
    const events: string[] = [];
    let launches = 0;
    let probes = 0;
    internal.client.run = async (args) => {
      if (args[0] === '--init-script') {
        events.push('launch');
        if (++launches === 1 && relaunch) throw new Error('no response came back');
      } else {
        events.push(args.join(' '));
      }
      return {};
    };
    internal.waitUntilReady = async () => {
      events.push('ready');
      if (++probes === 1 && relaunch) throw new Error('not ready');
    };
    await internal.start();
    assert.deepEqual(events, relaunch
      ? ['launch', 'ready', 'launch', 'ready', 'set media light']
      : ['launch', 'ready', 'set media light']);
    await internal.start();
    assert.equal(events.filter((event) => event === 'set media light').length, 1);
  });
}

it('Browser.start rejects a failed light pin after one retry and no relaunch inside either start', (context) => withHome(async () => {
  context.mock.method(console, 'error', () => undefined);
  const { internal } = harness();
  const commands: string[][] = [];
  internal.client.execute = async (args) => {
    commands.push(args);
    if (args[0] === '--init-script') throw new Error('no response came back');
    if (args[0] === 'set') throw new Error('no response came back');
    return {};
  };
  await assert.rejects(internal.start(), /no response came back/);
  assert.equal(commands.filter((args) => args[0] === '--init-script').length, 2);
  assert.deepEqual(commands.filter((args) => args[0] === 'set'), [['set', 'media', 'light'], ['set', 'media', 'light']]);
}));

it('setViewport returns only after the page window has the requested width and height', async () => {
  const { browser, sandbox, lag } = laggingPage(3);
  await browser.reset();
  lag.armed = true;
  await browser.setViewport(900, 170);
  assert.deepEqual([sandbox.innerWidth, sandbox.innerHeight], [900, 170]);
  assert.equal(lag.reads, 4);
});

it('setViewport keeps waiting while only the width has changed', async () => {
  const { browser, sandbox, lag } = laggingPage(null);
  await browser.reset();
  lag.armed = true;
  const settled = browser.setViewport(900, 170).then(() => 'settled');
  await new Promise((resolve) => setTimeout(resolve, 100));
  sandbox.innerWidth = 900;
  assert.equal(await Promise.race([settled, new Promise((resolve) => setTimeout(() => resolve('waiting'), 100))]), 'waiting');
  sandbox.innerHeight = 170;
  assert.equal(await settled, 'settled');
});

it('setViewport fails naming the requested and the actual size when the page never resizes', async () => {
  const { browser, internal, lag } = laggingPage(null);
  await browser.reset();
  lag.armed = true;
  internal.viewportTimeoutMs = 200;
  await assert.rejects(
    browser.setViewport(900, 170),
    /the page did not resize to 900x170px within 200ms; it is 1280x720px/,
  );
});

it('setViewport before the browser has started sends the viewport and reads no page', async () => {
  const { browser, internal } = harness();
  const commands: string[][] = [];
  internal.client.execute = async (args) => {
    commands.push(args);
    return {};
  };
  await browser.setViewport(900, 170);
  assert.deepEqual(commands, [['set', 'viewport', '900', '170']]);
});

it('reopening and reloading re-apply the viewport without reading the window size', async () => {
  const { sandbox } = page();
  const { browser, internal } = browserOnPage(sandbox);
  await browser.reset();
  await browser.setViewport(900, 170);
  const run = internal.client.execute;
  const sent: string[] = [];
  internal.client.execute = async (args, timeout, stdin) => {
    sent.push(args.join(' ') + (stdin ?? ''));
    return run(args, timeout, stdin);
  };
  await browser.open('/');
  await browser.reload();
  assert.equal(sent.filter((line) => line.startsWith('set viewport 900 170')).length, 2);
  assert.equal(sent.some((line) => line.includes('innerWidth')), false);
});

function seedFiles(directory: string, names: string[]): void {
  for (const name of names) writeFileSync(join(directory, name), '{}');
}

it('Browser.close removes only its own session file', () =>
  withHome(async (directory) => {
    const { browser, internal } = harness();
    internal.client.run = async () => ({});
    seedFiles(directory, ['pk244-unit.target', 'pk244-unit-other.target', 'pk244.target', 'pk244-unit.sock', 'someone-else.target']);
    await browser.close();
    assert.deepEqual(readdirSync(directory).sort(), ['pk244-unit-other.target', 'pk244-unit.sock', 'pk244.target', 'someone-else.target']);
  }));

it('Browser.close removes its session file when the close command fails', () =>
  withHome(async (directory) => {
    const { browser, internal } = harness();
    internal.client.run = async () => {
      throw new Error('close timed out');
    };
    seedFiles(directory, ['pk244-unit.target']);
    await assert.rejects(browser.close(), /close timed out/);
    assert.equal(existsSync(join(directory, 'pk244-unit.target')), false);
  }));

it('a failed start removes the files of both sessions and leaves other files', () =>
  withHome(async (directory) => {
    const { internal } = harness();
    internal.client.run = async (args) => {
      if (args[0] === '--init-script') throw new Error('browser executable missing');
      return {};
    };
    seedFiles(directory, ['pk244-unit.target', 'pk244-unit-retry.target', 'someone-else.target']);
    const error = mock.method(console, 'error', () => undefined);
    try {
      await assert.rejects(internal.start(), /session start failed twice/);
    } finally {
      error.mock.restore();
    }
    assert.deepEqual(readdirSync(directory), ['someone-else.target']);
  }));

it('a start that succeeds on the retry removes the first session file and keeps the retry session file', () =>
  withHome(async (directory) => {
    const { internal } = harness();
    internal.client.run = async (args) => {
      if (args[0] === '--init-script' && internal.client.name === 'pk244-unit') throw new Error('no JSON');
      return {};
    };
    seedFiles(directory, ['pk244-unit.target', 'pk244-unit-retry.target']);
    const error = mock.method(console, 'error', () => undefined);
    try {
      await internal.start();
    } finally {
      error.mock.restore();
    }
    assert.deepEqual(readdirSync(directory), ['pk244-unit-retry.target']);
  }));
