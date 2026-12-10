//! Input validation. Everything here is pure; biz adds the checks that need the database.

use chrono::NaiveDate;
use tonic::Status;

use crate::pb::service::focus as pb;

pub const SESSION_KINDS: [&str; 3] = ["focus", "short_break", "long_break"];
pub const HABIT_KINDS: [&str; 3] = ["check", "count", "duration"];
pub const PERIODS: [&str; 2] = ["day", "week"];
pub const MAX_PLANNED_MINUTES: i32 = 180;
/// Stats and history windows.
pub const MAX_WINDOW_DAYS: i64 = 400;
/// Check-ins can be backfilled this far.
pub const MAX_BACKFILL_DAYS: i64 = 366;

pub fn user_id_from_metadata(meta: &tonic::metadata::MetadataMap) -> Result<String, Status> {
    meta.get("x-user-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Status::unauthenticated("missing x-user-id metadata"))
}

pub fn id(field: &str, v: &str) -> Result<(), Status> {
    if v.is_empty() || v.len() > 36 {
        return Err(Status::invalid_argument(format!("{field} is required")));
    }
    Ok(())
}

pub fn parse_date(field: &str, v: &str) -> Result<NaiveDate, Status> {
    NaiveDate::parse_from_str(v.trim(), "%Y-%m-%d")
        .map_err(|_| Status::invalid_argument(format!("{field} must be YYYY-MM-DD")))
}

fn text(field: &str, v: &str, max: usize, required: bool) -> Result<String, Status> {
    let v = v.trim();
    if required && v.is_empty() {
        return Err(Status::invalid_argument(format!("{field} is required")));
    }
    if v.chars().count() > max {
        return Err(Status::invalid_argument(format!(
            "{field} must be at most {max} characters"
        )));
    }
    Ok(v.to_string())
}

/// `from..=to`, at most [`MAX_WINDOW_DAYS`] days.
pub fn window(from: &str, to: &str) -> Result<(NaiveDate, NaiveDate), Status> {
    let f = parse_date("from", from)?;
    let t = parse_date("to", to)?;
    if t < f {
        return Err(Status::invalid_argument("to must not be before from"));
    }
    if (t - f).num_days() > MAX_WINDOW_DAYS {
        return Err(Status::invalid_argument(
            "the window is limited to 400 days",
        ));
    }
    Ok((f, t))
}

#[derive(Debug, Clone, PartialEq)]
pub struct StartFields {
    pub group_key: String,
    /// None = the person's setting.
    pub strict: Option<bool>,
    pub kind: String,
    pub planned_minutes: i32,
    pub task_id: Option<String>,
    pub label: String,
}

pub fn start_input(r: &pb::StartSessionRequest) -> Result<StartFields, Status> {
    let kind = if r.kind.trim().is_empty() {
        "focus"
    } else {
        r.kind.trim()
    };
    if !SESSION_KINDS.contains(&kind) {
        return Err(Status::invalid_argument(
            "kind must be focus, short_break or long_break",
        ));
    }
    if !(1..=MAX_PLANNED_MINUTES).contains(&r.planned_minutes) {
        return Err(Status::invalid_argument(
            "planned_minutes must be between 1 and 180",
        ));
    }
    let task = r.task_id.trim();
    if task.len() > 36 {
        return Err(Status::invalid_argument("task_id is too long"));
    }
    let group = r.group_key.trim();
    if !group.is_empty() && crate::manager::biz::city::catalog().group(group).is_none() {
        return Err(Status::invalid_argument("unknown building group"));
    }
    let strict = match r.strict {
        0 => None,
        1 => Some(true),
        2 => Some(false),
        _ => return Err(Status::invalid_argument("strict is 0, 1 or 2")),
    };
    Ok(StartFields {
        group_key: group.to_string(),
        strict,
        kind: kind.to_string(),
        planned_minutes: r.planned_minutes,
        task_id: (!task.is_empty()).then(|| task.to_string()),
        label: text("label", &r.label, 200, false)?,
    })
}

pub fn note(v: &str) -> Result<String, Status> {
    text("note", v, 1000, false)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HabitFields {
    pub name: String,
    pub kind: String,
    pub period: String,
    pub target: i32,
    pub unit: String,
    pub color: String,
    pub icon: String,
    pub rest_weekdays: Vec<i32>,
    pub archived: bool,
}

pub fn habit_input(input: Option<&pb::HabitInput>) -> Result<HabitFields, Status> {
    let h = input.ok_or_else(|| Status::invalid_argument("habit is required"))?;
    let kind = if h.kind.is_empty() {
        "check"
    } else {
        h.kind.as_str()
    };
    if !HABIT_KINDS.contains(&kind) {
        return Err(Status::invalid_argument(
            "kind must be check, count or duration",
        ));
    }
    let period = if h.period.is_empty() {
        "day"
    } else {
        h.period.as_str()
    };
    if !PERIODS.contains(&period) {
        return Err(Status::invalid_argument("period must be day or week"));
    }
    // A daily check habit is done once a day; anything else needs a goal.
    let target = if kind == "check" && period == "day" {
        1
    } else {
        h.target
    };
    let max = match (kind, period) {
        ("check", _) => 7,
        ("duration", "day") => 1440,
        ("duration", _) => 10080,
        _ => 100_000,
    };
    if !(1..=max).contains(&target) {
        return Err(Status::invalid_argument(format!(
            "target must be between 1 and {max}"
        )));
    }
    let color = h.color.trim();
    if !color.is_empty()
        && !(color.len() == 7
            && color.starts_with('#')
            && color[1..].chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(Status::invalid_argument("color must look like #22c55e"));
    }
    let mut rest: Vec<i32> = h.rest_weekdays.clone();
    rest.sort_unstable();
    rest.dedup();
    if rest.iter().any(|d| !(0..=6).contains(d)) {
        return Err(Status::invalid_argument(
            "rest_weekdays are 0 (Sunday) to 6 (Saturday)",
        ));
    }
    if rest.len() == 7 {
        return Err(Status::invalid_argument(
            "a habit needs at least one active day",
        ));
    }
    Ok(HabitFields {
        name: text("name", &h.name, 120, true)?,
        kind: kind.to_string(),
        period: period.to_string(),
        target,
        unit: text("unit", &h.unit, 20, false)?,
        color: color.to_string(),
        icon: text("icon", &h.icon, 40, false)?,
        rest_weekdays: rest,
        archived: h.archived,
    })
}

/// A check-in value for a habit kind: check habits store 0/1, minutes are capped at a day.
pub fn checkin_value(kind: &str, value: i32) -> Result<i32, Status> {
    if value < 0 {
        return Err(Status::invalid_argument("value must not be negative"));
    }
    Ok(match kind {
        "check" => value.min(1),
        "duration" if value > 1440 => {
            return Err(Status::invalid_argument("a day has 1440 minutes"))
        }
        _ if value > 100_000 => return Err(Status::invalid_argument("value is too large")),
        _ => value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn habit() -> pb::HabitInput {
        pb::HabitInput {
            name: " Uống nước ".into(),
            kind: "count".into(),
            period: "day".into(),
            target: 8,
            unit: "ly".into(),
            rest_weekdays: vec![6, 0, 6],
            ..Default::default()
        }
    }

    #[test]
    fn habits() {
        let h = habit_input(Some(&habit())).unwrap();
        assert_eq!(h.name, "Uống nước");
        assert_eq!(h.rest_weekdays, vec![0, 6]);
        let check = habit_input(Some(&pb::HabitInput {
            name: "Đọc".into(),
            target: 0,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            (check.kind.as_str(), check.period.as_str(), check.target),
            ("check", "day", 1)
        );
        for bad in [
            pb::HabitInput {
                name: "".into(),
                ..habit()
            },
            pb::HabitInput {
                target: 0,
                ..habit()
            },
            pb::HabitInput {
                kind: "x".into(),
                ..habit()
            },
            pb::HabitInput {
                period: "month".into(),
                ..habit()
            },
            pb::HabitInput {
                color: "red".into(),
                ..habit()
            },
            pb::HabitInput {
                rest_weekdays: vec![7],
                ..habit()
            },
            pb::HabitInput {
                rest_weekdays: (0..7).collect(),
                ..habit()
            },
            pb::HabitInput {
                kind: "check".into(),
                period: "week".into(),
                target: 8,
                ..habit()
            },
        ] {
            assert!(habit_input(Some(&bad)).is_err(), "{bad:?}");
        }
        assert!(habit_input(None).is_err());
    }

    #[test]
    fn sessions_and_values() {
        let r = pb::StartSessionRequest {
            planned_minutes: 25,
            label: " viết ".into(),
            ..Default::default()
        };
        let s = start_input(&r).unwrap();
        assert_eq!(
            (s.kind.as_str(), s.label.as_str(), s.task_id),
            ("focus", "viết", None)
        );
        assert!(start_input(&pb::StartSessionRequest {
            group_key: "castle".into(),
            ..r.clone()
        })
        .is_err());
        assert!(start_input(&pb::StartSessionRequest {
            strict: 3,
            ..r.clone()
        })
        .is_err());
        let g = start_input(&pb::StartSessionRequest {
            group_key: "nature".into(),
            strict: 1,
            ..r.clone()
        })
        .unwrap();
        assert_eq!((g.group_key.as_str(), g.strict), ("nature", Some(true)));
        assert!(start_input(&pb::StartSessionRequest {
            planned_minutes: 0,
            ..r.clone()
        })
        .is_err());
        assert!(start_input(&pb::StartSessionRequest {
            planned_minutes: 181,
            ..r.clone()
        })
        .is_err());
        assert!(start_input(&pb::StartSessionRequest {
            kind: "nap".into(),
            ..r
        })
        .is_err());
        assert_eq!(checkin_value("check", 5).unwrap(), 1);
        assert_eq!(checkin_value("count", 0).unwrap(), 0);
        assert!(checkin_value("duration", 1441).is_err());
        assert!(checkin_value("count", -1).is_err());
        assert!(window("2026-01-01", "2026-12-31").is_ok());
        assert!(window("2026-01-01", "2027-03-01").is_err());
        assert!(window("2026-02-01", "2026-01-01").is_err());
    }
}
