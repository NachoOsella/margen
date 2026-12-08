import { decrypt, encrypt, isChallenge, isVerifier, randomId, s256, verifyChallenge } from "./crypto.mjs";
import { repository } from "./db.mjs";
import { forwarded, github, GitHubError, isToken } from "./github.mjs";
import { pagination, validBranch, validRepoName, validSlug, vaultMutation, vaultOperation, VAULT_PREFIX } from "./vault.mjs";

const ATTEMPT_TTL = 600;
const HANDOFF_TTL = 300;
const SESSION_TTL = 30 * 24 * 60 * 60;
const REFRESH_DEADLINE_MS = 30_000;
const REFRESH_WAIT_MS = 3_000;
const SMALL_BODY = 16 * 1024;
const VAULT_BODY = 8 * 1024 * 1024;
const SESSION_COOKIE = "margen_session";
const CALLBACK = "/api/auth/callback";

class HttpError extends Error {
  constructor(status, code, headers) {
    super(code);
    this.status = status;
    this.headers = headers;
  }
}

const fail = (status, code, headers) => { throw new HttpError(status, code, headers); };
const badRequest = () => fail(400, "invalid_request");
const forbidden = () => fail(403, "forbidden");
const expired = () => fail(401, "session_expired");
const json = (data, status = 200, headers) => Response.json(data, { status, headers });
const expires = (seconds, now = Date.now()) => now + seconds * 1000;
const accessExpiry = bundle => bundle.expires_in ? expires(bundle.expires_in) : null;
const cookie = (name, value, ttl, path = "/") =>
  `${name}=${value}; HttpOnly; Secure; SameSite=Lax; Path=${path}; Max-Age=${ttl}`;
const flowCookie = state => "margen_oauth_" + state;

function cookieValue(request, name) {
  const prefix = name + "=";
  const entries = (request.headers.get("Cookie") ?? "").split(";")
    .map(part => part.trim()).filter(part => part.startsWith(prefix));
  const value = entries.length === 1 ? entries[0].slice(prefix.length) : null;
  return isChallenge(value) ? value : null;
}

function redirect(location, ...cookies) {
  const headers = new Headers({ Location: location });
  for (const value of cookies) headers.append("Set-Cookie", value);
  return new Response(null, { status: 302, headers });
}

function page(message, status = 400, clearCookie) {
  const headers = new Headers({ "Content-Type": "text/html; charset=utf-8" });
  if (clearCookie) headers.set("Set-Cookie", clearCookie);
  return new Response(`<!doctype html><html lang="en"><meta charset="utf-8"><title>Margen sign-in</title><p>${message}</p></html>`,
    { status, headers });
}

function secure(response) {
  response.headers.set("Cache-Control", "no-store");
  response.headers.set("Referrer-Policy", "no-referrer");
  response.headers.set("X-Content-Type-Options", "nosniff");
  response.headers.set("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'; base-uri 'none'");
  return response;
}

async function readBody(request, limit) {
  if (!request.body) badRequest();
  if (Number(request.headers.get("Content-Length")) > limit) fail(413, "request_too_large");
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) {
        await reader.cancel();
        fail(413, "request_too_large");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  if (chunks.length === 1) return chunks[0];
  const buffer = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    buffer.set(chunk, offset);
    offset += chunk.length;
  }
  return buffer;
}

async function readJson(request, limit = SMALL_BODY) {
  const bytes = await readBody(request, limit);
  let value;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    badRequest();
  }
  if (!value || typeof value !== "object" || Array.isArray(value)) badRequest();
  return value;
}

function returnPath(value, origin) {
  if (value === undefined) return "/";
  if (typeof value !== "string" || value.length > 2048 || !value.startsWith("/") ||
      value.startsWith("//") || /[\\\x00-\x20\x7f]/.test(value)) badRequest();
  const url = new URL(value, origin);
  if (url.origin !== origin || /^\/(?:\/|%2f|%5c)/i.test(url.pathname)) badRequest();
  return url.pathname + url.search + url.hash;
}

function sessionInfo(session, active) {
  return {
    authenticated: active,
    ...(session && {
      user: { id: session.user_id, login: session.user_login, name: session.user_name },
      ...(session.bound_repo && { repo: session.bound_repo, branch: session.bound_branch }),
      ...(!active && { expired: true })
    })
  };
}

const isActive = session => session && !session.expired && session.expires_at > Date.now();

function webCredentials(db, gh, key) {
  const open = session => decrypt(key, session.session_id, session.token_blob);

  async function refresh(observed) {
    const id = observed.session_id;
    const start = Date.now();
    let delay = 40;
    while (true) {
      const current = await db.session(id);
      if (!isActive(current)) expired();
      if (current.token_version !== observed.token_version) return open(current);

      const now = Date.now();
      if (current.refresh_lock_until !== null && current.refresh_lock_until <= now) {
        await db.expireSession(id, current.token_version);
        expired();
      }
      if (current.refresh_lock_until === null &&
          await db.lockRefresh(id, current.token_version, now, now + REFRESH_DEADLINE_MS)) {
        try {
          const bundle = await open(current);
          if (!bundle.refresh_token) throw new GitHubError("invalid_grant");
          const next = await gh.refresh(bundle.refresh_token);
          const blob = await encrypt(key, id, next);
          if (!await db.finishRefresh(id, current.token_version, blob, accessExpiry(next), Date.now())) expired();
          return next;
        } catch (error) {
          // A failed or interrupted exchange may have rotated the token upstream.
          await db.expireSession(id, current.token_version);
          if (error.code === "invalid_grant") expired();
          throw error;
        }
      }
      if (Date.now() - start >= REFRESH_WAIT_MS) fail(503, "refresh_in_progress", { "Retry-After": "1" });
      await new Promise(resolve => setTimeout(resolve, delay));
      delay = Math.min(2 * delay, 320);
    }
  }

  return {
    open,
    async use(session, operation) {
      if (session.refresh_lock_until !== null ||
          (session.access_expires_at !== null && session.access_expires_at <= Date.now())) {
        return operation((await refresh(session)).access_token);
      }
      const bundle = await open(session);
      const result = await operation(bundle.access_token);
      if (result.status !== 401) return result;
      await result.body?.cancel();
      return operation((await refresh(session)).access_token);
    }
  };
}

async function verifiedRepo(response, slug, id) {
  if (!response.ok) return false;
  const repo = await response.json();
  return repo?.private === true && repo.archived !== true && repo.disabled !== true && repo.permissions?.push !== false &&
    Number.isSafeInteger(repo.id) && repo.id > 0 && (id === undefined || id === repo.id) &&
    typeof repo.full_name === "string" && repo.full_name.toLowerCase() === slug.toLowerCase() ? repo : false;
}

async function route(request, env, githubFetch) {
  const url = new URL(request.url);
  const { pathname, origin } = url;
  if (pathname !== "/api" && !pathname.startsWith("/api/")) {
    return env.ASSETS ? env.ASSETS.fetch(request) : new Response(null, { status: 404 });
  }
  if (origin !== env.ALLOWED_ORIGIN || url.protocol !== "https:") forbidden();
  const db = repository(env.DB);
  const gh = github(env, githubFetch);
  const key = env.SESSION_ENCRYPTION_KEY;
  const credentials = webCredentials(db, gh, key);
  const sessionId = cookieValue(request, SESSION_COOKIE);
  const redirectUri = origin + CALLBACK;
  const method = request.method;
  const incomingOrigin = request.headers.get("Origin");
  const sameOrigin = () => { if (incomingOrigin !== origin) forbidden(); };
  const webWrite = () => {
    sameOrigin();
    if (request.headers.get("X-Margen-Request") !== "1") forbidden();
  };
  const session = async () => sessionId ? db.session(sessionId) : null;
  const requireSession = async () => {
    const current = await session();
    if (!current) fail(401, "unauthenticated");
    if (!isActive(current)) expired();
    return current;
  };

  if (method === "POST" && pathname === "/api/auth/start") {
    if (incomingOrigin !== null) sameOrigin();
    const body = await readJson(request);
    const desktop = body.client === "desktop";
    if (!desktop && body.client !== "web") badRequest();
    if (desktop && !isChallenge(body.handoff_challenge)) badRequest();
    if (!desktop) sameOrigin();
    const state = randomId();
    const verifier = randomId();
    const proof = desktop ? null : randomId();
    const handoffId = desktop ? randomId() : null;
    await db.createAttempt({
      state, client: body.client, verifierBlob: await encrypt(key, state, verifier),
      handoffId, handoffChallenge: body.handoff_challenge, browserChallenge: proof && await s256(proof),
      returnTo: desktop ? "/" : returnPath(body.return_to, origin), expiresAt: expires(ATTEMPT_TTL)
    });
    return json({
      authorize_url: gh.authorize(redirectUri, state, await s256(verifier)),
      ...(desktop && { handoff_id: handoffId }), expires_in: ATTEMPT_TTL
    }, 200, proof ? { "Set-Cookie": cookie(flowCookie(state), proof, ATTEMPT_TTL, CALLBACK) } : undefined);
  }

  if (method === "GET" && pathname === CALLBACK) {
    const state = url.searchParams.get("state");
    if (!isChallenge(state)) return page("This sign-in attempt is invalid or expired.");
    const proof = cookieValue(request, flowCookie(state));
    const attempt = await db.consumeAttempt(state, proof && await s256(proof), Date.now());
    if (!attempt) return page("This sign-in attempt is invalid or expired.");
    const desktop = attempt.client === "desktop";
    const clearFlow = desktop ? undefined : cookie(flowCookie(state), "", 0, CALLBACK);
    const complete = (status, blob) => {
      const now = Date.now();
      return db.completeHandoff(attempt.handoff_id, status, blob, now, expires(HANDOFF_TTL, now));
    };
    if (url.searchParams.get("error") === "access_denied") {
      if (!desktop) return redirect("/?auth_error=access_denied", clearFlow);
      if (!await complete("declined", null)) return page("This sign-in attempt is invalid or expired.");
      return page("GitHub access was declined. You can close this tab.", 200);
    }
    const code = url.searchParams.get("code");
    if (url.searchParams.has("error") || !isToken(code)) return page("Could not sign in with GitHub.", 400, clearFlow);
    try {
      const tokens = await gh.exchange(code, await decrypt(key, state, attempt.verifier_blob), redirectUri);
      const user = await gh.user(tokens.access_token);
      if (desktop) {
        const blob = await encrypt(key, attempt.handoff_id, { ...tokens, user });
        if (!await complete("ready", blob)) return page("This sign-in attempt is invalid or expired.");
        return page("Signed in to Margen. You can close this tab.", 200);
      }
      const id = randomId();
      await db.createSession({
        id, user, blob: await encrypt(key, id, tokens), accessExpiresAt: accessExpiry(tokens),
        expiresAt: expires(SESSION_TTL)
      }, sessionId);
      return redirect(attempt.return_to, cookie(SESSION_COOKIE, id, SESSION_TTL), clearFlow);
    } catch {
      return page("Could not sign in with GitHub. Start a new sign-in attempt.", 502, clearFlow);
    }
  }

  if (method === "POST" && pathname.startsWith("/api/auth/desktop/")) {
    if (incomingOrigin !== null) sameOrigin();
    if (pathname === "/api/auth/desktop/pickup") {
      const { handoff_id: id, handoff_verifier: verifier } = await readJson(request);
      if (!isChallenge(id) || !isVerifier(verifier)) badRequest();
      const row = await db.handoff(id, Date.now());
      if (!row) return json({ status: "expired" }, 410);
      if (!await verifyChallenge(verifier, row.challenge)) forbidden();
      if (row.status === "pending") return json({ status: "pending" }, 202);
      const consumed = await db.consumeHandoff(id, row.challenge, Date.now());
      if (!consumed) return json({ status: "expired" }, 410);
      if (consumed.status === "declined") return json({ status: "declined" }, 403);
      return json({ status: "ready", ...await decrypt(key, id, consumed.token_blob) });
    }
    if (pathname === "/api/auth/desktop/refresh") {
      const { refresh_token: token } = await readJson(request);
      if (!isToken(token)) badRequest();
      return json(await gh.refresh(token));
    }
    if (pathname === "/api/auth/desktop/revoke") {
      const { access_token: supplied } = await readJson(request);
      const token = supplied ?? request.headers.get("Authorization")?.match(/^Bearer (\S+)$/i)?.[1];
      if (!isToken(token)) badRequest();
      await gh.revoke(token);
      return new Response(null, { status: 204 });
    }
  }

  if (method === "GET" && pathname === "/api/session") {
    const current = await session();
    return json(sessionInfo(current, Boolean(isActive(current))));
  }
  if (method === "POST" && pathname === "/api/session/target") {
    webWrite();
    const current = await requireSession();
    const { repo, branch } = await readJson(request);
    if (!validSlug(repo) || !validBranch(branch)) badRequest();
    const response = await credentials.use(current, token => gh.api("/repos/" + repo, token));
    if (!response.ok) return forwarded(response);
    const verified = await verifiedRepo(response, repo);
    if (!verified) forbidden();
    if (!await db.setTarget(current.session_id, verified.full_name, verified.id, branch, Date.now())) expired();
    return json({ authenticated: true, user: sessionInfo(current, true).user, repo: verified.full_name, branch });
  }
  if (method === "POST" && pathname === "/api/session/logout") {
    webWrite();
    const { revoke_github: revoke } = await readJson(request);
    if (revoke !== undefined && typeof revoke !== "boolean") badRequest();
    const current = await session();
    if (current) {
      if (revoke && isActive(current)) {
        try {
          await credentials.use(current, async token => {
            await gh.revoke(token);
            return new Response(null, { status: 204 });
          });
        } catch {
          // Local sign-out must still succeed if GitHub is unavailable.
        }
      }
      await db.deleteSession(current.session_id);
    }
    return new Response(null, { status: 204, headers: { "Set-Cookie": cookie(SESSION_COOKIE, "", 0) } });
  }

  if (pathname === "/api/github/repos" && (method === "GET" || method === "POST")) {
    if (method === "POST") webWrite();
    const current = await requireSession();
    if (method === "GET") {
      const page = pagination(url.searchParams);
      if (!page) badRequest();
      const response = await credentials.use(current, token => gh.listRepos(token, page.page, page.perPage));
      return forwarded(response, { pagination: true, repositoryList: true });
    }
    const { name, description } = await readJson(request);
    if (!validRepoName(name) || (description != null &&
        (typeof description !== "string" || description.length > 350))) badRequest();
    return forwarded(await credentials.use(current, token => gh.createRepo(token, name, description ?? undefined)),
      { repositoryCreated: true });
  }

  if (pathname.startsWith(VAULT_PREFIX)) {
    if (["POST", "PATCH", "PUT", "DELETE"].includes(method)) webWrite();
    const current = await requireSession();
    const operation = vaultOperation(url, request, current);
    if (!operation) forbidden();
    let body;
    if (operation.mutation) {
      const fields = vaultMutation(operation.mutation, await readJson(request));
      if (!fields) forbidden();
      body = JSON.stringify(fields);
    } else if (method !== "GET") {
      body = await readBody(request, VAULT_BODY);
    }
    const response = await credentials.use(current, async token => {
      // GitHub slugs can change ownership, and private repositories can become public.
      const metadata = await gh.api("/repos/" + current.bound_repo, token);
      if (!metadata.ok) return metadata;
      if (!await verifiedRepo(metadata, current.bound_repo, current.bound_repo_id)) forbidden();
      return gh.api(operation.path, token, {
        method, body, raw: operation.raw, etag: request.headers.get("If-None-Match")
      });
    });
    return forwarded(response, { raw: operation.raw });
  }

  if (pathname.startsWith("/api/github/")) forbidden();
  fail(404, "not_found");
}

export function createHandler({ githubFetch = fetch } = {}) {
  return async function handle(request, env) {
    try {
      const response = await route(request, env, githubFetch);
      const path = new URL(request.url).pathname;
      return path === "/api" || path.startsWith("/api/") ? secure(response) : response;
    } catch (error) {
      if (new URL(request.url).pathname === CALLBACK) return secure(page("Could not complete sign-in.", 400));
      if (error instanceof HttpError) return secure(json({ error: error.message }, error.status, error.headers));
      if (error instanceof GitHubError && error.code === "invalid_grant") return secure(json({ error: "invalid_grant" }, 401));
      return secure(json({ error: "service_unavailable" }, 502));
    }
  };
}

export default {
  fetch: createHandler(),
  scheduled(_event, env, ctx) {
    ctx.waitUntil(repository(env.DB).prune(Date.now()));
  }
};
