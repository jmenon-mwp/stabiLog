//! Crash reports from apport, Ubuntu's crash reporter, in `/var/crash`.
//! When apport handles crashes, systemd-coredump doesn't see them, so these
//! are the only record. A report is `Key: value` lines (long values continue
//! on lines starting with a space); only the first few keys are needed:
//!
//! ```text
//! ProblemType: Crash
//! Date: Tue Dec 30 08:42:56 2026
//! ExecutablePath: /usr/bin/foo
//! Package: foo 1.2-3
//! Signal: 11
//! ```

use chrono::NaiveDateTime;

use crate::event::{Event, Kind, Ts};

/// The crash in a report's text, if it is a crash. `to_utc` converts the
/// report's local time.
pub fn parse(text: &str, to_utc: &dyn Fn(NaiveDateTime) -> Option<Ts>) -> Option<Event> {
    let mut problem = None;
    let mut date = None;
    let mut exe = None;
    let mut package = None;
    let mut signal = None;
    for line in text.lines() {
        if line.starts_with(' ') {
            continue;
        }
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        match key {
            "ProblemType" => problem = Some(value.trim()),
            "Date" => date = Some(value.trim()),
            "ExecutablePath" => exe = Some(value.trim()),
            "Package" => package = value.split_whitespace().next(),
            "Signal" => signal = Some(value.trim()),
            _ => {}
        }
        if problem.is_some()
            && date.is_some()
            && exe.is_some()
            && package.is_some()
            && signal.is_some()
        {
            break;
        }
    }
    if problem != Some("Crash") {
        return None;
    }
    let (date, exe) = (date?, exe?);
    let when = NaiveDateTime::parse_from_str(date, "%a %b %e %H:%M:%S %Y").ok()?;
    let mut event = Event::new(
        format!("apport {exe} {date}"),
        to_utc(when)?,
        Kind::AppCrash,
        exe,
    );
    event.package = package.map(str::to_string);
    event.detail = match signal {
        Some(s) => format!("Signal {s} (crash report from apport)"),
        None => "Crash report from apport".into(),
    };
    Some(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(t: NaiveDateTime) -> Option<Ts> {
        Some(t.and_utc().timestamp())
    }

    #[test]
    fn reads_a_crash_report() {
        let text = "ProblemType: Crash\nArchitecture: amd64\nDate: Tue Dec  1 00:42:04 2026\n\
            ExecutablePath: /usr/bin/foo\nPackage: foo 1.2-3\nSignal: 11\nCoreDump: base64\n H4sICAAAAAAC/0NvcmVEdW1wAA==\n";
        let e = parse(text, &utc).unwrap();
        assert_eq!(
            (e.kind, e.subject.as_str(), e.at),
            (Kind::AppCrash, "/usr/bin/foo", 1_796_085_724)
        );
        assert_eq!(e.package.as_deref(), Some("foo"));
        assert_eq!(e.detail, "Signal 11 (crash report from apport)");
    }

    #[test]
    fn other_problem_types_are_skipped() {
        let text =
            "ProblemType: Package\nDate: Tue Dec  1 00:42:04 2026\nExecutablePath: /usr/bin/foo\n";
        assert!(parse(text, &utc).is_none());
    }
}
