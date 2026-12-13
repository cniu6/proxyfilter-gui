//! UTC calendar days, independent of locale, DST and timezone settings.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

#[derive(Clone, Copy)]
pub(super) struct Stamp(pub(super) u64);

impl Stamp {
    pub(super) fn now() -> Self {
        Self(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        )
    }

    /// YYYYMMDD for the first retained UTC day, inclusive of today.
    pub(super) fn cutoff(self, days: u16) -> u32 {
        calendar((self.0 / DAY).saturating_sub(u64::from(days.saturating_sub(1))))
    }

    pub(super) fn date(self) -> u32 {
        calendar(self.0 / DAY)
    }

    pub(super) fn utc(self) -> String {
        let date = self.date();
        let secs = self.0 % DAY;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            date / 10_000,
            date / 100 % 100,
            date % 100,
            secs / 3600,
            secs / 60 % 60,
            secs % 60
        )
    }
}

fn month_length(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

pub(super) fn valid_date(date: u32) -> bool {
    let year = date / 10_000;
    (1970..=9999).contains(&year)
        && (1..=month_length(year, date / 100 % 100)).contains(&(date % 100))
}

// Only invoked for accepted events and maintenance, never on a render path.
fn calendar(mut days: u64) -> u32 {
    for year in 1970..=9999 {
        let year_days = 337 + u64::from(month_length(year, 2));
        if days >= year_days {
            days -= year_days;
            continue;
        }
        for month in 1..=12 {
            let count = u64::from(month_length(year, month));
            if days < count {
                return year * 10_000 + month * 100 + days as u32 + 1;
            }
            days -= count;
        }
    }
    99_991_231
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates_and_inclusive_retention() {
        assert_eq!(Stamp(0).utc(), "1970-01-01T00:00:00Z");
        assert_eq!(Stamp(951_868_799).utc(), "2000-02-29T23:59:59Z");
        let march = Stamp(951_868_800);
        assert_eq!(march.utc(), "2000-03-01T00:00:00Z");
        assert_eq!(march.cutoff(2), 20000229);
        assert_eq!(march.cutoff(14), 20000217);
        assert!(valid_date(20000229));
        assert!(!valid_date(21000229));
        assert!(!valid_date(20260431));
        assert!(!valid_date(20261301));
    }
}
