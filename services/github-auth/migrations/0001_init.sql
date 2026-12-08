CREATE TABLE desktop_handoffs (
    handoff_id TEXT PRIMARY KEY NOT NULL,
    challenge TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'declined')),
    token_blob TEXT,
    expires_at INTEGER NOT NULL,
    CHECK ((status = 'ready') = (token_blob IS NOT NULL))
) STRICT;
CREATE INDEX desktop_handoffs_expiry ON desktop_handoffs (expires_at);

CREATE TABLE oauth_attempts (
    state TEXT PRIMARY KEY NOT NULL,
    client TEXT NOT NULL CHECK (client IN ('desktop', 'web')),
    verifier_blob TEXT NOT NULL,
    handoff_id TEXT REFERENCES desktop_handoffs (handoff_id) ON DELETE CASCADE,
    browser_challenge TEXT,
    return_to TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    CHECK ((client = 'desktop') = (handoff_id IS NOT NULL)),
    CHECK ((client = 'web') = (browser_challenge IS NOT NULL))
) STRICT;
CREATE INDEX oauth_attempts_expiry ON oauth_attempts (expires_at);
CREATE INDEX oauth_attempts_handoff ON oauth_attempts (handoff_id);

CREATE TABLE web_sessions (
    session_id TEXT PRIMARY KEY NOT NULL,
    user_id INTEGER NOT NULL,
    user_login TEXT NOT NULL,
    user_name TEXT,
    bound_repo TEXT,
    bound_repo_id INTEGER,
    bound_branch TEXT,
    token_blob TEXT,
    access_expires_at INTEGER,
    expires_at INTEGER NOT NULL,
    expired INTEGER NOT NULL DEFAULT 0 CHECK (expired IN (0, 1)),
    token_version INTEGER NOT NULL DEFAULT 0,
    refresh_lock_until INTEGER,
    CHECK ((expired = 0) = (token_blob IS NOT NULL))
) STRICT;
CREATE INDEX web_sessions_expiry ON web_sessions (expires_at);
