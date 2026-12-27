use chrono::NaiveDate;
use paxhtml::Element;
use serde::Deserialize;

use super::{Component, month_day_date_range};
use crate::views::tree::{Loading, Rendering};

/// `<MonthDayDateRange start="2025-11-06" end="2025-12-14" noyear />`
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonthDayDateRange {
    start: NaiveDate,
    end: NaiveDate,
    #[serde(default, rename = "noyear")]
    no_year: bool,
}

impl Component for MonthDayDateRange {
    type Loaded = ();

    const IS_BLOCK: bool = false;

    async fn load(&self, _: &Loading<'_>) -> Result<(), String> {
        Ok(())
    }

    fn render<'a>(&self, rendering: Rendering<'a>, (): &(), _: Element<'a>) -> Element<'a> {
        month_day_date_range(rendering.bump, self.start, self.end, self.no_year)
    }
}
