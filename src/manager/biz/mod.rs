//! Business rules of the focus service.

pub mod city;
pub mod city_ops;
pub mod habits;
pub mod sessions;
pub mod timer;

use std::sync::Arc;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use chrono_tz::Asia::Ho_Chi_Minh;
use tonic::Status;

use crate::manager::client::{OrgDirectory, Role};
use crate::manager::repository::FocusRepository;

/// Module key in identity's `org_modules` (ADR-0002).
pub const MODULE: &str = "focus";

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

pub struct FocusBiz {
    pub(crate) repo: FocusRepository,
    pub(crate) orgs: Arc<dyn OrgDirectory>,
    pub(crate) clock: Clock,
    /// Focus City (M6b, `FEATURE_FOCUS_CITY`): sessions build; no early finish for focus.
    pub(crate) city: bool,
}

/// The caller inside one org (ADR-0001 §8).
#[derive(Debug, Clone)]
pub struct Scope {
    pub org_id: String,
    pub user_id: String,
    pub role: Role,
}

impl Scope {
    /// Members edit what they created; owner/admin edit everything (ADR-0001 §4).
    pub fn can_edit(&self, created_by: &str) -> bool {
        self.role.manages() || created_by == self.user_id
    }
}

pub(crate) fn db_err(e: impl std::fmt::Display) -> Status {
    tracing::error!("focus database error: {e}");
    Status::internal("database error")
}

/// The Vietnamese calendar day of a Unix time.
pub fn day_of(ts: i64) -> NaiveDate {
    Ho_Chi_Minh
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.date_naive())
        .unwrap_or_default()
}

impl FocusBiz {
    pub fn new(repo: FocusRepository, orgs: Arc<dyn OrgDirectory>) -> Self {
        Self {
            repo,
            orgs,
            clock: Arc::new(Utc::now),
            city: false,
        }
    }

    /// Turns Focus City on (see `FEATURE_FOCUS_CITY`).
    pub fn with_city(mut self, on: bool) -> Self {
        self.city = on;
        self
    }

    /// For tests: a controlled "now".
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub fn now_ts(&self) -> i64 {
        (self.clock)().timestamp()
    }

    /// Today in Vietnam.
    pub fn today(&self) -> NaiveDate {
        day_of(self.now_ts())
    }

    /// Resolves the caller in `org_id`. Not a member → NotFound; module off → FailedPrecondition.
    pub async fn scope(&self, user_id: &str, org_id: &str) -> Result<Scope, Status> {
        crate::manager::validate::id("org_id", org_id)?;
        let role = self.orgs.role(user_id, org_id).await?;
        if !role.is_member() {
            return Err(Status::not_found("organization not found"));
        }
        if !self.orgs.module_enabled(org_id, MODULE).await? {
            return Err(Status::failed_precondition(
                "the focus module is off for this organization",
            ));
        }
        Ok(Scope {
            org_id: org_id.to_string(),
            user_id: user_id.to_string(),
            role,
        })
    }
}
