-- Focus City (Life OS M6b): the building (or ruin) each focus session leaves, the lots they stand
-- on, and per-person settings.
--
-- Idempotent: each column is added only when it is missing, and the index is created only when it
-- is absent. A plain `ALTER TABLE ... ADD COLUMN` is not re-runnable: once the columns exist the
-- statement fails with "Duplicate column name" (1060), which `run_idempotent` swallows — and because
-- sqlx aborts the whole migration set at that point, the versions after it never get recorded.
-- Pattern follows budget's 20261024000001_budget_period.sql.

CREATE TABLE IF NOT EXISTS focus_buildings (
    id           VARCHAR(36)  NOT NULL PRIMARY KEY,
    org_id       VARCHAR(36)  NOT NULL,
    user_id      VARCHAR(36)  NOT NULL,
    session_id   VARCHAR(36)  NULL,
    template_key VARCHAR(40)  NOT NULL,             -- catalog key, or 'ruin'
    group_key    VARCHAR(20)  NOT NULL,
    tier         TINYINT      NOT NULL,             -- 0 = ruin
    seed         INT UNSIGNED NOT NULL,
    catalog_ver  SMALLINT     NOT NULL,
    plot_x       INT          NOT NULL,
    plot_y       INT          NOT NULL,
    width        TINYINT      NOT NULL,
    depth        TINYINT      NOT NULL,
    minutes      INT          NOT NULL,             -- focus minutes the session ran
    built_at     BIGINT       NOT NULL,
    day          DATE         NOT NULL,             -- built_at in Asia/Ho_Chi_Minh
    deleted_at   BIGINT       NULL,
    UNIQUE KEY uq_focus_buildings_session (session_id),
    INDEX idx_focus_buildings_city (org_id, user_id, deleted_at),
    INDEX idx_focus_buildings_day (org_id, user_id, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

-- One row per covered lot: the primary key stops two buildings sharing a lot.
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

SET @dbname = DATABASE();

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
