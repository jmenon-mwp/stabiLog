//! Package changes from apt's history (`/var/log/apt/history.log` and its
//! rotated copies). Some systems keep apt's history much longer than
//! dpkg's log, so it extends the timeline back; where both have a change,
//! `analysis::merge` keeps dpkg's. A transaction looks like:
//!
//! ```text
//! Start-Date: 2026-12-30  08:42:56
//! Commandline: apt-get upgrade
//! Install: foo:amd64 (1.0-1, automatic)
//! Upgrade: bar:amd64 (2.0-1, 2.1-1), baz:all (1, 2)
//! Remove: old:amd64 (3.0-1)
//! End-Date: 2026-12-30  08:43:05
//! ```
//!
//! Times are local, with no zone; the caller converts them.

use chrono::NaiveDateTime;

use crate::event::{Event, Kind, Ts};

pub fn parse(text: &str, to_utc: &dyn Fn(NaiveDateTime) -> Option<Ts>) -> Vec<Event> {
    let mut out = Vec::new();
    let mut start: Option<(String, Ts)> = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        if key == "Start-Date" {
            let stamp = value.split_whitespace().collect::<Vec<_>>().join(" ");
            start = NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%d %H:%M:%S")
                .ok()
                .and_then(to_utc)
                .map(|t| (stamp, t));
            continue;
        }
        let kind = match key {
            "Install" | "Reinstall" => Kind::Installed,
            "Upgrade" => Kind::Upgraded,
            "Downgrade" => Kind::Downgraded,
            "Remove" | "Purge" => Kind::Removed,
            _ => continue,
        };
        let Some((stamp, at)) = &start else { continue };
        if key == "Reinstall" {
            continue; // nothing changed
        }
        for (package, versions) in entries(value) {
            let name = package.split(':').next().unwrap_or(package);
            let versions: Vec<&str> = versions
                .split(", ")
                .map(str::trim)
                .filter(|v| *v != "automatic")
                .collect();
            let (old, new) = match (kind, versions.as_slice()) {
                (Kind::Installed, [v, ..]) => (None, Some(*v)),
                (Kind::Removed, [v, ..]) => (Some(*v), None),
                (Kind::Upgraded | Kind::Downgraded, [o, n, ..]) => (Some(*o), Some(*n)),
                _ => continue,
            };
            let mut e = Event::new(
                format!("apt {stamp} {key} {package} {}", new.unwrap_or("-")),
                *at,
                kind,
                name,
            );
            e.old = old.map(str::to_string);
            e.new = new.map(str::to_string);
            e.package = Some(name.to_string());
            e.detail = format!(
                "{key}: {package} ({}) (from apt's history)",
                versions.join(", ")
            );
            out.push(e);
        }
    }
    out
}

/// `foo:amd64 (1.0, automatic), bar:all (2, 3)` as (name, versions) pairs.
fn entries(list: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = list;
    while let Some(open) = rest.find(" (") {
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let after = &rest[open + 2..];
        let Some(close) = after.find(')') else { break };
        out.push((name, &after[..close]));
        rest = &after[close + 1..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(t: NaiveDateTime) -> Option<Ts> {
        Some(t.and_utc().timestamp())
    }

    const LOG: &str = "
Start-Date: 2026-12-01  00:42:04
Commandline: apt-get upgrade
Install: python3-tomli:amd64 (2.4.0-1build1, automatic), foo:all (1.0)
Upgrade: rsync:amd64 (3.2.7-1, 3.2.8-1), bar:amd64 (2:1.0, 2:1.1)
Remove: old:amd64 (3.0-1)
End-Date: 2026-12-01  00:43:05

Start-Date: 2026-12-02  10:00:00
Reinstall: same:amd64 (1.0)
End-Date: 2026-12-02  10:00:01
";

    #[test]
    fn reads_each_change_in_a_transaction() {
        let got: Vec<_> = parse(LOG, &utc)
            .into_iter()
            .map(|e| (e.kind, e.subject, e.old, e.new, e.at))
            .collect();
        let s = |v: &str| Some(v.to_string());
        let t = 1_796_085_724;
        assert_eq!(
            got,
            [
                (
                    Kind::Installed,
                    "python3-tomli".into(),
                    None,
                    s("2.4.0-1build1"),
                    t
                ),
                (Kind::Installed, "foo".into(), None, s("1.0"), t),
                (
                    Kind::Upgraded,
                    "rsync".into(),
                    s("3.2.7-1"),
                    s("3.2.8-1"),
                    t
                ),
                (Kind::Upgraded, "bar".into(), s("2:1.0"), s("2:1.1"), t),
                (Kind::Removed, "old".into(), s("3.0-1"), None, t),
            ]
        );
    }
}
