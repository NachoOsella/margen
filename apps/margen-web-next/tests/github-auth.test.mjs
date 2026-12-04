import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import test from 'node:test';
import { handle, notePath } from '../server/github-auth.mjs';

const origin = 'https://margen.example';
const sha = 'a'.repeat(40);
const other = 'b'.repeat(40);
function fixture(t) {
  const sqlite = new DatabaseSync(':memory:');
  sqlite.exec(readFileSync(new URL('../migrations/0001_github_sessions.sql', import.meta.url), 'utf8'));
  t.after(() => sqlite.close());
  const prepare = (sql) => ({
    bind: (...args) => ({
      first: async () => sqlite.prepare(sql).get(...args),
      run: async () => ({ meta: sqlite.prepare(sql).run(...args) }),
    }),
  });
  const env = {
    APP_ORIGIN: origin, GITHUB_APP_SLUG: 'margen-test',
    GITHUB_CLIENT_ID: 'public-id', GITHUB_CLIENT_SECRET: 'secret-for-test',
    SESSION_ENCRYPTION_KEY: Buffer.alloc(32, 7).toString('base64'),
    AUTH_DB: { prepare, batch: (queries) => Promise.all(queries.map((query) => query.run())) },
  };
  const request = (action, { method = 'GET', cookie, body, from = origin } = {}) =>
    handle({ env, request: new Request(origin + '/auth/github/' + action, {
      method, body, headers: {
        ...(method !== 'GET' ? { Origin: from } : {}),
        ...(cookie ? { Cookie: cookie } : {}),
        ...(body ? { 'Content-Type': 'application/json' } : {}),
      },
    }) });
  return { request, sqlite };
}
const pair = (headers, name) => headers.getSetCookie().find((cookie) => cookie.startsWith(name + '=')).split(';')[0];
const token = (suffix = '') => ({
  access_token: 'access-test' + suffix, refresh_token: 'refresh-test' + suffix,
  expires_in: 28800, refresh_token_expires_in: 1000000,
});
async function connect(request) {
  const start = await request('start', { method: 'POST' });
  assert.equal(start.status, 303);
  const authorize = new URL(start.headers.get('Location'));
  assert.equal(authorize.origin, 'https://github.com');
  assert.equal(authorize.searchParams.get('code_challenge_method'), 'S256');
  assert.equal(authorize.searchParams.get('redirect_uri'), origin + '/auth/github/callback');
  const flow = pair(start.headers, '__Host-margen-oauth');
  const state = authorize.searchParams.get('state');
  const reply = await request('callback?code=approved&state=' + state, { cookie: flow });
  assert.equal(reply.headers.get('Location'), '/?vault=github');
  assert.match(reply.headers.getSetCookie()[1], /Secure; HttpOnly; SameSite=Lax/);
  assert.doesNotMatch(reply.headers.getSetCookie()[1], /access-test|refresh-test/);
  return pair(reply.headers, '__Host-margen-session');
}
test('wrong state is rejected without a GitHub call; cross-origin POST cannot start or sign out', async (t) => {
  const { request } = fixture(t);
  const fetch = t.mock.method(globalThis, 'fetch');
  const start = await request('start', { method: 'POST' });
  const flow = pair(start.headers, '__Host-margen-oauth');
  const result = await request('callback?code=approved&state=wrong', { cookie: flow });
  assert.equal(result.headers.get('Location'), '/?vault=github&auth=not_connected');
  assert.equal(fetch.mock.callCount(), 0);
  for (const route of ['start', 'logout', 'note']) {
    const rejected = await request(route, { method: 'POST', from: 'https://other.example' });
    assert.equal(rejected.status, 403);
  }
});
test('login, encrypted storage, restricted repo listing, refresh and logout', async (t) => {
  const { request, sqlite } = fixture(t);
  let tokenCalls = 0;
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (url.startsWith('https://github.com/')) {
      tokenCalls++;
      assert.equal(init.body.get('client_secret'), 'secret-for-test');
      if (tokenCalls === 1) assert.match(init.body.get('code_verifier'), /^[a-f0-9]{64}$/);
      else assert.equal(init.body.get('refresh_token'), 'refresh-test');
      return Response.json(token(tokenCalls === 1 ? '' : '-rotated'));
    }
    assert.equal(init.headers.Authorization, 'Bearer access-test-rotated');
    if (url.includes('/user/installations/12/repositories?')) return Response.json({
      total_count: 2, repositories: [{ private: true, full_name: 'nacho/notes' }, { private: false, full_name: 'nacho/demo' }],
    });
    assert.match(url, /\/user\/installations\?/);
    return Response.json({ total_count: 1, installations: [{ id: 12 }] });
  });
  const cookie = await connect(request);
  const row = sqlite.prepare('SELECT * FROM github_sessions').get();
  assert.doesNotMatch(row.credentials, /access-test|refresh-test/);
  assert.ok(!cookie.includes(row.id));
  sqlite.exec('UPDATE github_sessions SET access_until = 1');
  const reply = await request('vaults', { cookie });
  assert.equal(reply.status, 200);
  assert.equal(reply.headers.get('Cache-Control'), 'private, no-store');
  assert.deepEqual((await reply.json()).repos, ['nacho/notes']);
  assert.equal(tokenCalls, 2);
  const logout = await request('logout', { cookie, method: 'POST' });
  assert.equal(logout.status, 303);
  assert.equal((await request('vaults', { cookie })).status, 401);
});
test('private note writes refuse a stale SHA; same-version edits preserve UTF-8 and use the branch', async (t) => {
  const { request } = fixture(t);
  let writes = 0;
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (url.startsWith('https://github.com/')) return Response.json(token());
    if (url.endsWith('/repos/nacho/notes')) return Response.json({ private: true, full_name: 'nacho/notes', default_branch: 'main' });
    if (url.endsWith('/repos/nacho/demo')) return Response.json({ private: false, full_name: 'nacho/demo', default_branch: 'main' });
    assert.match(url, /\/contents\/T%C3%ADtulo\.md/);
    if (init.method === 'PUT') {
      writes++;
      const body = JSON.parse(init.body);
      assert.equal(body.sha, sha);
      assert.equal(body.branch, 'main');
      assert.equal(Buffer.from(body.content, 'base64').toString(), '¡Sí!');
      return Response.json({ content: { sha: other } });
    }
    return Response.json({ type: 'file', path: 'Título.md', encoding: 'base64', size: 4, content: 'aG9sYQ==', sha });
  });
  const cookie = await connect(request);
  const route = 'note?repo=nacho/notes&branch=main&path=T%C3%ADtulo.md';
  assert.deepEqual(await (await request(route, { cookie })).json(), { sha, text: 'hola' });
  assert.equal((await request(route.replace('notes', 'demo'), { cookie })).status, 403);
  const update = (fileSha) => request(route, { method: 'PUT', cookie, body: JSON.stringify({ sha: fileSha, text: '¡Sí!' }) });
  assert.equal((await update(other)).status, 409);
  assert.equal(writes, 0);
  assert.deepEqual(await (await update(sha)).json(), { sha: other });
  assert.equal(writes, 1);
});
test('only normal Markdown paths can be read or written', () => {
  for (const path of ['.app/local/token.md', './a.md', 'a/../b.md', '/a.md', 'a//b.md', 'a\\b.md', 'a.svg'])
    assert.equal(notePath(path), false, path);
  assert.equal(notePath('Clases/Álgebra.MD'), true);
});
test('refresh failure deletes dead sessions; already-rotated sessions skip 503', async (t) => {
  const { request, sqlite } = fixture(t);
  let failRefresh = false;
  t.mock.method(globalThis, 'fetch', async (url) => {
    if (url.startsWith('https://github.com/')) {
      return Response.json(failRefresh ? { error: 'bad_refresh_token' } : token());
    }
    return Response.json({ total_count: 0, installations: [] });
  });
  const cookie = await connect(request);
  failRefresh = true;
  sqlite.exec('UPDATE github_sessions SET access_until = 1');
  const revoked = await request('vaults', { cookie });
  assert.equal(revoked.status, 401);
  assert.equal(revoked.headers.get('Content-Security-Policy'), "default-src 'none'; frame-ancestors 'none'");
  assert.equal(sqlite.prepare('SELECT COUNT(*) AS n FROM github_sessions').get().n, 0);

  failRefresh = false;
  const freshCookie = await connect(request);
  sqlite.exec('UPDATE github_sessions SET access_until = 1, refreshing_until = 9999999999');
  const busy = await request('vaults', { cookie: freshCookie });
  assert.equal(busy.status, 503);
  assert.equal((await busy.json()).error, 'refresh_in_progress');
});
test('a concurrent request that finishes rotating before the lock is reused without 503', async (t) => {
  const { request, sqlite } = fixture(t);
  let calls = 0;
  let releaseFirst;
  const firstInFlight = new Promise((resolve) => { releaseFirst = resolve; });
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (url.startsWith('https://github.com/')) {
      calls++;
      if (calls === 2) await firstInFlight;
      return Response.json(token(calls === 1 ? '' : '-fresh'));
    }
    assert.equal(init.headers.Authorization, 'Bearer access-test-fresh');
    return Response.json({ total_count: 0, installations: [] });
  });
  const cookie = await connect(request);
  sqlite.exec('UPDATE github_sessions SET access_until = 1');
  const first = request('vaults', { cookie });
  await new Promise((resolve) => setTimeout(resolve, 10));
  const second = request('vaults', { cookie });
  assert.equal((await second).status, 503);
  releaseFirst();
  assert.equal((await first).status, 200);
  const third = await request('vaults', { cookie });
  assert.equal(third.status, 200);
  assert.equal(calls, 2);
});
test('empty repositories return no paths; slash branches sort paths; deleted notes surface 404/409', async (t) => {
  const { request } = fixture(t);
  t.mock.method(globalThis, 'fetch', async (url) => {
    if (url.startsWith('https://github.com/')) return Response.json(token());
    if (url.endsWith('/repos/nacho/empty')) return Response.json({ private: true, full_name: 'nacho/empty', default_branch: 'main' });
    if (url.endsWith('/repos/nacho/empty/branches/main')) return new Response(null, { status: 404 });
    if (url.endsWith('/repos/nacho/slash')) return Response.json({ private: true, full_name: 'nacho/slash', default_branch: 'notes/main' });
    if (url.endsWith('/repos/nacho/slash/branches/notes/main')) {
      return Response.json({ commit: { commit: { tree: { sha } } } });
    }
    if (url.includes(`/repos/nacho/slash/git/trees/${sha}?recursive=1`)) {
      return Response.json({
        truncated: false,
        tree: [
          { type: 'blob', mode: '100644', path: 'zeta.md' },
          { type: 'blob', mode: '100644', path: '.app/local/github.md' },
          { type: 'blob', mode: '100644', path: 'alpha.md' },
        ],
      });
    }
    if (url.includes('/repos/nacho/slash/contents/gone.md')) return new Response(null, { status: 404 });
    return new Response(null, { status: 500 });
  });
  const cookie = await connect(request);
  const empty = await request('files?repo=nacho/empty', { cookie });
  assert.equal(empty.status, 200);
  assert.deepEqual(await empty.json(), { branch: 'main', paths: [] });

  const listed = await request('files?repo=nacho/slash', { cookie });
  assert.equal(listed.status, 200);
  assert.deepEqual(await listed.json(), { branch: 'notes/main', paths: ['alpha.md', 'zeta.md'] });

  const missingGet = await request('note?repo=nacho/slash&branch=notes/main&path=gone.md', { cookie });
  assert.equal(missingGet.status, 404);
  assert.equal((await missingGet.json()).error, 'note_not_found');

  const missingPut = await request('note?repo=nacho/slash&branch=notes/main&path=gone.md', {
    method: 'PUT', cookie, body: JSON.stringify({ sha, text: 'draft' }),
  });
  assert.equal(missingPut.status, 409);
  assert.equal((await missingPut.json()).error, 'note_changed');
});
test('malformed encryption key reports not_configured instead of github_unavailable', async (t) => {
  const sqlite = new DatabaseSync(':memory:');
  sqlite.exec(readFileSync(new URL('../migrations/0001_github_sessions.sql', import.meta.url), 'utf8'));
  t.after(() => sqlite.close());
  const prepare = (sql) => ({
    bind: (...args) => ({
      first: async () => sqlite.prepare(sql).get(...args),
      run: async () => ({ meta: sqlite.prepare(sql).run(...args) }),
    }),
  });
  const env = {
    APP_ORIGIN: origin, GITHUB_APP_SLUG: 'margen-test',
    GITHUB_CLIENT_ID: 'public-id', GITHUB_CLIENT_SECRET: 'secret-for-test',
    SESSION_ENCRYPTION_KEY: 'short',
    AUTH_DB: { prepare, batch: (queries) => Promise.all(queries.map((query) => query.run())) },
  };
  const raw = 'a'.repeat(64);
  const id = Buffer.from(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(raw))).toString('hex');
  sqlite.prepare('INSERT INTO github_sessions (id, credentials, access_until, expires) VALUES (?, ?, ?, ?)')
    .run(id, 'AA==.AA==', Math.floor(Date.now() / 1000) + 3600, Math.floor(Date.now() / 1000) + 7200);
  const reply = await handle({
    env,
    request: new Request(origin + '/auth/github/vaults', { headers: { Cookie: `__Host-margen-session=${raw}` } }),
  });
  assert.equal(reply.status, 503);
  assert.equal((await reply.json()).error, 'not_configured');
});
