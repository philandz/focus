-- Focus City polish: the pause limit counts pauses, and a focus session that ended while its owner
-- wasn't watching is shown to them once ("seen"). Sessions from before this are treated as seen.
--
-- Idempotent: the columns are added only when missing and the index is created only when absent,
-- so a re-run does not fail with "Duplicate column name" (1060) or "Duplicate key name" (1061).
-- Pattern follows budget's 20261024000001_budget_period.sql.

SET @dbname = DATABASE();

-- focus_sessions.pauses
SET @columnname := 'pauses';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN pauses INT NOT NULL DEFAULT 0',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- focus_sessions.seen
SET @columnname := 'seen';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN seen TINYINT(1) NOT NULL DEFAULT 1',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

SET @has_index := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.STATISTICS
                   WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                     AND INDEX_NAME = 'idx_focus_sessions_unseen');
SET @sql := IF(@has_index = 0,
               'CREATE INDEX idx_focus_sessions_unseen ON focus_sessions (user_id, seen, ended_at)',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;
