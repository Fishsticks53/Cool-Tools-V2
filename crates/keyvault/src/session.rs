//! Session limits (FR-KV-005): locks after 10 minutes without activity and
//! 30 minutes after unlocking, whatever happens.

pub const IDLE_SECONDS: u64 = 600;
pub const HARD_SECONDS: u64 = 1800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockReason {
    Idle,
    HardLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    unlocked_at: u64,
    last_activity: u64,
}

impl Session {
    pub fn start(now: u64) -> Self {
        Session {
            unlocked_at: now,
            last_activity: now,
        }
    }

    pub fn touch(&mut self, now: u64) {
        self.last_activity = self.last_activity.max(now);
    }

    /// Why the session should end now, if it should.
    pub fn expired(&self, now: u64) -> Option<LockReason> {
        if now >= self.unlocked_at + HARD_SECONDS {
            Some(LockReason::HardLimit)
        } else if now >= self.last_activity + IDLE_SECONDS {
            Some(LockReason::Idle)
        } else {
            None
        }
    }

    /// Seconds until the vault locks by itself.
    pub fn remaining(&self, now: u64) -> u64 {
        let hard = (self.unlocked_at + HARD_SECONDS).saturating_sub(now);
        let idle = (self.last_activity + IDLE_SECONDS).saturating_sub(now);
        hard.min(idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_and_hard_limits() {
        let mut s = Session::start(1000);
        assert_eq!(s.expired(1000 + 599), None);
        assert_eq!(s.expired(1000 + 600), Some(LockReason::Idle));
        s.touch(1500);
        assert_eq!(s.expired(1600), None);
        assert_eq!(s.remaining(1600), 500);
        // Activity can't extend past the hard limit.
        s.touch(2700);
        assert_eq!(s.expired(2800), Some(LockReason::HardLimit));
        assert_eq!(s.remaining(2799), 1);
    }
}
