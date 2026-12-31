use crate::collectors::ServerSnapshot;
use crate::ui::theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};

pub fn render(frame: &mut Frame, area: Rect, snap: &ServerSnapshot) {
    let title = format!(" Players ({}/{}) ", snap.players.online, snap.players.max);
    let block = Block::default()
        .title(Span::styled(title, theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    if !snap.rcon_connected {
        let msg = snap.rcon_error.as_deref().unwrap_or("RCON disconnected");
        let p = Paragraph::new(Line::from(Span::styled(
            format!(" {msg}"),
            Style::default().fg(theme::RED),
        )))
        .block(block)
        .wrap(Wrap { trim: true });
        frame.render_widget(p, area);
        return;
    }

    if snap.players.players.is_empty() {
        let p = Paragraph::new(Line::from(Span::styled(
            " No players online",
            Style::default().fg(theme::MUTED),
        )))
        .block(block);
        frame.render_widget(p, area);
        return;
    }

    let items: Vec<ListItem> = snap
        .players
        .players
        .iter()
        .map(|name| {
            ListItem::new(Line::from(vec![
                Span::styled(" ● ", Style::default().fg(theme::GREEN)),
                Span::styled(name.as_str(), Style::default().fg(theme::TEXT)),
            ]))
        })
        .collect();

    let list = List::new(items).block(block);
    frame.render_widget(list, area);
}
