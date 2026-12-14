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

/// The lock serialises the migration. `tokio::sync::OnceCell::get_or_init` does not:
/// every `#[tokio::test]` gets its own runtime, so several tests can enter the
/// initialiser at once and run `run_idempotent` concurrently. sqlx locking is off
/// in that helper, so two migrators race and the second one's ALTER fails with
/// "Duplicate column name", so the columns it was adding never land.
static MIGRATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static MIGRATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "Now" starts at 2026-12-02 09:00 in Vietnam (02:00 UTC).
async fn setup() -> Option<Ctx> {
    setup_with(false).await
}

async fn setup_with(city: bool) -> Option<Ctx> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("DATABASE_URL not set: skipping focus integration tests");
        return None;
    };
    // Repository errors are logged, the caller only sees "database error": show the log.
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    // Migrate once, under the lock, so only one migrator touches the schema.
    if !MIGRATED.load(std::sync::atomic::Ordering::Relaxed) {
        let _guard = MIGRATE_LOCK.lock().await;
        if !MIGRATED.load(std::sync::atomic::Ordering::Relaxed) {
            FocusRepository::new(&url).await.expect("migrate");
            MIGRATED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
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
    let biz = FocusBiz::new(repo, orgs.clone())
        .with_clock(Arc::new(move || {
            Utc.timestamp_opt(clock_now.load(Ordering::SeqCst), 0)
                .unwrap()
        }))
        .with_city(city);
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
        label: label.into(),
        ..Default::default()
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

#[tokio::test]
async fn city_builds_on_full_sessions_and_ruins_on_giving_up() {
    let Some(c) = setup_with(true).await else {
        return;
    };
    let city = |c: &Ctx| pb::GetCityRequest {
        org_id: c.org.clone(),
        ..Default::default()
    };

    // A full 25 minutes: a townhouse at the centre.
    let s = c
        .biz
        .start_session(
            &c.member,
            pb::StartSessionRequest {
                group_key: "home".into(),
                ..start(&c.org, 25, "Báo cáo")
            },
        )
        .await
        .unwrap();
    assert_eq!(s.group_key, "home");
    // No early finish while the city is on.
    c.now.fetch_add(600, Ordering::SeqCst);
    let e = c
        .biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: s.id.clone(),
                note: String::new(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition);
    // The tab closes; the next read finishes it on time and builds once.
    c.now.fetch_add(5_000, Ordering::SeqCst);
    assert!(c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    assert!(c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    let got = c.biz.get_city(&c.member, city(&c)).await.unwrap();
    assert_eq!((got.count, got.ruins, got.minutes), (1, 0, 25));
    let b = &got.buildings[0];
    assert_eq!(
        (b.template_key.as_str(), b.x, b.y, b.label.as_str()),
        ("townhouse", 0, 0, "Báo cáo")
    );
    // The note can still be added; the answer carries the building.
    let f = c
        .biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: s.id.clone(),
                note: "xong".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(f.building.unwrap().id, b.id);
    assert_eq!(f.end_reason, "auto");

    // The default group is remembered; giving up after the grace minute leaves a ruin.
    let s2 = c
        .biz
        .start_session(
            &c.member,
            pb::StartSessionRequest {
                group_key: "nature".into(),
                ..start(&c.org, 50, "")
            },
        )
        .await
        .unwrap();
    c.now.fetch_add(120, Ordering::SeqCst);
    let given = c.biz.cancel_session(&c.member, &s2.id).await.unwrap();
    let ruin = given.building.unwrap();
    assert_eq!(
        (
            ruin.template_key.as_str(),
            ruin.tier,
            ruin.group_key.as_str()
        ),
        ("ruin", 0, "nature")
    );
    assert_ne!((ruin.x, ruin.y), (0, 0));
    assert_eq!(
        c.biz.get_prefs(&c.member).await.unwrap().default_group,
        "nature"
    );

    // Within the grace minute: nothing. Strict mode: leaving the tab gives up as "left".
    let s3 = c
        .biz
        .start_session(
            &c.member,
            pb::StartSessionRequest {
                strict: 1,
                ..start(&c.org, 25, "")
            },
        )
        .await
        .unwrap();
    assert!(s3.strict);
    assert_eq!(s3.group_key, "nature", "the remembered default");
    c.now.fetch_add(30, Ordering::SeqCst);
    let left = c.biz.abandon_session(&c.member, &s3.id).await.unwrap();
    assert_eq!(left.end_reason, "left");
    assert!(left.building.is_none());

    // Breaks build nothing and may end early.
    let br = c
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
    c.now.fetch_add(60, Ordering::SeqCst);
    let fb = c
        .biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: br.id,
                note: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(fb.building.is_none());

    // Big buildings need hours first: 120 minutes now still makes an apartment.
    let big = c
        .biz
        .start_session(
            &c.member,
            pb::StartSessionRequest {
                group_key: "home".into(),
                ..start(&c.org, 120, "")
            },
        )
        .await
        .unwrap();
    c.now.fetch_add(120 * 60, Ordering::SeqCst);
    c.biz.current_session(&c.member).await.unwrap();
    let got = c.biz.get_city(&c.member, city(&c)).await.unwrap();
    assert_eq!((got.count, got.ruins), (2, 1));
    let apt = got
        .buildings
        .iter()
        .find(|x| x.session_id == big.id)
        .unwrap();
    assert_eq!(apt.template_key, "apartment");
    let cat = c
        .biz
        .get_catalog(
            &c.member,
            pb::GetCatalogRequest {
                org_id: c.org.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(cat.total_minutes, 145, "25 + 120: breaks don't count");
    assert!(cat.templates.iter().any(|t| t.key == "hut" && t.unlocked));
    assert!(cat
        .templates
        .iter()
        .any(|t| t.key == "skyscraper" && !t.unlocked));

    // Moving: onto a free lot yes, onto a taken one or across a road no. Ruins clear, buildings don't.
    let e = c
        .biz
        .move_building(
            &c.member,
            pb::MoveBuildingRequest {
                id: apt.id.clone(),
                x: 0,
                y: 0,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition);
    let moved = c
        .biz
        .move_building(
            &c.member,
            pb::MoveBuildingRequest {
                id: apt.id.clone(),
                x: 4,
                y: 4,
            },
        )
        .await
        .unwrap();
    assert_eq!((moved.x, moved.y), (4, 4));
    let e = c
        .biz
        .move_building(
            &c.owner,
            pb::MoveBuildingRequest {
                id: apt.id.clone(),
                x: 5,
                y: 5,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::NotFound, "only its owner moves it");
    assert_eq!(
        c.biz
            .clear_ruin(&c.member, &apt.id)
            .await
            .unwrap_err()
            .code(),
        Code::FailedPrecondition
    );
    assert!(c.biz.clear_ruin(&c.member, &ruin.id).await.unwrap().cleared);
    let got = c.biz.get_city(&c.member, city(&c)).await.unwrap();
    assert_eq!(got.ruins, 0);

    // Other members can look; a window filters by build date; outsiders can't.
    let theirs = c
        .biz
        .get_city(
            &c.owner,
            pb::GetCityRequest {
                user_id: c.member.clone(),
                ..city(&c)
            },
        )
        .await
        .unwrap();
    assert_eq!(theirs.count, 2);
    let none = c
        .biz
        .get_city(
            &c.member,
            pb::GetCityRequest {
                from: "2026-11-01".into(),
                to: "2026-11-30".into(),
                ..city(&c)
            },
        )
        .await
        .unwrap();
    assert_eq!(none.buildings.len(), 0);
    assert_eq!(
        c.biz
            .get_city(&c.outsider, city(&c))
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
}

#[tokio::test]
async fn city_off_keeps_the_old_rules() {
    let Some(c) = setup().await else { return };
    let s = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    c.now.fetch_add(15 * 60, Ordering::SeqCst);
    let f = c
        .biz
        .finish_session(
            &c.member,
            pb::FinishSessionRequest {
                id: s.id,
                note: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(f.building.is_none());
    assert!(!c.biz.get_prefs(&c.member).await.unwrap().city_enabled);
    let e = c
        .biz
        .get_city(
            &c.member,
            pb::GetCityRequest {
                org_id: c.org.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn city_limits_pauses_and_reports_unseen_endings() {
    let Some(c) = setup_with(true).await else {
        return;
    };
    let id = |s: &pb::Session| s.id.clone();

    // One pause per focus session.
    let s = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    assert_eq!((s.pauses_left, s.pause_resumes_at), (1, 0));
    c.now.fetch_add(60, Ordering::SeqCst);
    let p = c.biz.pause_session(&c.member, &id(&s)).await.unwrap();
    assert_eq!(p.status, "paused");
    assert_eq!(p.pauses_left, 0);
    assert_eq!(p.pause_resumes_at, p.paused_at + 300);
    // Left paused for 7 minutes: it resumed by itself after 5, counting only those 5.
    c.now.fetch_add(420, Ordering::SeqCst);
    let cur = c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .unwrap();
    assert_eq!(cur.status, "running");
    assert_eq!(cur.paused_seconds, 300);
    assert_eq!(cur.elapsed_seconds, 60 + 120);
    // No second pause.
    let e = c.biz.pause_session(&c.member, &id(&s)).await.unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition);

    // Nothing unseen while it runs; once it runs out away from the page, it is.
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    c.now.fetch_add(25 * 60, Ordering::SeqCst);
    let u = c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .unwrap();
    assert_eq!((u.id.as_str(), u.status.as_str()), (s.id.as_str(), "done"));
    assert!(u.building.as_ref().is_some_and(|b| b.tier > 0));
    // Shown once.
    c.biz.mark_session_seen(&c.member, &u.id).await.unwrap();
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    // Someone else can't mark it.
    let e = c.biz.mark_session_seen(&c.owner, &u.id).await.unwrap_err();
    assert_eq!(e.code(), Code::NotFound);

    // Giving up by hand is seen at once; strict mode leaving is reported, with its ruin.
    let g = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    c.now.fetch_add(120, Ordering::SeqCst);
    c.biz.cancel_session(&c.member, &id(&g)).await.unwrap();
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
    let l = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    c.now.fetch_add(120, Ordering::SeqCst);
    c.biz.abandon_session(&c.member, &id(&l)).await.unwrap();
    let u = c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .unwrap();
    assert_eq!(u.end_reason, "left");
    assert_eq!(
        u.building.as_ref().map(|b| b.template_key.as_str()),
        Some("ruin")
    );
    c.biz.mark_session_seen(&c.member, &u.id).await.unwrap();
    // Leaving in the first minute leaves nothing, so there is nothing to report.
    let q = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    c.now.fetch_add(10, Ordering::SeqCst);
    c.biz.abandon_session(&c.member, &id(&q)).await.unwrap();
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());

    // Breaks have no limit and never show up as unseen.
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
    assert_eq!(b.pauses_left, -1);
    c.biz.pause_session(&c.member, &id(&b)).await.unwrap();
    c.biz.resume_session(&c.member, &id(&b)).await.unwrap();
    c.biz.pause_session(&c.member, &id(&b)).await.unwrap();
    c.now.fetch_add(3_600, Ordering::SeqCst);
    let cur = c
        .biz
        .current_session(&c.member)
        .await
        .unwrap()
        .session
        .unwrap();
    assert_eq!(cur.status, "paused");
    c.now.fetch_add(13 * 3_600, Ordering::SeqCst);
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());

    // Unseen sessions older than a day are not brought up any more.
    let o = c
        .biz
        .start_session(&c.member, start(&c.org, 25, ""))
        .await
        .unwrap();
    c.now.fetch_add(26 * 60, Ordering::SeqCst);
    assert_eq!(
        c.biz
            .unseen_session(&c.member)
            .await
            .unwrap()
            .session
            .map(|x| x.id),
        Some(o.id)
    );
    c.now.fetch_add(25 * 3_600, Ordering::SeqCst);
    assert!(c
        .biz
        .unseen_session(&c.member)
        .await
        .unwrap()
        .session
        .is_none());
}
