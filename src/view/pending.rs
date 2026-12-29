// SPDX-License-Identifier: GPL-2.0-only
//! Pending jobs tab rendering and view model.

use super::{BAR_BG, anonymize_filename};
use crate::app::ViewState;
use crate::model::SchedulerState;
use ratatui::prelude::*;
use ratatui::widgets::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRow {
    pub job_id: u32,
    pub client_id: u32,
    pub client_name: String,
    pub filename: String,
    pub waiting_secs: u64,
}

/// Build pending rows sorted by `start_time` ascending (oldest first).
/// `job_id` breaks ties for determinism.
pub fn build_pending_view_model(state: &SchedulerState, anonymize: bool) -> Vec<PendingRow> {
    let mut jobs: Vec<(&u32, &crate::model::Job)> = state.pending_jobs().collect();
    jobs.sort_by(|(a_id, a), (b_id, b)| {
        a.start_time.cmp(&b.start_time).then_with(|| a_id.cmp(b_id))
    });
    jobs.iter()
        .map(|(job_id, job)| PendingRow {
            job_id: **job_id,
            client_id: job.client_id,
            client_name: state
                .hosts
                .get(&job.client_id)
                .map_or(String::new(), |h| h.name.to_string()),
            filename: anonymize_filename(anonymize, &job.filename),
            waiting_secs: job.start_time.elapsed().as_secs(),
        })
        .collect()
}

pub fn draw_pending(f: &mut Frame, state: &SchedulerState, view: &mut ViewState, area: Rect) {
    let rows = build_pending_view_model(state, view.anonymize);
    if rows.is_empty() {
        let block = Block::default().title("Pending Jobs").borders(Borders::ALL);
        let paragraph = Paragraph::new("(no pending jobs)").block(block);
        f.render_widget(paragraph, area);
        return;
    }
    let sel = view.pending_selected.min(rows.len() - 1);
    view.table_state.select(Some(sel));
    let table_rows: Vec<Row> = rows
        .iter()
        .map(|r| {
            Row::new(vec![
                Cell::from(r.job_id.to_string()),
                Cell::from(r.client_name.as_str()),
                Cell::from(r.filename.as_str()),
                Cell::from(r.waiting_secs.to_string()),
            ])
        })
        .collect();
    let headers = [
        Cell::from("ID").style(Style::default().fg(Color::Cyan).bold()),
        Cell::from("CLIENT").style(Style::default().fg(Color::Cyan).bold()),
        Cell::from("FILE").style(Style::default().fg(Color::Cyan).bold()),
        Cell::from("WAIT").style(Style::default().fg(Color::Cyan).bold()),
    ];
    let table = Table::new(
        table_rows,
        [
            Constraint::Length(6),
            Constraint::Length(20),
            Constraint::Min(30),
            Constraint::Length(8),
        ],
    )
    .header(Row::new(headers).height(1))
    .row_highlight_style(Style::default().bg(BAR_BG))
    .highlight_symbol("▶ ");
    f.render_stateful_widget(table, area, &mut view.table_state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Job, JobState, MonitorEvent};
    use compact_str::CompactString;
    use std::time::{Duration, Instant};

    fn make_attrs(pairs: &[(&str, &str)]) -> Vec<(CompactString, CompactString)> {
        pairs
            .iter()
            .map(|(k, v)| (CompactString::new(k), CompactString::new(v)))
            .collect()
    }

    #[test]
    fn test_pending_view_model_oldest_first() {
        let mut state = SchedulerState::new();
        state.apply_event(MonitorEvent::HostStats {
            host_id: 7,
            attrs: make_attrs(&[("Name", "client-host")]),
        });
        let now = Instant::now();
        // Insert out of order: newest first, then oldest, then middle.
        for (job_id, age_secs, client_id) in [(30, 5, 7), (10, 60, 7), (20, 30, 99)] {
            state.jobs.insert(
                job_id,
                Job {
                    client_id,
                    host_id: 0,
                    filename: format!("f{job_id}.c"),
                    state: JobState::Pending,
                    start_time: now - Duration::from_secs(age_secs),
                },
            );
        }
        let model = build_pending_view_model(&state, false);
        assert_eq!(
            model.iter().map(|r| r.job_id).collect::<Vec<_>>(),
            vec![10, 20, 30]
        );
        assert_eq!(model[0].client_name, "client-host");
        assert_eq!(model[1].client_name, ""); // unknown client
        assert_eq!(model[0].filename, "f10.c");
        assert!(model[0].waiting_secs >= 60);

        let masked = build_pending_view_model(&state, true);
        assert!(masked[0].filename.starts_with("host_"));
        // Client name is not anonymized.
        assert_eq!(masked[0].client_name, "client-host");
    }
}
