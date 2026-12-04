CREATE TABLE github_sessions (
  id TEXT PRIMARY KEY,
  credentials TEXT NOT NULL,
  access_until INTEGER NOT NULL,
  expires INTEGER NOT NULL,
  refreshing_until INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX github_sessions_expires ON github_sessions (expires);
