# Margen GitHub authentication service

This Cloudflare Worker implements the service in the [GitHub sign-in proposal](../../docs/github-oauth-link-plan.md). Desktop receives credentials once through an expiring, proof-bound handoff and syncs directly with GitHub. The private web app runs on the Worker's origin and uses a secure session cookie. The Worker forwards vault data to GitHub without storing it in D1. It has no runtime npm dependencies.

## Test locally

Use Node.js 22.13 or newer and run from the repository root:

```sh
npm --prefix services/github-auth test
```

The tests use the D1 migration in an in-memory SQLite database and inject a fake GitHub implementation. They do not require Cloudflare, GitHub credentials, or a vault. They do not replace staging tests against GitHub and D1.

## Set up staging and production

1. Choose a public HTTPS hostname per environment. Register a separate [GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app) for each. Set the homepage to the deployed origin and the authorization callback to `<origin>/api/auth/callback`. The service requests `repo offline_access`; `repo` is a broad grant, not a one-repository permission. Check the actual access and refresh token lifetimes in staging before promoting.
2. From `services/github-auth/`, run `npx wrangler login`, then `npx wrangler d1 create margen-github-auth-staging` and `npx wrangler d1 create margen-github-auth-production`. Put the returned IDs in the corresponding `wrangler.toml` bindings. Set each environment's variables as described below.
3. Set the secrets with `npx wrangler secret put GITHUB_CLIENT_SECRET --env staging` and `npx wrangler secret put SESSION_ENCRYPTION_KEY --env staging`. Use `--env production` and separate values for production. Generate a fresh encryption key with `node -e 'process.stdout.write(require("node:crypto").randomBytes(32).toString("base64url") + "\n")'` and paste it only into Wrangler's secret prompt. Rotating the key without migrating encrypted values requires invalidating existing sessions and in-flight logins. Do not put secrets in `wrangler.toml`, shell history, or app builds.
4. Apply the schema, then deploy. In the Cloudflare dashboard attach the chosen hostname as a Worker custom domain, or configure the matching `workers.dev` origin. The API refuses requests on other hostnames. Place the built private web client in `assets/` when available; the directory is intentionally empty until then. Do not put a frontend or generated assets in this service's commits. The public Pages reader stays independent.

```sh
cd services/github-auth
npx wrangler d1 migrations apply DB --env staging --remote
npx wrangler deploy --env staging
# After staging validation:
npx wrangler d1 migrations apply DB --env production --remote
npx wrangler deploy --env production
```

| Binding | Where to set it | Value |
| --- | --- | --- |
| `GITHUB_CLIENT_ID` | Environment vars | Public GitHub OAuth App client ID |
| `GITHUB_CLIENT_SECRET` | Worker secret | GitHub OAuth App client secret |
| `SESSION_ENCRYPTION_KEY` | Worker secret | Unpadded base64url encoding of 32 random bytes |
| `ALLOWED_ORIGIN` | Environment vars | Exact HTTPS origin, without a trailing slash or path. Also used for the OAuth callback. |
| `GITHUB_API_BASE` | Environment vars | `https://api.github.com`; override only with a trusted HTTPS upstream |
| `GITHUB_OAUTH_BASE` | Environment vars | `https://github.com`; override only with a trusted HTTPS upstream |
| `DB` | Environment D1 binding | Separate database per environment. Use the primary database for session reads and writes. |

## API

All API responses are marked `Cache-Control: no-store`. Web mutations require the configured `Origin` and `X-Margen-Request: 1`. Web OAuth start checks `Origin` and issues a separate short-lived cookie to bind the callback to the initiating browser. Callbacks must be reached as top-level navigations.

| Endpoint | Purpose |
| --- | --- |
| `POST /api/auth/start` | Start web or desktop authorization. Desktop supplies `handoff_challenge`; web can supply `return_to`. |
| `GET /api/auth/callback` | Complete a login. Redirect web to the validated path or show desktop completion without putting credentials in the URL. |
| `POST /api/auth/desktop/pickup` | Redeem `handoff_id` with `handoff_verifier`. Pending is `202`, declined is `403`, and expired or consumed is `410`. |
| `POST /api/auth/desktop/refresh` | Exchange a `refresh_token`; revoked or expired grants return `401 invalid_grant`. |
| `POST /api/auth/desktop/revoke` | Revoke the grant using `access_token` or a bearer header. |
| `GET /api/session` | Read the web account and bound target, never the tokens. |
| `POST /api/session/target` | Bind `repo` and `branch` after checking access to an active private repository. |
| `POST /api/session/logout` | Delete the session and clear its cookie. Set `revoke_github: true` to also request grant revocation. |
| `GET, POST /api/github/repos` | List a page of private, active repositories or explicitly create a private repository. For pagination, use the `Link` relation to decide whether to increment the service's `page` parameter. Do not fetch the linked GitHub URL. |
| `/api/github/vault/repos/<owner>/<repo>/…` | Forward the allowlisted Git Data, history, and contents operations for the bound repository. Empty-repo initialization permits only `PUT .../contents/.app/.keep`. |

A web session lasts up to 30 days. The Worker serializes refreshes in D1. If a tab is still refreshing when another request's short wait ends, the second request receives `503` with `Retry-After: 1`. If a refresh is abandoned or its outcome is uncertain, the Worker expires the session rather than risk reusing a rotated token. The old session reports its target for reconnect. Hourly cleanup removes expired rows in bounded batches. It does not revoke the GitHub grant.

## Staging checklist

- Use two staging accounts and a synthetic private repository. Test consent denial, account switching, replayed handoffs, organization restrictions, refresh and revocation, and reconnect with unsynced local changes. Check redirect and cookie behavior in a real browser and on a phone.
- Check [Workers limits](https://developers.cloudflare.com/workers/platform/limits/) and [D1 limits](https://developers.cloudflare.com/d1/platform/limits/) for the selected plan. Vault reads stream. Git Data mutation bodies are limited to 8 MiB of request data so a retry can replay the body from memory; a base64 attachment that fits the desktop limit may not fit this web limit. Test the largest supported attachment and concurrent tabs under load.
- Measure the effect of rechecking the bound repository's ID and privacy on vault requests. Watch GitHub's rate limits and `Retry-After`, plus Cloudflare CPU, subrequests, D1 reads, and D1 writes. A GitHub `304` is passed through unchanged, but the separate repository check still consumes a GitHub request.
- Add and load-test Cloudflare edge rate limits for the unauthenticated `/api/auth/*` endpoints before publishing. Use a separate deployment environment and credentials. Keep Worker invocation logging and URL logging disabled for the API, particularly callback query strings. Do not log session IDs, authorization headers, or bodies in Cloudflare rules or external proxies.
- The default deploy does not ship a web client yet. The HTTP allowlist follows the proposed `.app/.keep` initializer; the existing direct transport's `.app/local/.keep` is intentionally not allowed. Align the web transport before testing initial sync into a genuinely empty repository.
