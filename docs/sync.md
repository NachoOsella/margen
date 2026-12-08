# GitHub sync

Each vault can connect to a private GitHub repository and choose a branch. The default is `main`. Margen uses the REST API and does not need Git installed. The vault repository is separate from the public code repository.

## Connecting

Desktop Margen offers three ways to connect a vault. **Sign in with GitHub** is the default. A fine-grained personal access token and the Margen GitHub App's Device Flow remain available, and existing connections of either kind keep working without changes.

### Sign in with GitHub

1. Open the folder you want to sync. You can browse for a folder, enter its path, or select a recent vault. Open **GitHub sync** from the ribbon or command palette and select **Sign in with GitHub**.
2. Before opening the browser, Margen explains that GitHub grants an OAuth App the [`repo`](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps) scope, which covers every repository the account can reach, not just the vault. Margen only touches the repository you link, but GitHub does not enforce that. If you want a one-repository grant, use a [fine-grained token](#fine-grained-token-or-device-flow) instead.
3. GitHub asks you to sign in if needed and to authorize Margen. Margen then shows the signed-in account with **Switch account**.
4. Pick a repository from the private repository list, or select **Create private repository**. The list loads in pages and can be searched. Public and archived repositories are left out, and the panel says how many were skipped. Repositories where the account cannot push are marked read-only and cannot be linked. If an organization restricts OAuth App access, Margen says so instead of showing an empty list; an organization owner must approve Margen on GitHub.
5. Margen uses the repository's default branch. To sync a different branch, open **Advanced**.
6. Review the local vault, repository, and branch, then link. The first sync starts only after this review.

On a new computer, choose **Open from GitHub**: select the account and repository first, then choose where to put the local vault. Signing in again with the same account keeps the existing destination.

#### How the sign-in works

The browser flow goes through the Margen authentication service in [`services/github-auth/`](../services/github-auth/README.md), because GitHub's code exchange needs the OAuth client secret, which never ships in the app. Desktop generates a PKCE verifier and sends only its S256 challenge; the service adds a single-use `state` to the GitHub authorization request. After you approve, desktop collects the result once, by proving it holds the verifier, from a handoff that expires within minutes and cannot be redeemed twice. Tokens never appear in a callback URL. Desktop then syncs directly with GitHub; vault data does not pass through the service.

The default service is `https://auth.margen.app`. `MARGEN_AUTH_SERVICE_URL` selects a different one at build time or in the environment, for example a staging deployment. Margen refuses a service URL that is not HTTPS, except `http://localhost` or `http://127.0.0.1` for local development.

#### Where credentials live

- The OAuth access token and refresh token are stored in the OS credential store: macOS Keychain, Linux Secret Service (through `secret-tool`), or Windows DPAPI. There is no plaintext fallback. If no credential store is available, sign-in fails and the token and Device Flow paths remain.
- `.app/local/github.toml` holds only the link: repository, branch, `auth_kind = "oauth_keyring"`, the GitHub `account_id`, and a `credential_ref` that names the keyring entry. It never contains an OAuth token. Older files without `auth_kind` are read as token connections.
- Before a request, Margen refreshes an access token that is about to expire. Refreshes are serialized, so two syncs never use the same refresh token twice, and a rotated access token and refresh token replace the stored pair together.
- If GitHub reports the grant expired or revoked, the panel shows **Reconnect**. Reconnecting to the same account, repository, and branch keeps pending edits and the sync baseline. Nothing is erased when a credential stops working.
- Switching accounts or changing the repository or branch is blocked while local edits are pending, so queued edits are never sent to a different repository. The panel asks you to sync or review them first, and continues only after an explicit confirmation.
- If a branch ruleset or branch protection rejects the ref update, the sync reports it as a ruleset block and leaves the local state unchanged. Margen does not probe with test writes or force-push. Pick another branch under **Advanced** or change the ruleset on GitHub.

A `repo` token cannot be exported through a [pairing QR code](web.md#pairing), because pairing refuses tokens that carry classic OAuth scopes. To use the vault on Margen Web, [sign in with GitHub there](web.md#direct-github-sign-in) instead.

### Fine-grained token or Device Flow

1. Use an existing private repository or create one on GitHub. Enter `owner/name` and the branch in Margen. Use the repository's default branch for an empty repository.
2. Create a fine-grained personal access token giving **Contents** read and write access to only that repository. Paste it into the token field and select **Sign in with token**. Only this kind of token can be paired with Margen Web; see the [web pairing flow](web.md#pairing).
3. Alternatively, install the [Margen GitHub App](https://github.com/apps/margen-notes/installations/new) and grant it access to the chosen repository. Back in Margen, select **Get a GitHub code**. Open [github.com/login/device](https://github.com/login/device), enter the code shown in Margen, and approve access. Margen checks the authorization in the background. If the code expires, request a new one. With expiring GitHub App tokens, sign in again when the token expires.

Margen checks access to the selected repository before saving the credential in `.app/local/github.toml`; these tokens are stored in that file. The sync planner excludes that directory. The Margen GitHub App's public client ID ships with the build. `MARGEN_GITHUB_APP_CLIENT_ID` can select a different GitHub App, and the legacy `MARGEN_GITHUB_CLIENT_ID` can select an OAuth App for Device Flow. Neither requires a client secret.

### During and after a sync

- Select **Sync now** to compare the vault with GitHub. The first sync can take several minutes. The panel shows the current step, including file counts during uploads and downloads. Closing the panel does not stop the sync. Desktop requests have a 10-second connection timeout and a 45-second timeout per request, not per sync batch.
- Check **Last result** for files sent or received and any conflict copies. Open a conflict copy from the panel to compare versions and choose which one to keep. Margen moves the other version to the vault trash. Sync again to send the resolution.
- **Local changes** counts files that differ from the last synced state. If files are still pending, check **Details from the last sync** for skipped files or warnings. Save any further edits, fix what the details report, and retry. For example, exclude files over 50 MiB in `.syncignore` if they should stay local.
- One sync runs at a time. A second press, a sign-out, or a target change is ignored while a batch is in flight.
- Every local write checks the blob the plan expected first, so an edit made during the sync aborts that path instead of losing it. A conflict that cannot be merged keeps the remote version as `<note> (conflict <YYYY-MM-DD>).md`; a remote deletion moves the local copy into `.trash/`.
- If the branch moved between the comparison and the batch, the sync stops before writing anything and asks for another run.
- Conflict copy names and the commit timestamp use UTC, because the app has no timezone database yet.
- `.app/study/reviews.jsonl` and `.app/study/exams.jsonl` reconcile at the event line level (deduplicated union; concurrent modifications never create conflict copies for JSONL study logs).
- After a successful sync, unreferenced blobs in `.app/cache/` are pruned automatically.
- The sync panel displays token pairing scope warnings, lets users create a new branch from the current remote head, and provides per-note commit history (`GitHub: Open note history`) with colored line diffs and `replace_if`-guarded restore.

## Push and pull

1. The desktop file watcher records pending changes and the last synced blob hash in `.app/local/sync-state.json`. The state is device-local and records the repository and branch; changing either invalidates the baseline. Base contents live in `.app/cache/`; neither reserved folder syncs. The reserved folders are matched at any depth, so a linked vault nested inside another one cannot upload its own credential. Plain Git does not honour these exclusions: if the vault is also a Git repository, add `.app/local/` and `.app/cache/` to its `.gitignore`.

- A public repository is refused by default, because notes are private. The panel offers an explicit confirmation per repository, stored in `.app/local/public-repositories.txt`.
2. A push starts after 30 seconds without edits, when closing the app, or on manual command. The delay is configurable. Send one commit per batch through the [Git Data API](https://docs.github.com/en/rest/git): create blobs, create the tree, create the commit, then update the ref. Mark the batch as synced only when GitHub accepts the ref update.
3. Update the [ref](https://docs.github.com/en/rest/git/refs#update-a-reference) without forcing it. If another device advanced the branch and GitHub rejects the update, read the ref again and reconcile before retrying.
4. Poll the ref every 60 seconds while the app has focus. If GitHub returns an ETag, reuse it with `If-None-Match`. An authenticated `304` does not count toward the primary rate limit. When the ref changes, compare trees and fetch only the blobs you need.

Desktop keeps working offline. Retain pending changes through a disconnect and retry when the network returns without blocking the editor. Show synced, uploading, offline, and conflict states.

## Conflicts and exclusions

- If both sides edited a note since its last synced version, try a line-based three-way merge. If it fails, keep the local note and save a remote copy, for example `note (conflict 2026-11-29).md`. Show both versions so the user can resolve the conflict without losing data. If either listing is incomplete, defer conflicts until a complete snapshot; a truncated tree can hide a file that the copy would replace.
- The study log needs [event-level reconciliation](study.md#persistence), not the merge used for notes. Define and test how to handle a deletion or rename concurrent with an edit.
- `.syncignore` follows `.gitignore` syntax. Malformed rules are skipped and reported, as Git does. Margen skips uploads over 50 MiB and lists the files in the result. It does not sync rebuildable indexes or credentials.
- P1 adds per-note version history with diffs and restore.

## Acceptance tests

Use a synthetic vault and a private test repository. Check the first commit, a batch of several notes, incremental pull between two devices, recovery after a network cut before the ref update, and a remote update during a push. Force conflicting edits and confirm both versions survive. Keep tokens and real notes out of logs and fixtures.

For **Sign in with GitHub**, also check declined consent, a cancelled or expired login, a replayed handoff, an organization that restricts OAuth Apps, a non-`main` default branch, **Open from GitHub** on a new computer, reconnecting after revocation with pending edits, and a ruleset-protected branch. Use a staging OAuth App and the staging service, not production credentials.
