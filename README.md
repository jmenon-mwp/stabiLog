# stabiLog

**A reliability monitor for Linux: what changed, what broke, and since when.**

Something that worked last week stops working: suspend fails, the screen
freezes, an app keeps crashing. Usually an update caused it, such as a new
kernel, a graphics driver or firmware. But the clues are spread across the
journal, dpkg's logs and crash reports, and nothing puts them side by side.

stabiLog does. It keeps one timeline of what changed on the system and what
went wrong, gives each day a stability index from 1 to 10, and for every
recurring problem answers two questions:

- **Since when?** When it first happened, how often, and on how many days.
- **What changed just before?** The changes from the week before it started,
  most likely first. A crashing program's own package and a new kernel for
  suspend or graphics trouble come before unrelated updates. Each one comes
  with what to try, such as booting the previous kernel or going back to the
  previous version of a package, as commands to copy. stabiLog never runs
  them.

![stabiLog showing that firefox has crashed 7 times since an update, with the update ranked first among the changes before it](docs/screenshot.png)

*(The window, with the built-in demo history.)*

A tray icon shows the index by color and sends a desktop notification when
a new problem appears. "Copy summary for a bug report" puts everything a
bug report needs on the clipboard.

## What it watches

| Problem | Where it comes from |
|---|---|
| App crashes | systemd-coredump in the journal; apport reports in `/var/crash` |
| Failed services | systemd's "unit failed" messages (system and user services) |
| Out of memory | the kernel's OOM killer and systemd-oomd |
| Kernel errors and warnings | the kernel's BUG, Oops, soft lockup, hung task and WARNING messages |
| Graphics faults | GPU hangs, resets and timeouts from amdgpu, i915, xe, nouveau, radeon and NVIDIA |
| Failed suspends | the kernel's suspend messages and systemd-sleep |
| Unexpected shutdowns | boots whose log ends without an orderly shutdown or reboot |

Changes come from dpkg's log (every install, upgrade, downgrade and removal,
including its rotated copies), from apt's history, which some systems keep
for much longer, and from the kernel each boot ran.

stabiLog keeps its own copy of what it found, so the history outlives the
system's log rotation.

## Requirements

- Linux with systemd (journald). Package changes are read from dpkg, so
  Debian, Ubuntu, Linux Mint, Pop!_OS and their relatives are fully
  supported. On other distributions problems are still tracked, but not
  package changes yet.
- To see system-wide problems, your user must be in the `adm` or
  `systemd-journal` group. On Ubuntu and Mint, the first user is in `adm`
  already. Otherwise stabiLog sees only your own programs and says so:

  ```sh
  sudo usermod -aG adm "$USER"   # then sign out and back in
  ```
- A notification area that supports StatusNotifierItem icons: KDE, MATE,
  Cinnamon, Xfce and Budgie do; on GNOME, install the AppIndicator
  extension.

## Install

Each [release](https://github.com/jmenon-mwp/stabiLog/releases) has a
`.deb` (Debian, Ubuntu, Mint), an `.rpm` (Fedora, openSUSE) and a
`.tar.gz` with the program, all for x86_64, plus `SHA256SUMS.txt`:

```sh
sha256sum -c --ignore-missing SHA256SUMS.txt
sudo apt install ./stabilog_*_amd64.deb      # or: sudo dnf install ./stabilog-*.rpm
stabilog autostart on      # start the tray icon at sign-in
stabilog &                 # and start it now
```

Change history is read from dpkg and apt only, so on Fedora and openSUSE
stabiLog shows crashes and failures but no suspects yet.

Or build it with Rust 1.95 or newer:

```sh
cargo build --release
install -Dm755 target/release/stabilog ~/.local/bin/stabilog
install -Dm644 assets/stabilog.svg ~/.local/share/icons/hicolor/scalable/apps/stabilog.svg
install -Dm644 packaging/stabilog.desktop ~/.local/share/applications/stabilog.desktop
stabilog autostart on      # start the tray icon at sign-in
stabilog &                 # and start it now
```

The first run reads the whole journal, which can take a minute on a
machine with a long history. After that, it reads only what's new, every
five minutes.

## Use

- **Tray icon:** green at 8 and above, amber from 5, red below 5. Hover for
  the last 7 days. Click to open the window. Its menu lists the latest
  problems and has switches for notifications and starting at sign-in.
- **Window** (`stabilog window`): the index and each day's crashes, failures,
  system problems and changes; click a day to see what happened, or a
  problem to see since when it happens and what changed just before.
- **Command line:**

  ```sh
  stabilog scan            # read the logs now and list what's new
  stabilog issues          # recurring problems and their likely causes
  stabilog report 2        # a bug-report summary of problem 2
  stabilog window --demo   # try it with made-up history
  ```

## How it decides what changed "just before"

For each problem, stabiLog takes the changes from the 7 days before it first
happened and scores each one. The score combines how closely the change is
related to the problem with how close in time it came:

- **A crash or failure:** the package that owns the program or service
  scores highest, then packages with the same name, then shared libraries.
- **Graphics faults:** a new kernel and graphics packages (Mesa, NVIDIA,
  libdrm, Xorg drivers, firmware) score highest.
- **Suspend failures, unexpected shutdowns and kernel errors:** a new
  kernel, then kernel and firmware packages, the NVIDIA driver, and systemd.

Kernel and driver changes usually take effect at the next boot. So when a
problem starts in the first boot of a new kernel, that kernel ranks higher.
A change made during the boot the problem started in ranks lower. If
nothing related changed, the closest changes are listed for context.

This is a ranking, not proof. Checking the top suspect is usually the
fastest way to find out.

## Privacy

stabiLog reads logs and keeps what it finds on your computer, in
`~/.local/share/stabilog/stabilog.db`, readable only by you. It has no
network code: no telemetry, no update checks. See [SECURITY.md](SECURITY.md)
for exactly what it reads and runs.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

The window's icons are [Phosphor Icons](https://phosphoricons.com) (MIT); see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
