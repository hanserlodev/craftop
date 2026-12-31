use crate::collectors::{ConsoleEntry, ConsoleLineKind, ServerSnapshot};
use crate::ui::{ConsoleTab, InputMode, theme};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

#[allow(clippy::too_many_arguments)]
pub fn render(
    frame: &mut Frame,
    area: Rect,
    snap: &ServerSnapshot,
    mode: InputMode,
    input: &str,
    log_filter: &str,
    tab: ConsoleTab,
    scroll_offset: usize,
) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(3)])
        .split(area);

    // 1. Console / logs output (separated RCON & server logs, with filter + manual scroll)
    let mut title = format!(" Console [{}] ", tab.label());
    if !log_filter.is_empty() {
        title.push_str(&format!("[filter: \"{log_filter}\"] "));
    }
    if scroll_offset > 0 {
        title.push_str(&format!("[PAUSED +{scroll_offset}] "));
    }

    let log_block = Block::default()
        .title(Span::styled(title, theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    let combined = select_entries(snap, tab);
    let filtered = filter_entries(&combined, log_filter);

    let visible_rows = chunks[0].height.saturating_sub(2) as usize;
    let window = slice_window(&filtered, visible_rows, scroll_offset);

    let items: Vec<ListItem> = window
        .into_iter()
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
                    "Tab",
                    Style::default()
                        .fg(theme::BLUE)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" View  ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    "↑/↓",
                    Style::default()
                        .fg(theme::SUBTEXT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Scroll  ", Style::default().fg(theme::SUBTEXT)),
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

fn select_entries(snap: &ServerSnapshot, tab: ConsoleTab) -> Vec<&ConsoleEntry> {
    match tab {
        ConsoleTab::Logs => snap.server_logs.iter().collect(),
        ConsoleTab::Rcon => snap.rcon_console.iter().collect(),
        ConsoleTab::All => snap
            .server_logs
            .iter()
            .chain(snap.rcon_console.iter())
            .collect(),
    }
}

pub fn filter_entries<'a>(entries: &[&'a ConsoleEntry], query: &str) -> Vec<&'a ConsoleEntry> {
    if query.is_empty() {
        return entries.to_vec();
    }
    let needle = query.to_ascii_lowercase();
    entries
        .iter()
        .copied()
        .filter(|e| e.text.to_ascii_lowercase().contains(&needle))
        .collect()
}

pub fn slice_window<'a>(
    entries: &[&'a ConsoleEntry],
    visible_rows: usize,
    scroll_offset: usize,
) -> Vec<&'a ConsoleEntry> {
    if visible_rows == 0 || entries.is_empty() {
        return Vec::new();
    }
    let total = entries.len();
    let clamped_offset = scroll_offset.min(total.saturating_sub(visible_rows));
    let end = total.saturating_sub(clamped_offset);
    let start = end.saturating_sub(visible_rows);
    entries[start..end].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_console_entries_case_insensitively() {
        let entries = [
            ConsoleEntry {
                kind: ConsoleLineKind::Log,
                text: "[INFO] Player Steve joined the game".to_string(),
            },
            ConsoleEntry {
                kind: ConsoleLineKind::Error,
                text: "[ERROR] Can't keep up! Is the server overloaded?".to_string(),
            },
        ];
        let refs: Vec<&ConsoleEntry> = entries.iter().collect();
        assert_eq!(filter_entries(&refs, "").len(), 2);
        let errs = filter_entries(&refs, "error");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].text.contains("overloaded"));
        assert!(filter_entries(&refs, "alex").is_empty());
    }

    #[test]
    fn slices_scroll_window_from_bottom() {
        let entries: Vec<ConsoleEntry> = (0..10)
            .map(|i| ConsoleEntry {
                kind: ConsoleLineKind::Log,
                text: format!("line {i}"),
            })
            .collect();
        let refs: Vec<&ConsoleEntry> = entries.iter().collect();

        let tail = slice_window(&refs, 3, 0);
        assert_eq!(
            tail.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            vec!["line 7", "line 8", "line 9"]
        );

        let scrolled = slice_window(&refs, 3, 4);
        assert_eq!(
            scrolled.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            vec!["line 3", "line 4", "line 5"]
        );

        let clamped = slice_window(&refs, 3, 999);
        assert_eq!(
            clamped.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            vec!["line 0", "line 1", "line 2"]
        );
    }
}
