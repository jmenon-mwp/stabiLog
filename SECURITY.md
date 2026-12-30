# Security

stabiLog reads system logs, which can say a lot about a computer and the
people using it. It is built to read only what it needs, keep what it
finds private, and need no special rights.

## Reporting a vulnerability

Please report it privately through GitHub:
**Security > Report a vulnerability** on this repository. Don't open a
public issue for it.

Include what you found, how to reproduce it, the stabiLog version and your
distribution. You'll get a reply within 14 days. Fixes go into a new
release, and the advisory is published once the release is out.

Only the latest release gets security fixes.

## What stabiLog promises

- **No network access.** It has no network code: no telemetry, no update
  checks, no crash uploads. The only connection it makes is to your
  desktop's local D-Bus session bus, for the tray icon and notifications.
- **Runs as you, never as root.** It refuses to start as root.
- **Reads, never changes.** It writes only its own files (below). The fixes
  it suggests, such as going back to an older package, are shown as text
  to copy; it never runs them.
- **Keeps its findings private.** Its database is created readable and
  writable only by you (mode 0600, in a 0700 folder).

## What it reads

| What | How | Why |
|---|---|---|
| The systemd journal | `journalctl -o json`, limited to crash, unit failure, out-of-memory, sleep and shutdown messages, kernel messages of priority notice or worse, and systemd-sleep | to find problems, boots and the kernel each boot ran |
| The boot list | `journalctl --list-boots -o json` | to tell boots apart and spot unexpected shutdowns |
| `/var/log/dpkg.log*` | read directly, including the compressed rotated copies | package installs, upgrades, downgrades and removals |
| `/var/log/apt/history.log*` | read directly, including the compressed rotated copies | older package changes, where dpkg's log has been rotated away |
| `/var/crash/*.crash` | the first 64 KB of each report you may read (the header, not the core dump) | crashes recorded by apport |
| Which package owns a program or service | `dpkg-query -S PATH`, and `systemctl show -p FragmentPath` for a service's file | to rank that package's updates first |
| The running boot's ID | `/proc/sys/kernel/random/boot_id` | so the current boot isn't counted as an unexpected shutdown |
| A font | `fc-match` and the font file it names | to draw the window without bundling fonts |

## Permissions, and why

| Permission | Needed? | Why |
|---|---|---|
| Membership of `adm` or `systemd-journal` | Optional | Without it, journald shows each user only their own messages, so system services and the kernel are missing. stabiLog works either way and says what's missing. Membership lets you read all system logs, which is what this tool is for; on Ubuntu and Mint the first user already has it. |
| root / sudo | Never | stabiLog refuses to run as root. |

## What it writes

| File | What |
|---|---|
| `~/.local/share/stabilog/stabilog.db` (and its `-wal`/`-shm` files) | the events it found, boots, the journal position it has read up to, and its settings |
| `~/.config/autostart/stabilog.desktop` | only when you turn on "Start at sign-in" (`stabilog autostart on`) |

Delete the folder to remove its history.

## What a notification shows

Notifications show what failed (a program, a service, "Suspend failed"),
how often it has happened, the related change, and the start of its log
message. They appear on your screen, may be kept by your desktop's
notification history, and can be turned off in the tray menu.
