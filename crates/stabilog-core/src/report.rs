//! A plain-text summary of an issue, to paste into a bug report or a forum
//! post: what fails, since when, how often, on which kernel, and what
//! changed just before.

use crate::analysis::{Issue, Suspect, ago, predates_history};
use crate::event::{Boot, Event, Ts};

/// `fmt` formats a time in the reader's zone.
pub fn issue_report(
    events: &[Event],
    boots: &[Boot],
    issue: &Issue,
    suspects: &[Suspect],
    history_start: Ts,
    now: Ts,
    fmt: &dyn Fn(Ts) -> String,
) -> String {
    let mut out = String::new();
    let line = |out: &mut String, text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    line(&mut out, format!("Problem: {}", issue.title()));
    if issue.subject != issue.name() {
        line(&mut out, format!("Subject: {}", issue.subject));
    }
    if let Some(p) = &issue.package {
        line(&mut out, format!("Package: {p}"));
    }
    let since = if predates_history(issue, history_start) {
        format!(
            "{} (when the logs start; it may be older)",
            fmt(issue.first)
        )
    } else {
        fmt(issue.first)
    };
    line(&mut out, format!("First seen: {since}"));
    line(
        &mut out,
        format!(
            "Last seen: {} ({} ago)",
            fmt(issue.last),
            ago(now - issue.last)
        ),
    );
    line(
        &mut out,
        format!("Occurrences: {} on {} day(s)", issue.count(), issue.days),
    );
    let kernel_at = |t: Ts| {
        boots
            .iter()
            .find(|b| b.first <= t && t <= b.last.max(b.first))
            .and_then(|b| b.kernel.clone())
    };
    if let Some(k) = kernel_at(issue.first) {
        line(&mut out, format!("Kernel when it started: {k}"));
    }
    if let Some(k) = boots
        .iter()
        .max_by_key(|b| b.first)
        .and_then(|b| b.kernel.clone())
    {
        line(&mut out, format!("Kernel now: {k}"));
    }
    out.push('\n');
    if suspects.is_empty() {
        line(
            &mut out,
            "Changes in the week before it started: none recorded.".into(),
        );
    } else {
        let heading = if suspects.iter().any(|s| s.related) {
            "Related changes shortly before it started:"
        } else {
            "Nothing related changed shortly before it started. The closest changes:"
        };
        line(&mut out, heading.into());
        for s in suspects {
            let e = &events[s.event];
            line(&mut out, format!("- {}  {}", fmt(e.at), e.headline()));
            line(&mut out, format!("  ({})", s.reasons.join("; ")));
        }
    }
    out.push('\n');
    line(&mut out, "Most recent occurrences:".into());
    for &i in issue.events.iter().rev().take(5) {
        let e = &events[i];
        let detail = if e.detail.is_empty() {
            e.headline()
        } else {
            e.detail.clone()
        };
        line(&mut out, format!("- {}  {}", fmt(e.at), detail));
    }
    out.push('\n');
    line(
        &mut out,
        format!("(Summary from stabiLog {})", env!("CARGO_PKG_VERSION")),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{issues, merge, suspects};
    use crate::event::Kind;

    #[test]
    fn a_report_names_the_problem_its_start_and_suspects() {
        let day = 86_400;
        let mut up = Event::new("u".into(), 8 * day, Kind::Upgraded, "foo");
        up.old = Some("1.0".into());
        up.new = Some("1.1".into());
        let mut crash = Event::new("c".into(), 10 * day, Kind::AppCrash, "/usr/bin/foo");
        crash.detail = "SIGSEGV: Process 1 (foo) dumped core.".into();
        crash.package = Some("foo".into());
        let events = merge(vec![up, crash]);
        let date_of = |t: Ts| chrono::DateTime::from_timestamp(t, 0).unwrap().date_naive();
        let issue = &issues(&events, &date_of)[0];
        let s = suspects(&events, &[], issue);
        let text = issue_report(&events, &[], issue, &s, 0, 11 * day, &|t| {
            format!("day {}", t / day)
        });
        assert!(text.starts_with(
            "Problem: foo crashes\nSubject: /usr/bin/foo\nPackage: foo\nFirst seen: day 10\n"
        ));
        assert!(text.contains("Last seen: day 10 (24 hours ago)"));
        assert!(text.contains(
            "Related changes shortly before it started:\n- day 8  foo upgraded 1.0 to 1.1\n"
        ));
        assert!(text.contains("- day 10  SIGSEGV: Process 1 (foo) dumped core."));
    }
}
