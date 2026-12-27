use chrono::NaiveDate;
use paxhtml::Element;
use serde::Deserialize;

use super::{Component, month_day_date};
use crate::views::tree::{Loading, Rendering};

/// `<MonthDayDate date="2025-11-06" noyear />`
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonthDayDate {
    date: NaiveDate,
    #[serde(default, rename = "noyear")]
    no_year: bool,
}

impl Component for MonthDayDate {
    type Loaded = ();

    const IS_BLOCK: bool = false;

    async fn load(&self, _: &Loading<'_>) -> Result<(), String> {
        Ok(())
    }

    fn render<'a>(&self, rendering: Rendering<'a>, (): &(), _: Element<'a>) -> Element<'a> {
        month_day_date(rendering.bump, self.date, self.no_year)
    }
}
