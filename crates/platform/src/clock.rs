//! Local wall-clock time for the Home greeting and date line.

/// Local date and time parts. `weekday` is 0 = Sunday.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
}

/// The current local time. On Windows this is the system local time; on
/// other systems (development only) it is UTC.
pub fn now() -> LocalTime {
    #[cfg(windows)]
    {
        crate::windows_impl::local_time()
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        from_unix_utc(secs)
    }
}

/// Converts Unix seconds to UTC parts (civil-from-days algorithm).
pub fn from_unix_utc(secs: u64) -> LocalTime {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as u32;
    let weekday = ((days + 4).rem_euclid(7)) as u32;
    LocalTime {
        year,
        month,
        day,
        weekday,
        hour: (rem / 3600) as u32,
        minute: ((rem % 3600) / 60) as u32,
    }
}

/// "Good morning" (before 12), "Good afternoon" (12–17), "Good evening".
pub fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// For example "Sat 19 Dec".
pub fn short_date(t: &LocalTime) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let wd = DAYS[(t.weekday % 7) as usize];
    let m = MONTHS[((t.month.clamp(1, 12)) - 1) as usize];
    format!("{wd} {} {m}", t.day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_conversion() {
        // 2026-12-19 07:21:06 UTC was a Saturday.
        let t = from_unix_utc(1_797_664_866);
        assert_eq!(
            (t.year, t.month, t.day, t.weekday, t.hour, t.minute),
            (2026, 12, 19, 6, 7, 21)
        );
        let t = from_unix_utc(0);
        assert_eq!((t.year, t.month, t.day, t.weekday), (1970, 1, 1, 4));
        assert_eq!(short_date(&from_unix_utc(1_797_664_866)), "Sat 19 Dec");
    }

    #[test]
    fn greetings() {
        assert_eq!(greeting(6), "Good morning");
        assert_eq!(greeting(13), "Good afternoon");
        assert_eq!(greeting(21), "Good evening");
    }
}
