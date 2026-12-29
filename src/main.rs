// SPDX-License-Identifier: GPL-2.0-only
mod app;
mod args;
mod model;
mod monitor;
mod view;

use anyhow::Result;
use app::App;
use args::Args;
use clap::Parser;
use crossterm::{
    event::{Event, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::prelude::*;
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval};

#[derive(Debug)]
enum UiEvent {
    Key(crossterm::event::KeyEvent),
    Redraw,
    Monitor(model::MonitorEvent),
    Tick,
    StaleSweep,
}

enum DrawDecision {
    Immediate,
    Throttled,
    None,
}

/// RAII terminal cleanup: restores the terminal on any exit path,
/// including early returns and unwinding.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // Restore the terminal on panic, then run the default hook.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        default_hook(info);
    }));

    let args = Args::parse();
    let scheduler_addr = args
        .scheduler
        .as_deref()
        .map(args::parse_scheduler_arg)
        .transpose()?
        .flatten();

    let (event_tx, mut event_rx) = mpsc::unbounded_channel::<UiEvent>();

    let (monitor_tx, mut monitor_rx) = mpsc::unbounded_channel::<model::MonitorEvent>();
    let netname = args.netname.clone();
    tokio::spawn(async move {
        monitor::run_monitor(scheduler_addr, &netname, monitor_tx).await;
    });

    let tx = event_tx.clone();
    tokio::spawn(async move {
        while let Some(event) = monitor_rx.recv().await {
            if tx.send(UiEvent::Monitor(event)).is_err() {
                break;
            }
        }
    });

    let tx = event_tx.clone();
    std::thread::spawn(move || {
        loop {
            match crossterm::event::read() {
                Ok(Event::Key(key))
                    if key.kind == KeyEventKind::Press && tx.send(UiEvent::Key(key)).is_err() =>
                {
                    break;
                }
                Ok(Event::Resize(..)) if tx.send(UiEvent::Redraw).is_err() => {
                    break;
                }
                _ => {}
            }
        }
    });
    drop(event_tx);

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let _terminal_guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut tick_interval = interval(Duration::from_secs(1));
    tick_interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Skip the immediate first tick.
    tick_interval.tick().await;
    let mut sweep_interval = interval(Duration::from_secs(120));
    sweep_interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    sweep_interval.tick().await;

    let mut app = App::new(args.anonymize);
    terminal.draw(|f| app.draw(f))?;
    let mut last_redraw = tokio::time::Instant::now();
    let mut redraw_pending = false;
    let min_interval = Duration::from_millis(100);

    loop {
        let remaining = min_interval.saturating_sub(last_redraw.elapsed());
        enum Action {
            Event(UiEvent),
            ChannelClosed,
            ThrottleExpired,
        }
        let action = tokio::select! {
            event = event_rx.recv() => match event {
                Some(event) => Action::Event(event),
                None => Action::ChannelClosed,
            },
            _ = tick_interval.tick() => Action::Event(UiEvent::Tick),
            _ = sweep_interval.tick() => Action::Event(UiEvent::StaleSweep),
            _ = tokio::time::sleep(remaining), if redraw_pending => Action::ThrottleExpired,
        };

        // Single shared event handler + shared draw decision below.
        let decision = match action {
            Action::ChannelClosed => break,
            Action::ThrottleExpired => {
                terminal.draw(|f| app.draw(f))?;
                last_redraw = tokio::time::Instant::now();
                redraw_pending = false;
                continue;
            }
            Action::Event(event) => match event {
                UiEvent::Key(key) => {
                    if app.handle_key(key) {
                        break;
                    }
                    DrawDecision::Immediate
                }
                UiEvent::Redraw => DrawDecision::Immediate,
                UiEvent::Monitor(event) => {
                    app.apply_monitor_event(event);
                    DrawDecision::Throttled
                }
                UiEvent::StaleSweep => {
                    app.on_stale_sweep();
                    DrawDecision::Throttled
                }
                UiEvent::Tick => {
                    if app.on_tick() {
                        DrawDecision::Throttled
                    } else {
                        DrawDecision::None
                    }
                }
            },
        };

        match decision {
            DrawDecision::Immediate => {
                terminal.draw(|f| app.draw(f))?;
                last_redraw = tokio::time::Instant::now();
                redraw_pending = false;
            }
            DrawDecision::Throttled if last_redraw.elapsed() >= min_interval => {
                terminal.draw(|f| app.draw(f))?;
                last_redraw = tokio::time::Instant::now();
                redraw_pending = false;
            }
            DrawDecision::Throttled => {
                redraw_pending = true;
            }
            DrawDecision::None => {}
        }
    }

    Ok(())
}
