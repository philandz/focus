//! Pomodoro sessions: start, pause, resume, finish, cancel; history and stats.
//!
//! The timer lives on the server: clients only display it. A session left running past its
//! planned length is closed as done at that length on the next read (the tab may be gone), and a
//! pause left for 12 hours is closed at the moment it was paused.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::Duration;
use tonic::Status;

use super::timer::SessionTimes;
use super::{day_of, db_err, FocusBiz};
use crate::converters::{fmt_date, session_to_pb};
use crate::manager::repository::{is_duplicate, SessionRow};
use crate::manager::validate;
use crate::pb::service::focus as pb;

fn times(s: &SessionRow) -> SessionTimes {
    SessionTimes {
        planned_minutes: s.planned_minutes,
        started_at: s.started_at,
        paused_at: s.paused_at,
        paused_seconds: s.paused_seconds,
        ended_at: s.ended_at,
    }
}

pub fn is_open(s: &SessionRow) -> bool {
    s.status == "running" || s.status == "paused"
}

/// The state an open session should be in at `now`, when it has to close by itself.
pub fn settled(s: &SessionRow, now: i64) -> Option<SessionRow> {
    let mut s = s.clone();
    match s.status.as_str() {
        "running" => {
            let end = times(&s).natural_end()?;
            if now < end {
                return None;
            }
            s.ended_at = end;
        }
        "paused" => {
            if now - s.paused_at < SessionTimes::STALE_PAUSE_SECONDS {
                return None;
            }
            s.ended_at = s.paused_at;
            s.paused_at = 0;
        }
        _ => return None,
    }
    s.status = "done".into();
    Some(s)
}

/// Closes the pause (if any) and the session at `now`.
fn close(s: &mut SessionRow, now: i64, status: &str) {
    if s.paused_at > 0 {
        s.paused_seconds += (now - s.paused_at).max(0);
        s.paused_at = 0;
    }
    s.ended_at = now;
    s.status = status.into();
}

/// Rounded minutes of a number of seconds.
fn minutes(seconds: i64) -> i32 {
    ((seconds + 30) / 60) as i32
}

/// Consecutive days with focus, ending today — or yesterday while today has none yet.
pub fn streak(days: &HashSet<chrono::NaiveDate>, today: chrono::NaiveDate) -> i32 {
    let mut d = if days.contains(&today) {
        today
    } else {
        today - Duration::days(1)
    };
    let mut n = 0;
    while days.contains(&d) {
        n += 1;
        d -= Duration::days(1);
    }
    n
}

impl FocusBiz {
    /// Applies [`settled`] and stores it. Returns the session as it is now.
    async fn settle(&self, s: SessionRow) -> Result<SessionRow, Status> {
        match settled(&s, self.now_ts()) {
            Some(done) => {
                self.repo.update_open_session(&done).await.map_err(db_err)?;
                Ok(done)
            }
            None => Ok(s),
        }
    }

    /// The caller's own session, settled. Someone else's is NotFound.
    async fn own_session(&self, user_id: &str, id: &str) -> Result<SessionRow, Status> {
        validate::id("id", id)?;
        let s = self
            .repo
            .get_session(id)
            .await
            .map_err(db_err)?
            .filter(|s| s.user_id == user_id)
            .ok_or_else(|| Status::not_found("session not found"))?;
        self.settle(s).await
    }

    async fn write(&self, s: SessionRow) -> Result<pb::Session, Status> {
        if !self.repo.update_open_session(&s).await.map_err(db_err)? {
            return Err(Status::aborted("the session changed meanwhile, reload it"));
        }
        Ok(session_to_pb(&s, self.now_ts()))
    }

    pub async fn start_session(
        &self,
        user_id: &str,
        r: pb::StartSessionRequest,
    ) -> Result<pb::Session, Status> {
        let scope = self.scope(user_id, &r.org_id).await?;
        let f = validate::start_input(&r)?;
        if let Some(open) = self.repo.open_session(user_id).await.map_err(db_err)? {
            if is_open(&self.settle(open).await?) {
                return Err(Status::already_exists(
                    "another session is running: finish or cancel it first",
                ));
            }
        }
        let now = self.now_ts();
        let s = SessionRow {
            id: uuid::Uuid::new_v4().to_string(),
            org_id: scope.org_id,
            user_id: user_id.to_string(),
            kind: f.kind,
            planned_minutes: f.planned_minutes,
            started_at: now,
            day: day_of(now),
            paused_at: 0,
            paused_seconds: 0,
            ended_at: 0,
            status: "running".into(),
            task_id: f.task_id,
            label: f.label,
            note: String::new(),
        };
        self.repo.insert_session(&s).await.map_err(|e| {
            if is_duplicate(&e) {
                Status::already_exists("another session is running: finish or cancel it first")
            } else {
                db_err(e)
            }
        })?;
        Ok(session_to_pb(&s, now))
    }

    pub async fn current_session(
        &self,
        user_id: &str,
    ) -> Result<pb::CurrentSessionResponse, Status> {
        let now = self.now_ts();
        let session = match self.repo.open_session(user_id).await.map_err(db_err)? {
            Some(s) => Some(self.settle(s).await?).filter(is_open),
            None => None,
        };
        Ok(pb::CurrentSessionResponse {
            session: session.map(|s| session_to_pb(&s, now)),
            server_now: now,
        })
    }

    pub async fn pause_session(&self, user_id: &str, id: &str) -> Result<pb::Session, Status> {
        let mut s = self.own_session(user_id, id).await?;
        match s.status.as_str() {
            "paused" => return Ok(session_to_pb(&s, self.now_ts())),
            "running" => {}
            _ => return Err(Status::failed_precondition("the session is already over")),
        }
        s.paused_at = self.now_ts();
        s.status = "paused".into();
        self.write(s).await
    }

    pub async fn resume_session(&self, user_id: &str, id: &str) -> Result<pb::Session, Status> {
        let mut s = self.own_session(user_id, id).await?;
        match s.status.as_str() {
            "running" => return Ok(session_to_pb(&s, self.now_ts())),
            "paused" => {}
            _ => return Err(Status::failed_precondition("the session is already over")),
        }
        s.paused_seconds += (self.now_ts() - s.paused_at).max(0);
        s.paused_at = 0;
        s.status = "running".into();
        self.write(s).await
    }

    /// Ends the session now (early finishes count the time done). A session that already ended
    /// by itself only takes the note.
    pub async fn finish_session(
        &self,
        user_id: &str,
        r: pb::FinishSessionRequest,
    ) -> Result<pb::Session, Status> {
        let note = validate::note(&r.note)?;
        let mut s = self.own_session(user_id, &r.id).await?;
        if !is_open(&s) {
            if s.status != "done" {
                return Err(Status::failed_precondition("the session was cancelled"));
            }
            if !note.is_empty() {
                self.repo.set_note(&s.id, &note).await.map_err(db_err)?;
                s.note = note;
            }
            return Ok(session_to_pb(&s, self.now_ts()));
        }
        close(&mut s, self.now_ts(), "done");
        s.note = note;
        self.write(s).await
    }

    pub async fn cancel_session(&self, user_id: &str, id: &str) -> Result<pb::Session, Status> {
        let mut s = self.own_session(user_id, id).await?;
        if !is_open(&s) {
            return Err(Status::failed_precondition("the session is already over"));
        }
        close(&mut s, self.now_ts(), "cancelled");
        self.write(s).await
    }

    /// The caller's own sessions in the org (a timer is personal; the org only scopes it).
    pub async fn list_sessions(
        &self,
        user_id: &str,
        r: pb::ListSessionsRequest,
    ) -> Result<pb::ListSessionsResponse, Status> {
        let scope = self.scope(user_id, &r.org_id).await?;
        let (from, to) = validate::window(&r.from, &r.to)?;
        let now = self.now_ts();
        let mut sessions = Vec::new();
        for s in self
            .repo
            .list_sessions(&scope.org_id, user_id, from, to)
            .await
            .map_err(db_err)?
        {
            let s = if is_open(&s) {
                self.settle(s).await?
            } else {
                s
            };
            sessions.push(session_to_pb(&s, now));
        }
        Ok(pb::ListSessionsResponse { sessions })
    }

    pub async fn focus_stats(
        &self,
        user_id: &str,
        r: pb::GetFocusStatsRequest,
    ) -> Result<pb::GetFocusStatsResponse, Status> {
        let scope = self.scope(user_id, &r.org_id).await?;
        let (from, to) = validate::window(&r.from, &r.to)?;
        // Close what has ended by itself first, so it counts.
        if let Some(open) = self.repo.open_session(user_id).await.map_err(db_err)? {
            self.settle(open).await?;
        }
        let sums: HashMap<_, _> = self
            .repo
            .focus_days(&scope.org_id, user_id, from, to)
            .await
            .map_err(db_err)?
            .into_iter()
            .map(|d| (d.day, d))
            .collect();
        let mut days = Vec::new();
        let (mut total_seconds, mut count) = (0i64, 0i64);
        let mut d = from;
        while d <= to {
            let (sec, n) = sums
                .get(&d)
                .map(|s| (s.seconds, s.sessions))
                .unwrap_or((0, 0));
            total_seconds += sec;
            count += n;
            days.push(pb::DayStat {
                date: fmt_date(d),
                focus_minutes: minutes(sec),
                sessions: n as i32,
            });
            d += Duration::days(1);
        }

        // Most-worked tasks (or labels when there is no task).
        let mut by_task: BTreeMap<String, (String, String, i64)> = BTreeMap::new();
        for s in self
            .repo
            .list_sessions(&scope.org_id, user_id, from, to)
            .await
            .map_err(db_err)?
            .iter()
            .filter(|s| s.kind == "focus" && s.status == "done")
        {
            let key = s
                .task_id
                .clone()
                .unwrap_or_else(|| format!("label:{}", s.label));
            let e = by_task
                .entry(key)
                .or_insert_with(|| (s.task_id.clone().unwrap_or_default(), s.label.clone(), 0));
            e.2 += times(s).elapsed(s.ended_at);
            if e.1.is_empty() {
                e.1 = s.label.clone();
            }
        }
        let mut top: Vec<_> = by_task.into_values().filter(|t| t.2 > 0).collect();
        top.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        top.truncate(10);

        let today = self.today();
        let active: HashSet<_> = self
            .repo
            .focus_days(&scope.org_id, user_id, today - Duration::days(400), today)
            .await
            .map_err(db_err)?
            .into_iter()
            .filter(|d| d.seconds > 0)
            .map(|d| d.day)
            .collect();

        Ok(pb::GetFocusStatsResponse {
            total_minutes: minutes(total_seconds),
            sessions: count as i32,
            days,
            top: top
                .into_iter()
                .map(|(task_id, label, sec)| pb::TaskStat {
                    task_id,
                    label,
                    focus_minutes: minutes(sec),
                })
                .collect(),
            streak_days: streak(&active, today),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn row(status: &str) -> SessionRow {
        SessionRow {
            id: "s".into(),
            org_id: "o".into(),
            user_id: "u".into(),
            kind: "focus".into(),
            planned_minutes: 25,
            started_at: 1_000,
            day: NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            paused_at: 0,
            paused_seconds: 0,
            ended_at: 0,
            status: status.into(),
            task_id: None,
            label: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn settles_overdue_and_stale_sessions() {
        let r = row("running");
        assert!(settled(&r, 2_000).is_none());
        let done = settled(&r, 99_999).unwrap();
        assert_eq!((done.status.as_str(), done.ended_at), ("done", 2_500));
        let mut p = row("paused");
        p.paused_at = 1_600;
        assert!(settled(&p, 1_600 + 3_600).is_none());
        let done = settled(&p, 1_600 + 12 * 3_600).unwrap();
        assert_eq!((done.ended_at, done.paused_at), (1_600, 0));
        assert_eq!(times(&done).elapsed(0), 600);
        assert!(settled(&row("done"), 99_999).is_none());
    }

    #[test]
    fn closing_counts_the_open_pause() {
        let mut p = row("paused");
        p.paused_at = 1_600;
        close(&mut p, 2_000, "done");
        assert_eq!((p.paused_seconds, p.ended_at, p.paused_at), (400, 2_000, 0));
        assert_eq!(times(&p).elapsed(0), 600);
    }

    #[test]
    fn streak_allows_today_to_be_empty() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let days: HashSet<_> = ["2026-11-29", "2026-11-30", "2026-12-01"]
            .iter()
            .map(|s| d(s))
            .collect();
        assert_eq!(streak(&days, d("2026-12-02")), 3);
        assert_eq!(streak(&days, d("2026-12-03")), 0);
        let mut with_today = days.clone();
        with_today.insert(d("2026-12-02"));
        assert_eq!(streak(&with_today, d("2026-12-02")), 4);
        assert_eq!(minutes(89), 1);
        assert_eq!(minutes(90), 2);
    }
}
