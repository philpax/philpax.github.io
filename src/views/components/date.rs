use chrono::NaiveDate;
use paxhtml::{builder::Builder, bumpalo::Bump};

/// `<MonthDayDate date="2025-11-06" />`: `2025-11-06`, or `11-06` with `noyear`.
pub fn month_day_date<'bump>(
    bump: &'bump Bump,
    date: &str,
    noyear: bool,
) -> Result<paxhtml::Element<'bump>, String> {
    let b = Builder::new(bump);
    let parsed = parse_date(date)?;
    Ok(b.time([b.attr(("datetime", date))])(b.text(&if noyear {
        month_day(parsed)
    } else {
        display_date(parsed)
    })))
}

/// `<MonthDayDateRange start="…" end="…" />`: two dates joined by a dash.
pub fn month_day_date_range<'bump>(
    bump: &'bump Bump,
    start: &str,
    end: &str,
    noyear: bool,
) -> Result<paxhtml::Element<'bump>, String> {
    let b = Builder::new(bump);
    Ok(b.fragment([
        month_day_date(bump, start, noyear)?,
        b.span([b.attr(("aria-hidden", "true"))])(b.text(" \u{2013} ")),
        month_day_date(bump, end, noyear)?,
    ]))
}

/// An ISO 8601 date: `2025-09-06`.
pub fn display_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// A month and day with no year: `09-06`.
pub fn month_day(date: NaiveDate) -> String {
    date.format("%m-%d").to_string()
}

/// A timestamp to the minute, for tooltips: `2026-09-28 21:39 UTC`.
pub fn display_timestamp(datetime: chrono::DateTime<chrono::Utc>) -> String {
    datetime.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// Parses a `YYYY-MM-DD` date.
pub fn parse_date(date: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|e| format!("invalid date '{date}': {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let date = NaiveDate::from_ymd_opt(2025, 9, 6).unwrap();
        assert_eq!(display_date(date), "2025-09-06");
        assert_eq!(month_day(date), "09-06");
        let at = chrono::DateTime::parse_from_rfc3339("2026-09-28T21:39:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(display_timestamp(at), "2026-09-28 21:39 UTC");
    }
}
