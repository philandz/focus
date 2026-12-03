//! Repository rows ↔ proto messages.

use chrono::NaiveDate;

use crate::manager::biz::city;
use crate::manager::biz::timer::SessionTimes;
use crate::manager::repository::{BuildingRow, CheckinRow, HabitRow, SessionRow};
use crate::pb::service::focus as pb;

pub fn fmt_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// `limited`: the city's pause limit applies (city on, focus session).
pub fn session_to_pb(s: &SessionRow, now: i64, limited: bool) -> pb::Session {
    let t = SessionTimes {
        planned_minutes: s.planned_minutes,
        started_at: s.started_at,
        paused_at: s.paused_at,
        paused_seconds: s.paused_seconds,
        ended_at: s.ended_at,
    };
    pb::Session {
        id: s.id.clone(),
        org_id: s.org_id.clone(),
        user_id: s.user_id.clone(),
        kind: s.kind.clone(),
        planned_minutes: s.planned_minutes,
        started_at: s.started_at,
        paused_at: s.paused_at,
        paused_seconds: s.paused_seconds,
        ended_at: s.ended_at,
        status: s.status.clone(),
        task_id: s.task_id.clone().unwrap_or_default(),
        label: s.label.clone(),
        note: s.note.clone(),
        elapsed_seconds: t.elapsed(now),
        remaining_seconds: t.remaining(now),
        server_now: now,
        group_key: s.group_key.clone(),
        strict: s.strict,
        end_reason: s.end_reason.clone(),
        building: None,
        pauses_left: if limited {
            (city::MAX_PAUSES - s.pauses).max(0)
        } else {
            -1
        },
        pause_resumes_at: if limited && s.paused_at > 0 {
            s.paused_at + city::MAX_PAUSE_SECONDS
        } else {
            0
        },
    }
}

pub fn building_to_pb(b: &BuildingRow) -> pb::Building {
    pb::Building {
        id: b.id.clone(),
        org_id: b.org_id.clone(),
        user_id: b.user_id.clone(),
        session_id: b.session_id.clone().unwrap_or_default(),
        template_key: b.template_key.clone(),
        group_key: b.group_key.clone(),
        tier: b.tier,
        seed: b.seed,
        x: b.x,
        y: b.y,
        width: b.width,
        depth: b.depth,
        minutes: b.minutes,
        built_at: b.built_at,
        date: fmt_date(b.day),
        label: b.label.clone(),
        task_id: b.task_id.clone(),
    }
}

/// Values computed for today (see `biz::habits::summarize`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HabitSummary {
    pub today_value: i32,
    pub period_value: i32,
    pub period_done: bool,
    pub streak: i32,
    pub best_streak: i32,
    pub last7: Vec<i32>,
}

pub fn habit_to_pb(h: &HabitRow, s: &HabitSummary) -> pb::Habit {
    pb::Habit {
        id: h.id.clone(),
        org_id: h.org_id.clone(),
        name: h.name.clone(),
        kind: h.kind.clone(),
        period: h.period.clone(),
        target: h.target,
        unit: h.unit.clone(),
        color: h.color.clone(),
        icon: h.icon.clone(),
        rest_weekdays: h.rest_weekdays.clone(),
        archived: h.archived,
        created_by: h.created_by.clone(),
        created_at: h.created_at,
        updated_at: h.updated_at,
        today_value: s.today_value,
        period_value: s.period_value,
        period_done: s.period_done,
        streak: s.streak,
        best_streak: s.best_streak,
        last7: s.last7.clone(),
    }
}

pub fn checkin_to_pb(c: &CheckinRow) -> pb::Checkin {
    pb::Checkin {
        date: fmt_date(c.day),
        value: c.value,
        note: c.note.clone(),
    }
}
