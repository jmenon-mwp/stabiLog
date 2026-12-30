//! Package changes from dpkg's log (`/var/log/dpkg.log` and its rotated
//! copies). It covers every install, upgrade and removal, whether apt,
//! a software center or `dpkg -i` made it. Lines look like:
//!
//! ```text
//! 2026-12-01 00:42:04 upgrade rsync:amd64 3.2.7-1ubuntu1.5 3.2.8-0ubuntu0.24.04.1
//! 2026-12-01 00:42:05 install foo:all <none> 1.0-1
//! 2026-12-01 00:42:06 remove bar:amd64 2.0-1 <none>
//! ```
//!
//! Times are local, with no zone; the caller converts them.

use std::cmp::Ordering;

use chrono::NaiveDateTime;

use crate::debver;
use crate::event::{Event, Kind, Ts};

/// The changes in a dpkg log. `to_utc` turns its local times into UTC.
pub fn parse(text: &str, to_utc: &dyn Fn(NaiveDateTime) -> Option<Ts>) -> Vec<Event> {
    text.lines()
        .filter_map(|line| parse_line(line, to_utc))
        .collect()
}

fn parse_line(line: &str, to_utc: &dyn Fn(NaiveDateTime) -> Option<Ts>) -> Option<Event> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [date, time, action, package, old, new] = words[..] else {
        return None;
    };
    let version = |v: &str| (v != "<none>").then(|| v.to_string());
    let (old, new) = (version(old), version(new));
    let kind = match action {
        "install" => Kind::Installed,
        "remove" => Kind::Removed,
        "upgrade" => {
            let (o, n) = (old.as_deref()?, new.as_deref()?);
            match debver::compare(n, o) {
                Ordering::Greater => Kind::Upgraded,
                Ordering::Less => Kind::Downgraded,
                Ordering::Equal => return None, // a reinstall changes nothing
            }
        }
        _ => return None,
    };
    let when =
        NaiveDateTime::parse_from_str(&format!("{date} {time}"), "%Y-%m-%d %H:%M:%S").ok()?;
    let name = package.split(':').next().unwrap_or(package);
    let mut event = Event::new(
        format!(
            "dpkg {date} {time} {action} {package} {}",
            new.as_deref().unwrap_or("-")
        ),
        to_utc(when)?,
        kind,
        name,
    );
    event.detail = line.trim().to_string();
    event.package = Some(name.to_string());
    event.old = old;
    event.new = new;
    Some(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(t: NaiveDateTime) -> Option<Ts> {
        Some(t.and_utc().timestamp())
    }

    const LOG: &str = "\
2026-12-01 00:42:03 startup archives unpack
2026-12-01 00:42:04 upgrade rsync:amd64 3.2.7-1ubuntu1.5 3.2.8-0ubuntu0.24.04.1
2026-12-01 00:42:04 status half-configured rsync:amd64 3.2.7-1ubuntu1.5
2026-12-01 00:42:05 install linux-image-7.0.0-56-generic:amd64 <none> 7.0.0-56.56
2026-12-01 00:42:06 remove oldthing:all 2.0-1 <none>
2026-12-01 00:42:07 upgrade mesa-vulkan-drivers:amd64 25.3.1-1 25.2.8-1
2026-12-01 00:42:08 upgrade same:amd64 1.0-1 1.0-1
garbage line
";

    #[test]
    fn reads_installs_upgrades_downgrades_and_removals() {
        let events = parse(LOG, &utc);
        let got: Vec<_> = events
            .iter()
            .map(|e| {
                (
                    e.kind,
                    e.subject.as_str(),
                    e.old.as_deref(),
                    e.new.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    Kind::Upgraded,
                    "rsync",
                    Some("3.2.7-1ubuntu1.5"),
                    Some("3.2.8-0ubuntu0.24.04.1")
                ),
                (
                    Kind::Installed,
                    "linux-image-7.0.0-56-generic",
                    None,
                    Some("7.0.0-56.56")
                ),
                (Kind::Removed, "oldthing", Some("2.0-1"), None),
                (
                    Kind::Downgraded,
                    "mesa-vulkan-drivers",
                    Some("25.3.1-1"),
                    Some("25.2.8-1")
                ),
            ]
        );
        assert_eq!(events[0].at, 1_796_085_724); // 2026-12-01 00:42:04 UTC
        assert_eq!(
            events[0].headline(),
            "rsync upgraded 3.2.7-1ubuntu1.5 to 3.2.8-0ubuntu0.24.04.1"
        );
    }

    #[test]
    fn the_same_line_gives_the_same_key() {
        let a = parse(LOG, &utc);
        let b = parse(LOG, &utc);
        assert_eq!(a[0].key, b[0].key);
        assert_ne!(a[0].key, a[1].key);
    }
}
