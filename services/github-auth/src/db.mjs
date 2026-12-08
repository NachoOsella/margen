export function repository(db) {
  const prepare = (sql, ...args) => db.prepare(sql).bind(...args);
  const first = (sql, ...args) => prepare(sql, ...args).first();
  const run = (sql, ...args) => prepare(sql, ...args).run();

  return {
    async createAttempt({ state, client, verifierBlob, handoffId, handoffChallenge, browserChallenge, returnTo, expiresAt }) {
      const attempt = prepare(
        "INSERT INTO oauth_attempts VALUES (?, ?, ?, ?, ?, ?, ?)",
        state, client, verifierBlob, handoffId, browserChallenge, returnTo, expiresAt
      );
      if (!handoffId) return attempt.run();
      return db.batch([
        prepare("INSERT INTO desktop_handoffs VALUES (?, ?, 'pending', NULL, ?)", handoffId, handoffChallenge, expiresAt),
        attempt
      ]);
    },

    consumeAttempt: (state, proof, now) => first(
      `DELETE FROM oauth_attempts WHERE state = ? AND expires_at > ?
       AND (client = 'desktop' OR browser_challenge = ?) RETURNING *`, state, now, proof
    ),

    handoff: (id, now) => first("SELECT * FROM desktop_handoffs WHERE handoff_id = ? AND expires_at > ?", id, now),
    completeHandoff: (id, status, blob, now, expiresAt) => first(
      `UPDATE desktop_handoffs SET status = ?, token_blob = ?, expires_at = ?
       WHERE handoff_id = ? AND status = 'pending' AND expires_at > ? RETURNING handoff_id`,
      status, blob, expiresAt, id, now
    ),
    consumeHandoff: (id, challenge, now) => first(
      `DELETE FROM desktop_handoffs
       WHERE handoff_id = ? AND challenge = ? AND status <> 'pending' AND expires_at > ? RETURNING *`,
      id, challenge, now
    ),

    createSession({ id, user, blob, accessExpiresAt, expiresAt }, previousId) {
      const insert = prepare(
        `INSERT INTO web_sessions
         (session_id, user_id, user_login, user_name, token_blob, access_expires_at, expires_at,
          bound_repo, bound_repo_id, bound_branch)
         SELECT ?, ?, ?, ?, ?, ?, ?, prior.bound_repo, prior.bound_repo_id, prior.bound_branch
         FROM (SELECT 1) LEFT JOIN web_sessions AS prior ON prior.session_id = ? AND prior.user_id = ?`,
        id, user.id, user.login, user.name, blob, accessExpiresAt, expiresAt, previousId, user.id
      );
      if (!previousId) return insert.run();
      return db.batch([insert, prepare("DELETE FROM web_sessions WHERE session_id = ?", previousId)]);
    },

    session: id => first("SELECT * FROM web_sessions WHERE session_id = ?", id),
    deleteSession: id => run("DELETE FROM web_sessions WHERE session_id = ?", id),
    setTarget: (id, repo, repoId, branch, now) => first(
      `UPDATE web_sessions SET bound_repo = ?, bound_repo_id = ?, bound_branch = ?
       WHERE session_id = ? AND expired = 0 AND expires_at > ? RETURNING session_id`,
      repo, repoId, branch, id, now
    ),

    // Never reclaim an abandoned refresh lock to reuse a possibly rotated token.
    lockRefresh: (id, version, now, deadline) => first(
      `UPDATE web_sessions SET refresh_lock_until = ? WHERE session_id = ? AND token_version = ?
       AND expired = 0 AND expires_at > ? AND refresh_lock_until IS NULL RETURNING session_id`,
      deadline, id, version, now
    ),
    finishRefresh: (id, version, blob, accessExpiresAt, now) => first(
      `UPDATE web_sessions SET token_blob = ?, access_expires_at = ?, refresh_lock_until = NULL,
       token_version = token_version + 1 WHERE session_id = ? AND token_version = ?
       AND expired = 0 AND expires_at > ? AND refresh_lock_until > ? RETURNING *`,
      blob, accessExpiresAt, id, version, now, now
    ),
    expireSession: (id, version) => run(
      `UPDATE web_sessions SET expired = 1, token_blob = NULL, access_expires_at = NULL,
       refresh_lock_until = NULL WHERE session_id = ? AND token_version = ?`, id, version
    ),

    async prune(now) {
      for (const [table, key] of [["oauth_attempts", "state"], ["desktop_handoffs", "handoff_id"], ["web_sessions", "session_id"]]) {
        await run(
          "DELETE FROM " + table + " WHERE " + key + " IN (SELECT " + key +
          " FROM " + table + " WHERE expires_at <= ? ORDER BY expires_at LIMIT 1000)", now
        );
      }
    }
  };
}
