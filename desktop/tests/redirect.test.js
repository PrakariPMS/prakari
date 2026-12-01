const assert = require('node:assert/strict');
const http = require('node:http');
const { after, before, describe, test } = require('node:test');
const { launchShell, poll } = require('./shell-harness');

const OFF_ORIGIN_TARGET = 'http://example.invalid/landed';

let server;
let serverUrl;
let shell;

function listen(handler) {
  return new Promise((resolve) => {
    const instance = http.createServer(handler);
    instance.listen(0, '127.0.0.1', () => resolve(instance));
  });
}

function serveRedirectingSite(request, response) {
  if (request.url === '/bounce') {
    response.writeHead(302, { Location: OFF_ORIGIN_TARGET });
    response.end();
    return;
  }
  response.writeHead(200, { 'Content-Type': 'text/html' });
  response.end('<!doctype html><title>home</title><a id="bounce" href="/bounce">bounce</a>');
}

describe('electron shell redirects', () => {
  before(async () => {
    server = await listen(serveRedirectingSite);
    serverUrl = `http://127.0.0.1:${server.address().port}`;
    shell = await launchShell(serverUrl);
  });

  after(async () => {
    await shell?.stop();
    await new Promise((resolve) => (server ? server.close(resolve) : resolve()));
  });

  test('a server redirect to another origin keeps the window on the server origin', async () => {
    await shell.browser('click', '#bounce');
    await poll(shell.openedExternally, (opened) => opened.length > 0, 'the external hand-off');
    assert.deepEqual(await shell.openedExternally(), [OFF_ORIGIN_TARGET]);
    assert.equal(await shell.pageValue('location.origin'), serverUrl);
  });
});
