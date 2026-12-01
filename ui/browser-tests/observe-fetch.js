(() => {
  const original = window.fetch.bind(window);
  const RealDate = globalThis.Date;
  const realNow = () => RealDate.now();
  const realSetTimeout = typeof globalThis.setTimeout === 'function' ? globalThis.setTimeout.bind(globalThis) : null;
  const realClearTimeout = typeof globalThis.clearTimeout === 'function' ? globalThis.clearTimeout.bind(globalThis) : null;
  const realSetInterval = typeof globalThis.setInterval === 'function' ? globalThis.setInterval.bind(globalThis) : null;
  const realClearInterval = typeof globalThis.clearInterval === 'function' ? globalThis.clearInterval.bind(globalThis) : null;

  function pinnedClockOffsetMs() {
    try {
      return Number(sessionStorage.getItem('__abClockOffsetMs')) || 0;
    } catch {
      return 0;
    }
  }

  const timecopState = {
    installed: false,
    frozen: false,
    virtualNow: 0,
    offsetMs: pinnedClockOffsetMs(),
    nextId: 1,
    timers: new Map(),
  };

  function currentNow() {
    if (timecopState.frozen) return timecopState.virtualNow;
    return realNow() + timecopState.offsetMs;
  }

  class VirtualDate extends RealDate {
    constructor(...args) {
      if (args.length === 0) super(currentNow());
      else super(...args);
    }

    static now() {
      return currentNow();
    }
  }

  if (timecopState.offsetMs !== 0) {
    globalThis.Date = VirtualDate;
  }

  function invokeTimer(entry) {
    if (typeof entry.fn === 'function') entry.fn(...entry.args);
    else if (typeof entry.fn === 'string') (0, eval)(entry.fn);
  }

  function scheduleBacking(entry) {
    if (entry.backing !== null && realClearTimeout) {
      realClearTimeout(entry.backing);
      entry.backing = null;
    }
    if (timecopState.frozen || !timecopState.installed || !realSetTimeout) return;
    const wait = Math.max(0, entry.due - currentNow());
    entry.backing = realSetTimeout(() => fireTimer(entry.id), wait);
  }

  function fireTimer(id) {
    const entry = timecopState.timers.get(id);
    if (!entry) return;
    entry.backing = null;
    if (entry.intervalMs === null) {
      timecopState.timers.delete(id);
    } else {
      entry.due = currentNow() + entry.intervalMs;
      scheduleBacking(entry);
    }
    invokeTimer(entry);
  }

  function installTimers(options = {}) {
    const freeze = Boolean(options.freeze);
    const base = typeof options.now === 'number' && Number.isFinite(options.now)
      ? options.now
      : currentNow();
    timecopState.frozen = freeze;
    if (freeze) timecopState.virtualNow = base;
    else timecopState.offsetMs = base - realNow();
    if (!timecopState.installed) {
      timecopState.installed = true;
      globalThis.Date = VirtualDate;
      const wrappedSetTimeout = (fn, ms, ...args) => {
        const id = timecopState.nextId++;
        const delay = Math.max(0, Number(ms) || 0);
        const entry = { id, fn, args, due: currentNow() + delay, intervalMs: null, backing: null };
        timecopState.timers.set(id, entry);
        scheduleBacking(entry);
        return id;
      };
      const wrappedSetInterval = (fn, ms, ...args) => {
        const id = timecopState.nextId++;
        const intervalMs = Math.max(1, Number(ms) || 1);
        const entry = { id, fn, args, due: currentNow() + intervalMs, intervalMs, backing: null };
        timecopState.timers.set(id, entry);
        scheduleBacking(entry);
        return id;
      };
      const wrappedClear = (id) => {
        const entry = timecopState.timers.get(id);
        if (entry) {
          if (entry.backing !== null && realClearTimeout) realClearTimeout(entry.backing);
          timecopState.timers.delete(id);
          return;
        }
        if (realClearTimeout) realClearTimeout(id);
        if (realClearInterval) realClearInterval(id);
      };
      globalThis.setTimeout = wrappedSetTimeout;
      globalThis.clearTimeout = wrappedClear;
      globalThis.setInterval = wrappedSetInterval;
      globalThis.clearInterval = wrappedClear;
    } else {
      for (const entry of timecopState.timers.values()) scheduleBacking(entry);
    }
    return { now: currentNow(), frozen: timecopState.frozen };
  }

  function advanceTimers(ms) {
    if (!timecopState.installed) installTimers({ freeze: false });
    const delta = Number(ms) || 0;
    const target = currentNow() + delta;
    let fired = 0;
    if (delta >= 0) {
      while (true) {
        let next = null;
        for (const entry of timecopState.timers.values()) {
          if (entry.due <= target && (next === null || entry.due < next.due || (entry.due === next.due && entry.id < next.id))) {
            next = entry;
          }
        }
        if (!next) break;
        if (next.backing !== null && realClearTimeout) {
          realClearTimeout(next.backing);
          next.backing = null;
        }
        if (timecopState.frozen) timecopState.virtualNow = next.due;
        else timecopState.offsetMs = next.due - realNow();
        if (next.intervalMs === null) {
          timecopState.timers.delete(next.id);
        } else {
          next.due += next.intervalMs;
        }
        fired += 1;
        invokeTimer(next);
      }
    }
    if (timecopState.frozen) timecopState.virtualNow = target;
    else timecopState.offsetMs = target - realNow();
    for (const entry of timecopState.timers.values()) scheduleBacking(entry);
    return { now: currentNow(), fired };
  }

  function restoreTimers() {
    for (const entry of timecopState.timers.values()) {
      if (entry.backing !== null && realClearTimeout) realClearTimeout(entry.backing);
    }
    timecopState.timers.clear();
    timecopState.installed = false;
    timecopState.frozen = false;
    timecopState.offsetMs = pinnedClockOffsetMs();
    globalThis.Date = timecopState.offsetMs !== 0 ? VirtualDate : RealDate;
    if (realSetTimeout) globalThis.setTimeout = realSetTimeout;
    if (realClearTimeout) globalThis.clearTimeout = realClearTimeout;
    if (realSetInterval) globalThis.setInterval = realSetInterval;
    if (realClearInterval) globalThis.clearInterval = realClearInterval;
    return { now: currentNow() };
  }

  globalThis.__abTimecop = {
    install: installTimers,
    advance: advanceTimers,
    restore: restoreTimers,
    now: currentNow,
  };

  globalThis.__abPermissions = false;
  globalThis.__abFetchLog = [];
  globalThis.__abCommandPosts = 0;

  if (typeof navigator !== 'undefined') {
    Object.defineProperty(navigator, 'platform', { get: () => 'Linux x86_64', configurable: true });
    Object.defineProperty(navigator, 'userAgentData', { get: () => undefined, configurable: true });
  }

  function liveRules() {
    if (Array.isArray(globalThis.__abFetchRules)) return globalThis.__abFetchRules;
    try {
      const raw = sessionStorage.getItem('__abFetchRules');
      if (!raw) return [];
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? parsed : [];
    } catch {
      return [];
    }
  }

  function urlOf(input) {
    if (typeof input === 'string') return input;
    if (input instanceof URL) return input.href;
    if (input instanceof Request) return input.url;
    return String(input);
  }

  function methodOf(input, init) {
    const raw = init && init.method ? init.method : input instanceof Request ? input.method : 'GET';
    return String(raw || 'GET').toUpperCase();
  }

  async function bodyText(input, init) {
    if (init && typeof init.body === 'string') return init.body;
    if (input instanceof Request) {
      try {
        return await input.clone().text();
      } catch {
        return '';
      }
    }
    return '';
  }

  function matches(rule, url, method) {
    if (rule.method && String(rule.method).toUpperCase() !== method) return false;
    if (rule.urlIncludes && !url.includes(rule.urlIncludes)) return false;
    return true;
  }

  function jsonResponse(payload, status) {
    return new Response(JSON.stringify(payload), {
      status,
      headers: { 'content-type': 'application/json' },
    });
  }

  window.fetch = async (...args) => {
    const input = args[0];
    let init = args[1] ? { ...args[1] } : {};
    const url = urlOf(input);
    const method = methodOf(input, init);
    if (method === 'POST' && url.includes('/commands')) globalThis.__abCommandPosts += 1;
    let requestBody = await bodyText(input, init);
    const rules = liveRules();

    for (const rule of rules) {
      if (!matches(rule, url, method) || rule.rewriteSecondFinding !== true) continue;
      try {
        const parsed = JSON.parse(requestBody);
        if (!Array.isArray(parsed.commands) || parsed.commands.length < 2) break;
        parsed.commands = parsed.commands.map((command, index) => {
          if (index !== 1 || !command || command.command !== 'record_finding' || !command.input) return command;
          return { ...command, input: { ...command.input, finding_type: 'nope' } };
        });
        requestBody = JSON.stringify(parsed);
        init = { ...init, body: requestBody };
        args[1] = init;
      } catch {
        break;
      }
      break;
    }

    const entry = {
      url,
      method,
      requestBody,
      signalled: Boolean(init && init.signal),
      done: false,
      status: 0,
      ok: false,
      responseBody: '',
    };
    globalThis.__abFetchLog.push(entry);

    const failing = rules.find((rule) => matches(rule, url, method) && rule.failRequest === true
      && !(typeof rule.skipBodyIncludes === 'string' && requestBody.includes(rule.skipBodyIncludes)));
    if (failing) {
      entry.done = true;
      throw new TypeError('Failed to fetch');
    }

    for (const rule of rules) {
      if (!matches(rule, url, method) || rule.holdFirst !== true || globalThis.__abHoldUsed === true) continue;
      if (typeof rule.skipBodyIncludes === 'string' && requestBody.includes(rule.skipBodyIncludes)) break;
      globalThis.__abHoldUsed = true;
      const limit = rule.holdUntilReleased === true ? Infinity : realNow() + (typeof rule.holdMs === 'number' ? rule.holdMs : 15000);
      while (globalThis.__abReleaseHold !== true && realNow() < limit) {
        await new Promise((resolve) => (realSetTimeout ?? globalThis.setTimeout)(resolve, 25));
      }
      break;
    }

    let response = null;
    for (const rule of rules) {
      if (!matches(rule, url, method)) continue;
      if (rule.respond) {
        if (typeof rule.skipBodyIncludes === 'string' && requestBody.includes(rule.skipBodyIncludes)) continue;
        const status = typeof rule.respond.status === 'number' ? rule.respond.status : 200;
        response = jsonResponse(rule.respond.body, status);
        break;
      }
      if (rule.clearCodeEdition === true) {
        const live = await original(args[0], args[1]);
        const catalog = await live.json();
        response = jsonResponse({ ...catalog, code_edition: '' }, live.status);
        break;
      }
      if (rule.clearEntryUndo === true) {
        const live = await original(args[0], args[1]);
        const entries = await live.json();
        response = jsonResponse(entries.map((entry) => ({ ...entry, undoable_by_reader: false, undo_command_id: null })), live.status);
        break;
      }
      if (rule.clearAppointmentUndo === true) {
        const live = await original(args[0], args[1]);
        const payload = await live.json();
        response = jsonResponse({ ...payload, appointments: payload.appointments.map((card) => ({ ...card, undo: null })) }, live.status);
        break;
      }
      if (typeof rule.dropBreakGlassGrant === 'string') {
        const live = await original(args[0], args[1]);
        const payload = await live.json();
        payload.break_glass_grants = payload.break_glass_grants.filter((name) => name !== rule.dropBreakGlassGrant);
        response = jsonResponse(payload, live.status);
        break;
      }
      if (typeof rule.dropHeldPermission === 'string') {
        const live = await original(args[0], args[1]);
        const payload = await live.json();
        if (payload && Array.isArray(payload.held)) {
          const name = rule.dropHeldPermission;
          payload.held = payload.held.filter((item) => item !== name);
        }
        response = jsonResponse(payload, live.status);
        break;
      }
    }

    try {
      if (!response) response = await original(args[0], args[1]);
      entry.status = response.status;
      entry.ok = response.ok;
      if (url.includes('/commands') || url.includes('/api/appointments') || url.includes('/api/permissions') || url.includes('/break-glass') || (method === 'POST' && (url.endsWith('/api/patients') || url.endsWith('/api/people') || /\/api\/patients\/[^/]+\/coverage$/.test(url)))) {
        try {
          entry.responseBody = await response.clone().text();
        } catch {
          entry.responseBody = '';
        }
      }
      if (url.includes('/api/permissions') && response.ok) globalThis.__abPermissions = true;
      if (url.includes('/api/day-book?') && response.ok) globalThis.__abDayBook = await response.clone().json();
      entry.done = true;
      const drop = rules.find((rule) => matches(rule, url, method) && rule.dropFirstResponse === true
        && !(typeof rule.skipBodyIncludes === 'string' && requestBody.includes(rule.skipBodyIncludes)));
      if (drop && globalThis.__abDroppedResponse !== true && response.ok) {
        globalThis.__abDroppedResponse = true;
        return Promise.reject(new TypeError('Committed response dropped'));
      }
      return response;
    } catch (error) {
      entry.done = true;
      entry.ok = false;
      throw error;
    }
  };

  const POINTER_KEY = '__abPointerEvents';

  function describeTarget(target) {
    if (!target || !target.tagName) return String(target);
    const id = target.getAttribute('data-testid');
    const label = target.getAttribute('aria-label');
    const text = (target.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 40);
    return target.tagName.toLowerCase() + (id ? '[data-testid=' + id + ']' : '') + (label ? '[aria-label=' + label + ']' : '') + (text ? ' "' + text + '"' : '');
  }

  function recordPointer(event) {
    if (!event.isTrusted) return;
    try {
      const raw = sessionStorage.getItem(POINTER_KEY);
      const events = raw ? JSON.parse(raw) : [];
      events.push({ type: event.type, target: describeTarget(event.target) });
      sessionStorage.setItem(POINTER_KEY, JSON.stringify(events));
    } catch {
      return;
    }
  }

  if (typeof window.addEventListener === 'function') {
    window.addEventListener('pointerdown', recordPointer, true);
    window.addEventListener('mousedown', recordPointer, true);
  }
})();
