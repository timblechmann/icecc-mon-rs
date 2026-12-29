// SPDX-License-Identifier: GPL-2.0-only
//! Application state and input/event handling, kept separate from rendering.

use crate::model::{MonitorEvent, SchedulerState, SortColumn};
use crate::view::build_hosts_view_model;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::widgets::TableState;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

pub const MAX_LOG_MESSAGES: usize = 1000;
pub const STALE_TIMEOUT: Duration = Duration::from_secs(300);

/// Active tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Hosts,
    Pending,
    Log,
}

impl Tab {
    pub fn next(self) -> Self {
        match self {
            Tab::Hosts => Tab::Pending,
            Tab::Pending => Tab::Log,
            Tab::Log => Tab::Hosts,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Tab::Hosts => Tab::Log,
            Tab::Pending => Tab::Hosts,
            Tab::Log => Tab::Pending,
        }
    }
}

/// View-only state: everything rendering/navigation needs beyond the model.
#[derive(Debug)]
pub struct ViewState {
    pub sort_col: SortColumn,
    pub sort_reverse: bool,
    pub selected: usize,
    pub expanded: HashSet<u32>,
    pub expand_all: bool,
    pub pending_selected: usize,
    pub log_scroll: usize,
    pub tab: Tab,
    pub search_active: bool,
    pub help_active: bool,
    pub search_query: String,
    pub table_state: TableState,
    pub anonymize: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            sort_col: SortColumn::Name,
            sort_reverse: false,
            selected: 0,
            expanded: HashSet::new(),
            expand_all: false,
            pending_selected: 0,
            log_scroll: 0,
            tab: Tab::Hosts,
            search_active: false,
            help_active: false,
            search_query: String::new(),
            table_state: TableState::default(),
            anonymize: false,
        }
    }
}

/// Log / error state fed by monitor events.
#[derive(Debug, Default)]
pub struct LogState {
    pub messages: VecDeque<String>,
    pub last_error: Option<String>,
}

#[derive(Debug)]
pub struct App {
    pub state: SchedulerState,
    pub view: ViewState,
    pub log: LogState,
    pub last_update: std::time::Instant,
}

impl App {
    pub fn new(anonymize: bool) -> Self {
        Self {
            state: SchedulerState::new(),
            view: ViewState {
                anonymize,
                ..Default::default()
            },
            log: LogState::default(),
            last_update: std::time::Instant::now(),
        }
    }

    /// Handle a key press. Returns `true` when the app should quit.
    ///
    /// Ctrl-C / Ctrl-D quit everywhere, including help and search.
    /// `q` quits only on the Hosts tab and not while searching.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C' | 'd' | 'D'))
        {
            return true;
        }
        if self.view.help_active {
            match key.code {
                KeyCode::Esc | KeyCode::Char('?') => self.view.help_active = false,
                _ => {}
            }
            return false;
        }
        if self.view.search_active {
            self.handle_search_key(key);
            return false;
        }
        if self.view.tab == Tab::Hosts && key.code == KeyCode::Char('q') {
            return true;
        }
        // Global keys (not while searching or in help).
        match key.code {
            KeyCode::Char('1') => self.view.tab = Tab::Hosts,
            KeyCode::Char('2') => self.view.tab = Tab::Pending,
            KeyCode::Char('3') => self.view.tab = Tab::Log,
            KeyCode::Tab => self.view.tab = self.view.tab.next(),
            KeyCode::BackTab => self.view.tab = self.view.tab.prev(),
            KeyCode::Char('?') => self.view.help_active = true,
            KeyCode::Char('L') => {
                self.view.tab = if self.view.tab == Tab::Log {
                    Tab::Hosts
                } else {
                    Tab::Log
                };
            }
            KeyCode::Char('/') if self.view.tab == Tab::Hosts => {
                self.view.search_active = true;
                self.view.search_query.clear();
            }
            KeyCode::Esc if self.view.tab == Tab::Log => self.view.tab = Tab::Hosts,
            _ => match self.view.tab {
                Tab::Hosts => self.handle_hosts_key(key),
                Tab::Pending => self.handle_pending_key(key),
                Tab::Log => self.handle_log_key(key),
            },
        }
        false
    }

    fn handle_hosts_key(&mut self, key: KeyEvent) {
        // Navigation bounds come from the filtered/sorted view model,
        // never from `state.hosts.len()`.
        let view_model = build_hosts_view_model(&self.state, &self.view);
        let host_count = view_model.ids.len();
        match key.code {
            KeyCode::Char('j') | KeyCode::Down if host_count > 0 => {
                self.view.selected = (self.view.selected + 1).min(host_count - 1);
            }
            KeyCode::Char('k') | KeyCode::Up if self.view.selected > 0 => {
                self.view.selected -= 1;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.view.sort_col = self.view.sort_col.next();
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.view.sort_col = self.view.sort_col.prev();
            }
            KeyCode::Char('r') => {
                self.view.sort_reverse = !self.view.sort_reverse;
            }
            KeyCode::Char(' ') => {
                if let Some(&id) = view_model.ids.get(self.view.selected)
                    && !self.view.expanded.remove(&id)
                {
                    self.view.expanded.insert(id);
                }
            }
            KeyCode::Char('a') => {
                self.view.expand_all = !self.view.expand_all;
                if !self.view.expand_all {
                    self.view.expanded.clear();
                }
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.view.selected = 0;
            }
            KeyCode::End | KeyCode::Char('G') if host_count > 0 => {
                self.view.selected = host_count - 1;
            }
            _ => {}
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.view.search_active = false;
                self.view.search_query.clear();
            }
            KeyCode::Enter => {
                self.view.search_active = false;
            }
            KeyCode::Backspace => {
                self.view.search_query.pop();
            }
            KeyCode::Char('u' | 'U') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.view.search_query.clear();
            }
            KeyCode::Char(c) => {
                self.view.search_query.push(c);
            }
            _ => {}
        }
    }

    fn handle_pending_key(&mut self, key: KeyEvent) {
        let len = self.state.pending_jobs().count();
        match key.code {
            KeyCode::Char('j') | KeyCode::Down if len > 0 => {
                self.view.pending_selected = (self.view.pending_selected + 1).min(len - 1);
            }
            KeyCode::Char('k') | KeyCode::Up if self.view.pending_selected > 0 => {
                self.view.pending_selected -= 1;
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.view.pending_selected = 0;
            }
            KeyCode::End | KeyCode::Char('G') if len > 0 => {
                self.view.pending_selected = len - 1;
            }
            _ => {}
        }
    }

    fn handle_log_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('L') => {
                self.view.tab = Tab::Hosts;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.view.log_scroll = self.view.log_scroll.saturating_add(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.view.log_scroll = self.view.log_scroll.saturating_sub(1);
            }
            KeyCode::PageDown => {
                self.view.log_scroll = self.view.log_scroll.saturating_add(10);
            }
            KeyCode::PageUp => {
                self.view.log_scroll = self.view.log_scroll.saturating_sub(10);
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.view.log_scroll = usize::MAX;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.view.log_scroll = 0;
            }
            _ => {}
        }
    }

    /// Record a monitor event: log it (trimmed to `MAX_LOG_MESSAGES`),
    /// update `last_error`, then apply it to the model.
    pub fn apply_monitor_event(&mut self, event: MonitorEvent) {
        self.last_update = std::time::Instant::now();
        self.push_log(format_log(&event));
        match &event {
            MonitorEvent::Error(msg) => {
                self.log.last_error = Some(msg.clone());
            }
            MonitorEvent::Connected { .. } => {
                self.log.last_error = None;
            }
            _ => {}
        }
        self.state.apply_event(event);
    }

    /// Sweep jobs older than `STALE_TIMEOUT`, logging each removal.
    pub fn on_stale_sweep(&mut self) {
        for id in self.state.sweep_stale_jobs(STALE_TIMEOUT) {
            self.push_log(format!("swept stale job: {}", id));
        }
    }

    /// Periodic tick. Redraw when elapsed timers (active/pending jobs)
    /// may have changed.
    pub fn on_tick(&mut self) -> bool {
        self.state.active_job_count() > 0 || self.state.pending_job_count() > 0
    }

    pub fn draw(&mut self, f: &mut Frame) {
        crate::view::draw(f, &self.state, &mut self.view, &self.log, self.last_update);
    }

    fn push_log(&mut self, msg: String) {
        self.log.messages.push_back(msg);
        while self.log.messages.len() > MAX_LOG_MESSAGES {
            self.log.messages.pop_front();
        }
    }
}

fn format_log(event: &MonitorEvent) -> String {
    use MonitorEvent;
    match event {
        MonitorEvent::Connected {
            scheduler_name,
            netname,
        } => {
            format!(
                "Connected: scheduler={} netname={}",
                scheduler_name, netname
            )
        }
        MonitorEvent::Disconnected => "Disconnected".into(),
        MonitorEvent::HostStats { host_id, attrs } => {
            let name = attrs
                .iter()
                .find(|(k, _)| k == "Name")
                .map_or("?", |(_, v)| v.as_str());
            format!("HostStats: host={} name={}", host_id, name)
        }
        MonitorEvent::JobPending {
            job_id,
            client_id,
            filename,
        } => {
            format!(
                "JobPending: id={} client={} file={}",
                job_id, client_id, filename
            )
        }
        MonitorEvent::JobBegin { job_id, host_id } => {
            format!("JobBegin: id={} host={}", job_id, host_id)
        }
        MonitorEvent::LocalJobBegin {
            job_id,
            host_id,
            filename,
        } => {
            format!(
                "LocalJobBegin: id={} host={} file={}",
                job_id, host_id, filename
            )
        }
        MonitorEvent::JobDone {
            job_id,
            exitcode,
            real_msec,
            ..
        } => {
            format!(
                "JobDone: id={} exitcode={} real_msec={}",
                job_id, exitcode, real_msec
            )
        }
        MonitorEvent::Log(msg) => msg.clone(),
        MonitorEvent::Error(msg) => msg.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compact_str::CompactString;
    use crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    fn ctrl(code: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(code), KeyModifiers::CONTROL)
    }

    fn make_attrs(pairs: &[(&str, &str)]) -> Vec<(CompactString, CompactString)> {
        pairs
            .iter()
            .map(|(k, v)| (CompactString::new(k), CompactString::new(v)))
            .collect()
    }

    fn add_host(app: &mut App, host_id: u32, name: &str) {
        app.state.apply_event(MonitorEvent::HostStats {
            host_id,
            attrs: make_attrs(&[("Name", name)]),
        });
    }

    fn shift(code: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(code), KeyModifiers::SHIFT)
    }

    fn add_pending(app: &mut App, job_id: u32) {
        app.state.apply_event(MonitorEvent::JobPending {
            job_id,
            client_id: 1,
            filename: format!("{job_id}.c"),
        });
    }

    #[test]
    fn test_q_quits_only_in_hosts_and_not_in_search() {
        let mut app = App::new(false);
        assert!(app.handle_key(key(KeyCode::Char('q'))));
        assert_eq!(app.view.tab, Tab::Hosts);

        app.view.search_active = true;
        assert!(!app.handle_key(key(KeyCode::Char('q'))));
        assert_eq!(app.view.search_query, "q");
        assert!(app.view.search_active);

        app.view.search_active = false;
        app.view.tab = Tab::Pending;
        assert!(!app.handle_key(key(KeyCode::Char('q'))));
        assert_eq!(app.view.tab, Tab::Pending);

        app.view.tab = Tab::Log;
        assert!(!app.handle_key(key(KeyCode::Char('q'))));
        assert_eq!(app.view.tab, Tab::Log);
    }

    #[test]
    fn test_ctrl_c_and_ctrl_d_quit_in_all_views() {
        for tab in [Tab::Hosts, Tab::Pending, Tab::Log] {
            let mut app = App::new(false);
            app.view.tab = tab;
            assert!(app.handle_key(ctrl('c')), "Ctrl-C in {tab:?}");
            app.view.tab = tab;
            assert!(app.handle_key(ctrl('d')), "Ctrl-D in {tab:?}");
        }
        // Search and help included.
        let mut app = App::new(false);
        app.view.search_active = true;
        assert!(app.handle_key(ctrl('c')));
        app.view.search_active = false;
        app.view.help_active = true;
        assert!(app.handle_key(ctrl('d')));
        assert!(app.handle_key(ctrl('c')));
    }

    #[test]
    fn test_search_ctrl_u_clears_and_esc_clears_and_enter_keeps() {
        let mut app = App::new(false);
        app.view.search_active = true;
        app.view.search_query = "appl".into();
        assert!(!app.handle_key(ctrl('u')));
        assert_eq!(app.view.search_query, "");
        assert!(app.view.search_active);

        app.view.search_query = "ban".into();
        assert!(!app.handle_key(key(KeyCode::Enter)));
        assert!(!app.view.search_active);
        assert_eq!(app.view.search_query, "ban");

        app.view.search_active = true;
        assert!(!app.handle_key(key(KeyCode::Esc)));
        assert!(!app.view.search_active);
        assert_eq!(app.view.search_query, "");
    }

    #[test]
    fn test_tab_number_keys_and_tab_cycling() {
        let mut app = App::new(false);
        assert_eq!(app.view.tab, Tab::Hosts);
        app.handle_key(key(KeyCode::Char('2')));
        assert_eq!(app.view.tab, Tab::Pending);
        app.handle_key(key(KeyCode::Char('3')));
        assert_eq!(app.view.tab, Tab::Log);
        app.handle_key(key(KeyCode::Char('1')));
        assert_eq!(app.view.tab, Tab::Hosts);

        // Tab cycles forward, BackTab cycles back.
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.view.tab, Tab::Pending);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.view.tab, Tab::Log);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.view.tab, Tab::Hosts);
        app.handle_key(key(KeyCode::BackTab));
        assert_eq!(app.view.tab, Tab::Log);
        app.handle_key(key(KeyCode::BackTab));
        assert_eq!(app.view.tab, Tab::Pending);
        // Tab in Hosts no longer cycles sort columns.
        app.handle_key(key(KeyCode::Char('1')));
        let col = app.view.sort_col;
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.view.sort_col, col);
        assert_eq!(app.view.tab, Tab::Pending);
    }

    #[test]
    fn test_slash_only_starts_search_in_hosts() {
        let mut app = App::new(false);
        app.handle_key(key(KeyCode::Char('/')));
        assert!(app.view.search_active);
        assert_eq!(app.view.search_query, "");
        app.handle_key(key(KeyCode::Esc));

        app.view.tab = Tab::Pending;
        app.handle_key(key(KeyCode::Char('/')));
        assert!(!app.view.search_active);
        app.view.tab = Tab::Log;
        app.handle_key(key(KeyCode::Char('/')));
        assert!(!app.view.search_active);
    }

    #[test]
    fn test_pending_navigation_clamps() {
        let mut app = App::new(false);
        add_pending(&mut app, 1);
        add_pending(&mut app, 2);
        add_pending(&mut app, 3);
        app.view.tab = Tab::Pending;
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.view.pending_selected, 1);
        app.handle_key(key(KeyCode::Char('j')));
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.view.pending_selected, 2);
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.view.pending_selected, 2);
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.view.pending_selected, 1);
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.view.pending_selected, 0);
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.view.pending_selected, 0);
        app.handle_key(key(KeyCode::End));
        assert_eq!(app.view.pending_selected, 2);
        app.handle_key(key(KeyCode::Home));
        assert_eq!(app.view.pending_selected, 0);
    }

    #[test]
    fn test_log_scroll_keys() {
        let mut app = App::new(false);
        app.view.tab = Tab::Log;
        assert_eq!(app.view.log_scroll, 0);
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.view.log_scroll, 1);
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.view.log_scroll, 2);
        app.handle_key(key(KeyCode::PageDown));
        assert_eq!(app.view.log_scroll, 12);
        app.handle_key(key(KeyCode::Char('k')));
        assert_eq!(app.view.log_scroll, 11);
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.view.log_scroll, 10);
        app.handle_key(key(KeyCode::PageUp));
        assert_eq!(app.view.log_scroll, 0);
        // Saturating: k/PageUp at 0 stay 0.
        app.handle_key(key(KeyCode::Char('k')));
        app.handle_key(key(KeyCode::PageUp));
        assert_eq!(app.view.log_scroll, 0);
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.view.log_scroll, usize::MAX);
        app.handle_key(key(KeyCode::Home));
        assert_eq!(app.view.log_scroll, usize::MAX);
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.view.log_scroll, 0);
        app.handle_key(key(KeyCode::End));
        assert_eq!(app.view.log_scroll, 0);
    }

    #[test]
    fn test_help_toggle_and_key_swallowing() {
        let mut app = App::new(false);
        app.handle_key(key(KeyCode::Char('?')));
        assert!(app.view.help_active);
        // Keys other than Esc/? are swallowed, including tab keys and q.
        assert!(!app.handle_key(key(KeyCode::Char('2'))));
        assert!(!app.handle_key(key(KeyCode::Tab)));
        assert!(!app.handle_key(key(KeyCode::Char('q'))));
        assert!(!app.handle_key(key(KeyCode::Char('j'))));
        assert_eq!(app.view.tab, Tab::Hosts);
        assert!(app.view.help_active);
        // '?' exits.
        app.handle_key(key(KeyCode::Char('?')));
        assert!(!app.view.help_active);
        // Reopen and Esc exits.
        app.handle_key(key(KeyCode::Char('?')));
        assert!(app.view.help_active);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.view.help_active);
        // Ctrl-C still quits in help.
        app.view.help_active = true;
        assert!(app.handle_key(ctrl('c')));
    }

    #[test]
    fn test_shift_l_goes_to_log_and_esc_or_l_returns() {
        let mut app = App::new(false);
        app.handle_key(shift('L'));
        assert_eq!(app.view.tab, Tab::Log);
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.view.tab, Tab::Hosts);
        app.handle_key(shift('L'));
        assert_eq!(app.view.tab, Tab::Log);
        app.handle_key(shift('L'));
        assert_eq!(app.view.tab, Tab::Hosts);
    }

    #[test]
    fn test_filtered_navigation_clamps_to_filtered_count() {
        let mut app = App::new(false);
        add_host(&mut app, 1, "apple");
        add_host(&mut app, 2, "banana");
        add_host(&mut app, 3, "apricot");
        // Filter "ap" -> apple, apricot (2 hosts), sorted by Name.
        app.view.search_query = "ap".into();

        assert!(!app.handle_key(key(KeyCode::Char('j'))));
        assert_eq!(app.view.selected, 1);
        // Further j / G clamp to filtered count, not state.hosts.len() (3).
        assert!(!app.handle_key(key(KeyCode::Char('j'))));
        assert_eq!(app.view.selected, 1);
        assert!(!app.handle_key(key(KeyCode::Char('G'))));
        assert_eq!(app.view.selected, 1);
        assert!(!app.handle_key(key(KeyCode::Char('k'))));
        assert_eq!(app.view.selected, 0);
        assert!(!app.handle_key(key(KeyCode::End)));
        assert_eq!(app.view.selected, 1);

        app.view.search_query.clear();
        assert!(!app.handle_key(key(KeyCode::Char('G'))));
        assert_eq!(app.view.selected, 2);
    }

    #[test]
    fn test_space_toggles_filtered_host() {
        let mut app = App::new(false);
        add_host(&mut app, 1, "apple");
        add_host(&mut app, 2, "banana");
        add_host(&mut app, 3, "apricot");
        app.view.search_query = "ap".into();
        app.view.selected = 1; // apricot (id 3) in filtered order
        assert!(!app.handle_key(key(KeyCode::Char(' '))));
        assert!(app.view.expanded.contains(&3));
        assert!(!app.view.expanded.contains(&1));
        assert!(!app.handle_key(key(KeyCode::Char(' '))));
        assert!(app.view.expanded.is_empty());
    }

    #[test]
    fn test_apply_monitor_event_error_and_connected_last_error() {
        let mut app = App::new(false);
        app.apply_monitor_event(MonitorEvent::Error("boom".into()));
        assert_eq!(app.log.last_error.as_deref(), Some("boom"));
        assert_eq!(app.log.messages.back().map(String::as_str), Some("boom"));

        app.apply_monitor_event(MonitorEvent::Connected {
            scheduler_name: CompactString::new("sched"),
            netname: CompactString::new("ICECREAM"),
        });
        assert_eq!(app.log.last_error, None);
        assert!(app.state.connected);
        assert!(
            app.log
                .messages
                .back()
                .is_some_and(|m| m.contains("Connected: scheduler=sched"))
        );
    }

    #[test]
    fn test_apply_monitor_event_job_done_log_includes_exitcode_and_real_msec() {
        let mut app = App::new(false);
        app.apply_monitor_event(MonitorEvent::JobDone {
            job_id: 7,
            exitcode: 1,
            real_msec: 1234,
            user_msec: 0,
            sys_msec: 0,
            pfaults: 0,
            in_compressed: 0,
            in_uncompressed: 0,
            out_compressed: 0,
            out_uncompressed: 0,
            flags: 0,
        });
        assert_eq!(
            app.log.messages.back().map(String::as_str),
            Some("JobDone: id=7 exitcode=1 real_msec=1234")
        );
    }

    #[test]
    fn test_apply_monitor_event_log_trims_at_1000() {
        let mut app = App::new(false);
        for i in 0..1005 {
            app.apply_monitor_event(MonitorEvent::Log(format!("msg {i}")));
        }
        assert_eq!(app.log.messages.len(), 1000);
        assert_eq!(app.log.messages.front().map(String::as_str), Some("msg 5"));
        assert_eq!(
            app.log.messages.back().map(String::as_str),
            Some("msg 1004")
        );
    }

    #[test]
    fn test_on_tick_idle_false_and_active_or_pending_true() {
        let mut app = App::new(false);
        assert!(!app.on_tick());

        add_pending(&mut app, 1);
        assert!(app.on_tick());

        app.state.apply_event(MonitorEvent::JobBegin {
            job_id: 1,
            host_id: 1,
        });
        assert_eq!(app.state.pending_job_count(), 0);
        assert!(app.on_tick());
    }

    #[test]
    fn test_apply_monitor_event_does_not_reset_log_scroll() {
        let mut app = App::new(false);
        app.view.tab = Tab::Log;
        app.view.log_scroll = 5;
        app.apply_monitor_event(MonitorEvent::Log("new".into()));
        assert_eq!(app.view.log_scroll, 5);
    }

    #[test]
    fn test_apply_monitor_event_updates_last_update() {
        let mut app = App::new(false);
        let before = app.last_update;
        std::thread::sleep(Duration::from_millis(2));
        app.apply_monitor_event(MonitorEvent::Log("x".into()));
        assert!(app.last_update > before);
    }

    #[test]
    fn test_on_stale_sweep_logs_removals() {
        use std::time::Instant;
        let mut app = App::new(false);
        add_host(&mut app, 1, "h1");
        app.state.jobs.insert(
            20,
            crate::model::Job {
                client_id: 1,
                host_id: 1,
                filename: "stale.c".into(),
                state: crate::model::JobState::RemoteActive,
                start_time: Instant::now() - Duration::from_secs(301),
            },
        );
        app.on_stale_sweep();
        assert!(!app.state.jobs.contains_key(&20));
        assert_eq!(
            app.log.messages.back().map(String::as_str),
            Some("swept stale job: 20")
        );
    }
}
