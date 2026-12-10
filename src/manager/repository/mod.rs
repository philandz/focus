//! All SQL of the focus service. Org data is always read with the org the caller was resolved
//! in (ADR-0001 §8); sessions are also filtered by their user.

use chrono::NaiveDate;
use sqlx::{MySqlPool, Row};

mod city;
pub use city::{BuildingRow, NewBuilding, Prefs};

#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub org_id: String,
    pub user_id: String,
    pub kind: String,
    pub planned_minutes: i32,
    pub started_at: i64,
    pub day: NaiveDate,
    pub paused_at: i64,
    pub paused_seconds: i64,
    pub ended_at: i64,
    pub status: String,
    pub task_id: Option<String>,
    pub label: String,
    pub note: String,
    /// Focus City (M6b): what the session builds, strict mode, why it ended.
    pub group_key: String,
    pub strict: bool,
    pub end_reason: String,
    /// Pauses taken (the city allows one per focus session).
    pub pauses: i32,
    /// False while the owner hasn't seen how a focus session ended.
    pub seen: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HabitRow {
    pub id: String,
    pub org_id: String,
    pub name: String,
    pub kind: String,
    pub period: String,
    pub target: i32,
    pub unit: String,
    pub color: String,
    pub icon: String,
    pub rest_weekdays: Vec<i32>,
    pub archived: bool,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckinRow {
    pub habit_id: String,
    pub day: NaiveDate,
    pub value: i32,
    pub note: String,
}

/// Seconds of focus per day.
#[derive(Debug, Clone, PartialEq)]
pub struct DaySum {
    pub day: NaiveDate,
    pub seconds: i64,
    pub sessions: i64,
}

const SESSION_COLS: &str = "id, org_id, user_id, kind, planned_minutes, started_at, day, \
     paused_at, paused_seconds, ended_at, status, task_id, label, note, group_key, strict, end_reason, pauses, seen";

const HABIT_COLS: &str = "id, org_id, name, kind, period, target, unit, color, icon, \
     rest_weekdays, archived, created_by, created_at, updated_at";

/// Counted seconds of a closed session, in SQL.
const SECONDS: &str = "GREATEST(ended_at - started_at - paused_seconds, 0)";

fn session_from_row(r: &sqlx::mysql::MySqlRow) -> Result<SessionRow, sqlx::Error> {
    Ok(SessionRow {
        id: r.try_get("id")?,
        org_id: r.try_get("org_id")?,
        user_id: r.try_get("user_id")?,
        kind: r.try_get("kind")?,
        planned_minutes: r.try_get("planned_minutes")?,
        started_at: r.try_get("started_at")?,
        day: r.try_get("day")?,
        paused_at: r.try_get("paused_at")?,
        paused_seconds: r.try_get("paused_seconds")?,
        ended_at: r.try_get("ended_at")?,
        status: r.try_get("status")?,
        task_id: r.try_get("task_id")?,
        label: r.try_get("label")?,
        note: r.try_get("note")?,
        group_key: r.try_get("group_key")?,
        strict: r.try_get::<bool, _>("strict")?,
        end_reason: r.try_get("end_reason")?,
        pauses: r.try_get("pauses")?,
        seen: r.try_get::<bool, _>("seen")?,
    })
}

fn habit_from_row(r: &sqlx::mysql::MySqlRow) -> Result<HabitRow, sqlx::Error> {
    let rest: String = r.try_get("rest_weekdays")?;
    Ok(HabitRow {
        id: r.try_get("id")?,
        org_id: r.try_get("org_id")?,
        name: r.try_get("name")?,
        kind: r.try_get("kind")?,
        period: r.try_get("period")?,
        target: r.try_get("target")?,
        unit: r.try_get("unit")?,
        color: r.try_get("color")?,
        icon: r.try_get("icon")?,
        rest_weekdays: rest
            .split(',')
            .filter_map(|d| d.trim().parse().ok())
            .collect(),
        archived: r.try_get::<bool, _>("archived")?,
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn join_days(days: &[i32]) -> String {
    days.iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// MySQL duplicate key (1062): here, a second open session for the user.
pub fn is_duplicate(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(d) if d.code().as_deref() == Some("23000"))
}

#[derive(Clone)]
pub struct FocusRepository {
    pool: MySqlPool,
}

impl FocusRepository {
    /// Connects and applies migrations (`./migrations`).
    pub async fn new(database_url: &str) -> anyhow::Result<Self> {
        let pool = MySqlPool::connect(database_url).await?;
        philand_storage::migrate::run_idempotent(&pool, "./migrations").await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: MySqlPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &MySqlPool {
        &self.pool
    }

    // -- sessions ----------------------------------------------------------------------------

    pub async fn insert_session(&self, s: &SessionRow) -> Result<(), sqlx::Error> {
        sqlx::query(&format!(
            "INSERT INTO focus_sessions ({SESSION_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ))
        .bind(&s.id)
        .bind(&s.org_id)
        .bind(&s.user_id)
        .bind(&s.kind)
        .bind(s.planned_minutes)
        .bind(s.started_at)
        .bind(s.day)
        .bind(s.paused_at)
        .bind(s.paused_seconds)
        .bind(s.ended_at)
        .bind(&s.status)
        .bind(&s.task_id)
        .bind(&s.label)
        .bind(&s.note)
        .bind(&s.group_key)
        .bind(s.strict)
        .bind(&s.end_reason)
        .bind(s.pauses)
        .bind(s.seen)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The user's running or paused session, in any org.
    pub async fn open_session(&self, user_id: &str) -> Result<Option<SessionRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {SESSION_COLS} FROM focus_sessions WHERE open_user = ?"
        ))
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| session_from_row(&r))
        .transpose()
    }

    pub async fn get_session(&self, id: &str) -> Result<Option<SessionRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {SESSION_COLS} FROM focus_sessions WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| session_from_row(&r))
        .transpose()
    }

    /// Writes the timer state of an open session. Returns false when it was closed meanwhile.
    pub async fn update_open_session(&self, s: &SessionRow) -> Result<bool, sqlx::Error> {
        let res = sqlx::query(
            "UPDATE focus_sessions SET paused_at = ?, paused_seconds = ?, ended_at = ?, status = ?, \
             note = ?, end_reason = ?, pauses = ?, seen = ? WHERE id = ? AND status IN ('running', 'paused')",
        )
        .bind(s.paused_at)
        .bind(s.paused_seconds)
        .bind(s.ended_at)
        .bind(&s.status)
        .bind(&s.note)
        .bind(&s.end_reason)
        .bind(s.pauses)
        .bind(s.seen)
        .bind(&s.id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    /// The user's latest focus session that closed after `since` and that they haven't seen.
    pub async fn unseen_session(
        &self,
        user_id: &str,
        since: i64,
    ) -> Result<Option<SessionRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {SESSION_COLS} FROM focus_sessions WHERE user_id = ? AND seen = 0 \
             AND kind = 'focus' AND status IN ('done', 'cancelled') AND ended_at >= ? \
             ORDER BY ended_at DESC LIMIT 1"
        ))
        .bind(user_id)
        .bind(since)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| session_from_row(&r))
        .transpose()
    }

    /// Marks a closed session, and any older unseen ones of the same person, as seen.
    pub async fn mark_seen(&self, user_id: &str, ended_at: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE focus_sessions SET seen = 1 WHERE user_id = ? AND seen = 0 \
             AND status IN ('done', 'cancelled') AND ended_at <= ?",
        )
        .bind(user_id)
        .bind(ended_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The note of a closed session.
    pub async fn set_note(&self, id: &str, note: &str) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE focus_sessions SET note = ? WHERE id = ?")
            .bind(note)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The user's sessions in an org started on `from..=to`, newest first.
    pub async fn list_sessions(
        &self,
        org_id: &str,
        user_id: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<SessionRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {SESSION_COLS} FROM focus_sessions WHERE org_id = ? AND user_id = ? \
             AND day BETWEEN ? AND ? ORDER BY started_at DESC LIMIT 2000"
        ))
        .bind(org_id)
        .bind(user_id)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(session_from_row)
        .collect()
    }

    /// Finished focus time per day of the user in an org.
    pub async fn focus_days(
        &self,
        org_id: &str,
        user_id: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<DaySum>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT day, CAST(SUM({SECONDS}) AS SIGNED) AS seconds, COUNT(*) AS sessions \
             FROM focus_sessions WHERE org_id = ? AND user_id = ? AND kind = 'focus' \
             AND status = 'done' AND day BETWEEN ? AND ? GROUP BY day ORDER BY day"
        ))
        .bind(org_id)
        .bind(user_id)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            Ok(DaySum {
                day: r.try_get("day")?,
                seconds: r.try_get("seconds")?,
                sessions: r.try_get("sessions")?,
            })
        })
        .collect()
    }

    // -- habits ------------------------------------------------------------------------------

    pub async fn insert_habit(&self, h: &HabitRow) -> Result<(), sqlx::Error> {
        sqlx::query(&format!(
            "INSERT INTO focus_habits ({HABIT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ))
        .bind(&h.id)
        .bind(&h.org_id)
        .bind(&h.name)
        .bind(&h.kind)
        .bind(&h.period)
        .bind(h.target)
        .bind(&h.unit)
        .bind(&h.color)
        .bind(&h.icon)
        .bind(join_days(&h.rest_weekdays))
        .bind(h.archived)
        .bind(&h.created_by)
        .bind(h.created_at)
        .bind(h.updated_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_habit(&self, h: &HabitRow) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE focus_habits SET name = ?, kind = ?, period = ?, target = ?, unit = ?, color = ?, \
             icon = ?, rest_weekdays = ?, archived = ?, updated_at = ? \
             WHERE id = ? AND org_id = ? AND deleted_at IS NULL",
        )
        .bind(&h.name)
        .bind(&h.kind)
        .bind(&h.period)
        .bind(h.target)
        .bind(&h.unit)
        .bind(&h.color)
        .bind(&h.icon)
        .bind(join_days(&h.rest_weekdays))
        .bind(h.archived)
        .bind(h.updated_at)
        .bind(&h.id)
        .bind(&h.org_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_habit(
        &self,
        org_id: &str,
        id: &str,
        now: i64,
    ) -> Result<bool, sqlx::Error> {
        let res = sqlx::query(
            "UPDATE focus_habits SET deleted_at = ? WHERE id = ? AND org_id = ? AND deleted_at IS NULL",
        )
        .bind(now)
        .bind(id)
        .bind(org_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    /// A live habit by id; the caller then resolves its org for the user.
    pub async fn get_habit(&self, id: &str) -> Result<Option<HabitRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {HABIT_COLS} FROM focus_habits WHERE id = ? AND deleted_at IS NULL"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .map(|r| habit_from_row(&r))
        .transpose()
    }

    pub async fn list_habits(
        &self,
        org_id: &str,
        include_archived: bool,
    ) -> Result<Vec<HabitRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {HABIT_COLS} FROM focus_habits WHERE org_id = ? AND deleted_at IS NULL \
             AND (? OR archived = 0) ORDER BY archived, created_at"
        ))
        .bind(org_id)
        .bind(include_archived)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(habit_from_row)
        .collect()
    }

    /// Check-ins of the habits on `from..=to`, oldest first.
    pub async fn checkins(
        &self,
        habit_ids: &[String],
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<CheckinRow>, sqlx::Error> {
        if habit_ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; habit_ids.len()].join(", ");
        let sql = format!(
            "SELECT habit_id, day, value, note FROM focus_checkins WHERE habit_id IN ({marks}) \
             AND day BETWEEN ? AND ? ORDER BY day"
        );
        let mut q = sqlx::query(&sql);
        for id in habit_ids {
            q = q.bind(id);
        }
        q.bind(from)
            .bind(to)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| {
                Ok(CheckinRow {
                    habit_id: r.try_get("habit_id")?,
                    day: r.try_get("day")?,
                    value: r.try_get("value")?,
                    note: r.try_get("note")?,
                })
            })
            .collect()
    }

    /// Sets a day's value; 0 removes the day.
    pub async fn set_checkin(
        &self,
        habit_id: &str,
        day: NaiveDate,
        value: i32,
        note: &str,
        user_id: &str,
        now: i64,
    ) -> Result<(), sqlx::Error> {
        if value == 0 && note.is_empty() {
            sqlx::query("DELETE FROM focus_checkins WHERE habit_id = ? AND day = ?")
                .bind(habit_id)
                .bind(day)
                .execute(&self.pool)
                .await?;
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO focus_checkins (habit_id, day, value, note, user_id, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE value = VALUES(value), \
             note = VALUES(note), user_id = VALUES(user_id), updated_at = VALUES(updated_at)",
        )
        .bind(habit_id)
        .bind(day)
        .bind(value)
        .bind(note)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
