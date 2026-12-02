-- Focus (Life OS M6): pomodoro sessions, habits and their check-ins. ADR-0001 (org = workspace).

CREATE TABLE IF NOT EXISTS focus_sessions (
    id              VARCHAR(36)  NOT NULL PRIMARY KEY,
    org_id          VARCHAR(36)  NOT NULL,
    user_id         VARCHAR(36)  NOT NULL,
    kind            VARCHAR(12)  NOT NULL,                 -- focus | short_break | long_break
    planned_minutes INT          NOT NULL,
    started_at      BIGINT       NOT NULL,
    day             DATE         NOT NULL,                 -- started_at in Asia/Ho_Chi_Minh
    paused_at       BIGINT       NOT NULL DEFAULT 0,
    paused_seconds  BIGINT       NOT NULL DEFAULT 0,
    ended_at        BIGINT       NOT NULL DEFAULT 0,
    status          VARCHAR(10)  NOT NULL,                 -- running | paused | done | cancelled
    task_id         VARCHAR(36)  NULL,
    label           VARCHAR(200) NOT NULL DEFAULT '',
    note            VARCHAR(1000) NOT NULL DEFAULT '',
    -- At most one open session per user, whatever the org (set only while running or paused).
    open_user       VARCHAR(36)  AS (IF(status IN ('running', 'paused'), user_id, NULL)) STORED,
    UNIQUE KEY uq_focus_sessions_open (open_user),
    INDEX idx_focus_sessions_user_day (org_id, user_id, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS focus_habits (
    id            VARCHAR(36)  NOT NULL PRIMARY KEY,
    org_id        VARCHAR(36)  NOT NULL,
    name          VARCHAR(120) NOT NULL,
    kind          VARCHAR(10)  NOT NULL,                   -- check | count | duration
    period        VARCHAR(5)   NOT NULL,                   -- day | week
    target        INT          NOT NULL,
    unit          VARCHAR(20)  NOT NULL DEFAULT '',
    color         VARCHAR(7)   NOT NULL DEFAULT '',
    icon          VARCHAR(40)  NOT NULL DEFAULT '',
    rest_weekdays VARCHAR(20)  NOT NULL DEFAULT '',        -- "0,6"
    archived      TINYINT(1)   NOT NULL DEFAULT 0,
    created_by    VARCHAR(36)  NOT NULL,
    created_at    BIGINT       NOT NULL,
    updated_at    BIGINT       NOT NULL,
    deleted_at    BIGINT       NULL,
    INDEX idx_focus_habits_org (org_id, deleted_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS focus_checkins (
    habit_id   VARCHAR(36)  NOT NULL,
    day        DATE         NOT NULL,
    value      INT          NOT NULL,
    note       VARCHAR(500) NOT NULL DEFAULT '',
    user_id    VARCHAR(36)  NOT NULL,                      -- who recorded it
    updated_at BIGINT       NOT NULL,
    PRIMARY KEY (habit_id, day)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
