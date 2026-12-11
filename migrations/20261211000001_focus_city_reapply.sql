-- Focus City (Life OS M6b): re-applyable version of 20261203000001_focus_city.sql.
--
-- The original migration ends with a plain `ALTER TABLE focus_sessions ADD COLUMN ...`,
-- which is not re-runnable: once the columns exist the statement fails with
-- "Duplicate column name" (1060). `run_idempotent` swallows that error, so the
-- migration was never recorded in `_sqlx_migrations` and was retried (and failed)
-- on every service start.
--
-- This file adds each column only when it is missing, so it succeeds whether the
-- columns are already there or not. The DDL is identical to the original; only
-- the "add if missing" logic is new.
-- Pattern follows budget's 20261024000001_budget_period.sql.

SET @dbname = DATABASE();

-- The three tables of the city migration, in case they are missing entirely.
CREATE TABLE IF NOT EXISTS focus_buildings (
    id           VARCHAR(36)  NOT NULL PRIMARY KEY,
    org_id       VARCHAR(36)  NOT NULL,
    user_id      VARCHAR(36)  NOT NULL,
    session_id   VARCHAR(36)  NULL,
    template_key VARCHAR(40)  NOT NULL,
    group_key    VARCHAR(20)  NOT NULL,
    tier         TINYINT      NOT NULL,
    seed         INT UNSIGNED NOT NULL,
    catalog_ver  SMALLINT     NOT NULL,
    plot_x       INT          NOT NULL,
    plot_y       INT          NOT NULL,
    width        TINYINT      NOT NULL,
    depth        TINYINT      NOT NULL,
    minutes      INT          NOT NULL,
    built_at     BIGINT       NOT NULL,
    day          DATE         NOT NULL,
    deleted_at   BIGINT       NULL,
    UNIQUE KEY uq_focus_buildings_session (session_id),
    INDEX idx_focus_buildings_city (org_id, user_id, deleted_at),
    INDEX idx_focus_buildings_day (org_id, user_id, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS focus_plots (
    org_id      VARCHAR(36) NOT NULL,
    user_id     VARCHAR(36) NOT NULL,
    x           INT         NOT NULL,
    y           INT         NOT NULL,
    building_id VARCHAR(36) NOT NULL,
    PRIMARY KEY (org_id, user_id, x, y),
    INDEX idx_focus_plots_building (building_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS focus_prefs (
    user_id       VARCHAR(36) NOT NULL PRIMARY KEY,
    strict_mode   TINYINT(1)  NOT NULL DEFAULT 0,
    default_group VARCHAR(20) NOT NULL DEFAULT 'home',
    updated_at    BIGINT      NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

-- focus_sessions.group_key
SET @columnname := 'group_key';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN group_key VARCHAR(20) NOT NULL DEFAULT ''home''',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- focus_sessions.strict
SET @columnname := 'strict';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN strict TINYINT(1) NOT NULL DEFAULT 0',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- focus_sessions.end_reason
SET @columnname := 'end_reason';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN end_reason VARCHAR(12) NOT NULL DEFAULT ''''',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- The index of 20261203100001_focus_session_seen.sql, added the same way:
-- CREATE INDEX is not re-runnable either.
SET @has_index := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.STATISTICS
                   WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                     AND INDEX_NAME = 'idx_focus_sessions_unseen');
SET @sql := IF(@has_index = 0,
               'CREATE INDEX idx_focus_sessions_unseen ON focus_sessions (user_id, seen, ended_at)',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- focus_sessions.pauses (from 20261203100001)
SET @columnname := 'pauses';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN pauses INT NOT NULL DEFAULT 0',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;

-- focus_sessions.seen (from 20261203100001)
SET @columnname := 'seen';
SET @has_column := (SELECT COUNT(*) FROM INFORMATION_SCHEMA.COLUMNS
                    WHERE TABLE_SCHEMA = @dbname AND TABLE_NAME = 'focus_sessions'
                      AND COLUMN_NAME = @columnname);
SET @sql := IF(@has_column = 0,
               'ALTER TABLE focus_sessions ADD COLUMN seen TINYINT(1) NOT NULL DEFAULT 1',
               'SELECT 1');
PREPARE stmt FROM @sql; EXECUTE stmt; DEALLOCATE PREPARE stmt;
