//! Making sense of the timeline: a daily stability index, the problems that
//! keep coming back (issues), and for each issue the changes that came just
//! before it first happened (suspects).

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;

use crate::event::{Boot, Event, Group, Kind, Ts, short_subject};

const DAY: Ts = 86_400;
/// How far before an issue's first occurrence changes are suspects.
pub const LOOKBACK: Ts = 7 * DAY;

/// Events the boot list implies: unexpected shutdowns (a boot whose log
/// ends without an orderly shutdown) and kernel changes between boots.
pub fn boot_events(boots: &[Boot]) -> Vec<Event> {
    let mut boots: Vec<&Boot> = boots.iter().collect();
    boots.sort_by_key(|b| b.first);
    let mut out = Vec::new();
    let mut previous_kernel: Option<&str> = None;
    for boot in boots {
        if let Some(kernel) = boot.kernel.as_deref() {
            if let Some(old) = previous_kernel.filter(|old| *old != kernel) {
                let mut e = Event::new(
                    format!("boot {} kernel", boot.id),
                    boot.first,
                    Kind::KernelChanged,
                    "kernel",
                );
                e.old = Some(old.to_string());
                e.new = Some(kernel.to_string());
                e.boot = Some(boot.id.clone());
                e.detail = format!("This boot ran kernel {kernel}; the one before ran {old}.");
                out.push(e);
            }
            previous_kernel = Some(kernel);
        }
        if !boot.current && !boot.clean {
            let mut e = Event::new(
                format!("boot {} unclean", boot.id),
                boot.last,
                Kind::UncleanShutdown,
                "shutdown",
            );
            e.boot = Some(boot.id.clone());
            e.detail =
                "The log of this boot stops without an orderly shutdown or reboot: the system \
                        crashed, froze, lost power or was switched off by its button."
                    .into();
            out.push(e);
        }
    }
    out
}

/// Without the services that failed in the last two minutes of a boot that
/// then shut down normally: services stopped during shutdown often report
/// a failure that means nothing.
pub fn drop_shutdown_noise(mut events: Vec<Event>, boots: &[Boot]) -> Vec<Event> {
    events.retain(|e| {
        e.kind != Kind::ServiceFailed
            || !e
                .boot
                .as_deref()
                .and_then(|id| boots.iter().find(|b| b.id == id))
                .is_some_and(|b| b.clean && !b.current && e.at >= b.last - 120)
    });
    events
}

/// All events in time order, without the crash reports that repeat a crash
/// the journal already has (apport and systemd-coredump can both see one),
/// and without apt's record of a package change dpkg's log already has.
pub fn merge(mut events: Vec<Event>) -> Vec<Event> {
    events.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.key.cmp(&b.key)));
    // (package, old version, new version) to when dpkg logged it.
    type Change<'a> = (&'a str, Option<&'a str>, Option<&'a str>);
    let mut dpkg: HashMap<Change, Vec<Ts>> = HashMap::new();
    for e in events.iter().filter(|e| e.key.starts_with("dpkg ")) {
        dpkg.entry((e.subject.as_str(), e.old.as_deref(), e.new.as_deref()))
            .or_default()
            .push(e.at);
    }
    let apt_repeats: HashSet<String> = events
        .iter()
        .filter(|e| e.key.starts_with("apt "))
        .filter(|e| {
            dpkg.get(&(e.subject.as_str(), e.old.as_deref(), e.new.as_deref()))
                .is_some_and(|times| times.iter().any(|t| (t - e.at).abs() <= 3600))
        })
        .map(|e| e.key.clone())
        .collect();
    events.retain(|e| !apt_repeats.contains(&e.key));
    let journal_crashes: Vec<(Ts, String)> = events
        .iter()
        .filter(|e| e.kind == Kind::AppCrash && e.key.starts_with("journal "))
        .map(|e| (e.at, e.subject.clone()))
        .collect();
    events.retain(|e| {
        !(e.kind == Kind::AppCrash
            && e.key.starts_with("apport ")
            && journal_crashes
                .iter()
                .any(|(at, subject)| *subject == e.subject && (at - e.at).abs() <= 120))
    });
    events
}

/// One day on the chart.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: NaiveDate,
    /// 1 to 10: 10 is a day (and run of days) with no problems.
    pub index: f64,
    /// Events by `Group::index`.
    pub counts: [u32; 5],
}

impl Day {
    pub fn problems(&self) -> u32 {
        self.counts[Group::App.index()]
            + self.counts[Group::Service.index()]
            + self.counts[Group::System.index()]
    }
}

/// The stability index and event counts for each day from `first` to
/// `last`. Each problem lowers the index by its weight; the effect fades
/// day by day, so a quiet stretch brings it back to 10.
pub fn days(
    events: &[Event],
    first: NaiveDate,
    last: NaiveDate,
    date_of: &dyn Fn(Ts) -> NaiveDate,
) -> Vec<Day> {
    let mut by_day: BTreeMap<NaiveDate, (f64, [u32; 5])> = BTreeMap::new();
    for e in events {
        let entry = by_day.entry(date_of(e.at)).or_default();
        entry.0 += e.kind.weight();
        entry.1[e.kind.group().index()] += 1;
    }
    let mut load = 0.0;
    let mut out = Vec::new();
    let mut date = first - chrono::Days::new(30); // warm up on the month before
    while date <= last {
        let (penalty, counts) = by_day.get(&date).copied().unwrap_or_default();
        load = load * 0.8 + penalty;
        if date >= first {
            out.push(Day {
                date,
                index: index_for(load),
                counts,
            });
        }
        date = date.succ_opt().expect("a date before the end of time");
    }
    out
}

fn index_for(load: f64) -> f64 {
    let index = 10.0 / (1.0 + 0.3 * load);
    (index * 10.0).round() / 10.0
}

/// A problem that happened once or keeps happening: all occurrences of the
/// same kind with the same subject.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub kind: Kind,
    pub subject: String,
    /// The package that owns the subject, when known.
    pub package: Option<String>,
    pub first: Ts,
    pub last: Ts,
    /// Indexes into the events, oldest first.
    pub events: Vec<usize>,
    /// Days with at least one occurrence.
    pub days: usize,
}

impl Issue {
    pub fn count(&self) -> usize {
        self.events.len()
    }

    pub fn name(&self) -> &str {
        short_subject(self.kind, &self.subject)
    }

    pub fn title(&self) -> String {
        match self.kind {
            Kind::SuspendFailed => "Suspend fails".into(),
            Kind::UncleanShutdown => "Unexpected shutdowns".into(),
            Kind::GpuFault => format!("Graphics faults ({})", self.name()),
            Kind::AppCrash => format!("{} crashes", self.name()),
            Kind::ServiceFailed => format!("{} fails", self.name()),
            Kind::OutOfMemory => format!("{} runs out of memory", self.name()),
            Kind::KernelOops => format!("Kernel error: {}", self.name()),
            Kind::KernelWarning => format!("Kernel warning in {}", self.name()),
            _ => format!("{}: {}", self.kind.label(), self.name()),
        }
    }
}

/// The problems in `events` (sorted by time), most recently seen first.
pub fn issues(events: &[Event], date_of: &dyn Fn(Ts) -> NaiveDate) -> Vec<Issue> {
    let mut groups: HashMap<(Kind, &str), Vec<usize>> = HashMap::new();
    for (i, e) in events.iter().enumerate() {
        if e.kind.is_problem() {
            groups
                .entry((e.kind, e.subject.as_str()))
                .or_default()
                .push(i);
        }
    }
    let mut out: Vec<Issue> = groups
        .into_iter()
        .map(|((kind, subject), idx)| {
            let days: HashSet<NaiveDate> = idx.iter().map(|&i| date_of(events[i].at)).collect();
            Issue {
                kind,
                subject: subject.to_string(),
                package: idx.iter().rev().find_map(|&i| events[i].package.clone()),
                first: events[idx[0]].at,
                last: events[*idx.last().expect("a group has an event")].at,
                days: days.len(),
                events: idx,
            }
        })
        .collect();
    out.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.title().cmp(&b.title())));
    out
}

/// A change that came before an issue started, and why it might be the cause.
#[derive(Clone, Debug, PartialEq)]
pub struct Suspect {
    /// Index of the change in the events.
    pub event: usize,
    pub score: f64,
    /// Whether it relates to the problem (its package, its driver, the
    /// kernel) rather than just happening around then.
    pub related: bool,
    pub reasons: Vec<String>,
    /// What to try, as text to copy; stabiLog never runs it.
    pub hint: Option<String>,
    /// Other packages changed in the same update (the same versions,
    /// within five minutes).
    pub siblings: usize,
}

/// The changes most likely to have started an issue: those in the week
/// before its first occurrence, ranked by how related they are and how
/// close they came. Kernel, driver and firmware problems take a change into
/// account from the next boot, so for them a change during the boot the
/// problem started in counts for less. Related changes come first; if there
/// are none, the closest few changes are listed for context.
pub fn suspects(events: &[Event], boots: &[Boot], issue: &Issue) -> Vec<Suspect> {
    let first = issue.first;
    let first_boot_start = events[issue.events[0]]
        .boot
        .as_deref()
        .and_then(|id| boots.iter().find(|b| b.id == id))
        .map(|b| b.first);
    let mut out: Vec<Suspect> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind.is_change() && e.at <= first && e.at >= first - LOOKBACK)
        .map(|(i, change)| {
            let (relevance, why) = relevance(issue, change);
            let hours = (first - change.at) as f64 / 3600.0;
            let mut score = relevance / (1.0 + hours / 24.0);
            let mut reasons = Vec::new();
            if let Some(why) = why {
                reasons.push(why);
            }
            reasons.push(format!(
                "{} before it first happened",
                ago(first - change.at)
            ));
            if issue.kind.boot_scoped() {
                match first_boot_start {
                    Some(start) if change.kind == Kind::KernelChanged && change.at == start => {
                        reasons
                            .push("the problem started in the first boot with this kernel".into());
                        score *= 1.5;
                    }
                    Some(start) if change.at > start => {
                        reasons.push(
                            "made during that boot, so it may not have applied until a restart"
                                .into(),
                        );
                        score *= 0.4;
                    }
                    _ => {}
                }
            }
            Suspect {
                event: i,
                score,
                related: relevance >= 1.0,
                reasons,
                // Undoing a shared library or an unrelated change can break
                // other programs: hints only for clearly related changes.
                hint: (relevance >= 2.0).then(|| hint(change)).flatten(),
                siblings: 0,
            }
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    // Packages built from the same source change together (libc6,
    // libc6-dev, libc6-dbg): one line for them, the best-scored.
    let mut kept: Vec<Suspect> = Vec::new();
    for s in out {
        let e = &events[s.event];
        let same_update = |k: &Suspect| {
            let o = &events[k.event];
            o.kind == e.kind
                && (o.at - e.at).abs() <= 300
                && o.old == e.old
                && o.new == e.new
                && o.kind != Kind::KernelChanged
        };
        match kept.iter().position(same_update) {
            Some(i) => kept[i].siblings += 1,
            None => kept.push(s),
        }
    }
    for s in &mut kept {
        if s.siblings > 0 {
            s.reasons.push(format!(
                "with {} related package{} from the same update",
                s.siblings,
                if s.siblings == 1 { "" } else { "s" }
            ));
        }
    }
    let mut out = kept;
    if out.iter().any(|s| s.related) {
        out.retain(|s| s.related);
        out.truncate(5);
    } else {
        out.sort_by_key(|s| std::cmp::Reverse(events[s.event].at));
        out.truncate(3);
    }
    out
}

/// How related a change is to an issue (0.2 to 4), and why.
fn relevance(issue: &Issue, change: &Event) -> (f64, Option<String>) {
    let package = change.subject.to_ascii_lowercase();
    let kernel_change = change.kind == Kind::KernelChanged;
    match issue.kind {
        Kind::AppCrash | Kind::OutOfMemory | Kind::ServiceFailed => {
            let name = issue.name().to_ascii_lowercase();
            let stem = name.split(['.', '@']).next().unwrap_or(&name).to_string();
            if issue
                .package
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&package))
            {
                (
                    4.0,
                    Some(format!("the package that contains {}", issue.name())),
                )
            } else if stem.len() >= 3
                && (package.contains(&stem) || (package.len() >= 4 && stem.contains(&package)))
            {
                (3.0, Some(format!("its name matches {}", issue.name())))
            } else if issue.kind == Kind::ServiceFailed && package.starts_with("systemd") {
                (1.0, Some("runs services".into()))
            } else if is_shared_library(&package) {
                (1.0, Some("a library many programs use".into()))
            } else if kernel_change {
                (0.5, None)
            } else {
                (0.2, None)
            }
        }
        Kind::GpuFault => {
            if kernel_change {
                (
                    3.0,
                    Some("a new kernel, which includes the graphics drivers".into()),
                )
            } else if is_graphics(&package) {
                (3.0, Some("graphics driver, library or firmware".into()))
            } else if is_kernel_package(&package) {
                (2.5, Some("kernel or firmware package".into()))
            } else {
                (0.2, None)
            }
        }
        Kind::SuspendFailed | Kind::UncleanShutdown | Kind::KernelOops | Kind::KernelWarning => {
            let graphics_place = issue.subject.contains("drm") || issue.subject.contains("gpu");
            if kernel_change {
                (3.0, Some("a new kernel".into()))
            } else if graphics_place && is_graphics(&package) {
                (3.0, Some("graphics driver, library or firmware".into()))
            } else if is_kernel_package(&package) {
                (2.5, Some("kernel or firmware package".into()))
            } else if package.starts_with("nvidia") {
                (
                    2.0,
                    Some("NVIDIA driver, which hooks into suspend and the kernel".into()),
                )
            } else if issue.kind == Kind::SuspendFailed
                && (package.starts_with("systemd") || package == "udev")
            {
                (1.5, Some("handles suspend".into()))
            } else {
                (0.2, None)
            }
        }
        _ => (0.2, None),
    }
}

fn is_kernel_package(p: &str) -> bool {
    [
        "linux-image",
        "linux-modules",
        "linux-generic",
        "linux-signed",
        "linux-firmware",
        "firmware-",
        "intel-microcode",
        "amd64-microcode",
    ]
    .iter()
    .any(|prefix| p.starts_with(prefix))
}

fn is_graphics(p: &str) -> bool {
    [
        "mesa",
        "libgl1",
        "libegl",
        "libgbm",
        "libdrm",
        "libvulkan",
        "nvidia",
        "xserver-xorg-video",
        "xserver-xorg-core",
        "xwayland",
        "linux-firmware",
        "firmware-amd",
        "firmware-misc",
    ]
    .iter()
    .any(|prefix| p.starts_with(prefix))
        || p.contains("mesa")
}

fn is_shared_library(p: &str) -> bool {
    [
        "libc6",
        "libstdc++",
        "libgcc",
        "libglib2",
        "libgtk",
        "libqt",
        "libnss3",
        "libssl",
        "libx11",
        "libwayland",
    ]
    .iter()
    .any(|prefix| p.starts_with(prefix))
}

/// What to try about a change, as commands to read and copy.
fn hint(change: &Event) -> Option<String> {
    let p = &change.subject;
    let old = change.old.as_deref();
    match change.kind {
        Kind::KernelChanged => Some(format!(
            "To test it, restart and pick kernel {} under \"Advanced options\" in the boot menu. If the \
             problem stops, it came with kernel {}: report it against that version.",
            old.unwrap_or("the previous one"),
            change.new.as_deref().unwrap_or("?")
        )),
        Kind::Upgraded => Some(match old {
            Some(old) => format!(
                "Look for a newer fix first (apt list --upgradable). To go back to the version before: \
                 sudo apt install {p}={old}  (if it's still available), then sudo apt-mark hold {p} \
                 to keep it until a fix arrives."
            ),
            None => format!("Look for a newer fix: apt list --upgradable | grep {p}"),
        }),
        Kind::Downgraded => {
            old.map(|old| format!("To return to the newer version: sudo apt install {p}={old}"))
        }
        Kind::Installed if !is_kernel_package(&p.to_ascii_lowercase()) => Some(format!(
            "If you don't need it, try without it: sudo apt remove {p}"
        )),
        Kind::Removed => Some(format!("To bring it back: sudo apt install {p}")),
        _ => None,
    }
}

/// "3 hours", "2 days".
pub fn ago(seconds: Ts) -> String {
    let s = seconds.max(0);
    let plural = |n: Ts, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if s < 3600 {
        plural((s / 60).max(1), "minute")
    } else if s < 2 * DAY {
        plural(s / 3600, "hour")
    } else {
        plural(s / DAY, "day")
    }
}

/// Whether an issue may have started before the history does: its first
/// occurrence is within a day of the oldest record.
pub fn predates_history(issue: &Issue, history_start: Ts) -> bool {
    issue.first - history_start < DAY
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date_of(t: Ts) -> NaiveDate {
        chrono::DateTime::from_timestamp(t, 0).unwrap().date_naive()
    }

    fn ev(key: &str, at: Ts, kind: Kind, subject: &str) -> Event {
        Event::new(key.into(), at, kind, subject)
    }

    fn boot(id: &str, first: Ts, last: Ts, kernel: &str, clean: bool) -> Boot {
        Boot {
            id: id.into(),
            first,
            last,
            kernel: Some(kernel.into()),
            clean,
            current: false,
        }
    }

    #[test]
    fn boots_give_kernel_changes_and_unexpected_shutdowns() {
        let mut boots = vec![
            boot("b1", 0, 100, "6.1", true),
            boot("b2", 200, 300, "6.2", false),
            boot("b3", 400, 500, "6.2", false),
        ];
        boots[2].current = true; // still running: not unclean
        let got: Vec<_> = boot_events(&boots)
            .into_iter()
            .map(|e| (e.kind, e.at, e.old, e.new))
            .collect();
        assert_eq!(
            got,
            [
                (
                    Kind::KernelChanged,
                    200,
                    Some("6.1".into()),
                    Some("6.2".into())
                ),
                (Kind::UncleanShutdown, 300, None, None),
            ]
        );
    }

    #[test]
    fn apport_reports_of_a_crash_the_journal_has_are_dropped() {
        let events = merge(vec![
            ev("journal c1", 1000, Kind::AppCrash, "/usr/bin/foo"),
            ev(
                "apport /usr/bin/foo x",
                1030,
                Kind::AppCrash,
                "/usr/bin/foo",
            ),
            ev(
                "apport /usr/bin/foo y",
                9000,
                Kind::AppCrash,
                "/usr/bin/foo",
            ),
        ]);
        let keys: Vec<_> = events.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["journal c1", "apport /usr/bin/foo y"]);
    }

    #[test]
    fn the_index_drops_with_problems_and_recovers() {
        let d0 = 1_796_083_200; // 2026-12-01 00:00 UTC
        let events = vec![
            ev("a", d0 + 3600, Kind::AppCrash, "x"),
            ev("b", d0 + 7200, Kind::KernelOops, "y"),
            ev("c", d0 + 7300, Kind::Upgraded, "z"),
        ];
        let days = days(&events, date_of(d0 - DAY), date_of(d0 + 20 * DAY), &date_of);
        assert_eq!(days[0].index, 10.0);
        assert_eq!(days[1].index, 5.3); // 10 / (1 + 0.3 * 3)
        assert_eq!(days[1].counts[Group::App.index()], 1);
        assert_eq!(days[1].counts[Group::System.index()], 1);
        assert_eq!(days[1].counts[Group::Change.index()], 1);
        assert_eq!(days[1].problems(), 2);
        assert!(days[2].index > days[1].index);
        assert!(days.last().unwrap().index > 9.5);
    }

    #[test]
    fn issues_group_by_kind_and_subject() {
        let events = vec![
            ev("1", 100, Kind::AppCrash, "/usr/bin/foo"),
            ev("2", 200, Kind::AppCrash, "/usr/bin/bar"),
            ev("3", 300 + DAY, Kind::AppCrash, "/usr/bin/foo"),
            ev("4", 400, Kind::Upgraded, "foo"),
        ];
        let issues = issues(&events, &date_of);
        assert_eq!(issues.len(), 2);
        assert_eq!(
            (issues[0].title(), issues[0].count(), issues[0].days),
            ("foo crashes".to_string(), 2, 2)
        );
        assert_eq!((issues[0].first, issues[0].last), (100, 300 + DAY));
    }

    #[test]
    fn the_programs_own_package_is_the_top_suspect() {
        let t = 10 * DAY;
        let mut crash = ev("c", t, Kind::AppCrash, "/usr/lib/firefox/firefox");
        crash.package = Some("firefox".into());
        let mut events = vec![
            ev("u1", t - 2 * DAY, Kind::Upgraded, "firefox"),
            ev("u2", t - 3600, Kind::Upgraded, "rsync"),
            ev("u3", t - 3 * DAY, Kind::Upgraded, "libgtk-3-0"),
            ev("old", t - 30 * DAY, Kind::Upgraded, "firefox"), // too long before
            ev("after", t + 10, Kind::Upgraded, "firefox"),     // after it started
            crash,
        ];
        events[0].old = Some("146.0".into());
        let events = merge(events);
        let issue = &issues(&events, &date_of)[0];
        let s = suspects(&events, &[], issue);
        let names: Vec<_> = s.iter().map(|s| events[s.event].key.as_str()).collect();
        assert_eq!(names, ["u1", "u3"]); // rsync is unrelated
        assert_eq!(s[0].reasons[0], "the package that contains firefox");
        assert_eq!(s[0].reasons[1], "2 days before it first happened");
        assert!(
            s[0].hint
                .as_deref()
                .unwrap()
                .contains("sudo apt install firefox=146.0")
        );
    }

    #[test]
    fn a_new_kernel_leads_for_suspend_failures_that_start_with_it() {
        let t = 10 * DAY;
        let boots = vec![
            boot("b1", 0, t - 2 * DAY, "7.0.0-54", true),
            boot("b2", t - DAY, t + DAY, "7.0.0-56", true),
        ];
        let mut events = boot_events(&boots);
        events.push(ev("fw", t - 3 * DAY, Kind::Upgraded, "linux-firmware"));
        events.push(ev("late", t - 3600, Kind::Upgraded, "linux-firmware-amd"));
        events.push(ev("x", t - 4 * DAY, Kind::Upgraded, "vim"));
        let mut fail = ev("s", t, Kind::SuspendFailed, "suspend");
        fail.boot = Some("b2".into());
        events.push(fail);
        let events = merge(events);
        let issue = &issues(&events, &date_of)[0];
        let s = suspects(&events, &boots, issue);
        let kinds: Vec<_> = s.iter().map(|s| events[s.event].key.as_str()).collect();
        // The late firmware change is closer but came during the failing boot.
        assert_eq!(kinds, ["boot b2 kernel", "late", "fw"]);
        assert!(
            s[0].reasons
                .iter()
                .any(|r| r.contains("first boot with this kernel"))
        );
        assert!(s[1].reasons.iter().any(|r| r.contains("until a restart")));
        assert!(
            s[0].hint
                .as_deref()
                .unwrap()
                .contains("pick kernel 7.0.0-54")
        );
    }

    #[test]
    fn with_nothing_related_the_closest_changes_are_listed() {
        let t = 10 * DAY;
        let events = merge(vec![
            ev("a", t - 3 * DAY, Kind::Upgraded, "vim"),
            ev("b", t - DAY, Kind::Upgraded, "rsync"),
            ev("c", t, Kind::ServiceFailed, "cups.service"),
        ]);
        let issue = &issues(&events, &date_of)[0];
        let s = suspects(&events, &[], issue);
        assert_eq!(
            s.iter()
                .map(|s| events[s.event].key.as_str())
                .collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert!(s.iter().all(|s| !s.related));
    }

    #[test]
    fn one_update_of_several_packages_is_one_suspect() {
        let t = 10 * DAY;
        let mut events = Vec::new();
        for (k, p) in [("a", "libc6"), ("b", "libc6-dev"), ("c", "libc6-dbg")] {
            let mut e = ev(k, t - DAY, Kind::Upgraded, p);
            e.old = Some("2.43-1".into());
            e.new = Some("2.43-2".into());
            events.push(e);
        }
        events.push(ev("x", t, Kind::AppCrash, "/usr/bin/caja"));
        let events = merge(events);
        let issue = &issues(&events, &date_of)[0];
        let s = suspects(&events, &[], issue);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].siblings, 2);
        assert!(
            s[0].reasons
                .last()
                .unwrap()
                .contains("with 2 related packages")
        );
    }

    #[test]
    fn failures_while_shutting_down_are_dropped() {
        let boots = vec![
            boot("b1", 0, 1000, "7", true),
            boot("b2", 2000, 3000, "7", false),
        ];
        let fail = |k: &str, at: Ts, b: &str| {
            let mut e = ev(k, at, Kind::ServiceFailed, "x.service");
            e.boot = Some(b.into());
            e
        };
        let kept = drop_shutdown_noise(
            vec![
                fail("early", 500, "b1"),
                fail("late", 950, "b1"),
                fail("crash", 2990, "b2"),
            ],
            &boots,
        );
        let keys: Vec<_> = kept.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["early", "crash"]); // b2 didn't shut down normally
    }

    #[test]
    fn apt_history_only_fills_in_what_dpkg_lacks() {
        let change = |k: &str, at: Ts, p: &str| {
            let mut e = ev(k, at, Kind::Upgraded, p);
            e.old = Some("1".into());
            e.new = Some("2".into());
            e
        };
        let kept = merge(vec![
            change("dpkg a", 1000, "foo"),
            change("apt a", 990, "foo"), // the same change, seen by both
            change("apt b", 500, "bar"), // only apt has it
        ]);
        let keys: Vec<_> = kept.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["apt b", "dpkg a"]);
    }

    #[test]
    fn ago_reads_naturally() {
        assert_eq!(ago(30), "1 minute");
        assert_eq!(ago(3 * 3600), "3 hours");
        assert_eq!(ago(DAY + 3600), "25 hours");
        assert_eq!(ago(3 * DAY), "3 days");
    }
}
