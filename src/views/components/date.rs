use chrono::NaiveDate;
use paxhtml::{Element, bumpalo::Bump, html};

/// `2025-11-06`, or `11-06` with `no_year`.
pub fn month_day_date(bump: &Bump, date: NaiveDate, no_year: bool) -> Element<'_> {
    let text = match no_year {
        true => month_day(date),
        false => display_date(date),
    };
    html! { in bump; <time datetime={display_date(date)}>{text}</time> }
}

/// Two dates joined by a dash.
pub fn month_day_date_range(
    bump: &Bump,
    start: NaiveDate,
    end: NaiveDate,
    no_year: bool,
) -> Element<'_> {
    html! { in bump;
        <>
            {month_day_date(bump, start, no_year)}
            <span ariaHidden="true">" \u{2013} "</span>
            {month_day_date(bump, end, no_year)}
        </>
    }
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
