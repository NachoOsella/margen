const FLOW = '__Host-margen-oauth';
const SESSION = '__Host-margen-session';
const API = 'https://api.github.com';
const GITHUB = 'https://github.com';
const FLOW_SECONDS = 600;
const MAX_SESSION = 90 * 86400;
const MAX_NOTE_BYTES = 512 * 1024;
const enc = new TextEncoder();
const dec = new TextDecoder('utf-8', { fatal: true });
const now = () => Math.floor(Date.now() / 1000);
const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
const random = () => hex(crypto.getRandomValues(new Uint8Array(32)));
const b64 = (bytes) => {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(binary);
};
const unb64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
const sha = async (value) => new Uint8Array(await crypto.subtle.digest('SHA-256', enc.encode(value)));
const cookie = (name, value, ttl) =>
  `${name}=${value}; Path=/; Max-Age=${ttl}; Secure; HttpOnly; SameSite=Lax`;
const readCookie = (request, name) =>
  request.headers.get('Cookie')?.split(/;\s*/).find((item) => item.startsWith(name + '='))?.slice(name.length + 1);
const authHeaders = {
  'Cache-Control': 'private, no-store',
  'Content-Security-Policy': "default-src 'none'; frame-ancestors 'none'",
  'Referrer-Policy': 'no-referrer',
  'X-Content-Type-Options': 'nosniff',
};
function json(value, status = 200) {
  return Response.json(value, { status, headers: authHeaders });
}
function redirect(location, cookies = []) {
  const headers = new Headers({ ...authHeaders, Location: location });
  for (const value of cookies) headers.append('Set-Cookie', value);
  return new Response(null, { status: 303, headers });
}
const ui = (error) => '/?vault=github' + (error ? '&auth=' + error : '');
class Failure extends Error {
  constructor(status, reason) { super(reason); this.status = status; this.reason = reason; }
}
const deny = (status, reason) => { throw new Failure(status, reason); };
const hex64 = /^[a-f0-9]{64}$/;
const objectSha = /^[a-f0-9]{40}$/;
function equal(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string' || a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}
const validSlug = (slug) => typeof slug === 'string' &&
  /^(?!-)[A-Za-z\d-]{1,39}\/[\w.-]{1,100}$/.test(slug) &&
  !['.', '..'].includes(slug.split('/')[1]);
const validBranch = (branch) => typeof branch === 'string' && branch.length > 0 && branch.length <= 255 &&
  !/[\u0000-\u001f\u007f\\]/.test(branch) &&
  branch.split('/').every((part) => part && part !== '.' && part !== '..');

export function notePath(path) {
  return typeof path === 'string' && path.length <= 1024 && /\.md$/i.test(path) &&
    !/[\u0000-\u001f\u007f\\]/.test(path) &&
    path.split('/').every((part) => part && !part.startsWith('.'));
}
const restPath = (path) => path.split('/').map(encodeURIComponent).join('/');
const issue = (response, write) => {
  if (response.status === 401) deny(401, 'sign_in_required');
  if (response.status === 403 || response.status === 404) deny(403, 'vault_unavailable');
  if (write && (response.status === 409 || response.status === 422)) deny(409, 'note_changed');
  if (!response.ok) deny(502, 'github_unavailable');
};
function callGitHub(token, path, init = {}) {
  return fetch(API + path, {
    ...init, redirect: 'error', signal: AbortSignal.timeout(15000), headers: {
      Accept: 'application/vnd.github+json', Authorization: `Bearer ${token}`,
      'X-GitHub-Api-Version': '2026-03-10', 'User-Agent': 'Margen-Web',
      ...(init.body ? { 'Content-Type': 'application/json' } : {}),
    },
  });
}
async function gh(token, path, init) {
  const reply = await callGitHub(token, path, init);
  issue(reply, init?.method === 'PUT');
  return reply.json();
}
async function exchange(env, fields) {
  const body = new URLSearchParams({
    client_id: env.GITHUB_CLIENT_ID, client_secret: env.GITHUB_CLIENT_SECRET, ...fields,
  });
  const reply = await fetch(GITHUB + '/login/oauth/access_token', {
    method: 'POST', redirect: 'error', headers: { Accept: 'application/json' }, body,
    signal: AbortSignal.timeout(12000),
  });
  if (!reply.ok) deny(502, 'github_unavailable');
  const data = await reply.json();
  if (data.error === 'bad_refresh_token' || data.error === 'refresh_token_expired') {
    deny(401, 'sign_in_required');
  }
  if (typeof data.access_token !== 'string' || typeof data.refresh_token !== 'string' ||
      !(data.expires_in > 0) || !(data.refresh_token_expires_in > 0)) deny(502, 'github_oauth_failed');
  return data;
}
async function key(env) {
  let raw;
  try { raw = unb64(env.SESSION_ENCRYPTION_KEY); } catch { deny(503, 'not_configured'); }
  if (raw.length !== 32) deny(503, 'not_configured');
  return crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt', 'decrypt']);
}
async function seal(env, id, data) {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const payload = { access: data.access_token, refresh: data.refresh_token };
  const cipher = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: enc.encode(id) },
    await key(env), enc.encode(JSON.stringify(payload)));
  return b64(iv) + '.' + b64(new Uint8Array(cipher));
}
async function unseal(env, id, value) {
  const [iv, cipher] = value.split('.');
  const plain = await crypto.subtle.decrypt(
    { name: 'AES-GCM', iv: unb64(iv), additionalData: enc.encode(id) }, await key(env), unb64(cipher));
  return JSON.parse(dec.decode(plain));
}
const db = (env, sql, ...params) => env.AUTH_DB.prepare(sql).bind(...params);
async function sessionId(request) {
  const raw = readCookie(request, SESSION);
  return hex64.test(raw ?? '') ? hex(await sha(raw)) : null;
}
async function access(request, env) {
  const id = await sessionId(request);
  if (!id) deny(401, 'sign_in_required');
  const time = now();
  const row = await db(env, 'SELECT * FROM github_sessions WHERE id = ? AND expires > ?', id, time).first();
  if (!row) deny(401, 'sign_in_required');
  const credentials = await unseal(env, id, row.credentials);
  if (row.access_until > time + 60) return credentials.access;

  // Refresh tokens rotate. One request at a time can use the old refresh token.
  const lease = time + 30;
  const lock = await db(env, `UPDATE github_sessions SET refreshing_until = ?
    WHERE id = ? AND refreshing_until <= ? AND credentials = ?`, lease, id, time, row.credentials).run();
  if (lock.meta.changes !== 1) {
    const fresh = await db(env, 'SELECT * FROM github_sessions WHERE id = ? AND expires > ?', id, time).first();
    if (!fresh) deny(401, 'sign_in_required');
    if (fresh.access_until > time + 60) return (await unseal(env, id, fresh.credentials)).access;
    deny(503, 'refresh_in_progress');
  }
  try {
    const data = await exchange(env, { grant_type: 'refresh_token', refresh_token: credentials.refresh });
    const updated = await db(env, `UPDATE github_sessions SET credentials = ?, access_until = ?,
      expires = ?, refreshing_until = 0 WHERE id = ? AND refreshing_until = ?`,
      await seal(env, id, data), time + data.expires_in,
      Math.min(row.expires, time + data.refresh_token_expires_in), id, lease).run();
    if (updated.meta.changes !== 1) deny(401, 'sign_in_required');
    return data.access_token;
  } catch (error) {
    if (error instanceof Failure && error.status === 401) {
      await db(env, 'DELETE FROM github_sessions WHERE id = ? AND refreshing_until = ?', id, lease).run();
    } else {
      await db(env, 'UPDATE github_sessions SET refreshing_until = 0 WHERE id = ? AND refreshing_until = ?',
        id, lease).run();
    }
    throw error;
  }
}
async function start(env) {
  const state = random();
  const verifier = random();
  const challenge = b64(await sha(verifier)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const location = new URL('/login/oauth/authorize', GITHUB);
  location.search = new URLSearchParams({
    client_id: env.GITHUB_CLIENT_ID, redirect_uri: env.APP_ORIGIN + '/auth/github/callback',
    state, code_challenge: challenge, code_challenge_method: 'S256',
  });
  return redirect(location.href, [cookie(FLOW, state + '.' + verifier, FLOW_SECONDS)]);
}
async function callback(request, env, url) {
  const clear = cookie(FLOW, '', 0);
  const [state, verifier] = (readCookie(request, FLOW) ?? '').split('.');
  const code = url.searchParams.get('code');
  if (!hex64.test(state ?? '') || !hex64.test(verifier ?? '') ||
      !equal(state, url.searchParams.get('state')) || !code || code.length > 256) {
    return redirect(ui('not_connected'), [clear]);
  }
  try {
    const data = await exchange(env, {
      code, code_verifier: verifier, redirect_uri: env.APP_ORIGIN + '/auth/github/callback',
    });
    const raw = random();
    const id = hex(await sha(raw));
    const time = now();
    const lifetime = Math.min(MAX_SESSION, data.refresh_token_expires_in);
    const previous = await sessionId(request);
    const queries = [
      db(env, 'DELETE FROM github_sessions WHERE expires <= ?', time),
      db(env, 'INSERT INTO github_sessions (id, credentials, access_until, expires) VALUES (?, ?, ?, ?)',
        id, await seal(env, id, data), time + data.expires_in, time + lifetime),
    ];
    if (previous) queries.push(db(env, 'DELETE FROM github_sessions WHERE id = ?', previous));
    await env.AUTH_DB.batch(queries);
    return redirect(ui(), [clear, cookie(SESSION, raw, lifetime)]);
  } catch {
    return redirect(ui('not_connected'), [clear]);
  }
}
async function collect(token, path, keyName) {
  const rows = [];
  for (let page = 1; page <= 10; page++) {
    const data = await gh(token, `${path}?per_page=100&page=${page}`);
    const group = data[keyName];
    if (!Array.isArray(group)) deny(502, 'github_unavailable');
    rows.push(...group);
    if (rows.length >= data.total_count || group.length < 100) return rows;
  }
  deny(422, 'too_many_repositories');
}
async function vaults(token, env) {
  const installations = await collect(token, '/user/installations', 'installations');
  // Bound network fan-out; most users have one installation.
  if (installations.length > 10) deny(422, 'too_many_installations');
  const repos = new Set();
  for (const installation of installations) {
    if (!Number.isSafeInteger(installation.id) || installation.suspended_at) continue;
    for (const { private: isPrivate, full_name: slug } of await collect(token,
      `/user/installations/${installation.id}/repositories`, 'repositories')) {
      if (isPrivate && validSlug(slug)) repos.add(slug);
    }
  }
  return { repos: [...repos].sort(), install: `${GITHUB}/apps/${env.GITHUB_APP_SLUG}/installations/new` };
}
async function verifiedRepo(token, slug) {
  if (!validSlug(slug)) deny(400, 'invalid_repository');
  const prefix = '/repos/' + restPath(slug);
  const repo = await gh(token, prefix);
  if (!repo.private || repo.full_name?.toLowerCase() !== slug.toLowerCase() ||
      !validBranch(repo.default_branch)) deny(403, 'vault_unavailable');
  return { prefix, branch: repo.default_branch };
}
async function files(token, url) {
  const { prefix, branch } = await verifiedRepo(token, url.searchParams.get('repo'));
  const headReply = await callGitHub(token, `${prefix}/branches/${restPath(branch)}`);
  if (headReply.status === 404) return { branch, paths: [] };
  issue(headReply, false);
  const head = await headReply.json();
  const sha = head.commit?.commit?.tree?.sha;
  if (!objectSha.test(sha ?? '')) deny(502, 'github_unavailable');
  const tree = await gh(token, `${prefix}/git/trees/${sha}?recursive=1`);
  if (tree.truncated) deny(422, 'vault_too_large');
  if (!Array.isArray(tree.tree)) deny(502, 'github_unavailable');
  return {
    branch,
    paths: tree.tree
      .filter((file) => file.type === 'blob' && ['100644', '100755'].includes(file.mode) && notePath(file.path))
      .map((file) => file.path)
      .sort((a, b) => a.localeCompare(b)),
  };
}
async function note(request, token, url) {
  const path = url.searchParams.get('path');
  if (!notePath(path)) deny(400, 'invalid_note');
  const { prefix, branch } = await verifiedRepo(token, url.searchParams.get('repo'));
  if (url.searchParams.get('branch') !== branch) deny(409, 'note_changed');
  const endpoint = `${prefix}/contents/${restPath(path)}`;
  const currentReply = await callGitHub(token, endpoint + '?' + new URLSearchParams({ ref: branch }));
  if (currentReply.status === 404) {
    if (request.method === 'PUT') deny(409, 'note_changed');
    deny(404, 'note_not_found');
  }
  issue(currentReply, false);
  const current = await currentReply.json();
  if (current.type !== 'file' || current.path !== path || current.encoding !== 'base64' || !objectSha.test(current.sha ?? '') ||
      typeof current.content !== 'string' || typeof current.size !== 'number' || current.size < 0 ||
      current.size > MAX_NOTE_BYTES || current.content.length > MAX_NOTE_BYTES * 2) deny(422, 'unsupported_note');
  if (request.method === 'GET') {
    let decoded;
    try { decoded = unb64(current.content); } catch { deny(422, 'unsupported_note'); }
    if (decoded.length > MAX_NOTE_BYTES) deny(422, 'unsupported_note');
    try {
      return { text: dec.decode(decoded), sha: current.sha };
    } catch {
      deny(422, 'unsupported_note');
    }
  }
  const bytes = await boundedBody(request);
  let draft;
  try { draft = JSON.parse(dec.decode(bytes)); } catch { deny(400, 'invalid_note'); }
  if (!draft || typeof draft.text !== 'string' || !objectSha.test(draft.sha ?? '')) deny(400, 'invalid_note');
  const content = enc.encode(draft.text);
  if (content.length > MAX_NOTE_BYTES) deny(413, 'note_too_large');
  if (current.sha !== draft.sha) deny(409, 'note_changed');
  const saved = await gh(token, endpoint, { method: 'PUT', body: JSON.stringify({
    message: 'Update note from Margen Web', content: b64(content), sha: draft.sha, branch,
  }) });
  if (!objectSha.test(saved?.content?.sha ?? '')) deny(502, 'github_unavailable');
  return { sha: saved.content.sha };
}
async function boundedBody(request) {
  if (!request.headers.get('Content-Type')?.startsWith('application/json') || !request.body)
    deny(400, 'invalid_note');
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > MAX_NOTE_BYTES * 6 + 1024) {
      await reader.cancel();
      deny(413, 'note_too_large');
    }
    chunks.push(value);
  }
  const result = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { result.set(chunk, offset); offset += chunk.length; }
  return result;
}
export async function handle({ request, env }) {
  const url = new URL(request.url);
  const { method } = request;
  try {
    if (!url.pathname.startsWith('/auth/github/')) deny(404, 'not_found');
    const action = url.pathname.slice('/auth/github/'.length);
    if (url.protocol !== 'https:' || url.origin !== env.APP_ORIGIN || !env.AUTH_DB ||
        !env.GITHUB_CLIENT_ID || !env.GITHUB_CLIENT_SECRET || !env.SESSION_ENCRYPTION_KEY ||
        !/^[a-z0-9-]+$/.test(env.GITHUB_APP_SLUG ?? '')) deny(503, 'not_configured');
    if (method !== 'GET' && request.headers.get('Origin') !== url.origin) deny(403, 'invalid_origin');
    if (action === 'start' && method === 'POST') return await start(env);
    if (action === 'callback' && method === 'GET') return await callback(request, env, url);
    if (action === 'logout' && method === 'POST') {
      const id = await sessionId(request);
      if (id) await db(env, 'DELETE FROM github_sessions WHERE id = ?', id).run();
      return redirect('/', [cookie(SESSION, '', 0), cookie(FLOW, '', 0)]);
    }
    if (!((action === 'vaults' || action === 'files') && method === 'GET') &&
        !(action === 'note' && (method === 'GET' || method === 'PUT'))) deny(404, 'not_found');
    const token = await access(request, env);
    if (action === 'vaults') return json(await vaults(token, env));
    if (action === 'files') return json(await files(token, url));
    return json(await note(request, token, url));
  } catch (error) {
    if (error instanceof Failure) return json({ error: error.reason }, error.status);
    // Neither upstream responses nor internal exceptions should expose secrets or filenames.
    return json({ error: 'github_unavailable' }, 502);
  }
}
