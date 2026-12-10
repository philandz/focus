//! Session time, from the server clock only (refresh, sleep or a wrong phone clock change nothing).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTimes {
    pub planned_minutes: i32,
    pub started_at: i64,
    /// 0 unless paused now.
    pub paused_at: i64,
    /// Closed pauses.
    pub paused_seconds: i64,
    /// 0 while open.
    pub ended_at: i64,
}

impl SessionTimes {
    pub fn planned_seconds(&self) -> i64 {
        self.planned_minutes as i64 * 60
    }

    /// Counted seconds at `now` (never negative, never past the end).
    pub fn elapsed(&self, now: i64) -> i64 {
        let until = if self.ended_at > 0 {
            self.ended_at
        } else if self.paused_at > 0 {
            self.paused_at
        } else {
            now
        };
        (until - self.started_at - self.paused_seconds).max(0)
    }

    pub fn remaining(&self, now: i64) -> i64 {
        (self.planned_seconds() - self.elapsed(now)).max(0)
    }

    /// When a running session reaches its planned length, without a pause: the moment it did.
    /// Used to close sessions whose tab was closed: they end at the planned time, not "now".
    pub fn natural_end(&self) -> Option<i64> {
        (self.ended_at == 0 && self.paused_at == 0)
            .then(|| self.started_at + self.paused_seconds + self.planned_seconds())
    }

    /// Paused sessions left for this long are cancelled on the next read.
    pub const STALE_PAUSE_SECONDS: i64 = 12 * 3600;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> SessionTimes {
        SessionTimes {
            planned_minutes: 25,
            started_at: 1_000,
            paused_at: 0,
            paused_seconds: 0,
            ended_at: 0,
        }
    }

    #[test]
    fn counts_running_paused_and_ended_time() {
        let mut s = t();
        assert_eq!(s.elapsed(1_600), 600);
        assert_eq!(s.remaining(1_600), 900);
        s.paused_at = 1_300;
        assert_eq!(s.elapsed(5_000), 300, "a pause stops the clock");
        s.paused_at = 0;
        s.paused_seconds = 200;
        assert_eq!(s.elapsed(1_600), 400);
        assert_eq!(s.natural_end(), Some(1_000 + 200 + 1_500));
        s.ended_at = 1_500;
        assert_eq!(s.elapsed(9_999), 300);
        assert_eq!(s.natural_end(), None);
        assert_eq!(t().remaining(99_999), 0);
        assert_eq!(t().elapsed(900), 0, "clock skew never goes negative");
    }
}
