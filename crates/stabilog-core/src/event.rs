//! The timeline's building blocks: events (a change or a problem at a moment)
//! and boots.

use serde::{Deserialize, Serialize};

/// Seconds since the Unix epoch, UTC.
pub type Ts = i64;

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    // Changes to the system.
    Installed,
    Upgraded,
    Downgraded,
    Removed,
    KernelChanged,
    // Problems.
    AppCrash,
    ServiceFailed,
    OutOfMemory,
    KernelOops,
    KernelWarning,
    GpuFault,
    SuspendFailed,
    UncleanShutdown,
    // Worth knowing, neither a change nor a problem.
    Slept,
}

/// The rows of the timeline chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    App,
    Service,
    System,
    Change,
    Info,
}

impl Group {
    pub const ROWS: [Group; 4] = [Group::App, Group::Service, Group::System, Group::Change];

    pub fn label(self) -> &'static str {
        match self {
            Group::App => "App crashes",
            Group::Service => "Service failures",
            Group::System => "System problems",
            Group::Change => "Changes",
            Group::Info => "Other",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Installed,
        Kind::Upgraded,
        Kind::Downgraded,
        Kind::Removed,
        Kind::KernelChanged,
        Kind::AppCrash,
        Kind::ServiceFailed,
        Kind::OutOfMemory,
        Kind::KernelOops,
        Kind::KernelWarning,
        Kind::GpuFault,
        Kind::SuspendFailed,
        Kind::UncleanShutdown,
        Kind::Slept,
    ];

    /// The name stored in the database.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Installed => "installed",
            Kind::Upgraded => "upgraded",
            Kind::Downgraded => "downgraded",
            Kind::Removed => "removed",
            Kind::KernelChanged => "kernel_changed",
            Kind::AppCrash => "app_crash",
            Kind::ServiceFailed => "service_failed",
            Kind::OutOfMemory => "out_of_memory",
            Kind::KernelOops => "kernel_oops",
            Kind::KernelWarning => "kernel_warning",
            Kind::GpuFault => "gpu_fault",
            Kind::SuspendFailed => "suspend_failed",
            Kind::UncleanShutdown => "unclean_shutdown",
            Kind::Slept => "slept",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// How people see it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Installed => "Installed",
            Kind::Upgraded => "Upgraded",
            Kind::Downgraded => "Downgraded",
            Kind::Removed => "Removed",
            Kind::KernelChanged => "New kernel",
            Kind::AppCrash => "App crash",
            Kind::ServiceFailed => "Service failed",
            Kind::OutOfMemory => "Out of memory",
            Kind::KernelOops => "Kernel error",
            Kind::KernelWarning => "Kernel warning",
            Kind::GpuFault => "Graphics fault",
            Kind::SuspendFailed => "Suspend failed",
            Kind::UncleanShutdown => "Unexpected shutdown",
            Kind::Slept => "Suspended",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Kind::Installed
            | Kind::Upgraded
            | Kind::Downgraded
            | Kind::Removed
            | Kind::KernelChanged => Group::Change,
            Kind::AppCrash | Kind::OutOfMemory => Group::App,
            Kind::ServiceFailed => Group::Service,
            Kind::KernelOops
            | Kind::KernelWarning
            | Kind::GpuFault
            | Kind::SuspendFailed
            | Kind::UncleanShutdown => Group::System,
            Kind::Slept => Group::Info,
        }
    }

    pub fn is_problem(self) -> bool {
        matches!(self.group(), Group::App | Group::Service | Group::System)
    }

    pub fn is_change(self) -> bool {
        self.group() == Group::Change
    }

    /// How much one of these lowers the stability index.
    pub fn weight(self) -> f64 {
        match self {
            Kind::AppCrash | Kind::OutOfMemory => 1.0,
            Kind::ServiceFailed => 0.5,
            Kind::KernelOops | Kind::UncleanShutdown => 2.0,
            Kind::GpuFault | Kind::SuspendFailed => 1.5,
            Kind::KernelWarning => 0.25,
            _ => 0.0,
        }
    }

    /// Problems that come from the kernel, drivers or firmware: a change
    /// usually takes effect for them at the next boot.
    pub fn boot_scoped(self) -> bool {
        matches!(
            self,
            Kind::KernelOops
                | Kind::KernelWarning
                | Kind::GpuFault
                | Kind::SuspendFailed
                | Kind::UncleanShutdown
        )
    }
}

/// One thing on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Unique for the same occurrence however often the logs are read, so
    /// storing it twice is a no-op.
    pub key: String,
    pub at: Ts,
    pub kind: Kind,
    /// What it's about: a package, a program's path, a service, a driver.
    pub subject: String,
    /// Versions for package and kernel changes.
    pub old: Option<String>,
    pub new: Option<String>,
    /// The package that owns the subject, when known (a crashed program's).
    pub package: Option<String>,
    /// The log line or summary behind it.
    pub detail: String,
    pub boot: Option<String>,
}

impl Event {
    pub fn new(key: String, at: Ts, kind: Kind, subject: impl Into<String>) -> Event {
        Event {
            key,
            at,
            kind,
            subject: subject.into(),
            old: None,
            new: None,
            package: None,
            detail: String::new(),
            boot: None,
        }
    }

    /// The subject as people read it: a program's name rather than its path.
    pub fn subject_name(&self) -> &str {
        short_subject(self.kind, &self.subject)
    }

    /// One line saying what happened.
    pub fn headline(&self) -> String {
        let name = self.subject_name();
        let ver = |v: &Option<String>| v.clone().unwrap_or_else(|| "?".into());
        match self.kind {
            Kind::Installed => format!("{name} {} installed", ver(&self.new)),
            Kind::Upgraded => format!("{name} upgraded {} to {}", ver(&self.old), ver(&self.new)),
            Kind::Downgraded => {
                format!("{name} downgraded {} to {}", ver(&self.old), ver(&self.new))
            }
            Kind::Removed => format!("{name} {} removed", ver(&self.old)),
            Kind::KernelChanged => match &self.old {
                Some(old) => format!("Booted kernel {} (was {old})", ver(&self.new)),
                None => format!("Booted kernel {}", ver(&self.new)),
            },
            Kind::AppCrash => format!("{name} crashed"),
            Kind::ServiceFailed => format!("{name} failed"),
            Kind::OutOfMemory => format!("{name} was stopped: out of memory"),
            Kind::KernelOops => format!("Kernel error: {name}"),
            Kind::KernelWarning => format!("Kernel warning in {name}"),
            Kind::GpuFault => format!("Graphics fault ({name})"),
            Kind::SuspendFailed => "Suspend failed".into(),
            Kind::UncleanShutdown => "Shut down unexpectedly (crash, freeze or power loss)".into(),
            Kind::Slept => format!("Went to sleep ({name})"),
        }
    }
}

/// See `Event::subject_name`: a crashed program's name without its folder,
/// a kernel warning's function and module without the source file.
pub fn short_subject(kind: Kind, subject: &str) -> &str {
    match kind {
        Kind::AppCrash => subject.rsplit('/').next().unwrap_or(subject),
        Kind::KernelWarning => match subject.split_once(' ') {
            Some((file, rest)) if file.contains('/') => rest,
            _ => subject,
        },
        _ => subject,
    }
}

/// One boot of the machine, from the journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Boot {
    pub id: String,
    pub first: Ts,
    pub last: Ts,
    /// The kernel it ran (from the "Linux version" line).
    pub kernel: Option<String>,
    /// It ended with an orderly shutdown or reboot.
    pub clean: bool,
    /// The boot the machine is running now.
    pub current: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_round_trip() {
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.name()), Some(kind));
        }
        assert_eq!(Kind::parse("nope"), None);
    }

    #[test]
    fn crash_headlines_use_the_program_name() {
        let e = Event::new("k".into(), 0, Kind::AppCrash, "/usr/lib/firefox/firefox");
        assert_eq!(e.headline(), "firefox crashed");
    }

    #[test]
    fn kernel_warnings_name_the_function() {
        let e = Event::new(
            "k".into(),
            0,
            Kind::KernelWarning,
            "drivers/net/foo.c foo_reset [foo]",
        );
        assert_eq!(e.headline(), "Kernel warning in foo_reset [foo]");
    }
}
