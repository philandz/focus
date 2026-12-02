//! Focus against MySQL (plan M6 "done when": a refresh or a closed tab keeps the timer right,
//! one open session per user, streaks skip rest days, other orgs get 404).
//! Needs `DATABASE_URL`; skipped without it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use focus::manager::biz::FocusBiz;
use focus::manager::client::{OrgDirectory, Role};
use focus::manager::repository::FocusRepository;
use focus::pb::service::focus as pb;
use tonic::{Code, Status};

#[derive(Default)]
struct FakeOrgs {
    roles: Mutex<HashMap<(String, String), Role>>,
    off: Mutex<Vec<String>>,
}

impl FakeOrgs {
    fn set(&self, user: &str, org: &str, role: Role) {
        self.roles
            .lock()
            .unwrap()
            .insert((user.into(), org.into()), role);
    }
}

#[async_trait]
impl OrgDirectory for FakeOrgs {
    async fn role(&self, user_id: &str, org_id: &str) -> Result<Role, Status> {
        Ok(*self
            .roles
            .lock()
            .unwrap()
            .get(&(user_id.to_string(), org_id.to_string()))
            .unwrap_or(&Role::None))
    }
    async fn module_enabled(&self, org_id: &str, _module: &str) -> Result<bool, Status> {
        Ok(!self.off.lock().unwrap().iter().any(|o| o == org_id))
    }
}

struct Ctx {
    biz: FocusBiz,
    orgs: Arc<FakeOrgs>,
    now: Arc<AtomicI64>,
    org: String,
    owner: String,
    member: String,
    outsider: String,
}

impl Ctx {
    fn advance(&self, seconds: i64) {
        self.now.fetch_add(seconds, Ordering::SeqCst);
    }
}

static MIGRATED: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

/// "Now" starts at 2026-12-02 09:00 in Vietnam (02:00 UTC).
async fn setup() -> Option<Ctx> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("DATABASE_URL not set: skipping focus integration tests");
        return None;
    };
    MIGRATED
        .get_or_init(|| async {
            FocusRepository::new(&url).await.expect("migrate");
        })
        .await;
    let repo = FocusRepository::from_pool(sqlx::MySqlPool::connect(&url).await.unwrap());
    let orgs = Arc::new(FakeOrgs::default());
    let id = || uuid::Uuid::new_v4().to_string();
    let (org, owner, member, outsider) = (id(), id(), id(), id());
    orgs.set(&owner, &org, Role::Owner);
    orgs.set(&member, &org, Role::Member);
    let now = Arc::new(AtomicI64::new(
        Utc.with_ymd_and_hms(2026, 12, 2, 2, 0, 0)
            .unwrap()
            .timestamp(),
    ));
    let clock_now = now.clone();
    let biz = FocusBiz::new(repo, orgs.clone()).with_clock(Arc::new(move || {
        Utc.timestamp_opt(clock_now.load(Ordering::SeqCst), 0)
            .unwrap()
    }));
    Some(Ctx {
        biz,
        orgs,
        now,
        org,
        owner,
        member,
        outsider,
    })
}

fn start(org: &str, minutes: i32, label: &str) -> pb::StartSessionRequest {
    pb::StartSessionRequest {
        org_id: org.into(),
        kind: "focus".into(),
        planned_minutes: minutes,
        task_id: String::new(),
        label: label.into(),
    }
}

#[tokio::test]
async fn timer_follows_the_server_clock() {
    let Some(c) = setup().await else { return };
    let s = c
        .biz
        .start_session(&c.member, start(&c.org, 25, "Viết báo cáo"))
        .await
        .unwrap();
    assert_eq!((s.status.as_str(), s.remaining_seconds), ("running", 1500));

    // Only one open session per user.
    let err = c
        .biz
        .start_session(&c.member, start(&c.org, 25, "x"))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::AlreadyExists);

    c.advance(600);
    let p = c.biz.pause_session(&c.member, &s.id).await.unwrap();
    assert_eq!((p.status.as_str(), p.elapsed_seconds), ("paused", 600));
    c.advance(3_000); // a long pause does not count
    let cur = c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .unwrap();
    assert_eq!(cur.elapsed_seconds, 600);
    let r = c.biz.resume_session(&c.member, &s.id).await.unwrap();
    assert_eq!((r.paused_seconds, r.remaining_seconds), (3_000, 900));

    // The tab is closed: the session ends by itself at its planned length.
    c.advance(5_000);
    assert!(c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    let today = "2026-12-02";
    let list = c
        .biz
        .list_sessions(
            &c.member,
            pb::ListSessionsRequest {
                org_id: c.org.clone(),
                from: today.into(),
                to: today.into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(list.sessions.len(), 1);
    assert_eq!(
        (
            list.sessions[0].status.as_str(),
            list.sessions[0].elapsed_seconds
        ),
        ("done", 1500)
    );
    let f = c
        .biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: s.id.clone(),
                note: "xong phần 1".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(f.note, "xong phần 1");

    // Someone else's session does not exist for you.
    assert_eq!(
        c.biz
            .pause_session(&c.owner, &s.id)
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );

    // Early finish counts the time done; cancel counts nothing; breaks count nothing.
    let s2 = c
        .biz
        .start_session(&c.member, start(&c.org, 50, "Viết báo cáo"))
        .await
        .unwrap();
    c.advance(20 * 60);
    c.biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: s2.id,
                note: String::new(),
            },
        )
        .await
        .unwrap();
    let s3 = c
        .biz
        .start_session(&c.member, start(&c.org, 25, "Email"))
        .await
        .unwrap();
    c.advance(300);
    let x = c.biz.cancel_session(&c.member, &s3.id).await.unwrap();
    assert_eq!(x.status, "cancelled");
    let b = c
        .biz
        .start_session(
            &c.member,
            pb::StartSessionRequest {
                kind: "short_break".into(),
                ..start(&c.org, 5, "")
            },
        )
        .await
        .unwrap();
    c.advance(600);

    let stats = c
        .biz
        .focus_stats(
            &c.member,
            pb::GetFocusStatsRequest {
                org_id: c.org.clone(),
                from: "2026-11-26".into(),
                to: today.into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(stats.days.len(), 7);
    assert_eq!(
        (stats.total_minutes, stats.sessions, stats.streak_days),
        (45, 2, 1)
    );
    assert_eq!(stats.days[6].focus_minutes, 45);
    assert_eq!(stats.top[0].label, "Viết báo cáo");
    assert_eq!(stats.top[0].focus_minutes, 45);
    // The break closed by itself and a new session can start.
    assert!(c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    let _ = b;
}

#[tokio::test]
async fn org_scope() {
    let Some(c) = setup().await else { return };
    let e = c
        .biz
        .start_session(&c.outsider, start(&c.org, 25, ""))
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::NotFound);
    c.orgs.off.lock().unwrap().push(c.org.clone());
    let e = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn habits_and_streaks() {
    let Some(c) = setup().await else { return };
    let h = c
        .biz
        .create_habit(
            &c.member,
            pb::CreateHabitRequest {
                org_id: c.org.clone(),
                habit: Some(pb::HabitInput {
                    name: "Đọc sách".into(),
                    kind: "check".into(),
                    period: "day".into(),
                    rest_weekdays: vec![0],
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();
    // Fri 27/11, Sat 28/11, (Sun 29/11 rest), Mon 30/11, Tue 1/12.
    for d in ["2026-11-27", "2026-11-28", "2026-11-30", "2026-12-01"] {
        c.biz
            .checkin(
                &c.member,
                pb::CheckinRequest {
                    habit_id: h.id.clone(),
                    date: d.into(),
                    value: 1,
                    note: String::new(),
                },
            )
            .await
            .unwrap();
    }
    let list = c
        .biz
        .list_habits(
            &c.member,
            pb::ListHabitsRequest {
                org_id: c.org.clone(),
                include_archived: false,
            },
        )
        .await
        .unwrap();
    let got = list.habits.iter().find(|x| x.id == h.id).unwrap();
    assert_eq!(
        (got.streak, got.best_streak, got.period_done),
        (4, 4, false)
    );
    assert_eq!(got.last7, vec![0, 1, 1, 0, 1, 1, 0]);
    let today = c
        .biz
        .checkin(
            &c.member,
            pb::CheckinRequest {
                habit_id: h.id.clone(),
                date: "2026-12-02".into(),
                value: 1,
                note: "chương 3".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!((today.streak, today.period_done), (5, true));
    // Clearing a day.
    let cleared = c
        .biz
        .checkin(
            &c.member,
            pb::CheckinRequest {
                habit_id: h.id.clone(),
                date: "2026-12-02".into(),
                value: 0,
                note: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(cleared.today_value, 0);

    // Rights: a member can't check in on someone else's habit, the owner can; outsiders get 404.
    let other = c
        .biz
        .checkin(
            &c.owner,
            pb::CheckinRequest {
                habit_id: h.id.clone(),
                date: "2026-12-02".into(),
                value: 1,
                note: String::new(),
            },
        )
        .await;
    assert!(other.is_ok());
    let owners = c
        .biz
        .create_habit(
            &c.owner,
            pb::CreateHabitRequest {
                org_id: c.org.clone(),
                habit: Some(pb::HabitInput {
                    name: "Uống nước".into(),
                    kind: "count".into(),
                    target: 8,
                    unit: "ly".into(),
                    ..Default::default()
                }),
            },
        )
        .await
        .unwrap();
    let e = c
        .biz
        .checkin(
            &c.member,
            pb::CheckinRequest {
                habit_id: owners.id.clone(),
                date: "2026-12-02".into(),
                value: 2,
                note: String::new(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::PermissionDenied);
    let e = c
        .biz
        .habit_history(
            &c.outsider,
            pb::GetHabitHistoryRequest {
                habit_id: h.id.clone(),
                from: "2026-11-01".into(),
                to: "2026-12-02".into(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::NotFound);
    let e = c
        .biz
        .checkin(
            &c.member,
            pb::CheckinRequest {
                habit_id: h.id.clone(),
                date: "2026-12-03".into(),
                value: 1,
                note: String::new(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::InvalidArgument);

    let hist = c
        .biz
        .habit_history(
            &c.member,
            pb::GetHabitHistoryRequest {
                habit_id: h.id.clone(),
                from: "2026-11-01".into(),
                to: "2026-12-02".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(hist.checkins.len(), 5);

    // Archive hides it from the default list; delete removes it.
    let mut input = pb::HabitInput {
        name: "Đọc sách".into(),
        rest_weekdays: vec![0],
        archived: true,
        ..Default::default()
    };
    c.biz
        .update_habit(
            &c.member,
            pb::UpdateHabitRequest {
                id: h.id.clone(),
                habit: Some(input.clone()),
            },
        )
        .await
        .unwrap();
    let list = c
        .biz
        .list_habits(
            &c.member,
            pb::ListHabitsRequest {
                org_id: c.org.clone(),
                include_archived: false,
            },
        )
        .await
        .unwrap();
    assert!(list.habits.iter().all(|x| x.id != h.id));
    input.archived = false;
    assert!(c.biz.delete_habit(&c.member, &h.id).await.unwrap().deleted);
    assert_eq!(
        c.biz
            .update_habit(
                &c.member,
                pb::UpdateHabitRequest {
                    id: h.id,
                    habit: Some(input)
                }
            )
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
}
