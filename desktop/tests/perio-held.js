const assert = require('node:assert/strict');
const { poll } = require('./shell-harness');

const CLINICIAN_ID = '01JD0000000000000000000012';
const PATIENT = 'Marisol Vega';

function present(shell, testId) {
  return shell.pageValue(`document.querySelector('[data-testid="${testId}"]') !== null`);
}

function focusedTestId(shell) {
  return shell.pageValue('document.activeElement?.dataset.testid ?? ""');
}

function unsavedText(shell) {
  return shell.pageValue('document.querySelector("[data-testid=probe-unsaved]")?.textContent?.trim() ?? ""');
}

async function until(read, expected, description) {
  await poll(read, (value) => value === expected, description);
}

async function openPerioAsClinician(shell) {
  const signedIn = await shell.pageValue(
    `fetch('/api/session', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: ${JSON.stringify(CLINICIAN_ID)} }),
    }).then((response) => response.ok)`,
  );
  assert.equal(signedIn, true);
  const chartId = await shell.pageValue(
    `fetch('/api/people?q=${encodeURIComponent(PATIENT)}', { credentials: 'same-origin' })
      .then((response) => response.json())
      .then((people) => people.find((person) => person.display_name.startsWith(${JSON.stringify(PATIENT)}) && person.chart_id).chart_id)`,
  );
  await shell.pageValue(
    `(() => {
      window.location.hash = '#chart=' + encodeURIComponent(${JSON.stringify(chartId)});
      setTimeout(() => window.location.reload(), 0);
      return true;
    })()`,
  );
  await poll(() => present(shell, 'quick-line'), (found) => found === true, 'the chart');
  await shell.browser('press', 'p');
  await poll(() => present(shell, 'perio-grid'), (found) => found === true, 'the perio grid');
  await shell.browser('press', 'Space');
  await until(() => focusedTestId(shell), 'quick-line', 'the quick line focus');
  await shell.browser('keyboard', 'type', '3 db');
  await shell.browser('press', 'Enter');
  await until(() => focusedTestId(shell), 'perio-site-3-DB', 'the first site focus');
}

async function answerCommandPosts(shell, mode) {
  await shell.pageValue(`(() => {
    if (!window.__realFetch) {
      window.__realFetch = window.fetch.bind(window);
      window.fetch = (input, init) => {
        const url = typeof input === 'string' ? input : input.url;
        const method = (init?.method ?? 'GET').toUpperCase();
        const isCommandPost = method === 'POST' && url.includes('/commands') && !String(init?.body ?? '').includes('"undo"');
        if (isCommandPost && window.__postAnswer === 'down') {
          return Promise.reject(new TypeError('Failed to fetch'));
        }
        if (isCommandPost && window.__postAnswer === 'unauthenticated') {
          return Promise.resolve(
            new Response(JSON.stringify({ error: 'unauthenticated', message: null }), {
              status: 401,
              headers: { 'content-type': 'application/json' },
            }),
          );
        }
        return window.__realFetch(input, init);
      };
    }
    window.__postAnswer = ${JSON.stringify(mode)};
    return true;
  })()`);
}

module.exports = { answerCommandPosts, focusedTestId, openPerioAsClinician, present, unsavedText, until };
