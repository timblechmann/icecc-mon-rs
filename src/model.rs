// SPDX-License-Identifier: GPL-2.0-only
//! Data model: Host, Job, SchedulerState, MonitorEvent.

use compact_str::CompactString;
use std::time::{Duration, Instant};

/// Event sent from the monitor task to the TUI.
#[derive(Debug, Clone)]
pub enum MonitorEvent {
    Connected {
        scheduler_name: CompactString,
        netname: CompactString,
    },
    Disconnected,
    HostStats {
        host_id: u32,
        attrs: Vec<(CompactString, CompactString)>,
    },
    JobPending {
        job_id: u32,
        client_id: u32,
        filename: String,
    },
    JobBegin {
        job_id: u32,
        host_id: u32,
    },
    LocalJobBegin {
        job_id: u32,
        host_id: u32,
        filename: String,
    },
    JobDone {
        job_id: u32,
        exitcode: u32,
        real_msec: u32,
        user_msec: u32,
        sys_msec: u32,
        pfaults: u32,
        in_compressed: u32,
        in_uncompressed: u32,
        out_compressed: u32,
        out_uncompressed: u32,
        flags: u32,
    },
    Log(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Host {
    pub id: u32,
    pub name: CompactString,
    pub max_jobs: u32,
    pub speed: f32,
    pub platform: CompactString,
    pub no_remote: bool,
    pub ip: CompactString,
    pub attrs: Vec<(CompactString, CompactString)>,
    pub total_in: u32,
    pub total_out: u32,
    pub total_local: u32,
    pub color_idx: u8,
}

impl Host {
    pub fn new(id: u32, color_idx: u8) -> Self {
        Self {
            id,
            name: CompactString::new(""),
            max_jobs: 0,
            speed: 0.0,
            platform: CompactString::new(""),
            no_remote: false,
            ip: CompactString::new(""),
            attrs: Vec::new(),
            total_in: 0,
            total_out: 0,
            total_local: 0,
            color_idx,
        }
    }

    pub fn update_attrs(&mut self, attrs: Vec<(CompactString, CompactString)>) {
        // Reset known fields so removed attrs don't leave stale values.
        self.name = CompactString::new("");
        self.max_jobs = 0;
        self.speed = 0.0;
        self.platform = CompactString::new("");
        self.no_remote = false;
        self.ip = CompactString::new("");
        for (k, v) in &attrs {
            if k == "Name" {
                self.name = v.clone();
            } else if k == "MaxJobs" {
                self.max_jobs = v.parse().unwrap_or(0);
            } else if k == "Speed" {
                let parsed = v.parse::<f32>().unwrap_or(0.0);
                self.speed = if parsed.is_finite() {
                    parsed.max(0.0)
                } else {
                    0.0
                };
            } else if k == "Platform" {
                self.platform = v.clone();
            } else if k == "NoRemote" {
                self.no_remote = v == "true" || v == "1";
            } else if k == "IP" {
                self.ip = v.clone();
            }
        }
        self.attrs = attrs;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Pending,
    RemoteActive,
    LocalActive,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub client_id: u32,
    pub host_id: u32,
    pub filename: String,
    pub state: JobState,
    pub start_time: Instant,
}

/// A job that has finished, retaining its `MonJobDone` stats.
#[allow(dead_code)] // Consumed by Phase 3 UI/monitor work; not yet wired up.
#[derive(Debug, Clone)]
pub struct CompletedJob {
    pub job_id: u32,
    pub client_id: u32,
    pub host_id: u32,
    pub filename: String,
    pub state: JobState,
    pub exitcode: u32,
    pub real_msec: u32,
    pub user_msec: u32,
    pub sys_msec: u32,
    pub pfaults: u32,
    pub in_compressed: u32,
    pub in_uncompressed: u32,
    pub out_compressed: u32,
    pub out_uncompressed: u32,
    pub flags: u32,
}

/// Maximum number of finished jobs retained in `SchedulerState::completed_jobs`.
pub const MAX_COMPLETED_JOBS: usize = 100;

/// Aggregate state of the scheduler.
#[derive(Debug)]
pub struct SchedulerState {
    pub hosts: std::collections::HashMap<u32, Host>,
    pub jobs: std::collections::HashMap<u32, Job>,
    pub completed_jobs: std::collections::VecDeque<CompletedJob>,
    pub failed_jobs: u64,
    pub scheduler_name: CompactString,
    pub netname: CompactString,
    pub connected: bool,
    pub total_remote: u64,
    pub total_local: u64,
    next_color: u8,
}

impl Default for SchedulerState {
    fn default() -> Self {
        Self::new()
    }
}

impl SchedulerState {
    pub fn new() -> Self {
        Self {
            hosts: std::collections::HashMap::new(),
            jobs: std::collections::HashMap::new(),
            completed_jobs: std::collections::VecDeque::new(),
            failed_jobs: 0,
            scheduler_name: CompactString::new(""),
            netname: CompactString::new(""),
            connected: false,
            total_remote: 0,
            total_local: 0,
            next_color: 0,
        }
    }

    pub fn apply_event(&mut self, event: MonitorEvent) {
        match event {
            MonitorEvent::Connected {
                scheduler_name,
                netname,
            } => {
                self.scheduler_name = scheduler_name;
                self.netname = netname;
                self.connected = true;
            }
            MonitorEvent::Disconnected => {
                self.connected = false;
                self.hosts.clear();
                self.jobs.clear();
            }
            MonitorEvent::HostStats { host_id, attrs } => {
                // No Name → host is dead, remove
                if !attrs.iter().any(|(k, _)| k == "Name") {
                    self.hosts.remove(&host_id);
                    return;
                }
                let color = self.next_color;
                let host = self.hosts.entry(host_id).or_insert_with(|| {
                    self.next_color = self.next_color.wrapping_add(1);
                    Host::new(host_id, color)
                });
                host.update_attrs(attrs);
            }
            MonitorEvent::JobPending {
                job_id,
                client_id,
                filename,
            } => {
                self.jobs.insert(
                    job_id,
                    Job {
                        client_id,
                        host_id: 0,
                        filename,
                        state: JobState::Pending,
                        start_time: Instant::now(),
                    },
                );
            }
            MonitorEvent::JobBegin { job_id, host_id } => {
                if let Some(job) = self.jobs.get_mut(&job_id) {
                    let already_active =
                        matches!(job.state, JobState::RemoteActive | JobState::LocalActive);
                    job.host_id = host_id;
                    job.state = JobState::RemoteActive;
                    job.start_time = Instant::now();
                    if !already_active {
                        if let Some(host) = self.hosts.get_mut(&host_id) {
                            host.total_in += 1;
                        }
                        if let Some(host) = self.hosts.get_mut(&job.client_id) {
                            host.total_out += 1;
                        }
                        self.total_remote += 1;
                    }
                } else {
                    // No pending job: create a placeholder and count normally.
                    self.jobs.insert(
                        job_id,
                        Job {
                            client_id: 0,
                            host_id,
                            filename: String::new(),
                            state: JobState::RemoteActive,
                            start_time: Instant::now(),
                        },
                    );
                    if let Some(host) = self.hosts.get_mut(&host_id) {
                        host.total_in += 1;
                    }
                    self.total_remote += 1;
                }
            }
            MonitorEvent::LocalJobBegin {
                job_id,
                host_id,
                filename,
            } => {
                let already_local = self
                    .jobs
                    .get(&job_id)
                    .is_some_and(|j| j.state == JobState::LocalActive);
                self.jobs.insert(
                    job_id,
                    Job {
                        client_id: host_id,
                        host_id,
                        filename,
                        state: JobState::LocalActive,
                        start_time: Instant::now(),
                    },
                );
                if !already_local {
                    if let Some(host) = self.hosts.get_mut(&host_id) {
                        host.total_local += 1;
                    }
                    self.total_local += 1;
                }
            }
            MonitorEvent::JobDone {
                job_id,
                exitcode,
                real_msec,
                user_msec,
                sys_msec,
                pfaults,
                in_compressed,
                in_uncompressed,
                out_compressed,
                out_uncompressed,
                flags,
            } => {
                if let Some(job) = self.jobs.remove(&job_id) {
                    if exitcode != 0 {
                        self.failed_jobs += 1;
                    }
                    self.completed_jobs.push_back(CompletedJob {
                        job_id,
                        client_id: job.client_id,
                        host_id: job.host_id,
                        filename: job.filename,
                        state: job.state,
                        exitcode,
                        real_msec,
                        user_msec,
                        sys_msec,
                        pfaults,
                        in_compressed,
                        in_uncompressed,
                        out_compressed,
                        out_uncompressed,
                        flags,
                    });
                    while self.completed_jobs.len() > MAX_COMPLETED_JOBS {
                        self.completed_jobs.pop_front();
                    }
                }
                // Unknown job_id: no-op, no CompletedJob pushed.
            }
            MonitorEvent::Log(_) => {}   // no state change
            MonitorEvent::Error(_) => {} // no state change
        }
    }

    /// Active jobs on a given host (executing there).
    pub fn active_jobs_on_host(&self, host_id: u32) -> impl Iterator<Item = &Job> {
        self.jobs.values().filter(move |j| {
            j.host_id == host_id
                && matches!(j.state, JobState::RemoteActive | JobState::LocalActive)
        })
    }

    /// All pending jobs as `(job_id, job)` pairs, unsorted.
    pub fn pending_jobs(&self) -> impl Iterator<Item = (&u32, &Job)> {
        self.jobs
            .iter()
            .filter(|(_, j)| j.state == JobState::Pending)
    }

    /// Pending jobs from a given client.
    #[allow(dead_code)]
    pub fn pending_jobs_from_client(&self, client_id: u32) -> impl Iterator<Item = &Job> {
        self.jobs
            .values()
            .filter(move |j| j.client_id == client_id && j.state == JobState::Pending)
    }

    /// Remove jobs that have been active longer than `max_age`.
    /// Returns the IDs of removed jobs.
    pub fn sweep_stale_jobs(&mut self, max_age: Duration) -> Vec<u32> {
        self.sweep_stale_jobs_at(Instant::now(), max_age)
    }

    fn sweep_stale_jobs_at(&mut self, now: Instant, max_age: Duration) -> Vec<u32> {
        let stale: Vec<u32> = self
            .jobs
            .iter()
            .filter(|(_, j)| {
                j.state != JobState::Pending && now.duration_since(j.start_time) > max_age
            })
            .map(|(id, _)| *id)
            .collect();
        for id in &stale {
            self.jobs.remove(id);
        }
        stale
    }

    /// Total active (non-pending) job count.
    pub fn active_job_count(&self) -> usize {
        self.jobs
            .values()
            .filter(|j| j.state != JobState::Pending)
            .count()
    }

    /// Total pending job count.
    pub fn pending_job_count(&self) -> usize {
        self.jobs
            .values()
            .filter(|j| j.state == JobState::Pending)
            .count()
    }

    /// Total local active job count.
    pub fn local_job_count(&self) -> usize {
        self.jobs
            .values()
            .filter(|j| j.state == JobState::LocalActive)
            .count()
    }

    /// Active (non-pending) job counts keyed by host id.
    ///
    /// Hosts with no active jobs are omitted; use `unwrap_or(0)` for lookups.
    pub fn active_counts(&self) -> std::collections::HashMap<u32, usize> {
        let mut counts = std::collections::HashMap::new();
        for job in self.jobs.values() {
            if matches!(job.state, JobState::RemoteActive | JobState::LocalActive) {
                *counts.entry(job.host_id).or_insert(0) += 1;
            }
        }
        counts
    }

    /// Sorted host IDs for display.
    /// Retained for callers/tests; rendering uses the counts-aware variant.
    #[allow(dead_code)]
    pub fn sorted_host_ids(&self, sort_col: SortColumn, reverse: bool) -> Vec<u32> {
        self.sorted_host_ids_with_counts(sort_col, reverse, &self.active_counts())
    }

    /// Sorted host IDs using precomputed `active_counts` for the `Current`
    /// column, avoiding an O(n^2) rescan of jobs inside the comparator.
    pub fn sorted_host_ids_with_counts(
        &self,
        sort_col: SortColumn,
        reverse: bool,
        counts: &std::collections::HashMap<u32, usize>,
    ) -> Vec<u32> {
        let mut ids: Vec<u32> = self.hosts.keys().copied().collect();
        ids.sort_by(|a, b| {
            let ha = &self.hosts[a];
            let hb = &self.hosts[b];
            let cmp = match sort_col {
                SortColumn::Id => ha.id.cmp(&hb.id),
                SortColumn::Name => ha.name.cmp(&hb.name),
                SortColumn::In => ha.total_in.cmp(&hb.total_in),
                SortColumn::Current => counts
                    .get(a)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&counts.get(b).copied().unwrap_or(0)),
                SortColumn::MaxJobs => ha.max_jobs.cmp(&hb.max_jobs),
                SortColumn::Out => ha.total_out.cmp(&hb.total_out),
                SortColumn::Local => ha.total_local.cmp(&hb.total_local),
                SortColumn::Speed => ha
                    .speed
                    .partial_cmp(&hb.speed)
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            if reverse { cmp.reverse() } else { cmp }
        });
        ids
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Id,
    Name,
    In,
    Current,
    MaxJobs,
    Out,
    Local,
    Speed,
}

impl SortColumn {
    pub const ALL: &'static [SortColumn] = &[
        SortColumn::Id,
        SortColumn::Name,
        SortColumn::In,
        SortColumn::Current,
        SortColumn::MaxJobs,
        SortColumn::Out,
        SortColumn::Local,
        SortColumn::Speed,
    ];

    pub fn header(&self) -> &'static str {
        match self {
            SortColumn::Id => "ID",
            SortColumn::Name => "NAME",
            SortColumn::In => "IN",
            SortColumn::Current => "CUR",
            SortColumn::MaxJobs => "MAX",
            SortColumn::Out => "OUT",
            SortColumn::Local => "LOCAL",
            SortColumn::Speed => "SPEED",
        }
    }

    pub fn next(&self) -> SortColumn {
        let all = Self::ALL;
        let idx = all.iter().position(|c| c == self).unwrap_or(0);
        all[(idx + 1) % all.len()]
    }

    pub fn prev(&self) -> SortColumn {
        let all = Self::ALL;
        let idx = all.iter().position(|c| c == self).unwrap_or(0);
        all[(idx + all.len() - 1) % all.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_attrs(pairs: &[(&str, &str)]) -> Vec<(CompactString, CompactString)> {
        pairs
            .iter()
            .map(|(k, v)| (CompactString::new(k), CompactString::new(v)))
            .collect()
    }

    fn job_done_event(job_id: u32, exitcode: u32) -> MonitorEvent {
        MonitorEvent::JobDone {
            job_id,
            exitcode,
            real_msec: 0,
            user_msec: 0,
            sys_msec: 0,
            pfaults: 0,
            in_compressed: 0,
            in_uncompressed: 0,
            out_compressed: 0,
            out_uncompressed: 0,
            flags: 0,
        }
    }

    fn add_host(state: &mut SchedulerState, host_id: u32) {
        state.apply_event(MonitorEvent::HostStats {
            host_id,
            attrs: make_attrs(&[("Name", "h1")]),
        });
    }

    #[test]
    fn test_apply_host_stats() {
        let mut state = SchedulerState::new();
        let attrs = make_attrs(&[("Name", "host1"), ("MaxJobs", "4"), ("Speed", "100")]);

        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });

        assert_eq!(state.hosts.len(), 1);
        assert_eq!(state.hosts[&1].name, "host1");
        assert_eq!(state.hosts[&1].max_jobs, 4);
    }

    #[test]
    fn test_host_removed_when_no_name() {
        let mut state = SchedulerState::new();
        let attrs = make_attrs(&[("Name", "host1")]);
        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });
        assert_eq!(state.hosts.len(), 1);

        // No Name → remove
        state.apply_event(MonitorEvent::HostStats {
            host_id: 1,
            attrs: Vec::new(),
        });
        assert_eq!(state.hosts.len(), 0);
    }

    #[test]
    fn test_job_lifecycle() {
        let mut state = SchedulerState::new();
        // Add host
        let attrs = make_attrs(&[("Name", "h1")]);
        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });

        // Pending
        state.apply_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "test.c".into(),
        });
        assert_eq!(state.pending_job_count(), 1);

        // Begin
        state.apply_event(MonitorEvent::JobBegin {
            job_id: 10,
            host_id: 1,
        });
        assert_eq!(state.pending_job_count(), 0);
        assert_eq!(state.active_job_count(), 1);

        // Done
        state.apply_event(job_done_event(10, 0));
        assert_eq!(state.active_job_count(), 0);
    }

    #[test]
    fn test_local_job() {
        let mut state = SchedulerState::new();
        let attrs = make_attrs(&[("Name", "h1")]);
        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });

        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 20,
            host_id: 1,
            filename: "main.c".into(),
        });
        assert_eq!(state.local_job_count(), 1);
        assert_eq!(state.hosts[&1].total_local, 1);
        assert_eq!(state.total_local, 1);
    }

    #[test]
    fn test_disconnect_clears_state() {
        let mut state = SchedulerState::new();
        let attrs = make_attrs(&[("Name", "h1")]);
        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });
        state.apply_event(MonitorEvent::Disconnected);
        assert!(state.hosts.is_empty());
        assert!(!state.connected);
    }

    #[test]
    fn test_sweep_stale_jobs() {
        let mut state = SchedulerState::new();
        let attrs = make_attrs(&[("Name", "h1")]);
        state.apply_event(MonitorEvent::HostStats { host_id: 1, attrs });

        // Add fresh pending job — should NOT be swept
        state.apply_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "fresh.c".into(),
        });
        // Add stale active job — set start_time far in past via raw insertion
        let stale_start = Instant::now() - Duration::from_secs(301);
        state.jobs.insert(
            20,
            Job {
                client_id: 1,
                host_id: 1,
                filename: "stale.c".into(),
                state: JobState::RemoteActive,
                start_time: stale_start,
            },
        );
        // Add stale local job
        state.jobs.insert(
            30,
            Job {
                client_id: 1,
                host_id: 1,
                filename: "stale_local.c".into(),
                state: JobState::LocalActive,
                start_time: stale_start,
            },
        );

        assert_eq!(state.jobs.len(), 3);
        let removed = state.sweep_stale_jobs(Duration::from_secs(300));
        assert_eq!(removed.len(), 2); // both stale jobs removed
        assert!(removed.contains(&20));
        assert!(removed.contains(&30));
        assert_eq!(state.jobs.len(), 1); // pending job remains
    }

    #[test]
    fn test_speed_parse_float() {
        let mut host = Host::new(1, 0);
        host.update_attrs(make_attrs(&[("Name", "h1"), ("Speed", "100.000")]));
        assert_eq!(host.speed, 100.0);

        host.update_attrs(make_attrs(&[("Name", "h1"), ("Speed", "12.5")]));
        assert_eq!(host.speed, 12.5);

        host.update_attrs(make_attrs(&[("Name", "h1"), ("Speed", "not-a-number")]));
        assert_eq!(host.speed, 0.0);

        host.update_attrs(make_attrs(&[("Name", "h1"), ("Speed", "-3.5")]));
        assert_eq!(host.speed, 0.0);
    }

    #[test]
    fn test_unknown_job_begin_creates_placeholder() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);

        state.apply_event(MonitorEvent::JobBegin {
            job_id: 99,
            host_id: 1,
        });

        assert_eq!(state.jobs.len(), 1);
        let job = &state.jobs[&99];
        assert_eq!(job.state, JobState::RemoteActive);
        assert_eq!(job.host_id, 1);
        assert_eq!(job.filename, "");
        assert_eq!(state.hosts[&1].total_in, 1);
        assert_eq!(state.total_remote, 1);
    }

    #[test]
    fn test_duplicate_job_begin_no_double_count() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);
        add_host(&mut state, 2);
        state.apply_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "test.c".into(),
        });

        state.apply_event(MonitorEvent::JobBegin {
            job_id: 10,
            host_id: 1,
        });
        state.apply_event(MonitorEvent::JobBegin {
            job_id: 10,
            host_id: 2,
        });

        assert_eq!(state.jobs.len(), 1);
        assert_eq!(state.jobs[&10].host_id, 2);
        assert_eq!(state.jobs[&10].state, JobState::RemoteActive);
        assert_eq!(state.hosts[&1].total_in, 1);
        assert_eq!(state.hosts[&2].total_in, 0);
        assert_eq!(state.hosts[&1].total_out, 1);
        assert_eq!(state.total_remote, 1);
    }

    #[test]
    fn test_duplicate_local_job_begin_no_double_count() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);

        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 20,
            host_id: 1,
            filename: "main.c".into(),
        });
        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 20,
            host_id: 1,
            filename: "main.c".into(),
        });

        assert_eq!(state.jobs.len(), 1);
        assert_eq!(state.local_job_count(), 1);
        assert_eq!(state.hosts[&1].total_local, 1);
        assert_eq!(state.total_local, 1);
    }

    #[test]
    fn test_update_attrs_removal_resets_fields() {
        let mut host = Host::new(1, 0);
        host.update_attrs(make_attrs(&[
            ("Name", "h1"),
            ("MaxJobs", "4"),
            ("Speed", "100.000"),
            ("Platform", "x86_64-linux-gnu"),
            ("NoRemote", "true"),
            ("IP", "10.0.0.1"),
        ]));
        assert_eq!(host.name, "h1");
        assert_eq!(host.max_jobs, 4);
        assert_eq!(host.speed, 100.0);
        assert_eq!(host.platform, "x86_64-linux-gnu");
        assert!(host.no_remote);
        assert_eq!(host.ip, "10.0.0.1");

        host.update_attrs(make_attrs(&[("Name", "h1")]));

        assert_eq!(host.name, "h1");
        assert_eq!(host.max_jobs, 0);
        assert_eq!(host.speed, 0.0);
        assert_eq!(host.platform, "");
        assert!(!host.no_remote);
        assert_eq!(host.ip, "");
    }

    #[test]
    fn test_job_done_stores_stats_and_failed_count() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);
        state.apply_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "test.c".into(),
        });
        state.apply_event(MonitorEvent::JobBegin {
            job_id: 10,
            host_id: 1,
        });

        state.apply_event(MonitorEvent::JobDone {
            job_id: 10,
            exitcode: 1,
            real_msec: 1000,
            user_msec: 800,
            sys_msec: 50,
            pfaults: 7,
            in_compressed: 500,
            in_uncompressed: 1000,
            out_compressed: 200,
            out_uncompressed: 400,
            flags: 3,
        });

        assert!(state.jobs.is_empty());
        assert_eq!(state.failed_jobs, 1);
        assert_eq!(state.completed_jobs.len(), 1);
        let done = &state.completed_jobs[0];
        assert_eq!(done.job_id, 10);
        assert_eq!(done.client_id, 1);
        assert_eq!(done.host_id, 1);
        assert_eq!(done.filename, "test.c");
        assert_eq!(done.state, JobState::RemoteActive);
        assert_eq!(done.exitcode, 1);
        assert_eq!(done.real_msec, 1000);
        assert_eq!(done.user_msec, 800);
        assert_eq!(done.sys_msec, 50);
        assert_eq!(done.pfaults, 7);
        assert_eq!(done.in_compressed, 500);
        assert_eq!(done.in_uncompressed, 1000);
        assert_eq!(done.out_compressed, 200);
        assert_eq!(done.out_uncompressed, 400);
        assert_eq!(done.flags, 3);

        // Successful completion does not bump the failed counter.
        state.apply_event(MonitorEvent::JobPending {
            job_id: 11,
            client_id: 1,
            filename: "ok.c".into(),
        });
        state.apply_event(MonitorEvent::JobBegin {
            job_id: 11,
            host_id: 1,
        });
        state.apply_event(job_done_event(11, 0));
        assert_eq!(state.failed_jobs, 1);
        assert_eq!(state.completed_jobs.len(), 2);

        // Unknown job_id: no-op, no push.
        state.apply_event(job_done_event(999, 1));
        assert_eq!(state.failed_jobs, 1);
        assert_eq!(state.completed_jobs.len(), 2);
    }

    #[test]
    fn test_completed_jobs_capped_at_100() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);
        // Drive real completions: ids 0..=100 (101 jobs).
        for job_id in 0..=100u32 {
            state.apply_event(MonitorEvent::LocalJobBegin {
                job_id,
                host_id: 1,
                filename: format!("f{job_id}.c"),
            });
            state.apply_event(job_done_event(job_id, 0));
        }
        assert_eq!(state.completed_jobs.len(), MAX_COMPLETED_JOBS);
        assert_eq!(state.completed_jobs.front().unwrap().job_id, 1);
        assert_eq!(state.completed_jobs.back().unwrap().job_id, 100);
    }

    #[test]
    fn test_sweep_boundary_exactly_max_age_not_stale() {
        let mut state = SchedulerState::new();
        add_host(&mut state, 1);
        let start = Instant::now();
        state.jobs.insert(
            20,
            Job {
                client_id: 1,
                host_id: 1,
                filename: "boundary.c".into(),
                state: JobState::RemoteActive,
                start_time: start,
            },
        );
        let max_age = Duration::from_secs(300);

        // Aged exactly max_age: not stale (> comparison).
        assert!(
            state
                .sweep_stale_jobs_at(start + max_age, max_age)
                .is_empty()
        );
        assert!(state.jobs.contains_key(&20));

        // One nanosecond past max_age: stale.
        let removed = state.sweep_stale_jobs_at(start + max_age + Duration::from_nanos(1), max_age);
        assert_eq!(removed, vec![20]);
        assert!(!state.jobs.contains_key(&20));
    }

    #[test]
    fn test_sorted_host_ids_by_speed_float() {
        let mut state = SchedulerState::new();
        state.apply_event(MonitorEvent::HostStats {
            host_id: 1,
            attrs: make_attrs(&[("Name", "slow"), ("Speed", "12.5")]),
        });
        state.apply_event(MonitorEvent::HostStats {
            host_id: 2,
            attrs: make_attrs(&[("Name", "fast"), ("Speed", "100.000")]),
        });
        assert_eq!(state.sorted_host_ids(SortColumn::Speed, false), vec![1, 2]);
        assert_eq!(state.sorted_host_ids(SortColumn::Speed, true), vec![2, 1]);
    }

    #[test]
    fn test_active_counts_and_sorted_with_counts() {
        let mut state = SchedulerState::new();
        state.apply_event(MonitorEvent::HostStats {
            host_id: 1,
            attrs: make_attrs(&[("Name", "h1")]),
        });
        state.apply_event(MonitorEvent::HostStats {
            host_id: 2,
            attrs: make_attrs(&[("Name", "h2")]),
        });
        // Pending jobs do not count as active.
        state.apply_event(MonitorEvent::JobPending {
            job_id: 10,
            client_id: 1,
            filename: "p.c".into(),
        });
        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 20,
            host_id: 1,
            filename: "a.c".into(),
        });
        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 21,
            host_id: 1,
            filename: "b.c".into(),
        });
        state.apply_event(MonitorEvent::JobBegin {
            job_id: 22,
            host_id: 2,
        });

        let counts = state.active_counts();
        assert_eq!(counts.get(&1), Some(&2));
        assert_eq!(counts.get(&2), Some(&1));
        assert_eq!(
            state.sorted_host_ids_with_counts(SortColumn::Current, false, &counts),
            vec![2, 1]
        );
        assert_eq!(
            state.sorted_host_ids_with_counts(SortColumn::Current, true, &counts),
            vec![1, 2]
        );
    }

    #[test]
    fn test_sort_columns() {
        assert_eq!(SortColumn::Id.next(), SortColumn::Name);
        assert_eq!(SortColumn::Speed.next(), SortColumn::Id);
        assert_eq!(SortColumn::Id.prev(), SortColumn::Speed);
    }
}
