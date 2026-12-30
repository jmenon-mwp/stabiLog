//! The history, loaded and analyzed, as the window, the tray and the
//! command line show it.

use chrono::{DateTime, Local, NaiveDate};
use stabilog_core::analysis::{self, Day, Issue, Suspect};
use stabilog_core::{Boot, Event, Kind, Ts};

use crate::store::Store;

pub struct Model {
    pub events: Vec<Event>,
    pub boots: Vec<Boot>,
    pub issues: Vec<Issue>,
    /// The oldest record.
    pub history_start: Ts,
    /// What limits the history (from the last scan), if anything.
    pub note: Option<String>,
    pub last_scan: Option<Ts>,
    pub demo: bool,
}

pub fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

/// The local date of a time.
pub fn date_of(t: Ts) -> NaiveDate {
    DateTime::from_timestamp(t, 0)
        .map(|t| t.with_timezone(&Local).date_naive())
        .unwrap_or_default()
}

/// "Tue 30 Dec 14:05", local time.
pub fn when(t: Ts) -> String {
    DateTime::from_timestamp(t, 0)
        .map(|t| {
            t.with_timezone(&Local)
                .format("%a %-d %b %Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// "14:05".
pub fn time_of_day(t: Ts) -> String {
    DateTime::from_timestamp(t, 0)
        .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

impl Model {
    pub fn load(store: &Store, current_boot: Option<&str>) -> Result<Model, String> {
        let boots = store.boots(current_boot)?;
        let events = analysis::drop_shutdown_noise(analysis::merge(store.events()?), &boots);
        Ok(Model::from_parts(
            events,
            boots,
            store.get("note").filter(|n| !n.is_empty()),
            store.get("last_scan").and_then(|v| v.parse().ok()),
            false,
        ))
    }

    pub fn demo() -> Model {
        let (mut events, boots) = stabilog_core::demo::history(now());
        events.extend(analysis::boot_events(&boots));
        Model::from_parts(analysis::merge(events), boots, None, Some(now()), true)
    }

    fn from_parts(
        events: Vec<Event>,
        boots: Vec<Boot>,
        note: Option<String>,
        last_scan: Option<Ts>,
        demo: bool,
    ) -> Model {
        let issues = analysis::issues(&events, &date_of);
        let history_start = events
            .iter()
            .map(|e| e.at)
            .chain(boots.iter().map(|b| b.first))
            .min()
            .unwrap_or_else(now);
        Model {
            events,
            boots,
            issues,
            history_start,
            note,
            last_scan,
            demo,
        }
    }

    pub fn days(&self, count: u64) -> Vec<Day> {
        let today = date_of(now());
        let first = today - chrono::Days::new(count.saturating_sub(1));
        analysis::days(&self.events, first, today, &date_of)
    }

    pub fn index_now(&self) -> f64 {
        self.days(1).last().map_or(10.0, |d| d.index)
    }

    pub fn suspects(&self, issue: &Issue) -> Vec<Suspect> {
        analysis::suspects(&self.events, &self.boots, issue)
    }

    pub fn report(&self, issue: &Issue) -> String {
        stabilog_core::report::issue_report(
            &self.events,
            &self.boots,
            issue,
            &self.suspects(issue),
            self.history_start,
            now(),
            &when,
        )
    }

    /// Problems in the last `days` days, by kind, most first.
    pub fn recent_counts(&self, days: i64) -> Vec<(Kind, usize)> {
        let since = now() - days * 86_400;
        let mut counts: Vec<(Kind, usize)> = Vec::new();
        for e in self
            .events
            .iter()
            .filter(|e| e.kind.is_problem() && e.at >= since)
        {
            match counts.iter_mut().find(|(kind, _)| *kind == e.kind) {
                Some((_, n)) => *n += 1,
                None => counts.push((e.kind, 1)),
            }
        }
        counts.sort_by_key(|c| std::cmp::Reverse(c.1));
        counts
    }

    /// The most recent problems, newest first.
    pub fn recent_problems(&self, n: usize) -> Vec<&Event> {
        self.events
            .iter()
            .rev()
            .filter(|e| e.kind.is_problem())
            .take(n)
            .collect()
    }
}
