import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { commandIsIdempotent, daemonGaveNoResponse, launchNeedsRetry } from './idempotent.ts';

describe('idempotent browser commands', () => {
  it('treats set viewport as idempotent', () => {
    assert.equal(commandIsIdempotent(['set', 'viewport', '1280', '720']), true);
  });

  it('does not treat other set commands as idempotent', () => {
    assert.equal(commandIsIdempotent(['set', 'offline', 'on']), false);
    assert.equal(commandIsIdempotent(['set', 'headers', '{}']), false);
  });

  it('treats get, is, wait, and snapshot as idempotent', () => {
    assert.equal(commandIsIdempotent(['get', 'url']), true);
    assert.equal(commandIsIdempotent(['get', 'text', '[data-ab-target="1"]']), true);
    assert.equal(commandIsIdempotent(['is', 'visible', '[data-ab-target="1"]']), true);
    assert.equal(commandIsIdempotent(['wait', '--fn', 'true']), true);
    assert.equal(commandIsIdempotent(['wait', '400']), true);
    assert.equal(commandIsIdempotent(['snapshot', '-i']), true);
  });

  it('treats an eval that only reads as idempotent', () => {
    assert.equal(commandIsIdempotent(['eval', 'document.title']), true);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'globalThis.__abDayBook'), true);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'window.location.hash'), true);
    assert.equal(
      commandIsIdempotent(
        ['eval', '--stdin'],
        'document.activeElement?.getAttribute("data-testid")',
      ),
      true,
    );
    assert.equal(
      commandIsIdempotent(
        ['eval', '--stdin'],
        '(() => { const read = (element) => element.scrollLeft; return read(document.body); })()',
      ),
      true,
    );
    assert.equal(
      commandIsIdempotent(['eval', '--stdin'], 'document.title + "element.click()"'),
      true,
    );
  });

  it('does not treat an eval that writes or posts as idempotent', () => {
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'globalThis.__abReleaseHold = true'), false);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'element.scrollLeft = 120'), false);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'input.value = "x"'), false);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'window.fetch = () => 1'), false);
    assert.equal(
      commandIsIdempotent(['eval', '--stdin'], "fetch('/api/session', { method: 'POST' })"),
      false,
    );
    assert.equal(commandIsIdempotent(['eval', '--stdin'], "fetch('/api/people?q=Wren')"), false);
    assert.equal(
      commandIsIdempotent(['eval', '--stdin'], 'element.dispatchEvent(new Event("input"))'),
      false,
    );
    assert.equal(
      commandIsIdempotent(['eval', '--stdin'], 'element.setAttribute("data-ab-target", "1")'),
      false,
    );
    assert.equal(
      commandIsIdempotent(['eval', '--stdin'], 'element.removeAttribute("data-ab-target")'),
      false,
    );
    assert.equal(commandIsIdempotent(['eval', '--stdin'], 'element.click()'), false);
    assert.equal(commandIsIdempotent(['eval', '--stdin'], '`${document.title}`'), false);
  });

  it('click is not idempotent', () => {
    assert.equal(commandIsIdempotent(['click', '@e1']), false);
    assert.equal(commandIsIdempotent(['dblclick', '@e1']), false);
  });

  it('does not retry presses, fills, typing, keyboard, or mouse', () => {
    assert.equal(commandIsIdempotent(['press', 'Enter']), false);
    assert.equal(commandIsIdempotent(['fill', '#login', 'dana']), false);
    assert.equal(commandIsIdempotent(['type', '#login', 'a']), false);
    assert.equal(commandIsIdempotent(['keyboard', 'type', 'a']), false);
    assert.equal(commandIsIdempotent(['keyboard', 'inserttext', 'a']), false);
    assert.equal(commandIsIdempotent(['mouse', 'move', '1', '2']), false);
    assert.equal(commandIsIdempotent(['mouse', 'down', 'left']), false);
    assert.equal(commandIsIdempotent(['mouse', 'up', 'left']), false);
  });

  it('does not retry open or network route changes', () => {
    assert.equal(commandIsIdempotent(['open', 'http://127.0.0.1:18080/']), false);
    assert.equal(
      commandIsIdempotent(['--init-script', 'browser-tests/observe-fetch.js', 'open', 'about:blank']),
      false,
    );
    assert.equal(
      commandIsIdempotent(['network', 'route', '**/api/day-book?**', '--body', '{}']),
      false,
    );
    assert.equal(commandIsIdempotent(['network', 'unroute']), false);
    assert.equal(commandIsIdempotent(['reload']), false);
  });

  it('does not treat unread commands as idempotent just because they are safe to repeat', () => {
    assert.equal(commandIsIdempotent(['cookies', 'get']), false);
    assert.equal(commandIsIdempotent(['cookies', 'clear']), false);
    assert.equal(commandIsIdempotent(['console']), false);
    assert.equal(commandIsIdempotent(['errors']), false);
    assert.equal(commandIsIdempotent(['screenshot', 'shot.png']), false);
    assert.equal(commandIsIdempotent(['scrollintoview', '[data-ab-target="1"]']), false);
    assert.equal(commandIsIdempotent(['focus', '[data-ab-target="1"]']), false);
    assert.equal(commandIsIdempotent(['close']), false);
    assert.equal(commandIsIdempotent(['drag', '[data-ab-source="1"]', '[data-ab-target="1"]']), false);
  });
});

describe('daemon no response', () => {
  it('matches EOF while parsing a value', () => {
    assert.equal(
      daemonGaveNoResponse('Invalid response: EOF while parsing a value at line 1 column 0'),
      true,
    );
  });

  it('matches a daemon that sent no response', () => {
    assert.equal(
      daemonGaveNoResponse(
        'the command reached the daemon but no response came back; it may or may not have run, so it was not retried',
      ),
      true,
    );
  });

  it('does not match an ordinary timeout', () => {
    assert.equal(daemonGaveNoResponse('timed out after 5000ms waiting for testid=day-book'), false);
  });

  it('matches a read that failed because the resource was temporarily unavailable', () => {
    assert.equal(
      daemonGaveNoResponse('Failed to read: Resource temporarily unavailable (os error 35)'),
      true,
    );
  });

  it('matches os error 35 alone', () => {
    assert.equal(daemonGaveNoResponse('os error 35'), true);
  });
});

describe('launch retry decision', () => {
  it('retries a launch only when the daemon gave no response', () => {
    assert.equal(launchNeedsRetry('Failed to read: Resource temporarily unavailable (os error 35)'), true);
    assert.equal(launchNeedsRetry('os error 35'), true);
    assert.equal(launchNeedsRetry('EOF while parsing a value'), true);
    assert.equal(launchNeedsRetry('no response came back'), true);
    assert.equal(launchNeedsRetry('timed out after 5000ms waiting for testid=day-book'), false);
  });
});
