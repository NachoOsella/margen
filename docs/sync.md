# GitHub sync

Each vault can connect to a private GitHub repository and choose a branch. The default is `main`. Margen uses the REST API and does not need Git installed. The vault repository is separate from the public code repository.

## Connecting

1. In desktop Margen, open the folder you want to sync. You can browse for a folder, enter its path, or select a recent vault. Open **GitHub sync** from the ribbon or command palette.
2. Use an existing private repository or create one on GitHub. Enter `owner/name` and the branch in Margen. Use the repository's default branch for an empty repository.
3. Install the [Margen GitHub App](https://github.com/apps/margen-notes/installations/new) and grant it access to the chosen repository. Back in Margen, select **Get a GitHub code**. Open [github.com/login/device](https://github.com/login/device), enter the code shown in Margen, and approve access. Margen checks the authorization in the background. If the code expires, request a new one.

To skip the GitHub App, create a fine-grained personal access token giving **Contents** read and write access to only that repository. Paste it into the token field and select **Sign in with token**. For browser setup, follow the [web pairing flow](web.md#pairing).

Margen checks access to the selected repository before saving the credential in `.app/local/github.toml`. The sync planner excludes that directory. The Margen GitHub App's public client ID ships with the build. `MARGEN_GITHUB_APP_CLIENT_ID` can select a different GitHub App, and the legacy `MARGEN_GITHUB_CLIENT_ID` can select an OAuth App. Neither requires a client secret.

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
