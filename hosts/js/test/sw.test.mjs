// The app's service worker, run against an in-memory cache.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('../../web/sw.js', import.meta.url), 'utf8');

function worker(fetch) {
  const stored = new Map();
  const handlers = {};
  const cache = { put: async (request, response) => void stored.set(request.url, await response.text()) };
  const caches = { open: async () => cache, match: async (request) => (stored.has(request.url) ? new Response(stored.get(request.url)) : undefined) };
  const self = { addEventListener: (type, handler) => (handlers[type] = handler) };
  vm.runInNewContext(source, { self, caches, fetch, location: { origin: 'https://app.test' }, URL });
  return async (url) => {
    const waits = [];
    let response;
    handlers.fetch({ request: { method: 'GET', url }, respondWith: (r) => (response = r), waitUntil: (p) => waits.push(p) });
    const answer = await response;
    await Promise.all(waits);
    await new Promise(setImmediate); // a write nobody waits for is done too
    return answer;
  };
}

test('offline, the app shell is the last good copy, not an error page', async () => {
  const replies = [async () => new Response('the app'), async () => new Response('Bad gateway', { status: 502 }), async () => { throw new TypeError('offline'); }];
  const get = worker(() => replies.shift()());
  const url = 'https://app.test/app.js';
  assert.equal(await (await get(url)).text(), 'the app');
  assert.equal((await get(url)).status, 502);
  assert.equal(await (await get(url)).text(), 'the app');
});
