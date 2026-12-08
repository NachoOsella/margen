import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { decrypt, encrypt, randomId, s256 } from "../src/crypto.mjs";
import { createHandler } from "../src/worker.mjs";

const ORIGIN = "https://margen.example";
const API = "https://github-api.example";
const OAUTH = "https://github-oauth.example";
const SECRET = "fake-only-client-secret";
const USER = {
  alice: { id: 1, login: "alice", name: "Alice" },
  bob: { id: 2, login: "bob", name: null }
};
const repo = (x, extra) => ({
  id: x === "alice" ? 11 : 22,
  full_name: `${x}/vault`, name: "vault", private: true, archived: false,
  default_branch: "main", permissions: { push: true }, ...extra
});
const V = "/api/github/vault/repos/";
const SHA = "a".repeat(40);
const writeHeaders = { Origin: ORIGIN, "X-Margen-Request": "1" };
const migration = readFileSync(new URL("../migrations/0001_init.sql", import.meta.url), "utf8");

// Run the real statements against SQLite, including DELETE RETURNING and the refresh CAS.
function d1(t) {
  const sql = new DatabaseSync(":memory:");
  t.after(() => sql.close());
  sql.exec(migration);
  return {
    sql,
    prepare(query) {
      const statement = sql.prepare(query);
      return {
        bind: (...args) => ({
          first: async () => statement.get(...args) ?? null,
          run: async () => statement.run(...args)
        })
      };
    },
    async batch(statements) {
      sql.exec("BEGIN");
      try {
        const result = [];
        for (const statement of statements) result.push(await statement.run());
        sql.exec("COMMIT");
        return result;
      } catch (error) {
        sql.exec("ROLLBACK");
        throw error;
      }
    }
  };
}

function fixture(t, override = () => undefined) {
  const DB = d1(t);
  const env = {
    DB, ALLOWED_ORIGIN: ORIGIN, SESSION_ENCRYPTION_KEY: randomId(),
    GITHUB_CLIENT_ID: "fake-client-id", GITHUB_CLIENT_SECRET: SECRET, GITHUB_API_BASE: API, GITHUB_OAUTH_BASE: OAUTH
  };
  const calls = [];
  const challenges = new Map();
  const bundle = (account, version = 1) => ({
    access_token: `fake-access-${account}-${version}`, refresh_token: `fake-refresh-${account}-${version}`,
    scope: "repo offline_access", expires_in: 28_800, refresh_token_expires_in: 15_552_000
  });
  const handle = createHandler({ githubFetch: async (input, init) => {
    const url = new URL(input);
    const headers = new Headers(init.headers);
    const fields = init.body instanceof URLSearchParams ? init.body : null;
    const token = headers.get("Authorization")?.replace(/^Bearer /, "");
    const account = token?.split("-")[2];
    const call = { url, init, headers, fields, token, account };
    calls.push(call);
    assert.equal(init.redirect, "manual");
    const custom = override(call);
    if (custom !== undefined) return custom;
    if (url.origin === OAUTH && url.pathname === "/login/oauth/access_token") {
      assert.equal(fields.get("client_id"), env.GITHUB_CLIENT_ID);
      assert.equal(fields.get("client_secret"), SECRET);
      if (fields.get("grant_type") === "refresh_token") {
        const refresh = fields.get("refresh_token");
        return refresh === "fake-refresh-alice-1" ? Response.json(bundle("alice", 2)) :
          Response.json({ error: "bad_refresh_token", error_description: SECRET });
      }
      const code = fields.get("code");
      assert.equal(fields.get("redirect_uri"), ORIGIN + "/api/auth/callback");
      assert.equal(await s256(fields.get("code_verifier")), challenges.get(code));
      return Response.json(bundle(code));
    }
    assert.equal(url.origin, API);
    if (url.pathname === "/applications/fake-client-id/grant") {
      assert.equal(init.method, "DELETE");
      assert.equal(headers.get("Authorization"), "Basic " + btoa("fake-client-id:" + SECRET));
      return new Response(null, { status: 204 });
    }
    if (!Object.hasOwn(USER, account)) return new Response(null, { status: 401 });
    if (url.pathname === "/user") return Response.json(USER[account]);
    if (url.pathname === "/user/repos") {
      if (init.method === "POST") {
        const fields = JSON.parse(init.body);
        assert.equal(fields.private, true);
        return Response.json(repo(account, { name: fields.name, full_name: `${account}/${fields.name}` }), { status: 201 });
      }
      assert.equal(url.searchParams.get("affiliation"), "owner,collaborator,organization_member");
      assert.equal(url.searchParams.get("sort"), "updated");
      return Response.json([
        repo(account), repo(account, { private: false }), repo(account, { archived: true })
      ], { headers: { Link: `<${API}/user/repos?page=2>; rel="next"`, "X-RateLimit-Remaining": "49" } });
    }
    if (url.pathname === `/repos/${account}/vault`) return Response.json(repo(account));
    if (url.pathname.startsWith(`/repos/${account}/vault/`)) return Response.json({ ok: true });
    return Response.json({ message: SECRET }, { status: 404 });
  }});
  const request = (path, { method, body, headers, cookie } = {}) => handle(new Request(ORIGIN + path, {
    method: method ?? (body === undefined ? "GET" : "POST"),
    headers: { ...headers, ...(cookie === undefined ? {} : { Cookie: cookie }) },
    body: body === undefined ? undefined : JSON.stringify(body)
  }), env);
  const takeCookie = (response, prefix) => response.headers.getSetCookie().find(p => p.startsWith(prefix))?.split(";")[0];
  async function start(client, options = {}) {
    const response = await request("/api/auth/start", {
      body: { client, ...options }, headers: client === "web" ? writeHeaders : undefined
    });
    assert.equal(response.status, 200);
    const result = await response.json();
    const url = new URL(result.authorize_url);
    assert.equal(url.origin + url.pathname, OAUTH + "/login/oauth/authorize");
    assert.equal(url.searchParams.get("code_challenge_method"), "S256");
    assert.equal(url.searchParams.get("scope"), "repo offline_access");
    assert.equal(url.searchParams.get("redirect_uri"), ORIGIN + "/api/auth/callback");
    assert.equal(result.expires_in, 600);
    return { ...result, state: url.searchParams.get("state"), challenge: url.searchParams.get("code_challenge"),
      proof: takeCookie(response, "margen_oauth_") };
  }
  async function callback(flow, code, error, sessionCookie) {
    challenges.set(code, flow.challenge);
    const params = new URLSearchParams({ state: flow.state });
    if (code) params.set("code", code);
    if (error) params.set("error", error);
    const cookie = [flow.proof, sessionCookie].filter(Boolean).join("; ");
    return request("/api/auth/callback?" + params, { cookie });
  }
  async function login(account, returnTo = "/vault/", oldCookie) {
    const flow = await start("web", { return_to: returnTo });
    const response = await callback(flow, account, null, oldCookie);
    assert.equal(response.status, 302);
    assert.equal(response.headers.get("Location"), returnTo);
    const cookie = takeCookie(response, "margen_session=");
    assert.ok(cookie);
    assert.match(response.headers.getSetCookie()[0], /HttpOnly; Secure; SameSite=Lax; Path=\/; Max-Age=2592000/);
    return cookie;
  }
  const bind = (cookie, repo, branch = "main") => request("/api/session/target", {
    cookie, body: { repo, branch }, headers: writeHeaders
  });
  return { DB, env, calls, request, start, callback, login, bind, bundle };
}

test("AES-GCM is randomized and binds encrypted bundles to their record IDs", async () => {
  const key = randomId();
  const blob = await encrypt(key, "session-one", { token: "fake-secret" });
  assert.notEqual(blob, await encrypt(key, "session-one", { token: "fake-secret" }));
  assert.deepEqual(await decrypt(key, "session-one", blob), { token: "fake-secret" });
  await assert.rejects(decrypt(key, "session-two", blob));
});

test("desktop verifies proof and atomically consumes state and handoff exactly once", async t => {
  const f = fixture(t);
  const verifier = randomId();
  const flow = await f.start("desktop", { handoff_challenge: await s256(verifier) });
  const pickup = (proof = verifier) => f.request("/api/auth/desktop/pickup", {
    body: { handoff_id: flow.handoff_id, handoff_verifier: proof }
  });
  assert.equal((await pickup(randomId())).status, 403);
  const pending = await pickup();
  assert.equal(pending.status, 202);
  assert.deepEqual(await pending.json(), { status: "pending" });
  const callbacks = await Promise.all([f.callback(flow, "alice"), f.callback(flow, "alice")]);
  assert.deepEqual(callbacks.map(r => r.status).sort(), [200, 400]);
  for (const response of callbacks) assert.doesNotMatch(await response.text(), /fake-access|fake-refresh|fake-only/);
  assert.equal(f.calls.filter(c => c.fields).length, 1);
  const row = f.DB.sql.prepare("SELECT * FROM desktop_handoffs").get();
  assert.equal(row.status, "ready");
  assert.doesNotMatch(row.token_blob, /fake-access|fake-refresh/);
  assert.equal((await pickup(randomId())).status, 403);
  const responses = await Promise.all([pickup(), pickup()]);
  assert.deepEqual(responses.map(r => r.status).sort(), [200, 410]);
  assert.deepEqual(await responses.find(r => r.ok).json(), { status: "ready", ...f.bundle("alice"), user: USER.alice });
  assert.deepEqual(await responses.find(r => !r.ok).json(), { status: "expired" });
});

test("desktop decline is delivered once, and expired state and ready handoffs cannot be used", async t => {
  const f = fixture(t);
  const verifier = randomId();
  const start = async () => f.start("desktop", { handoff_challenge: await s256(verifier) });
  const pickup = flow => f.request("/api/auth/desktop/pickup", {
    body: { handoff_id: flow.handoff_id, handoff_verifier: verifier }
  });
  const declined = await start();
  assert.equal((await f.callback(declined, null, "access_denied")).status, 200);
  const response = await pickup(declined);
  assert.equal(response.status, 403);
  assert.deepEqual(await response.json(), { status: "declined" });
  assert.equal((await pickup(declined)).status, 410);
  const expiredAttempt = await start();
  f.DB.sql.exec("UPDATE oauth_attempts SET expires_at = 0");
  assert.equal((await f.callback(expiredAttempt, "alice")).status, 400);
  assert.equal(f.calls.length, 0);
  const ready = await start();
  assert.equal((await f.callback(ready, "alice")).status, 200);
  f.DB.sql.exec("UPDATE desktop_handoffs SET expires_at = 0");
  assert.equal((await pickup(ready)).status, 410);
});

test("web state is bound to its browser, rejects open redirects, and consumes once on consent denial", async t => {
  const f = fixture(t);
  const web = await f.start("web");
  const fields = { body: { client: "web" } };
  assert.equal((await f.request("/api/auth/start", fields)).status, 403);
  for (const return_to of ["https://evil.example", "//evil.example", "/\\evil.example", "/foo/..//evil.example", "/%2f/evil.example"]) {
    const response = await f.request("/api/auth/start", { body: { client: "web", return_to }, headers: writeHeaders });
    assert.equal(response.status, 400, return_to);
  }
  assert.equal((await f.callback({ ...web, proof: undefined }, "alice")).status, 400);
  const denial = await f.callback(web, null, "access_denied");
  assert.equal(denial.status, 302);
  assert.equal(denial.headers.get("Location"), "/?auth_error=access_denied");
  assert.equal((await f.callback(web, "alice")).status, 400);
  assert.equal(f.calls.length, 0);
});

test("web sessions isolate two accounts, preserve pagination, and rotate cookies on reauthorization", async t => {
  const f = fixture(t);
  const a = await f.login("alice", "/vault/?key=value#notes");
  const b = await f.login("bob");
  assert.notEqual(a, b);
  for (const [cookie, account] of [[a, "alice"], [b, "bob"]]) {
    const response = await f.request("/api/github/repos?page=2&per_page=30", { cookie });
    assert.equal(response.status, 200);
    assert.match(response.headers.get("Link"), /rel="next"/);
    assert.equal(response.headers.get("X-RateLimit-Remaining"), "49");
    assert.deepEqual(await response.json(), [{ ...repo(account), disabled: false, can_push: true }]);
    const { url } = f.calls.at(-1);
    assert.equal(url.searchParams.get("per_page"), "30");
    assert.equal(url.searchParams.get("page"), "2");
    assert.equal((await f.bind(cookie, `${account}/vault`, "feature/notes#draft")).status, 200);
    assert.deepEqual(await (await f.request("/api/session", { cookie })).json(), {
      authenticated: true, user: USER[account], repo: `${account}/vault`, branch: "feature/notes#draft"
    });
  }
  assert.equal((await f.bind(a, "bob/vault")).status, 404);
  assert.equal((await f.request(V + "alice/vault", { cookie: b })).status, 403);
  assert.equal((await f.request(V + "alice/vault", { cookie: a })).status, 200);
  const newCookie = await f.login("alice", "/", a);
  assert.notEqual(newCookie, a);
  assert.deepEqual(await (await f.request("/api/session", { cookie: a })).json(), { authenticated: false });
  assert.equal((await (await f.request("/api/session", { cookie: newCookie })).json()).repo, "alice/vault");
  const switched = await f.login("bob", "/", newCookie);
  assert.deepEqual(await (await f.request("/api/session", { cookie: switched })).json(), {
    authenticated: true, user: USER.bob
  });
});

test("session writes require both origin and marker; repository creation forces private", async t => {
  const f = fixture(t);
  const cookie = await f.login("alice");
  assert.equal((await f.request("/api/github/repos")).status, 401);
  assert.equal((await f.request("/api/github/repos?per_page=101", { cookie })).status, 400);
  for (const [path, body] of [
    ["/api/session/target", { repo: "alice/vault", branch: "main" }],
    ["/api/session/logout", {}], ["/api/github/repos", { name: "new" }],
    [V + "alice/vault/git/blobs", { content: "test" }]
  ]) {
    assert.equal((await f.request(path, { cookie, body, headers: { ...writeHeaders, Origin: "https://evil.example" } })).status, 403);
    assert.equal((await f.request(path, { cookie, body, headers: { Origin: ORIGIN } })).status, 403);
    assert.equal((await f.request(path, { cookie, body, headers: { "X-Margen-Request": "1" } })).status, 403);
  }
  const response = await f.request("/api/github/repos", { cookie, headers: writeHeaders,
    body: { name: "new", description: null, private: false } });
  assert.equal(response.status, 201);
  assert.equal((await response.json()).private, true);
});

test("the vault allowlist rejects arbitrary paths and unsafe writes before calling GitHub", async t => {
  const f = fixture(t);
  const cookie = await f.login("alice");
  await f.bind(cookie, "alice/vault");
  const count = f.calls.length;
  for (const path of [
    "/api/github/vault/user/emails", "/api/github/vault/orgs/some-org", "/api/github/graphql",
    V + "bob/vault", V + "alice/vault/issues", V + "alice/vault/contents/%2f..%2f..%2f..%2fbob/vault",
    V + "alice/vault/contents/%252e%252e", V + "alice/vault/git/trees/" + SHA + "?api=bad",
    V + "alice/vault/git/ref/heads/%2e%2e%2f..%2f..%2fissues", V + "alice/vault/git/ref/heads/",
    V + "alice/vault/git/blobs/" + SHA + "/extra", V + "alice/vault/commits?sha=main&sha=test"
  ]) assert.equal((await f.request(path, { cookie })).status, 403, path);
  for (const [method, suffix, body] of [
    ["DELETE", "git/refs/heads/main"], ["PATCH", "git/refs/heads/main", { sha: SHA, force: true }],
    ["POST", "git/refs", { ref: "refs/tags/main", sha: SHA }], ["PUT", "contents/note.md", {}]
  ]) assert.equal((await f.request(V + "alice/vault/" + suffix, { cookie, method, body, headers: writeHeaders })).status, 403);
  assert.equal(f.calls.length, count);
  const get = await f.request(V + "ALICE/Vault/git/ref/heads/feature%2Ffoo%23draft", { cookie });
  assert.equal(get.status, 200);
  assert.equal(f.calls.at(-1).url.pathname, "/repos/alice/vault/git/ref/heads/feature/foo%23draft");
});

test("vault initialization, history and fast-forward updates preserve the expected GitHub request", async t => {
  const f = fixture(t, ({ url }) => url.pathname.endsWith("/contents/Notes/Hello%20world.md") ?
    new Response("# Hello world") : undefined);
  const cookie = await f.login("alice");
  await f.bind(cookie, "alice/vault");
  const request = (suffix, options) => f.request(V + "alice/vault/" + suffix, { cookie, ...options });
  const put = await request("contents/.app/.keep", {
    method: "PUT", body: { message: "Initialize", content: "", branch: "main" }, headers: writeHeaders
  });
  assert.equal(put.status, 200);
  assert.deepEqual(JSON.parse(f.calls.at(-1).init.body), { message: "Initialize", content: "", branch: "main" });
  const update = await request("git/refs/heads/main", { method: "PATCH", body: { sha: SHA }, headers: writeHeaders });
  assert.equal(update.status, 200);
  assert.deepEqual(JSON.parse(f.calls.at(-1).init.body), { sha: SHA, force: false });
  await request("commits?sha=main&path=Notes%2FHello%20world.md&per_page=3");
  assert.deepEqual(Object.fromEntries(f.calls.at(-1).url.searchParams), {
    sha: "main", path: "Notes/Hello world.md", per_page: "3"
  });
  const content = await request("contents/Notes/Hello%20world.md?ref=" + SHA, {
    headers: { Accept: "application/vnd.github.raw+json" }
  });
  assert.equal(await content.text(), "# Hello world");
  assert.equal(content.headers.get("Content-Type"), "application/octet-stream");
  assert.equal(f.calls.at(-1).headers.get("Accept"), "application/vnd.github.raw+json");
});

test("target binding rejects public and archived repositories and rechecks private repo identity before forwarding", async t => {
  let metadata = repo("alice", { private: false });
  const f = fixture(t, call => call.url.pathname === "/repos/alice/vault" ? Response.json(metadata) : undefined);
  const cookie = await f.login("alice");
  assert.equal((await f.bind(cookie, "alice/vault")).status, 403);
  metadata = repo("alice", { archived: true });
  assert.equal((await f.bind(cookie, "alice/vault")).status, 403);
  metadata = repo("alice");
  assert.equal((await f.bind(cookie, "alice/vault")).status, 200);
  for (const changed of [{ id: 500 }, { private: false }, { permissions: { push: false } }]) {
    metadata = repo("alice", changed);
    const count = f.calls.length;
    assert.equal((await f.request(V + "alice/vault/git/blobs", { cookie, headers: writeHeaders, body: { content: "test" } })).status, 403);
    assert.equal(f.calls.length, count + 1);
    assert.equal(f.calls.at(-1).init.method, "GET");
  }
});

test("vault forwards conditional requests, 304 and rate limits, and does not forward upstream redirects or cookies", async t => {
  const f = fixture(t, ({ url, headers }) => {
    if (url.pathname.endsWith("/git/ref/heads/main")) {
      assert.equal(headers.get("If-None-Match"), 'W/"etag"');
      return new Response(null, { status: 304, headers: {
        ETag: 'W/"etag"', "X-RateLimit-Limit": "5000", "X-RateLimit-Remaining": "4998",
        "X-RateLimit-Reset": "12345", "Retry-After": "3", "Set-Cookie": "fake=leak"
      }});
    }
    if (url.pathname.endsWith("/contents/Note.md")) return new Response(null, {
      status: 302, headers: { Location: "https://evil.example/?secret=" + SECRET }
    });
  });
  const cookie = await f.login("alice");
  await f.bind(cookie, "alice/vault");
  const response = await f.request(V + "alice/vault/git/ref/heads/main", { cookie, headers: { "If-None-Match": 'W/"etag"' } });
  assert.equal(response.status, 304);
  assert.equal(await response.text(), "");
  assert.equal(response.headers.get("set-cookie"), null);
  for (const [key, value] of Object.entries({ etag: 'W/"etag"', "x-ratelimit-limit": "5000",
    "x-ratelimit-remaining": "4998", "x-ratelimit-reset": "12345", "retry-after": "3" })) {
    assert.equal(response.headers.get(key), value, key);
  }
  const redirected = await f.request(V + "alice/vault/contents/Note.md", { cookie });
  assert.equal(redirected.status, 502);
  assert.equal(redirected.headers.get("Location"), null);
  assert.doesNotMatch(await redirected.text(), /fake-only/);
});

test("two tabs retry once using one rotated refresh token, without dropping the bound target", async t => {
  let release;
  let entered;
  const refreshing = new Promise(resolve => { entered = resolve; });
  const wait = new Promise(resolve => { release = resolve; });
  const f = fixture(t, ({ url, fields, token, init }) => {
    if (fields?.get("grant_type") === "refresh_token") {
      assert.equal(fields.get("refresh_token"), "fake-refresh-alice-1");
      entered();
      return wait.then(() => Response.json(f.bundle("alice", 2)));
    }
    if (url.pathname.endsWith("/git/blobs")) {
      assert.deepEqual(JSON.parse(new TextDecoder().decode(init.body)), { content: "b2xk", encoding: "base64" });
      return token.endsWith("-1") ? new Response(null, { status: 401 }) : Response.json({ sha: SHA });
    }
  });
  const cookie = await f.login("alice");
  await f.bind(cookie, "alice/vault");
  const write = () => f.request(V + "alice/vault/git/blobs", { cookie, headers: writeHeaders,
    body: { content: "b2xk", encoding: "base64" } });
  const a = write();
  await refreshing;
  const b = write();
  release();
  assert.deepEqual((await Promise.all([a, b])).map(r => r.status), [200, 200]);
  assert.equal(f.calls.filter(c => c.fields?.has("refresh_token")).length, 1);
  const row = f.DB.sql.prepare("SELECT * FROM web_sessions").get();
  assert.equal(row.token_version, 1);
  assert.equal(row.refresh_lock_until, null);
  assert.deepEqual(await decrypt(f.env.SESSION_ENCRYPTION_KEY, row.session_id, row.token_blob), f.bundle("alice", 2));
  assert.equal(row.bound_repo, "alice/vault");
});

test("proactive refresh on access expiry and invalid_grant preserve expired session metadata", async t => {
  const f = fixture(t);
  const cookie = await f.login("alice");
  await f.bind(cookie, "alice/vault", "notes");
  f.DB.sql.exec("UPDATE web_sessions SET access_expires_at = 0");
  assert.equal((await f.request("/api/github/repos", { cookie })).status, 200);
  assert.equal(f.calls.at(-1).token, "fake-access-alice-2");
  f.DB.sql.exec("UPDATE web_sessions SET access_expires_at = 0");
  const result = await f.request("/api/github/repos", { cookie });
  assert.equal(result.status, 401);
  assert.deepEqual(await result.json(), { error: "session_expired" });
  assert.deepEqual(await (await f.request("/api/session", { cookie })).json(), {
    authenticated: false, user: USER.alice, repo: "alice/vault", branch: "notes", expired: true
  });
  assert.equal(f.DB.sql.prepare("SELECT token_blob FROM web_sessions").get().token_blob, null);
});

test("an abandoned refresh lock expires the session without reusing a potentially rotated token", async t => {
  const f = fixture(t);
  const cookie = await f.login("alice");
  f.DB.sql.exec("UPDATE web_sessions SET refresh_lock_until = 0");
  assert.equal((await f.request("/api/github/repos", { cookie })).status, 401);
  assert.equal(f.calls.filter(c => c.fields?.has("refresh_token")).length, 0);
});

test("desktop refresh and desktop/web revocation follow the GitHub grant API", async t => {
  const f = fixture(t);
  const refresh = await f.request("/api/auth/desktop/refresh", { body: { refresh_token: "fake-refresh-alice-1" } });
  assert.deepEqual(await refresh.json(), f.bundle("alice", 2));
  const invalid = await f.request("/api/auth/desktop/refresh", { body: { refresh_token: "revoked" } });
  assert.equal(invalid.status, 401);
  assert.deepEqual(await invalid.json(), { error: "invalid_grant" });
  const path = "/api/auth/desktop/revoke";
  assert.equal((await f.request(path, { body: { access_token: "fake-access-alice-1" } })).status, 204);
  assert.equal((await f.request(path, { body: {}, headers: { Authorization: "Bearer fake-access-bob-1" } })).status, 204);
  const cookie = await f.login("bob");
  const response = await f.request("/api/session/logout", { cookie, headers: writeHeaders, body: { revoke_github: true } });
  assert.equal(response.status, 204);
  assert.match(response.headers.get("Set-Cookie"), /margen_session=;.*Max-Age=0/);
  assert.deepEqual(f.calls.filter(c => c.init.method === "DELETE").map(c => JSON.parse(c.init.body).access_token),
    ["fake-access-alice-1", "fake-access-bob-1", "fake-access-bob-1"]);
  assert.deepEqual(await (await f.request("/api/session", { cookie })).json(), { authenticated: false });
});

test("web responses and failures never expose OAuth credentials or upstream diagnostics", async t => {
  const loggers = ["log", "error", "warn", "info", "debug"].map(method => t.mock.method(console, method, () => {}));
  let failGrant = false;
  const f = fixture(t, call => {
    if (call.url.pathname === "/applications/fake-client-id/grant" && failGrant) throw new Error(SECRET);
    if (call.url.pathname === "/user/repos") return Response.json({ message: call.token + SECRET }, { status: 403 });
  });
  const cookie = await f.login("alice");
  const row = f.DB.sql.prepare("SELECT * FROM web_sessions").get();
  assert.doesNotMatch(row.token_blob, /fake-access|fake-refresh/);
  failGrant = true;
  const logout = () => f.request("/api/session/logout", { cookie, headers: writeHeaders, body: { revoke_github: true } });
  const responses = [await f.request("/api/session", { cookie }), await f.request("/api/github/repos", { cookie }), await logout()];
  assert.deepEqual(responses.map(r => r.status), [200, 403, 204]);
  for (const response of responses) {
    assert.equal(response.headers.get("Cache-Control"), "no-store");
    assert.doesNotMatch(JSON.stringify([...response.headers]) + await response.text(), /fake-access|fake-refresh|fake-only/);
  }
  assert.deepEqual(await (await f.request("/api/session", { cookie })).json(), { authenticated: false });
  for (const logger of loggers) assert.equal(logger.mock.callCount(), 0);
});
