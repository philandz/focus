//! Habit goals and streaks (Life OS M6). Pure: no IO.
//!
//! Streaks don't punish: rest weekdays are skipped, and the period still in progress never breaks
//! a streak — it only adds to it once met.

use std::collections::HashMap;

use chrono::{Datelike, Duration, NaiveDate};
use tonic::Status;

use super::{day_of, db_err, FocusBiz, Scope};
use crate::converters::{checkin_to_pb, habit_to_pb, HabitSummary};
use crate::manager::repository::{CheckinRow, HabitRow};
use crate::manager::validate;
use crate::pb::service::focus as pb;

/// Streaks look back this far.
pub const HISTORY_DAYS: i64 = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Day,
    Week,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub kind_check: bool,
    pub period: Period,
    pub target: i32,
    /// 0 = Sunday … 6 = Saturday.
    pub rest_weekdays: Vec<i32>,
}

/// Monday of the week of `d`.
pub fn week_start(d: NaiveDate) -> NaiveDate {
    d - Duration::days(d.weekday().num_days_from_monday() as i64)
}

impl Goal {
    fn rest(&self, d: NaiveDate) -> bool {
        self.rest_weekdays
            .contains(&(d.weekday().num_days_from_sunday() as i32))
    }

    /// What a day adds towards the goal: check habits count 1 per checked day.
    fn amount(&self, value: i32) -> i32 {
        if self.kind_check {
            (value > 0) as i32
        } else {
            value.max(0)
        }
    }

    /// Sum over the period containing `d`, up to `today`.
    pub fn period_value(
        &self,
        values: &HashMap<NaiveDate, i32>,
        d: NaiveDate,
        today: NaiveDate,
    ) -> i32 {
        match self.period {
            Period::Day => self.amount(*values.get(&d).unwrap_or(&0)),
            Period::Week => {
                let start = week_start(d);
                (0..7)
                    .map(|i| start + Duration::days(i))
                    .filter(|x| *x <= today)
                    .map(|x| self.amount(*values.get(&x).unwrap_or(&0)))
                    .sum()
            }
        }
    }

    pub fn met(&self, values: &HashMap<NaiveDate, i32>, d: NaiveDate, today: NaiveDate) -> bool {
        self.period_value(values, d, today) >= self.target.max(1)
    }

    /// (current streak, best streak) over the periods from `first` to `today`.
    pub fn streaks(
        &self,
        values: &HashMap<NaiveDate, i32>,
        today: NaiveDate,
        first: NaiveDate,
    ) -> (i32, i32) {
        // Periods from `first` to today, oldest first: (met, is_rest, is_current).
        let mut periods: Vec<(bool, bool, bool)> = Vec::new();
        match self.period {
            Period::Day => {
                let mut d = first;
                while d <= today {
                    periods.push((self.met(values, d, today), self.rest(d), d == today));
                    d += Duration::days(1);
                }
            }
            Period::Week => {
                let mut w = week_start(first);
                while w <= today {
                    periods.push((self.met(values, w, today), false, w == week_start(today)));
                    w += Duration::days(7);
                }
            }
        }
        let mut best = 0;
        let mut run = 0;
        for &(met, rest, _) in &periods {
            if met {
                run += 1;
                best = best.max(run);
            } else if !rest {
                run = 0;
            }
        }
        // The open period counts once met, but missing it (yet) does not end the streak.
        let mut current = 0;
        for (i, &(met, rest, is_current)) in periods.iter().enumerate().rev() {
            if met {
                current += 1;
            } else if rest || (is_current && i == periods.len() - 1) {
                continue;
            } else {
                break;
            }
        }
        (current, best.max(current))
    }
}

impl Goal {
    pub fn of(h: &HabitRow) -> Self {
        Goal {
            kind_check: h.kind == "check",
            period: if h.period == "week" {
                Period::Week
            } else {
                Period::Day
            },
            target: h.target,
            rest_weekdays: h.rest_weekdays.clone(),
        }
    }
}

/// What a habit card shows today.
pub fn summarize(h: &HabitRow, values: &HashMap<NaiveDate, i32>, today: NaiveDate) -> HabitSummary {
    let g = Goal::of(h);
    let earliest = values.keys().min().copied().unwrap_or(today);
    let first = earliest
        .min(day_of(h.created_at))
        .max(today - Duration::days(HISTORY_DAYS - 1));
    let (streak, best_streak) = g.streaks(values, today, first);
    let period_value = g.period_value(values, today, today);
    HabitSummary {
        today_value: *values.get(&today).unwrap_or(&0),
        period_value,
        period_done: period_value >= g.target.max(1),
        streak,
        best_streak,
        last7: (0..7)
            .rev()
            .map(|i| *values.get(&(today - Duration::days(i))).unwrap_or(&0))
            .collect(),
    }
}

fn values_of(rows: &[CheckinRow], habit_id: &str) -> HashMap<NaiveDate, i32> {
    rows.iter()
        .filter(|c| c.habit_id == habit_id)
        .map(|c| (c.day, c.value))
        .collect()
}

impl FocusBiz {
    /// A habit and the caller resolved in its org. Unknown or other-org habits are NotFound.
    async fn habit_scope(&self, user_id: &str, id: &str) -> Result<(HabitRow, Scope), Status> {
        validate::id("id", id)?;
        let h = self
            .repo
            .get_habit(id)
            .await
            .map_err(db_err)?
            .ok_or_else(|| Status::not_found("habit not found"))?;
        let scope = self.scope(user_id, &h.org_id).await.map_err(|e| {
            if e.code() == tonic::Code::NotFound {
                Status::not_found("habit not found")
            } else {
                e
            }
        })?;
        Ok((h, scope))
    }

    fn editable(scope: &Scope, h: &HabitRow) -> Result<(), Status> {
        if scope.can_edit(&h.created_by) {
            Ok(())
        } else {
            Err(Status::permission_denied(
                "only its creator, owners and admins change this habit",
            ))
        }
    }

    async fn habit_pb(&self, h: &HabitRow) -> Result<pb::Habit, Status> {
        let today = self.today();
        let rows = self
            .repo
            .checkins(
                std::slice::from_ref(&h.id),
                today - Duration::days(HISTORY_DAYS - 1),
                today,
            )
            .await
            .map_err(db_err)?;
        Ok(habit_to_pb(
            h,
            &summarize(h, &values_of(&rows, &h.id), today),
        ))
    }

    pub async fn list_habits(
        &self,
        user_id: &str,
        r: pb::ListHabitsRequest,
    ) -> Result<pb::ListHabitsResponse, Status> {
        let scope = self.scope(user_id, &r.org_id).await?;
        let habits = self
            .repo
            .list_habits(&scope.org_id, r.include_archived)
            .await
            .map_err(db_err)?;
        let today = self.today();
        let ids: Vec<String> = habits.iter().map(|h| h.id.clone()).collect();
        let rows = self
            .repo
            .checkins(&ids, today - Duration::days(HISTORY_DAYS - 1), today)
            .await
            .map_err(db_err)?;
        Ok(pb::ListHabitsResponse {
            habits: habits
                .iter()
                .map(|h| habit_to_pb(h, &summarize(h, &values_of(&rows, &h.id), today)))
                .collect(),
        })
    }

    pub async fn create_habit(
        &self,
        user_id: &str,
        r: pb::CreateHabitRequest,
    ) -> Result<pb::Habit, Status> {
        let scope = self.scope(user_id, &r.org_id).await?;
        let f = validate::habit_input(r.habit.as_ref())?;
        let now = self.now_ts();
        let h = HabitRow {
            id: uuid::Uuid::new_v4().to_string(),
            org_id: scope.org_id,
            name: f.name,
            kind: f.kind,
            period: f.period,
            target: f.target,
            unit: f.unit,
            color: f.color,
            icon: f.icon,
            rest_weekdays: f.rest_weekdays,
            archived: f.archived,
            created_by: user_id.to_string(),
            created_at: now,
            updated_at: now,
        };
        self.repo.insert_habit(&h).await.map_err(db_err)?;
        self.habit_pb(&h).await
    }

    pub async fn update_habit(
        &self,
        user_id: &str,
        r: pb::UpdateHabitRequest,
    ) -> Result<pb::Habit, Status> {
        let (mut h, scope) = self.habit_scope(user_id, &r.id).await?;
        Self::editable(&scope, &h)?;
        let f = validate::habit_input(r.habit.as_ref())?;
        h.name = f.name;
        h.kind = f.kind;
        h.period = f.period;
        h.target = f.target;
        h.unit = f.unit;
        h.color = f.color;
        h.icon = f.icon;
        h.rest_weekdays = f.rest_weekdays;
        h.archived = f.archived;
        h.updated_at = self.now_ts();
        self.repo.update_habit(&h).await.map_err(db_err)?;
        self.habit_pb(&h).await
    }

    pub async fn delete_habit(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<pb::DeleteHabitResponse, Status> {
        let (h, scope) = self.habit_scope(user_id, id).await?;
        Self::editable(&scope, &h)?;
        let deleted = self
            .repo
            .delete_habit(&scope.org_id, &h.id, self.now_ts())
            .await
            .map_err(db_err)?;
        Ok(pb::DeleteHabitResponse { deleted })
    }

    /// Records a day (today or up to a year back). Check-ins follow the edit rights.
    pub async fn checkin(&self, user_id: &str, r: pb::CheckinRequest) -> Result<pb::Habit, Status> {
        let (h, scope) = self.habit_scope(user_id, &r.habit_id).await?;
        Self::editable(&scope, &h)?;
        let day = validate::parse_date("date", &r.date)?;
        let today = self.today();
        if day > today {
            return Err(Status::invalid_argument("future days can't be checked in"));
        }
        if (today - day).num_days() > validate::MAX_BACKFILL_DAYS {
            return Err(Status::invalid_argument(
                "check-ins go back one year at most",
            ));
        }
        let value = validate::checkin_value(&h.kind, r.value)?;
        let note = r.note.trim();
        if note.chars().count() > 500 {
            return Err(Status::invalid_argument(
                "note must be at most 500 characters",
            ));
        }
        self.repo
            .set_checkin(&h.id, day, value, note, user_id, self.now_ts())
            .await
            .map_err(db_err)?;
        self.habit_pb(&h).await
    }

    pub async fn habit_history(
        &self,
        user_id: &str,
        r: pb::GetHabitHistoryRequest,
    ) -> Result<pb::GetHabitHistoryResponse, Status> {
        let (h, _) = self.habit_scope(user_id, &r.habit_id).await?;
        let (from, to) = validate::window(&r.from, &r.to)?;
        let rows = self
            .repo
            .checkins(std::slice::from_ref(&h.id), from, to)
            .await
            .map_err(db_err)?;
        Ok(pb::GetHabitHistoryResponse {
            habit: Some(self.habit_pb(&h).await?),
            checkins: rows.iter().map(checkin_to_pb).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn vals(days: &[(&str, i32)]) -> HashMap<NaiveDate, i32> {
        days.iter().map(|(s, v)| (d(s), *v)).collect()
    }

    #[test]
    fn daily_check_streak_skips_rest_days_and_today() {
        // Wed 2/12/2026 is today; Sunday is a rest day.
        let g = Goal {
            kind_check: true,
            period: Period::Day,
            target: 1,
            rest_weekdays: vec![0],
        };
        let v = vals(&[
            ("2026-11-27", 1),
            ("2026-11-28", 1),
            ("2026-11-30", 1),
            ("2026-12-01", 1),
        ]);
        // 29/11 is Sunday (rest), today not done yet → 4.
        assert_eq!(g.streaks(&v, d("2026-12-02"), d("2026-11-20")), (4, 4));
        let mut v2 = v.clone();
        v2.insert(d("2026-12-02"), 1);
        assert_eq!(g.streaks(&v2, d("2026-12-02"), d("2026-11-20")).0, 5);
        // A missed Monday breaks it.
        let v3 = vals(&[("2026-11-28", 1), ("2026-12-01", 1)]);
        assert_eq!(g.streaks(&v3, d("2026-12-02"), d("2026-11-20")), (1, 1));
    }

    #[test]
    fn count_and_weekly_goals() {
        let water = Goal {
            kind_check: false,
            period: Period::Day,
            target: 8,
            rest_weekdays: vec![],
        };
        let v = vals(&[("2026-12-01", 8), ("2026-12-02", 5)]);
        assert!(water.met(&v, d("2026-12-01"), d("2026-12-02")));
        assert!(!water.met(&v, d("2026-12-02"), d("2026-12-02")));
        assert_eq!(water.streaks(&v, d("2026-12-02"), d("2026-11-25")), (1, 1));

        let gym = Goal {
            kind_check: true,
            period: Period::Week,
            target: 3,
            rest_weekdays: vec![],
        };
        let w = vals(&[
            ("2026-11-23", 1),
            ("2026-11-25", 1),
            ("2026-11-27", 1), // week of 23/11: met
            ("2026-11-30", 1),
            ("2026-12-02", 2), // this week: 2 days so far
        ]);
        assert_eq!(gym.period_value(&w, d("2026-12-02"), d("2026-12-02")), 2);
        assert_eq!(gym.streaks(&w, d("2026-12-02"), d("2026-11-16")), (1, 1));
    }
}
