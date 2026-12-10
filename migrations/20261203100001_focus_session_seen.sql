-- Focus City polish: the pause limit counts pauses, and a focus session that ended while its owner
-- wasn't watching is shown to them once ("seen"). Sessions from before this are treated as seen.
ALTER TABLE focus_sessions
    ADD COLUMN pauses INT NOT NULL DEFAULT 0,
    ADD COLUMN seen   TINYINT(1) NOT NULL DEFAULT 1;

CREATE INDEX idx_focus_sessions_unseen ON focus_sessions (user_id, seen, ended_at);
