# icecc-mon

A TUI monitor for the `icecc` distributed compilation system.

`icecc-mon` provides a terminal-based user interface to monitor the status of distributed compilation tasks managed by `icecc`. It allows users to visualize the progress of compilation across different nodes in the `icecc` network.

Heavily inspired by `icecream-sundae`, `icecc-mon` is an extremely lightweight implementation written in Rust.

## Getting Started

### Prerequisites

- [Rust and Cargo](https://rustup.rs/)

## Installation

### From Source

Clone the repository and build it with Cargo:

```bash
cargo build --release
```

The binary will be located in `target/release/icecc-mon`.

### Homebrew

Install via Homebrew using the following tap:

```bash
brew tap timblechmann/icecc-mon-rs-tap
brew install icecc-mon
```

### Debian

Download the `.deb` package from the [releases page](https://github.com/timblechmann/icecc-mon-rs/releases) and install it using `apt`:

```bash
sudo apt install ./icecc-mon_*.deb
```

## Usage

```bash
icecc-mon [OPTIONS]
```

| Flag | Description |
|------|-------------|
| `-s, --scheduler <SCHEDULER>` | Scheduler address (see below). If omitted, the scheduler is discovered via UDP broadcast. |
| `-n, --netname <NETNAME>` | Network name. Default: `ICECREAM`. |
| `--anonymize` | Anonymize job filenames (for demos). See [Behavior notes](#behavior-notes). |
| `-h, --help` | Print help. |
| `-V, --version` | Print version. |

Examples:

```bash
# Discover the scheduler automatically
icecc-mon

# Connect to a specific scheduler (default port 8765)
icecc-mon --scheduler 127.0.0.1
icecc-mon -s 127.0.0.1:8765

# Custom netname, with job filenames anonymized
icecc-mon -s 127.0.0.1 -n MYNET --anonymize

# IPv6 scheduler addresses
icecc-mon -s ::1
icecc-mon -s '[::1]:9999'

icecc-mon --help
icecc-mon --version
```

### Scheduler address forms

The `--scheduler` value is a `host:port` address. The host is an IP
address; if no port is given, the default port `8765` is used.

| Form | Example | Connects to |
|------|---------|-------------|
| `host` | `127.0.0.1` | `127.0.0.1:8765` |
| `host:port` | `127.0.0.1:9999` | `127.0.0.1:9999` |
| IPv6 without port | `::1` | `[::1]:8765` |
| IPv6 with port | `[::1]:9999` | `[::1]:9999` |

## Keymap

Press `?` in the TUI to show the same help overlay. `Ctrl-C` / `Ctrl-D`
quit everywhere, including help and search. `q` quits only on the
Hosts tab and not while searching.

### Global

| Key | Action |
|-----|--------|
| `1` / `2` / `3` | Switch to Hosts / Pending / Log tab |
| `Tab` / `Shift+Tab` | Next / previous tab |
| `L` | Go to Log tab (from Log, back to Hosts) |
| `?` | Toggle help |
| `Ctrl-C` / `Ctrl-D` | Quit |

### Hosts tab

| Key | Action |
|-----|--------|
| `j` / `k`, `Down` / `Up` | Move selection down / up |
| `g` / `Home`, `G` / `End` | First / last host |
| `h` / `l`, `Left` / `Right` | Previous / next sort column |
| `r` | Reverse sort |
| `Space` | Expand / collapse host details |
| `a` | Expand / collapse all hosts |
| `/` | Search (Hosts tab only) |
| `q` | Quit (Hosts tab only) |

`h` / `l` cycle the sort column in this order, wrapping around:
ID, NAME, IN, CUR, MAX, OUT, LOCAL, SPEED.

### Pending tab

| Key | Action |
|-----|--------|
| `j` / `k`, `Down` / `Up` | Move selection down / up |
| `g` / `Home`, `G` / `End` | First / last pending job |

### Log tab

| Key | Action |
|-----|--------|
| `j` / `Down` | Scroll up (older messages) |
| `k` / `Up` | Scroll down (newer messages) |
| `PageDown` / `PageUp` | Scroll by 10 |
| `g` / `Home` | Scroll to top (oldest) |
| `G` / `End` | Scroll to bottom (follow) |
| `Esc` / `L` | Back to Hosts tab |

### Search

Started with `/` on the Hosts tab.

| Key | Action |
|-----|--------|
| Type | Append to query |
| `Backspace` | Remove last character |
| `Ctrl-U` | Clear query |
| `Enter` | Exit search, keep query |
| `Esc` | Exit search, clear query |

### Help

| Key | Action |
|-----|--------|
| `?` / `Esc` | Close help (all other keys are ignored) |

## Behavior notes

- **Discovery:** When no `--scheduler` is given, the scheduler is
  discovered via UDP broadcast with a 5-second timeout. An explicit
  `--scheduler` skips discovery.
- **Reconnect:** If the connection fails or drops, `icecc-mon`
  reconnects automatically. The delay doubles from 1s up to a 30s cap
  (1s, 2s, 4s, 8s, 16s, 30s) and resets after a successful connection.
- **Stale jobs:** A periodic sweep removes jobs older than 300 seconds.
- **`--anonymize`:** Masks job filenames only. In the Hosts and
  Pending tabs, each job filename is replaced by a stable `host_XXXX`
  hash of the filename. Host names, IPs, host attributes, and the
  scheduler name are always shown verbatim.

## License

This project is licensed under the GPL-v2.
