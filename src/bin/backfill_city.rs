//! Focus City backfill (Life OS M6b): gives past focus sessions their building.
//!
//! Dry run by default: prints what it would build. `--apply` writes. Safe to run again (a session
//! gets at most one building). Only sessions that ran their full planned time build (the city's
//! rule); sessions cut short or given up before the city existed leave nothing — no ruins for
//! choices made under the old rules.
//!
//! ```text
//! DATABASE_URL=... cargo run --bin backfill_city            # report
//! DATABASE_URL=... cargo run --bin backfill_city -- --apply # build
//! ```

use std::collections::{BTreeMap, HashMap};

use focus::manager::biz::city::{self, Outcome};
use focus::manager::biz::day_of;
use focus::manager::biz::timer::SessionTimes;
use focus::manager::repository::{FocusRepository, NewBuilding};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let apply = std::env::args().any(|a| a == "--apply");
    let url = std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("DATABASE_URL not set"))?;
    let repo = FocusRepository::new(&url).await?;
    let catalog = city::catalog();

    // Unlocks follow the focus done before each session, oldest first.
    let mut totals: HashMap<(String, String), i32> = HashMap::new();
    let mut built: BTreeMap<String, u32> = BTreeMap::new();
    let (mut seen, mut skipped, mut cursor) = (0u32, 0u32, i64::MIN);
    loop {
        let page = repo.sessions_without_building(cursor, 500).await?;
        let Some(last) = page.last() else { break };
        cursor = last.started_at;
        for s in &page {
            seen += 1;
            let t = SessionTimes {
                planned_minutes: s.planned_minutes,
                started_at: s.started_at,
                paused_at: s.paused_at,
                paused_seconds: s.paused_seconds,
                ended_at: s.ended_at,
            };
            let elapsed = t.elapsed(s.ended_at);
            let key = (s.org_id.clone(), s.user_id.clone());
            let total = *totals.get(&key).unwrap_or(&0);
            if s.status == "done" {
                *totals.entry(key).or_default() += (elapsed / 60) as i32;
            }
            if city::outcome(&s.kind, &s.status, s.planned_minutes, elapsed) != Outcome::Build {
                skipped += 1;
                continue;
            }
            let group = catalog.group_or_default(&s.group_key);
            let Some(tpl) = city::pick(group, s.planned_minutes, total) else {
                skipped += 1;
                continue;
            };
            *built.entry(tpl.key.clone()).or_default() += 1;
            if apply {
                repo.add_building_for_closed(
                    s,
                    &NewBuilding {
                        template_key: tpl.key.clone(),
                        group_key: group.key.clone(),
                        tier: tpl.tier,
                        seed: city::seed_of(&s.id),
                        catalog_ver: catalog.version,
                        width: tpl.width,
                        depth: tpl.depth,
                        minutes: (elapsed / 60) as i32,
                        built_at: s.ended_at,
                        day: day_of(s.ended_at),
                    },
                )
                .await?;
            }
        }
    }

    println!(
        "{} — sessions without a building: {seen}",
        if apply { "APPLIED" } else { "DRY RUN" }
    );
    println!("  build: {}", built.values().sum::<u32>());
    for (k, n) in &built {
        println!("    {k:<20} {n}");
    }
    println!("  nothing (short, cut short, given up, breaks): {skipped}");
    if !apply {
        println!("Run again with --apply to build.");
    }
    Ok(())
}
