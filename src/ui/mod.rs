//! Ratatui TUI rendering, btop-style theme, and keyboard input handling.

pub mod theme;
pub mod widgets;

use crate::collectors::{CollectorCommand, CollectorHandle, ServerSnapshot};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use std::io;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingAction {
    Start,
    Stop,
    Restart,
    Backup,
}

impl PendingAction {
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Start => "Start server",
            Self::Stop => "Stop server",
            Self::Restart => "Restart server",
            Self::Backup => "Run backup",
        }
    }

    fn into_command(self) -> CollectorCommand {
        match self {
            Self::Start => CollectorCommand::Start,
            Self::Stop => CollectorCommand::Stop,
            Self::Restart => CollectorCommand::Restart,
            Self::Backup => CollectorCommand::Backup,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleTab {
    All,
    Logs,
    Rcon,
}

impl ConsoleTab {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Logs,
            Self::Logs => Self::Rcon,
            Self::Rcon => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Logs => "Logs",
            Self::Rcon => "RCON",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Command,
    Filter,
    Confirm(PendingAction),
}

struct UiState {
    mode: InputMode,
    tab: ConsoleTab,
    scroll_offset: usize,
    input: String,
    log_filter: String,
    history: Vec<String>,
    history_idx: Option<usize>,
}

impl UiState {
    fn new() -> Self {
        Self {
            mode: InputMode::Normal,
            tab: ConsoleTab::All,
            scroll_offset: 0,
            input: String::new(),
            log_filter: String::new(),
            history: Vec::new(),
            history_idx: None,
        }
    }

    fn push_history(&mut self, cmd: String) {
        if self.history.last() != Some(&cmd) {
            self.history.push(cmd);
        }
        self.history_idx = None;
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next_idx = match self.history_idx {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_idx = Some(next_idx);
        self.input = self.history[next_idx].clone();
    }

    fn history_next(&mut self) {
        let Some(idx) = self.history_idx else {
            return;
        };
        if idx + 1 >= self.history.len() {
            self.history_idx = None;
            self.input.clear();
        } else {
            let next_idx = idx + 1;
            self.history_idx = Some(next_idx);
            self.input = self.history[next_idx].clone();
        }
    }
}

pub fn run(handle: CollectorHandle) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = run_loop(&mut terminal, handle);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    handle: CollectorHandle,
) -> Result<()> {
    let mut ui = UiState::new();
    let CollectorHandle {
        snapshot_rx,
        cmd_tx,
    } = handle;

    loop {
        let snap: ServerSnapshot = snapshot_rx.borrow().clone();
        terminal.draw(|frame| {
            draw_ui(
                frame,
                &snap,
                ui.mode,
                &ui.input,
                &ui.log_filter,
                ui.tab,
                ui.scroll_offset,
            )
        })?;

        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
        {
            if key.kind != KeyEventKind::Press {
                continue;
            }

            // Always allow Ctrl+C to exit cleanly
            if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                return Ok(());
            }

            match ui.mode {
                InputMode::Normal => match key.code {
                    KeyCode::Char('q') => return Ok(()),
                    KeyCode::Char(':') | KeyCode::Char('c') => {
                        ui.mode = InputMode::Command;
                        ui.input.clear();
                        ui.history_idx = None;
                    }
                    KeyCode::Char('/') => {
                        ui.mode = InputMode::Filter;
                    }
                    KeyCode::Esc => {
                        ui.log_filter.clear();
                        ui.scroll_offset = 0;
                    }
                    KeyCode::Tab => {
                        ui.tab = ui.tab.next();
                        ui.scroll_offset = 0;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        ui.scroll_offset = ui.scroll_offset.saturating_add(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        ui.scroll_offset = ui.scroll_offset.saturating_sub(1);
                    }
                    KeyCode::PageUp => {
                        ui.scroll_offset = ui.scroll_offset.saturating_add(10);
                    }
                    KeyCode::PageDown => {
                        ui.scroll_offset = ui.scroll_offset.saturating_sub(10);
                    }
                    KeyCode::End | KeyCode::Char('G') => {
                        ui.scroll_offset = 0;
                    }
                    KeyCode::Char('r') => {
                        let _ = cmd_tx.send(CollectorCommand::RefreshNow);
                    }
                    KeyCode::Char('s') => {
                        ui.mode = InputMode::Confirm(PendingAction::Start);
                    }
                    KeyCode::Char('x') => {
                        ui.mode = InputMode::Confirm(PendingAction::Stop);
                    }
                    KeyCode::Char('R') => {
                        ui.mode = InputMode::Confirm(PendingAction::Restart);
                    }
                    KeyCode::Char('b') => {
                        ui.mode = InputMode::Confirm(PendingAction::Backup);
                    }
                    _ => {}
                },
                InputMode::Confirm(action) => {
                    if key.code == KeyCode::Char('y') || key.code == KeyCode::Char('Y') {
                        let _ = cmd_tx.send(action.into_command());
                    }
                    ui.mode = InputMode::Normal;
                }
                InputMode::Filter => match key.code {
                    KeyCode::Esc => {
                        ui.log_filter.clear();
                        ui.mode = InputMode::Normal;
                    }
                    KeyCode::Enter => {
                        ui.mode = InputMode::Normal;
                    }
                    KeyCode::Backspace => {
                        ui.log_filter.pop();
                    }
                    KeyCode::Char(ch) => {
                        ui.log_filter.push(ch);
                    }
                    _ => {}
                },
                InputMode::Command => match key.code {
                    KeyCode::Esc => {
                        ui.mode = InputMode::Normal;
                        ui.input.clear();
                        ui.history_idx = None;
                    }
                    KeyCode::Enter => {
                        let cmd = ui.input.trim().to_string();
                        if !cmd.is_empty() {
                            ui.push_history(cmd.clone());
                            let _ = cmd_tx.send(CollectorCommand::SendRcon(cmd));
                        }
                        ui.input.clear();
                        ui.mode = InputMode::Normal;
                    }
                    KeyCode::Backspace => {
                        ui.input.pop();
                    }
                    KeyCode::Up => ui.history_prev(),
                    KeyCode::Down => ui.history_next(),
                    KeyCode::Char(ch) => {
                        ui.input.push(ch);
                    }
                    _ => {}
                },
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ui(
    frame: &mut ratatui::Frame,
    snap: &ServerSnapshot,
    mode: InputMode,
    input: &str,
    log_filter: &str,
    tab: ConsoleTab,
    scroll_offset: usize,
) {
    let area = frame.area();
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(10),
            Constraint::Min(8),
        ])
        .split(area);

    widgets::header::render(frame, root[0], snap);

    if area.width >= 100 {
        let mid = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(42),
                Constraint::Percentage(33),
                Constraint::Percentage(25),
            ])
            .split(root[1]);

        widgets::perf::render(frame, mid[0], snap);
        widgets::host::render(frame, mid[1], snap);
        widgets::players::render(frame, mid[2], snap);
    } else {
        let mid = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
            .split(root[1]);

        widgets::perf::render(frame, mid[0], snap);
        widgets::players::render(frame, mid[1], snap);
    }

    widgets::logs::render(
        frame,
        root[2],
        snap,
        mode,
        input,
        log_filter,
        tab,
        scroll_offset,
    );
}
