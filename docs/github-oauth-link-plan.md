# GitHub sign-in for vault sync

Status: proposal. This changes the [no-server assumption in the PRD](prd.md#design-principles). It does not change where vaults are stored or how conflicts are resolved.

## Implementation status

Implemented on `feat/github-oauth-link`, not yet released. The scope change to the PRD is still a proposal until the release checks below pass.

| Area | Where |
| --- | --- |
| Authentication service: web and desktop login, single-use desktop handoff, refresh, revoke, sessions, repository listing and creation, restricted vault proxy | [`services/github-auth/`](../services/github-auth/README.md) |
| Desktop service client, S256 PKCE, private repository discovery and creation, ruleset and organization-restriction errors | `crates/core-github` |
| `auth_kind = "oauth_keyring"` link metadata in `github.toml`, without tokens | `crates/core-config` |
| `OAuthCookie` web sessions, `ServiceHttp` vault transport, session API client | `crates/core-web` |
| Desktop sign-in, OS credential store, serialized refresh, picker, review, **Reconnect**, switch guard | `apps/margen/src/sync` |
| Web sign-in, picker, **Create private repository**, **Advanced**, **Switch account**, **Reconnect**, sign-out with or without revocation | `apps/margen-web` |

User documentation: [desktop sync](sync.md#sign-in-with-github) and [web sign-in](web.md#direct-github-sign-in).

**Automated checks in the repository.** `npm --prefix services/github-auth test` runs the Worker against the D1 migration in in-memory SQLite with a fake GitHub. Rust tests cover the OAuth client and repository setup (`crates/core-github/tests/oauth.rs`, `repository_setup.rs`), the cookie transport (`crates/core-web/tests/oauth_http_tests.rs`), credential metadata round trips, and the desktop and web sign-in state. Headless Rune scenes in `apps/margen-web` cover the web sign-in, repository picker, review, and OAuth menu in English and Spanish, and desktop headless scenes in `apps/margen` (`sync-oauth-consent`, `sync-oauth-repos`, `sync-oauth-review`, `sync-oauth-reconnect`, `sync-oauth-repos-es`) cover the desktop OAuth flow. None of these talk to GitHub or Cloudflare.

**Still required before production.**

- Register real staging and production GitHub OAuth Apps and check the actual access and refresh token lifetimes with `offline_access`.
- Deploy the Worker and D1 schema to staging and run the [service staging checklist](../services/github-auth/README.md#staging-checklist) with two test accounts, including organization restrictions, revocation, and replayed handoffs.
- Sign in on a real phone browser: redirects, the `HttpOnly` cookie, **Reconnect** with unsynced notes and reviews, and both sign-out options. Confirm that no URL, IndexedDB entry, or log contains the token.
- Measure sync volume, attachment sizes, and concurrent tabs against Workers and D1 limits before promising free operation, and add edge rate limits for `/api/auth/*`.
- Run the desktop flow against staging on macOS, Linux, and Windows to exercise each credential store.

## What users do

1. Select **Sign in with GitHub** in desktop Margen or Margen Web. GitHub shows its sign-in screen if needed and asks the user to authorize Margen on the first connection. No GitHub App installation, device code, personal token, or pairing QR is required in this flow.
2. In Margen, select **Create private repository** or pick an existing private repository from a searchable list. Show the signed-in GitHub account and offer **Switch account**. Use the repository's default branch; leave the branch selector under **Advanced**.
3. Review the local vault, repository, and branch before starting the first sync. On a new computer, **Open from GitHub** selects the remote first, then asks where to put the local vault. Returning users keep the existing destination when they sign in again with the same account.

Use one OAuth App registration for all users in production and a separate registration for staging. Each user authorizes their own account. The repository picker is populated with that user's token, not a shared installation or an aggregate list of customers' repositories.

## Permission and hosting decisions

- An OAuth App needs [`repo`](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps) to sync private repositories. That grant is broader than one repository. Explain this before sending the user to GitHub. The in-app selection restricts what Margen does, not what GitHub permits the token to do. Keep the fine-grained token path available for users who want a one-repo grant.
- Use [GitHub's web authorization flow](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps) with `state`, S256 PKCE, and a fixed HTTPS callback. The OAuth client secret lives only in the service. Request `offline_access` to test expiring credentials and renewal from the start. Do not copy the OAuth token into a link or reuse the existing QR format for it.
- Start with a serverless service in staging. [Cloudflare Workers Static Assets](https://developers.cloudflare.com/workers/static-assets/) with D1 for short-lived login state and encrypted web credentials is one option. Keep the public sample reader on GitHub Pages. Serve the new private web client and its session API from the same origin so the browser can use a secure `HttpOnly` cookie without depending on third-party cookies.
- Desktop sync still goes directly to GitHub. Web sync requests go through the same-origin service so JavaScript and IndexedDB never receive the broad GitHub token. The service forwards vault data to GitHub but does not persist it. The only durable application data in the service is for authentication and web sessions, not notes, attachments, or review history.

## Implementation order

### 1. Validate the login and repository APIs

Build a staging spike that opens the browser, completes the exchange, verifies the GitHub user, and uses test accounts to list private repositories and create one only on request. Confirm token renewal with `offline_access`, including revocation. Check what GitHub returns for an organization that restricts OAuth apps. Test account isolation with two users before wiring up a real vault.

Store only the secrets and authorization state needed for the flow. Validate and consume login state once, set short expiry on pending attempts, and use fixed callback destinations. Do not log callback parameters, tokens, repository names, or note contents.

### 2. Ship the new desktop link flow

- In `apps/margen/src/sync`, separate account authorization from vault linking. Start the browser flow from desktop and let the native client collect the result using an expiring, single-use handoff tied to that login attempt. The private proof for pickup stays in the native client. Never put a GitHub token into a callback URL. Store the resulting access and refresh tokens in the OS credential store, not the vault's `github.toml`. Use the service for exchanges that require the OAuth client secret. Serialize refreshes and replace rotated credentials together.
- In `crates/core-github`, add paginated repository discovery and explicit private repository creation. Filter out public and archived repositories, and surface missing push permissions and organization restrictions. Repository-level permission is not proof that a particular branch accepts updates; report ruleset failures without a write probe or a force push.
- Keep the sync planner and vault format. Link only after the user approves the destination. Preserve the sync baseline when reauthorizing the same target. Switching accounts or changing the target must not redirect queued edits to a different repository. Leave existing connections working until the user opts into the new flow.

### 3. Ship direct web sign-in

- Replace token entry as the default in `apps/margen-web`. The service stores encrypted OAuth credentials, issues a secure session cookie, and validates the origin of write requests. In `crates/core-web`, store only the account and selected vault metadata for OAuth sessions. Keep the existing IndexedDB cache for notes and pending reviews.
- Add a web transport for the existing Git operations. The service allows only the GitHub operations needed to list and select repositories, create a private repository on request, and sync the bound repository. It is not a general GitHub proxy. Preserve ETags, `304` responses, and rate-limit information. Test sync volume and attachment sizes against [Workers limits](https://developers.cloudflare.com/workers/platform/limits/) before promising free operation at 100 users.
- Keep the old Pages vault route available during migration. IndexedDB is isolated by origin: warn users with pending edits or reviews to sync or export them on the old route before switching. Do not move the old PAT to the new origin. Present session expiry as **Reconnect**, not as sign-out that clears pending data. Distinguish local sign-out from explicitly revoking access on GitHub.

## Release checks

- Desktop: first connection, existing repo, new private repo, non-`main` default branch, new computer, declined consent, cancelled or expired login, and reauthorization after revocation. Check the first real upload with a synthetic private vault.
- Web: sign in on an actual phone without a paired desktop and verify that neither URL, IndexedDB, nor logs contain the OAuth token. Test that a browser session cannot request another user's vault or use the service as an arbitrary GitHub proxy. Cover session expiry, two tabs refreshing at once, replayed handoffs, and recovery with unsynced notes and reviews.
- Run `cargo test --locked -p core-github -p core-web -p margen -p margen-web`, the README's wasm check, and the desktop headless keyboard flow. Test browser redirects and cookies in a real browser, not just headless Rune scenes. Update `docs/sync.md` and `docs/web.md` when the corresponding flows ship.
