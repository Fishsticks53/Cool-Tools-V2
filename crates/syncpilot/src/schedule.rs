//! When is a repository due? Pure arithmetic on unix seconds plus the
//! local UTC offset, so it is testable without a clock. A slot missed while
//! the app was closed runs once on the next check, not once per slot.

use crate::model::Schedule;

/// The most recent daily slot at or before `now` (unix seconds).
fn latest_daily_slot(hour: u8, minute: u8, now: i64, offset: i64) -> i64 {
    let local = now + offset;
    let day_start = local - local.rem_euclid(86_400);
    let slot_local = day_start + i64::from(hour) * 3600 + i64::from(minute) * 60;
    let slot = slot_local - offset;
    if slot <= now { slot } else { slot - 86_400 }
}

pub fn is_due(
    schedule: &Schedule,
    since: Option<i64>,
    last: Option<i64>,
    now: i64,
    offset: i64,
) -> bool {
    let floor = since.into_iter().chain(last).max();
    match *schedule {
        Schedule::Off => false,
        Schedule::Daily { hour, minute } => {
            let slot = latest_daily_slot(hour, minute, now, offset);
            floor.is_none_or(|f| slot > f)
        }
        Schedule::EveryNHours { hours } => {
            let period = i64::from(hours.max(1)) * 3600;
            floor.is_none_or(|f| now - f >= period)
        }
    }
}

/// The next time the schedule will fire, if any.
pub fn next_run(
    schedule: &Schedule,
    since: Option<i64>,
    last: Option<i64>,
    now: i64,
    offset: i64,
) -> Option<i64> {
    if is_due(schedule, since, last, now, offset) {
        return Some(now);
    }
    let floor = since.into_iter().chain(last).max();
    match *schedule {
        Schedule::Off => None,
        Schedule::Daily { hour, minute } => {
            Some(latest_daily_slot(hour, minute, now, offset) + 86_400)
        }
        Schedule::EveryNHours { hours } => floor.map(|f| f + i64::from(hours.max(1)) * 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    // 2026-12-19 00:00 UTC
    const D0: i64 = 1_797_638_400;

    #[test]
    fn daily_runs_once_after_the_slot() {
        let s = Schedule::Daily {
            hour: 8,
            minute: 30,
        };
        let slot = D0 + 8 * 3600 + 30 * 60;
        assert!(!is_due(&s, Some(D0), None, slot - 60, 0));
        assert!(is_due(&s, Some(D0), None, slot + 60, 0));
        assert!(!is_due(&s, Some(D0), Some(slot + 60), slot + 3600, 0));
        // Missed for three days: due once.
        assert!(is_due(&s, Some(D0), Some(slot + 60), slot + 3 * DAY + 5, 0));
    }

    #[test]
    fn daily_respects_the_local_offset() {
        // 08:30 in UTC+05:30 is 03:00 UTC.
        let s = Schedule::Daily {
            hour: 8,
            minute: 30,
        };
        let off = 5 * 3600 + 1800;
        assert!(!is_due(&s, Some(D0), None, D0 + 2 * 3600 + 59 * 60, off));
        assert!(is_due(&s, Some(D0), None, D0 + 3 * 3600 + 60, off));
        assert_eq!(
            next_run(&s, Some(D0), None, D0 + 60, off),
            Some(D0 + 3 * 3600)
        );
    }

    #[test]
    fn every_n_hours_and_off() {
        let s = Schedule::EveryNHours { hours: 6 };
        assert!(!is_due(&s, Some(D0), None, D0 + 5 * 3600, 0));
        assert!(is_due(&s, Some(D0), None, D0 + 6 * 3600, 0));
        assert_eq!(
            next_run(&s, Some(D0), None, D0 + 3600, 0),
            Some(D0 + 6 * 3600)
        );
        assert!(!is_due(&Schedule::Off, None, None, D0, 0));
        assert_eq!(next_run(&Schedule::Off, None, None, D0, 0), None);
    }
}
