use crate::collectors::{ConsoleLineKind, ServerSnapshot};
use crate::ui::{InputMode, theme};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

pub fn render(
    frame: &mut Frame,
    area: Rect,
    snap: &ServerSnapshot,
    mode: InputMode,
    input: &str,
    log_filter: &str,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(3)])
        .split(area);

    // 1. Console / logs output (with optional case-insensitive filter)
    let title = if log_filter.is_empty() {
        " Console & RCON ".to_string()
    } else {
        format!(" Console & RCON [filter: \"{log_filter}\"] ")
    };
    let log_block = Block::default()
        .title(Span::styled(title, theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    let filter_lower = log_filter.to_ascii_lowercase();
    let filtered: Vec<_> = snap
        .console
        .iter()
        .filter(|e| filter_lower.is_empty() || e.text.to_ascii_lowercase().contains(&filter_lower))
        .collect();

    let visible_rows = chunks[0].height.saturating_sub(2) as usize;
    let total = filtered.len();
    let skip = total.saturating_sub(visible_rows);

    let items: Vec<ListItem> = filtered
        .into_iter()
        .skip(skip)
        .map(|entry| {
            let color = match entry.kind {
                ConsoleLineKind::Command => theme::CYAN,
                ConsoleLineKind::Response => theme::TEXT,
                ConsoleLineKind::Error => theme::RED,
                ConsoleLineKind::System => theme::YELLOW,
                ConsoleLineKind::Log => theme::SUBTEXT,
            };
            ListItem::new(Line::from(Span::styled(
                entry.text.as_str(),
                Style::default().fg(color),
            )))
        })
        .collect();

    let list = List::new(items).block(log_block);
    frame.render_widget(list, chunks[0]);

    // 2. Prompt / keybindings bar
    let (prompt_title, prompt_line, active) = match mode {
        InputMode::Normal => (
            " Controls ",
            Line::from(vec![
                Span::styled(
                    " :",
                    Style::default()
                        .fg(theme::CYAN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" RCON  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "/",
                    Style::default()
                        .fg(theme::BLUE)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Filter  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "s",
                    Style::default()
                        .fg(theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Start  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "x",
                    Style::default().fg(theme::RED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Stop  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "R",
                    Style::default()
                        .fg(theme::YELLOW)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Restart  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "b",
                    Style::default()
                        .fg(theme::MAUVE)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Backup  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "r",
                    Style::default()
                        .fg(theme::CYAN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Refresh  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "q",
                    Style::default()
                        .fg(theme::YELLOW)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Quit", Style::default().fg(theme::SUBTEXT)),
            ]),
            false,
        ),
        InputMode::Command => (
            " RCON Prompt (Enter to send, Esc to cancel) ",
            Line::from(vec![
                Span::styled(
                    " rcon> ",
                    Style::default()
                        .fg(theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(input, Style::default().fg(theme::TEXT)),
                Span::styled("█", Style::default().fg(theme::BLUE)),
            ]),
            true,
        ),
        InputMode::Filter => (
            " Filter Logs (Enter to apply, Esc to clear) ",
            Line::from(vec![
                Span::styled(
                    " filter> ",
                    Style::default()
                        .fg(theme::BLUE)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(log_filter, Style::default().fg(theme::TEXT)),
                Span::styled("█", Style::default().fg(theme::BLUE)),
            ]),
            true,
        ),
        InputMode::Confirm(action) => (
            " Confirm Action ",
            Line::from(vec![Span::styled(
                format!(
                    " {}? Press 'y' to confirm or any other key to cancel.",
                    action.prompt()
                ),
                Style::default().fg(theme::RED).add_modifier(Modifier::BOLD),
            )]),
            true,
        ),
    };

    let prompt_block = Block::default()
        .title(Span::styled(prompt_title, theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(active));

    let prompt = Paragraph::new(prompt_line).block(prompt_block);
    frame.render_widget(prompt, chunks[1]);
}
