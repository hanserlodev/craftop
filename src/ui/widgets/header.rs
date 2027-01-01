use crate::backend::ServiceStatus;
use crate::collectors::ServerSnapshot;
use crate::ui::theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

pub fn render(frame: &mut Frame, area: Rect, snap: &ServerSnapshot) {
    let status_color = theme::status_color(&snap.status);
    let rcon_span = if snap.rcon_connected {
        Span::styled("RCON: OK", Style::default().fg(theme::GREEN))
    } else {
        Span::styled("RCON: OFF", Style::default().fg(theme::RED))
    };

    let status_text = match &snap.status {
        ServiceStatus::Online { uptime: Some(up) } => format!("● ONLINE ({up}) "),
        _ => format!("● {} ", snap.status.label()),
    };

    let line = if area.width < 95 {
        // Compact header for 80-column terminals so status & RCON are never clipped
        Line::from(vec![
            Span::styled(
                format!(" craftop {} ", env!("CARGO_PKG_VERSION")),
                Style::default()
                    .fg(theme::MAUVE)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            Span::styled(
                format!("[{}] ", snap.backend_label),
                Style::default().fg(theme::SUBTEXT),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            Span::styled(
                status_text,
                Style::default()
                    .fg(status_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            rcon_span,
        ])
    } else {
        Line::from(vec![
            Span::styled(
                format!(" craftop v{} ", env!("CARGO_PKG_VERSION")),
                Style::default()
                    .fg(theme::MAUVE)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            Span::styled(
                &snap.server_name,
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  [{}]  ", snap.backend_label),
                Style::default().fg(theme::SUBTEXT),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            Span::styled(
                status_text,
                Style::default()
                    .fg(status_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("│ ", Style::default().fg(theme::BORDER)),
            rcon_span,
        ])
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    let paragraph = Paragraph::new(line).block(block);
    frame.render_widget(paragraph, area);
}
