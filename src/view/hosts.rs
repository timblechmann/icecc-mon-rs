// SPDX-License-Identifier: GPL-2.0-only
//! Host table rendering and the precomputed hosts view model.

use super::{BAR_BG, DETAIL, anonymize_filename, host_color};
use crate::app::ViewState;
use crate::model::{JobState, SchedulerState, SortColumn};
use ratatui::prelude::*;
use ratatui::widgets::*;
use std::collections::HashMap;

/// Precomputed, sorted + filtered host list for one draw/navigation pass.
///
/// `active_counts` covers every host in `SchedulerState` (not only the
/// filtered `ids`), so the header can count active hosts without a
/// per-host rescan of jobs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostsViewModel {
    pub ids: Vec<u32>,
    pub active_counts: HashMap<u32, usize>,
}

/// Build the view model once: active counts, sort, then search filter.
pub fn build_hosts_view_model(state: &SchedulerState, view: &ViewState) -> HostsViewModel {
    let active_counts = state.active_counts();
    let mut ids =
        state.sorted_host_ids_with_counts(view.sort_col, view.sort_reverse, &active_counts);
    if !view.search_query.is_empty() {
        let q = view.search_query.to_lowercase();
        ids.retain(|id| {
            state.hosts.get(id).is_some_and(|h| {
                h.name.to_lowercase().contains(&q)
                    || h.ip.contains(&q)
                    || h.platform.to_lowercase().contains(&q)
            })
        });
    }
    HostsViewModel { ids, active_counts }
}

/// Row index in the full table (host + details) for a given host index.
fn host_to_table_row(
    host_ids: &[u32],
    host_index: usize,
    state: &SchedulerState,
    view: &ViewState,
) -> usize {
    let mut row = 0;
    for &id in host_ids.iter().take(host_index) {
        row += 1;
        if (view.expand_all || view.expanded.contains(&id))
            && let Some(host) = state.hosts.get(&id)
        {
            row += state.active_jobs_on_host(id).count() + host.attrs.len();
        }
    }
    row
}

pub fn draw_table(
    f: &mut Frame,
    state: &SchedulerState,
    view: &mut ViewState,
    view_model: &HostsViewModel,
    area: Rect,
) {
    let host_ids: &[u32] = &view_model.ids;

    let widths = [
        Constraint::Length(5), // ID
        Constraint::Max(30),   // NAME
        Constraint::Length(5), // IN
        Constraint::Length(5), // CUR
        Constraint::Length(5), // MAX
        Constraint::Length(5), // OUT
        Constraint::Length(6), // LOCAL
        Constraint::Length(6), // SPEED
        Constraint::Min(30),   // JOBS bar
    ];

    // Table subtracts highlight symbol for selection, adds 1-char column spacing.
    let sel_w = if view.table_state.selected().is_some() {
        2
    } else {
        0
    };
    let col_rects = Layout::horizontal(widths).spacing(1).split(Rect::new(
        0,
        0,
        area.width.saturating_sub(sel_w),
        1,
    ));
    let jobs_bar_w = (col_rects[8].width as usize).saturating_sub(2);

    // Spanning rect for detail overlays: union of columns 1-8 (NAME through JOBS)
    let span_rect = (1..9).fold(col_rects[1], |acc, c| acc.union(col_rects[c]));

    // Build table rows + overlay list
    struct Overlay {
        row_idx: usize,
        text: String,
    }

    let mut table_rows: Vec<Row> = Vec::new();
    let mut overlays: Vec<Overlay> = Vec::new();

    for &host_id in host_ids {
        let host = match state.hosts.get(&host_id) {
            Some(h) => h,
            None => continue,
        };
        let cur = view_model.active_counts.get(&host_id).copied().unwrap_or(0);
        let color = host_color(host.color_idx);
        // Host names are always shown verbatim; anonymize applies
        // only to job filenames.
        let name = host.name.to_string();

        let mut name_style = Style::default().fg(color);
        if host.no_remote {
            name_style = name_style.add_modifier(Modifier::DIM);
        }

        let filled = if host.max_jobs > 0 {
            (cur * jobs_bar_w) / host.max_jobs as usize
        } else {
            0
        };
        let pct = if host.max_jobs > 0 {
            cur * 100 / host.max_jobs as usize
        } else {
            0
        };
        let bar = format!(
            "[{}{}] {}%",
            "━".repeat(filled.min(jobs_bar_w)),
            " ".repeat(jobs_bar_w.saturating_sub(filled.min(jobs_bar_w))),
            pct
        );
        let bar_color = if host.max_jobs > 0 && cur >= host.max_jobs as usize {
            Color::Red
        } else {
            color
        };

        table_rows.push(Row::new(vec![
            Cell::from(host_id.to_string()),
            Cell::from(Line::from(Span::styled(name, name_style))),
            Cell::from(host.total_in.to_string()),
            Cell::from(cur.to_string()).style(if cur > 0 {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            }),
            Cell::from(host.max_jobs.to_string()),
            Cell::from(host.total_out.to_string()),
            Cell::from(host.total_local.to_string()),
            Cell::from(host.speed.to_string()),
            Cell::from(bar).style(Style::default().fg(bar_color)),
        ]));

        if view.expand_all || view.expanded.contains(&host_id) {
            for job in state.active_jobs_on_host(host_id) {
                let elapsed = job.start_time.elapsed().as_secs();
                let fname = anonymize_filename(view.anonymize, &job.filename);
                let state_tag = match job.state {
                    JobState::RemoteActive => "remote",
                    JobState::LocalActive => "local",
                    JobState::Pending => "pending",
                };
                let text = format!("  └─ [{}] {}s {}", state_tag, elapsed, fname);
                let ri = table_rows.len();
                table_rows.push(Row::new(vec![Cell::from(""); 9]));
                overlays.push(Overlay { row_idx: ri, text });
            }
            for (k, v) in &host.attrs {
                let attr = format!("     {} = {}", k, v);
                let ri = table_rows.len();
                table_rows.push(Row::new(vec![Cell::from(""); 9]));
                overlays.push(Overlay {
                    row_idx: ri,
                    text: attr,
                });
            }
        }
    }

    // Header
    let headers: Vec<Cell> = SortColumn::ALL
        .iter()
        .map(|col| {
            let label = if *col == view.sort_col {
                let arrow = if view.sort_reverse { "▼" } else { "▲" };
                format!("{} {}", col.header(), arrow)
            } else {
                col.header().to_string()
            };
            Cell::from(label).style(Style::default().fg(Color::Cyan).bold())
        })
        .chain(std::iter::once(
            Cell::from("JOBS").style(Style::default().fg(Color::Cyan).bold()),
        ))
        .collect();

    // Select the correct row (host row, not detail). Only widget state
    // (`table_state`) is mutated here; `view.selected` is left as-is.
    // Clamp the row index so an out-of-range `selected` (e.g. after a
    // filter change) cannot panic; App navigation already clamps.
    if !host_ids.is_empty() {
        let sel = view.selected.min(host_ids.len() - 1);
        let sel_row = host_to_table_row(host_ids, sel, state, view);
        view.table_state.select(Some(sel_row));
    }

    // Render Table — host rows rendered normally, detail rows show empty cells
    let table = Table::new(table_rows, widths)
        .header(Row::new(headers).height(1))
        .row_highlight_style(Style::default().bg(BAR_BG))
        .highlight_symbol("▶ ");
    f.render_stateful_widget(table, area, &mut view.table_state);

    // Overlay full-width detail content on top of visible detail rows
    let offset = view.table_state.offset();
    let visible_body = (area.height as usize).saturating_sub(1);
    for ov in &overlays {
        if ov.row_idx >= offset && ov.row_idx < offset + visible_body {
            let local_idx = ov.row_idx - offset;
            let y = area.y + 1 + local_idx as u16;
            let overlay_rect = Rect::new(area.x + span_rect.x, y, span_rect.width, 1);
            f.render_widget(
                Paragraph::new(ov.text.as_str()).style(Style::default().fg(DETAIL)),
                overlay_rect,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MonitorEvent, SortColumn};
    use compact_str::CompactString;

    fn make_attrs(pairs: &[(&str, &str)]) -> Vec<(CompactString, CompactString)> {
        pairs
            .iter()
            .map(|(k, v)| (CompactString::new(k), CompactString::new(v)))
            .collect()
    }

    fn state_with_hosts() -> SchedulerState {
        let mut state = SchedulerState::new();
        for (id, name) in [(1, "apple"), (2, "banana"), (3, "apricot")] {
            state.apply_event(MonitorEvent::HostStats {
                host_id: id,
                attrs: make_attrs(&[("Name", name)]),
            });
        }
        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 10,
            host_id: 1,
            filename: "a.c".into(),
        });
        state.apply_event(MonitorEvent::LocalJobBegin {
            job_id: 11,
            host_id: 1,
            filename: "b.c".into(),
        });
        state.apply_event(MonitorEvent::JobPending {
            job_id: 12,
            client_id: 2,
            filename: "p.c".into(),
        });
        state
    }

    fn view(sort_col: SortColumn, sort_reverse: bool, search_query: &str) -> ViewState {
        ViewState {
            sort_col,
            sort_reverse,
            search_query: search_query.into(),
            ..Default::default()
        }
    }

    #[test]
    fn test_build_hosts_view_model_no_filter() {
        let state = state_with_hosts();
        let model = build_hosts_view_model(&state, &view(SortColumn::Id, false, ""));
        assert_eq!(model.ids, vec![1, 2, 3]);
        assert_eq!(model.active_counts.get(&1), Some(&2));
        assert_eq!(model.active_counts.get(&2), None);
        assert_eq!(model.active_counts.get(&3), None);
    }

    #[test]
    fn test_build_hosts_view_model_filter_and_sort() {
        let state = state_with_hosts();
        let model = build_hosts_view_model(&state, &view(SortColumn::Id, false, "ap"));
        assert_eq!(model.ids, vec![1, 3]);
        // Active counts still cover unfiltered hosts.
        assert_eq!(model.active_counts.get(&1), Some(&2));

        let model = build_hosts_view_model(&state, &view(SortColumn::Id, true, "ap"));
        assert_eq!(model.ids, vec![3, 1]);
    }

    #[test]
    fn test_build_hosts_view_model_filter_by_ip_and_platform() {
        let mut state = SchedulerState::new();
        state.apply_event(MonitorEvent::HostStats {
            host_id: 1,
            attrs: make_attrs(&[("Name", "h1"), ("IP", "10.0.0.1"), ("Platform", "x86_64")]),
        });
        state.apply_event(MonitorEvent::HostStats {
            host_id: 2,
            attrs: make_attrs(&[("Name", "h2"), ("IP", "10.0.0.2"), ("Platform", "aarch64")]),
        });
        assert_eq!(
            build_hosts_view_model(&state, &view(SortColumn::Id, false, "10.0.0.2")).ids,
            vec![2]
        );
        assert_eq!(
            build_hosts_view_model(&state, &view(SortColumn::Id, false, "aarch")).ids,
            vec![2]
        );
    }
}
