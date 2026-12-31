use crate::collectors::ServerSnapshot;
use crate::rcon::TpsSource;
use crate::ui::theme;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Sparkline};

pub fn render(frame: &mut Frame, area: Rect, snap: &ServerSnapshot) {
    let block = Block::default()
        .title(Span::styled(" Performance ", theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(inner);

    // 1. TPS summary line
    let (tps_line, spark_color) = match snap.tps {
        Some(reading) => {
            let color = theme::tps_color(reading.tps_1m);
            let source_tag = match reading.source {
                TpsSource::PaperTps => "Paper",
                TpsSource::GameTimeDelta => "gametime",
            };
            let mut spans = vec![
                Span::styled(" TPS: ", Style::default().fg(theme::SUBTEXT)),
                Span::styled(
                    format!("{:.2}", reading.tps_1m),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ];
            if let (Some(m5), Some(m15)) = (reading.tps_5m, reading.tps_15m) {
                spans.push(Span::styled(
                    format!("  (5m: {m5:.2}, 15m: {m15:.2})"),
                    Style::default().fg(theme::SUBTEXT),
                ));
            }
            spans.push(Span::styled(
                format!("  [{source_tag}]"),
                Style::default().fg(theme::MUTED),
            ));
            (Line::from(spans), color)
        }
        None => {
            let hint = if snap.rcon_connected {
                "sampling..."
            } else {
                "waiting for RCON"
            };
            (
                Line::from(vec![
                    Span::styled(" TPS: ", Style::default().fg(theme::SUBTEXT)),
                    Span::styled(hint, Style::default().fg(theme::MUTED)),
                ]),
                theme::MUTED,
            )
        }
    };
    frame.render_widget(Paragraph::new(tps_line), chunks[0]);

    // 2. TPS sparkline (scaled x10, max = 200 -> 20.0 TPS)
    let spark = Sparkline::default()
        .data(&snap.tps_history)
        .max(200)
        .style(Style::default().fg(spark_color));
    frame.render_widget(spark, chunks[1]);

    // 3. Process CPU / RAM summary (populated by docker/systemd backends in Phase 2)
    let cpu_str = snap
        .metrics
        .cpu_percent
        .map(|c| format!("{c:.1}%"))
        .unwrap_or_else(|| "N/A".to_string());
    let ram_str = snap
        .metrics
        .rss_bytes
        .map(format_bytes)
        .unwrap_or_else(|| "N/A".to_string());

    let metrics_line = Line::from(vec![
        Span::styled(" CPU: ", Style::default().fg(theme::SUBTEXT)),
        Span::styled(cpu_str, Style::default().fg(theme::CYAN)),
        Span::styled("   RAM (RSS): ", Style::default().fg(theme::SUBTEXT)),
        Span::styled(ram_str, Style::default().fg(theme::CYAN)),
    ]);
    frame.render_widget(Paragraph::new(metrics_line), chunks[2]);
}

fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if (bytes as f64) >= GIB {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else {
        format!("{:.0} MiB", bytes as f64 / MIB)
    }
}
