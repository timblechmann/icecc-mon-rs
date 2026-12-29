// SPDX-License-Identifier: GPL-2.0-only
//! Help overlay rendering.

use ratatui::prelude::*;
use ratatui::widgets::*;

pub fn draw_help(f: &mut Frame, area: Rect) {
    let lines = vec![
        Line::from("Global"),
        Line::from("  1 / 2 / 3      Switch to Hosts / Pending / Log tab"),
        Line::from("  Tab / Shift+Tab  Next / previous tab"),
        Line::from("  L              Go to Log tab"),
        Line::from("  ?              Toggle this help"),
        Line::from("  Ctrl-C / Ctrl-D  Quit (everywhere, including help and search)"),
        Line::from(""),
        Line::from("Hosts tab"),
        Line::from("  j / k, Down / Up  Move selection"),
        Line::from("  g / Home, G / End  First / last host"),
        Line::from("  h / l, Left / Right  Previous / next sort column"),
        Line::from("  r              Reverse sort"),
        Line::from("  Space          Expand / collapse host details"),
        Line::from("  a              Expand / collapse all hosts"),
        Line::from("  /              Search (Hosts tab only)"),
        Line::from("  q              Quit (Hosts tab only)"),
        Line::from(""),
        Line::from("Pending tab"),
        Line::from("  j / k, Down / Up  Move selection"),
        Line::from("  g / Home, G / End  First / last pending job"),
        Line::from(""),
        Line::from("Log tab"),
        Line::from("  j / Down       Scroll up (older messages)"),
        Line::from("  k / Up         Scroll down (newer messages)"),
        Line::from("  PageDown / PageUp  Scroll by 10"),
        Line::from("  g / Home       Scroll to top (oldest)"),
        Line::from("  G / End        Scroll to bottom (follow)"),
        Line::from("  Esc / L        Back to Hosts tab"),
        Line::from(""),
        Line::from("Search"),
        Line::from("  Type           Append to query"),
        Line::from("  Backspace      Remove last character"),
        Line::from("  Ctrl-U         Clear query"),
        Line::from("  Enter          Exit search, keep query"),
        Line::from("  Esc            Exit search, clear query"),
        Line::from(""),
        Line::from("Help"),
        Line::from("  ? / Esc        Close help (all other keys ignored)"),
    ];
    let block = Block::default()
        .title("Help (Esc to close)")
        .borders(Borders::ALL);
    let paragraph = Paragraph::new(lines).block(block);
    f.render_widget(paragraph, area);
}
