//! SQL for Focus City (Life OS M6b): buildings, the lots they cover, per-person settings.

use std::collections::HashSet;

use chrono::NaiveDate;
use sqlx::{MySql, Row, Transaction};

use super::{is_duplicate, FocusRepository, SessionRow};
use crate::manager::biz::city;

/// What a closing session should leave; where it stands is chosen in the transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBuilding {
    pub template_key: String,
    pub group_key: String,
    pub tier: i32,
    pub seed: u32,
    pub catalog_ver: i32,
    pub width: i32,
    pub depth: i32,
    pub minutes: i32,
    pub built_at: i64,
    pub day: NaiveDate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BuildingRow {
    pub id: String,
    pub org_id: String,
    pub user_id: String,
    pub session_id: Option<String>,
    pub template_key: String,
    pub group_key: String,
    pub tier: i32,
    pub seed: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub depth: i32,
    pub minutes: i32,
    pub built_at: i64,
    pub day: NaiveDate,
    /// From the session (read).
    pub label: String,
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub strict_mode: bool,
    pub default_group: String,
}

const B_COLS: &str =
    "b.id, b.org_id, b.user_id, b.session_id, b.template_key, b.group_key, b.tier, \
     b.seed, b.plot_x, b.plot_y, b.width, b.depth, b.minutes, b.built_at, b.day, \
     COALESCE(s.label, '') AS label, COALESCE(s.task_id, '') AS task_id";
const B_FROM: &str = "focus_buildings b LEFT JOIN focus_sessions s ON s.id = b.session_id";

fn building_from_row(r: &sqlx::mysql::MySqlRow) -> Result<BuildingRow, sqlx::Error> {
    Ok(BuildingRow {
        id: r.try_get("id")?,
        org_id: r.try_get("org_id")?,
        user_id: r.try_get("user_id")?,
        session_id: r.try_get("session_id")?,
        template_key: r.try_get("template_key")?,
        group_key: r.try_get("group_key")?,
        tier: r.try_get::<i8, _>("tier")? as i32,
        seed: r.try_get("seed")?,
        x: r.try_get("plot_x")?,
        y: r.try_get("plot_y")?,
        width: r.try_get::<i8, _>("width")? as i32,
        depth: r.try_get::<i8, _>("depth")? as i32,
        minutes: r.try_get("minutes")?,
        built_at: r.try_get("built_at")?,
        day: r.try_get("day")?,
        label: r.try_get("label")?,
        task_id: r.try_get("task_id")?,
    })
}

/// The user's taken lots, locked for the rest of the transaction (so two closings queue up).
async fn occupied(
    tx: &mut Transaction<'_, MySql>,
    org_id: &str,
    user_id: &str,
) -> Result<HashSet<(i32, i32)>, sqlx::Error> {
    sqlx::query("SELECT x, y FROM focus_plots WHERE org_id = ? AND user_id = ? FOR UPDATE")
        .bind(org_id)
        .bind(user_id)
        .fetch_all(&mut **tx)
        .await?
        .iter()
        .map(|r| Ok((r.try_get("x")?, r.try_get("y")?)))
        .collect::<Result<HashSet<_>, sqlx::Error>>()
}

async fn take_lots(tx: &mut Transaction<'_, MySql>, b: &BuildingRow) -> Result<(), sqlx::Error> {
    for (x, y) in city::cells(b.x, b.y, b.width, b.depth) {
        sqlx::query(
            "INSERT INTO focus_plots (org_id, user_id, x, y, building_id) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&b.org_id)
        .bind(&b.user_id)
        .bind(x)
        .bind(y)
        .bind(&b.id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

impl FocusRepository {
    /// Closes (or pauses/resumes) an open session and, when `building` is given, puts it on the
    /// first free lot — all in one transaction. `Ok(None)`: the session was no longer open.
    pub async fn close_session(
        &self,
        s: &SessionRow,
        building: Option<&NewBuilding>,
    ) -> Result<Option<Option<BuildingRow>>, sqlx::Error> {
        for _ in 0..8 {
            let mut tx = self.pool().begin().await?;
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
            .execute(&mut *tx)
            .await?;
            if res.rows_affected() != 1 {
                tx.rollback().await?;
                return Ok(None);
            }
            let Some(nb) = building else {
                tx.commit().await?;
                return Ok(Some(None));
            };
            let taken = occupied(&mut tx, &s.org_id, &s.user_id).await?;
            let (x, y) = city::allocate(&taken, nb.width, nb.depth);
            let b = BuildingRow {
                id: uuid::Uuid::new_v4().to_string(),
                org_id: s.org_id.clone(),
                user_id: s.user_id.clone(),
                session_id: Some(s.id.clone()),
                template_key: nb.template_key.clone(),
                group_key: nb.group_key.clone(),
                tier: nb.tier,
                seed: nb.seed,
                x,
                y,
                width: nb.width,
                depth: nb.depth,
                minutes: nb.minutes,
                built_at: nb.built_at,
                day: nb.day,
                label: s.label.clone(),
                task_id: s.task_id.clone().unwrap_or_default(),
            };
            let inserted = async {
                sqlx::query(
                    "INSERT INTO focus_buildings (id, org_id, user_id, session_id, template_key, group_key, \
                     tier, seed, catalog_ver, plot_x, plot_y, width, depth, minutes, built_at, day) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&b.id)
                .bind(&b.org_id)
                .bind(&b.user_id)
                .bind(&b.session_id)
                .bind(&b.template_key)
                .bind(&b.group_key)
                .bind(b.tier)
                .bind(b.seed)
                .bind(nb.catalog_ver)
                .bind(b.x)
                .bind(b.y)
                .bind(b.width)
                .bind(b.depth)
                .bind(b.minutes)
                .bind(b.built_at)
                .bind(b.day)
                .execute(&mut *tx)
                .await?;
                take_lots(&mut tx, &b).await
            }
            .await;
            match inserted {
                Ok(()) => {
                    tx.commit().await?;
                    return Ok(Some(Some(b)));
                }
                // A lot taken in between (or by a backfill): try again from the top.
                Err(e) if is_duplicate(&e) => {
                    tx.rollback().await?;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Err(sqlx::Error::Protocol("no free lot after retries".into()))
    }

    /// Builds for a session already closed (the backfill). `Ok(None)` when it has one already.
    pub async fn add_building_for_closed(
        &self,
        s: &SessionRow,
        nb: &NewBuilding,
    ) -> Result<Option<BuildingRow>, sqlx::Error> {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM focus_buildings WHERE session_id = ?")
                .bind(&s.id)
                .fetch_optional(self.pool())
                .await?;
        if exists.is_some() {
            return Ok(None);
        }
        let mut tx = self.pool().begin().await?;
        let taken = occupied(&mut tx, &s.org_id, &s.user_id).await?;
        let (x, y) = city::allocate(&taken, nb.width, nb.depth);
        let b = BuildingRow {
            id: uuid::Uuid::new_v4().to_string(),
            org_id: s.org_id.clone(),
            user_id: s.user_id.clone(),
            session_id: Some(s.id.clone()),
            template_key: nb.template_key.clone(),
            group_key: nb.group_key.clone(),
            tier: nb.tier,
            seed: nb.seed,
            x,
            y,
            width: nb.width,
            depth: nb.depth,
            minutes: nb.minutes,
            built_at: nb.built_at,
            day: nb.day,
            label: s.label.clone(),
            task_id: s.task_id.clone().unwrap_or_default(),
        };
        sqlx::query(
            "INSERT INTO focus_buildings (id, org_id, user_id, session_id, template_key, group_key, \
             tier, seed, catalog_ver, plot_x, plot_y, width, depth, minutes, built_at, day) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&b.id)
        .bind(&b.org_id)
        .bind(&b.user_id)
        .bind(&b.session_id)
        .bind(&b.template_key)
        .bind(&b.group_key)
        .bind(b.tier)
        .bind(b.seed)
        .bind(nb.catalog_ver)
        .bind(b.x)
        .bind(b.y)
        .bind(b.width)
        .bind(b.depth)
        .bind(b.minutes)
        .bind(b.built_at)
        .bind(b.day)
        .execute(&mut *tx)
        .await?;
        take_lots(&mut tx, &b).await?;
        tx.commit().await?;
        Ok(Some(b))
    }

    /// Finished focus minutes of a user in an org (unlocks).
    pub async fn total_focus_minutes(
        &self,
        org_id: &str,
        user_id: &str,
    ) -> Result<i32, sqlx::Error> {
        let secs: Option<i64> = sqlx::query_scalar(
            "SELECT CAST(SUM(GREATEST(ended_at - started_at - paused_seconds, 0)) AS SIGNED) \
             FROM focus_sessions WHERE org_id = ? AND user_id = ? AND kind = 'focus' AND status = 'done'",
        )
        .bind(org_id)
        .bind(user_id)
        .fetch_one(self.pool())
        .await?;
        Ok((secs.unwrap_or(0) / 60) as i32)
    }

    /// A user's buildings in an org, oldest first; with dates, only those built on `from..=to`.
    pub async fn list_buildings(
        &self,
        org_id: &str,
        user_id: &str,
        window: Option<(NaiveDate, NaiveDate)>,
    ) -> Result<Vec<BuildingRow>, sqlx::Error> {
        let mut sql = format!(
            "SELECT {B_COLS} FROM {B_FROM} WHERE b.org_id = ? AND b.user_id = ? AND b.deleted_at IS NULL"
        );
        if window.is_some() {
            sql.push_str(" AND b.day BETWEEN ? AND ?");
        }
        sql.push_str(" ORDER BY b.built_at LIMIT 5000");
        let mut q = sqlx::query(&sql).bind(org_id).bind(user_id);
        if let Some((f, t)) = window {
            q = q.bind(f).bind(t);
        }
        q.fetch_all(self.pool())
            .await?
            .iter()
            .map(building_from_row)
            .collect()
    }

    pub async fn get_building(&self, id: &str) -> Result<Option<BuildingRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {B_COLS} FROM {B_FROM} WHERE b.id = ? AND b.deleted_at IS NULL"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?
        .map(|r| building_from_row(&r))
        .transpose()
    }

    pub async fn building_of_session(
        &self,
        session_id: &str,
    ) -> Result<Option<BuildingRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {B_COLS} FROM {B_FROM} WHERE b.session_id = ? AND b.deleted_at IS NULL"
        ))
        .bind(session_id)
        .fetch_optional(self.pool())
        .await?
        .map(|r| building_from_row(&r))
        .transpose()
    }

    /// Moves a building to (x, y) when the lots there are free. False when they are not.
    pub async fn move_building(
        &self,
        b: &BuildingRow,
        x: i32,
        y: i32,
    ) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool().begin().await?;
        let mut taken = occupied(&mut tx, &b.org_id, &b.user_id).await?;
        for c in city::cells(b.x, b.y, b.width, b.depth) {
            taken.remove(&c);
        }
        if !city::fits(&taken, x, y, b.width, b.depth) {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query("DELETE FROM focus_plots WHERE building_id = ?")
            .bind(&b.id)
            .execute(&mut *tx)
            .await?;
        let moved = BuildingRow { x, y, ..b.clone() };
        take_lots(&mut tx, &moved).await?;
        sqlx::query("UPDATE focus_buildings SET plot_x = ?, plot_y = ? WHERE id = ?")
            .bind(x)
            .bind(y)
            .bind(&b.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Removes a building and frees its lots.
    pub async fn clear_building(&self, id: &str, now: i64) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool().begin().await?;
        sqlx::query("DELETE FROM focus_plots WHERE building_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let res = sqlx::query(
            "UPDATE focus_buildings SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn prefs(&self, user_id: &str) -> Result<Prefs, sqlx::Error> {
        Ok(
            sqlx::query("SELECT strict_mode, default_group FROM focus_prefs WHERE user_id = ?")
                .bind(user_id)
                .fetch_optional(self.pool())
                .await?
                .map(|r| -> Result<Prefs, sqlx::Error> {
                    Ok(Prefs {
                        strict_mode: r.try_get::<bool, _>("strict_mode")?,
                        default_group: r.try_get("default_group")?,
                    })
                })
                .transpose()?
                .unwrap_or(Prefs {
                    strict_mode: false,
                    default_group: "home".into(),
                }),
        )
    }

    pub async fn save_prefs(&self, user_id: &str, p: &Prefs, now: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO focus_prefs (user_id, strict_mode, default_group, updated_at) VALUES (?, ?, ?, ?) \
             ON DUPLICATE KEY UPDATE strict_mode = VALUES(strict_mode), default_group = VALUES(default_group), \
             updated_at = VALUES(updated_at)",
        )
        .bind(user_id)
        .bind(p.strict_mode)
        .bind(&p.default_group)
        .bind(now)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Closed focus sessions with no building yet, started after `after` (a cursor), oldest
    /// first (the backfill).
    pub async fn sessions_without_building(
        &self,
        after: i64,
        limit: i64,
    ) -> Result<Vec<SessionRow>, sqlx::Error> {
        sqlx::query(&format!(
            "SELECT {} FROM focus_sessions s WHERE s.kind = 'focus' AND s.status IN ('done', 'cancelled') \
             AND s.started_at > ? \
             AND NOT EXISTS (SELECT 1 FROM focus_buildings b WHERE b.session_id = s.id) \
             ORDER BY s.started_at LIMIT ?",
            super::SESSION_COLS
                .split(", ")
                .map(|c| format!("s.{}", c.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        ))
        .bind(after)
        .bind(limit)
        .fetch_all(self.pool())
        .await?
        .iter()
        .map(super::session_from_row)
        .collect()
    }
}
