// SPDX-License-Identifier: GPL-2.0-only
//! TUI rendering. Rendering must not mutate `SchedulerState` or
//! `ViewState::selected`; only `ViewState::table_state` (widget state)
//! may be mutated.

pub mod help;
pub mod hosts;
pub mod log;
pub mod pending;

use crate::app::{LogState, Tab, ViewState};
use crate::model::SchedulerState;
use ratatui::prelude::*;
use ratatui::widgets::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

pub use hosts::{HostsViewModel, build_hosts_view_model};

// Brightness-optimized grays (256-color). DarkGray(8) too dim on black.
pub(crate) const LABEL: Color = Color::Indexed(252); // labels like "Scheduler:"
pub(crate) const DIM: Color = Color::Indexed(245); // secondary values like pending count
pub(crate) const DETAIL: Color = Color::Indexed(248); // expanded host detail lines
pub(crate) const BAR_BG: Color = Color::Indexed(236); // row highlight bg, subtly off-black

/// Host color palette (16 distinct colors).
pub(crate) const HOST_COLORS: &[Color] = &[
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
    Color::Gray,
    Color::DarkGray,
    Color::Indexed(208), // orange
];

pub(crate) fn host_color(idx: u8) -> Color {
    HOST_COLORS[idx as usize % HOST_COLORS.len()]
}

/// Anonymize a job filename by replacing it with a stable `host_XXXX` hash.
/// Applies only to job filenames; host names, IPs, attrs and scheduler
/// name are always shown verbatim.
pub(crate) fn anonymize_filename(anonymize: bool, s: &str) -> String {
    if !anonymize {
        return s.to_string();
    }
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    format!("host_{:04x}", hasher.finish() & 0xFFFF)
}

/// Main draw function.
pub fn draw(
    f: &mut Frame,
    state: &SchedulerState,
    view: &mut ViewState,
    log: &LogState,
    last_update: Instant,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // header (tab strip + 4 info lines + bottom border)
            Constraint::Min(10),   // table
            Constraint::Length(1), // status bar
        ])
        .split(f.area());

    let view_model = build_hosts_view_model(state, view);

    draw_header(f, state, view, &view_model, last_update, chunks[0]);

    match view.tab {
        Tab::Hosts => {
            hosts::draw_table(f, state, view, &view_model, chunks[1]);
        }
        Tab::Pending => {
            pending::draw_pending(f, state, view, chunks[1]);
        }
        Tab::Log => {
            log::draw_log(f, log, view, chunks[1]);
        }
    }

    draw_status_bar(f, view, log, chunks[2]);

    if view.help_active {
        help::draw_help(f, f.area());
    }
}

fn tab_style(active: bool) -> Style {
    if active {
        Style::default().fg(Color::Cyan).bold()
    } else {
        Style::default().fg(DIM)
    }
}

fn draw_header(
    f: &mut Frame,
    state: &SchedulerState,
    view: &ViewState,
    view_model: &HostsViewModel,
    last_update: Instant,
    area: Rect,
) {
    let status = if state.connected {
        "Connected"
    } else {
        "Disconnected"
    };

    // Active hosts: hosts (across all hosts, not just the filtered view)
    // with at least one active job, per the precomputed view model.
    let active_hosts = view_model
        .active_counts
        .iter()
        .filter(|&(&id, &count)| count > 0 && state.hosts.contains_key(&id))
        .count();

    let elapsed = last_update.elapsed().as_secs();
    let updated = if elapsed < 1 {
        "Updated: just now".to_string()
    } else {
        format!("Updated: {elapsed}s ago")
    };

    let text = vec![
        Line::from(vec![
            Span::styled("[1] Hosts", tab_style(view.tab == Tab::Hosts)),
            Span::raw("  "),
            Span::styled(
                format!("[2] Pending ({})", state.pending_job_count()),
                tab_style(view.tab == Tab::Pending),
            ),
            Span::raw("  "),
            Span::styled("[3] Log", tab_style(view.tab == Tab::Log)),
        ]),
        Line::from(vec![
            Span::styled("Scheduler: ", Style::default().fg(LABEL)),
            Span::styled(
                &state.scheduler_name,
                Style::default().fg(Color::White).bold(),
            ),
            Span::raw("  "),
            Span::styled("Netname: ", Style::default().fg(LABEL)),
            Span::styled(&state.netname, Style::default().fg(Color::White).bold()),
            Span::raw("  "),
            Span::styled(
                status,
                Style::default().fg(if state.connected {
                    Color::Green
                } else {
                    Color::Red
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Servers: ", Style::default().fg(LABEL)),
            Span::styled(
                format!("Total:{}", state.hosts.len()),
                Style::default().fg(Color::White),
            ),
            Span::raw("  "),
            Span::styled(
                format!("Active:{}", active_hosts),
                Style::default().fg(Color::Yellow),
            ),
        ]),
        Line::from(vec![
            Span::styled("Total: ", Style::default().fg(LABEL)),
            Span::styled(
                format!("Remote:{}", state.total_remote),
                Style::default().fg(Color::Cyan),
            ),
            Span::raw("  "),
            Span::styled(
                format!("Local:{}", state.total_local),
                Style::default().fg(Color::Green),
            ),
        ]),
        Line::from(vec![
            Span::styled("Jobs: ", Style::default().fg(LABEL)),
            Span::styled(
                format!("Active:{}", state.active_job_count()),
                Style::default().fg(Color::Yellow),
            ),
            Span::raw("  "),
            Span::styled(
                format!("Local:{}", state.local_job_count()),
                Style::default().fg(Color::Green),
            ),
            Span::raw("  "),
            Span::styled(
                format!("Pending:{}", state.pending_job_count()),
                Style::default().fg(DIM),
            ),
            Span::raw("  "),
            Span::styled(updated, Style::default().fg(DIM)),
        ]),
    ];

    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Style::default().fg(LABEL));
    let paragraph = Paragraph::new(text).block(block);
    f.render_widget(paragraph, area);
}

fn draw_status_bar(f: &mut Frame, view: &ViewState, log: &LogState, area: Rect) {
    let (text, style) = if view.help_active {
        (
            "Help | Esc or ?: close".to_string(),
            Style::default().fg(DIM).bg(Color::Black),
        )
    } else if view.search_active {
        (
            format!("Search: {}█", view.search_query),
            Style::default().fg(DIM).bg(Color::Black),
        )
    } else {
        match view.tab {
            Tab::Hosts => match &log.last_error {
                Some(err) => (
                    format!(" ERROR {}", err),
                    Style::default().fg(Color::Red).bg(Color::Black),
                ),
                None => (
                    "j/k:nav  h/l:sort  r:reverse  space:expand  a:all  /:search  L:log  1/2/3:tabs  ?:help  q:quit"
                        .into(),
                    Style::default().fg(DIM).bg(Color::Black),
                ),
            },
            Tab::Pending => (
                "j/k:nav  g/G:jump  1/2/3:tabs  Tab:next  ?:help".to_string(),
                Style::default().fg(DIM).bg(Color::Black),
            ),
            Tab::Log => (
                "j/k:scroll  PgUp/PgDn:10  g/G:top/bottom  Esc/L:back  1/2/3:tabs  ?:help".to_string(),
                Style::default().fg(DIM).bg(Color::Black),
            ),
        }
    };
    let bar = Paragraph::new(text).style(style);
    f.render_widget(bar, area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::model::{Job, JobState, MonitorEvent};
    use compact_str::CompactString;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::time::Duration;

    fn make_attrs(pairs: &[(&str, &str)]) -> Vec<(CompactString, CompactString)> {
        pairs
            .iter()
            .map(|(k, v)| (CompactString::new(k), CompactString::new(v)))
            .collect()
    }

    fn add_host(app: &mut App, host_id: u32, name: &str) {
        app.apply_monitor_event(MonitorEvent::HostStats {
            host_id,
            attrs: make_attrs(&[("Name", name)]),
        });
    }

    fn render_text(app: &mut App) -> String {
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            let mut line = String::new();
            for x in 0..buffer.area.width {
                line.push_str(buffer[(x, y)].symbol());
            }
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    #[test]
    fn test_render_header_shows_pending_count_in_tab_strip() {
        let mut app = App::new(false);
        add_host(&mut app, 1, "client1");
        app.apply_monitor_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "secret.c".into(),
        });
        app.apply_monitor_event(MonitorEvent::JobPending {
            job_id: 11,
            client_id: 1,
            filename: "other.c".into(),
        });
        let text = render_text(&mut app);
        assert!(text.contains("[2] Pending (2)"), "buffer:\n{text}");
        assert!(text.contains("[1] Hosts"), "buffer:\n{text}");
        assert!(text.contains("[3] Log"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_pending_tab_lists_job_with_real_client_name() {
        let mut app = App::new(false);
        add_host(&mut app, 42, "real-client");
        app.apply_monitor_event(MonitorEvent::JobPending {
            job_id: 99,
            client_id: 42,
            filename: "pending-file.c".into(),
        });
        app.view.tab = Tab::Pending;
        let text = render_text(&mut app);
        assert!(text.contains("real-client"), "buffer:\n{text}");
        assert!(text.contains("pending-file.c"), "buffer:\n{text}");
        assert!(text.contains("99"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_log_tab_shows_messages() {
        let mut app = App::new(false);
        app.apply_monitor_event(MonitorEvent::Log("hello-log-marker".into()));
        app.view.tab = Tab::Log;
        let text = render_text(&mut app);
        assert!(text.contains("hello-log-marker"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_help_overlay_contains_pending() {
        let mut app = App::new(false);
        app.view.help_active = true;
        let text = render_text(&mut app);
        assert!(text.contains("Pending"), "buffer:\n{text}");
        assert!(text.contains("Help"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_anonymize_masks_filename_but_not_host_name() {
        let mut app = App::new(true);
        add_host(&mut app, 1, "visible-host");
        app.apply_monitor_event(MonitorEvent::LocalJobBegin {
            job_id: 5,
            host_id: 1,
            filename: "secret-source.c".into(),
        });
        app.view.expand_all = true;
        let text = render_text(&mut app);
        assert!(text.contains("visible-host"), "buffer:\n{text}");
        assert!(
            !text.contains("secret-source.c"),
            "filename should be masked:\n{text}"
        );
        assert!(text.contains("host_"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_log_scroll_top_vs_follow_bottom() {
        let mut app = App::new(false);
        for i in 0..30 {
            app.apply_monitor_event(MonitorEvent::Log(format!("log-{i:02}")));
        }
        app.view.tab = Tab::Log;
        // Follow bottom (0): last message visible, first hidden.
        let text = render_text(&mut app);
        assert!(text.contains("log-29"), "buffer:\n{text}");
        assert!(!text.contains("log-00"), "buffer:\n{text}");
        // Top sentinel: first message visible, last hidden.
        app.view.log_scroll = usize::MAX;
        let text = render_text(&mut app);
        assert!(text.contains("log-00"), "buffer:\n{text}");
        assert!(!text.contains("log-29"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_pending_empty_shows_message() {
        let mut app = App::new(false);
        app.view.tab = Tab::Pending;
        let text = render_text(&mut app);
        assert!(text.contains("(no pending jobs)"), "buffer:\n{text}");
    }

    #[test]
    fn test_render_pending_anonymize_masks_filename_only() {
        let mut app = App::new(true);
        add_host(&mut app, 3, "pending-client");
        app.state.jobs.insert(
            12,
            Job {
                client_id: 3,
                host_id: 0,
                filename: "hidden.c".into(),
                state: JobState::Pending,
                start_time: std::time::Instant::now() - Duration::from_secs(3),
            },
        );
        app.view.tab = Tab::Pending;
        let text = render_text(&mut app);
        assert!(text.contains("pending-client"), "buffer:\n{text}");
        assert!(!text.contains("hidden.c"), "buffer:\n{text}");
    }
}
