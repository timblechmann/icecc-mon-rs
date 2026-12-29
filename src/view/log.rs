// SPDX-License-Identifier: GPL-2.0-only
//! Log view rendering.

use crate::app::LogState;
use ratatui::prelude::*;
use ratatui::widgets::*;

pub fn draw_log(f: &mut Frame, log: &LogState, view: &crate::app::ViewState, area: Rect) {
    let max_lines = (area.height as usize).saturating_sub(2);
    let len = log.messages.len();
    // `log_scroll` is offset from the bottom; `usize::MAX` (from g/Home)
    // means top. Clamp the effective offset so the window always shows
    // `max_lines` lines when available and never goes negative.
    let effective = view.log_scroll.min(len.saturating_sub(max_lines));
    let end = len.saturating_sub(effective);
    let start = end.saturating_sub(max_lines);
    let lines: Vec<Line> = log
        .messages
        .iter()
        .skip(start)
        .take(end - start)
        .map(|s| Line::from(s.as_str()))
        .collect();
    let block = Block::default()
        .title("Log (press Esc to close)")
        .borders(Borders::ALL);
    let paragraph = Paragraph::new(lines).block(block);
    f.render_widget(paragraph, area);
}
