use crate::collectors::ServerSnapshot;
use crate::ui::theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

pub fn render(frame: &mut Frame, area: Rect, snap: &ServerSnapshot) {
    let block = Block::default()
        .title(Span::styled(" Host & Homelab ", theme::title_style()))
        .borders(Borders::ALL)
        .border_style(theme::border_style(false));

    let mut lines: Vec<Line> = Vec::new();

    // Host CPU & RAM
    let mem_used = format_gib(snap.host.mem_used_bytes);
    let mem_total = format_gib(snap.host.mem_total_bytes);
    lines.push(Line::from(vec![
        Span::styled(" CPU: ", Style::default().fg(theme::SUBTEXT)),
        Span::styled(
            format!("{:.1}%", snap.host.cpu_percent),
            Style::default().fg(theme::CYAN),
        ),
        Span::styled("  RAM: ", Style::default().fg(theme::SUBTEXT)),
        Span::styled(
            format!("{mem_used}/{mem_total} GiB"),
            Style::default().fg(theme::CYAN),
        ),
    ]));

    // Disk
    if snap.host.disk_total_bytes > 0 {
        let used = format_gib(snap.host.disk_used_bytes);
        let total = format_gib(snap.host.disk_total_bytes);
        lines.push(Line::from(vec![
            Span::styled(" Disk: ", Style::default().fg(theme::SUBTEXT)),
            Span::styled(
                format!("{used}/{total} GiB"),
                Style::default().fg(theme::TEXT),
            ),
        ]));
    }

    // hwmon sensors (Temp + Fan)
    if snap.host.cpu_temp_c.is_some() || snap.host.fan_rpm.is_some() {
        let mut spans = vec![Span::styled(
            " Sensors: ",
            Style::default().fg(theme::SUBTEXT),
        )];
        if let Some(temp) = snap.host.cpu_temp_c {
            let color = if temp >= 80.0 {
                theme::RED
            } else if temp >= 65.0 {
                theme::YELLOW
            } else {
                theme::GREEN
            };
            spans.push(Span::styled(
                format!("{temp:.1}°C"),
                Style::default().fg(color),
            ));
        }
        if let Some(rpm) = snap.host.fan_rpm {
            spans.push(Span::styled(
                format!("  {rpm} RPM"),
                Style::default().fg(theme::SUBTEXT),
            ));
        }
        lines.push(Line::from(spans));
    }

    // Network / MC port / Tailscale
    let mut net_spans = vec![
        Span::styled(
            format!(" :{} ", snap.homelab.mc_port),
            Style::default().fg(theme::SUBTEXT),
        ),
        if snap.homelab.mc_port_open {
            Span::styled("OPEN", Style::default().fg(theme::GREEN))
        } else {
            Span::styled("CLOSED", Style::default().fg(theme::RED))
        },
    ];
    if let Some(ts) = &snap.homelab.tailscale_ip {
        net_spans.push(Span::styled("  TS: ", Style::default().fg(theme::SUBTEXT)));
        net_spans.push(Span::styled(ts.as_str(), Style::default().fg(theme::BLUE)));
    }
    lines.push(Line::from(net_spans));

    // lazymc / playit
    if snap.homelab.lazymc_state.is_some() || snap.homelab.playit_state.is_some() {
        let mut extra = Vec::new();
        if let Some(st) = &snap.homelab.lazymc_state {
            extra.push(Span::styled(
                " lazymc: ",
                Style::default().fg(theme::SUBTEXT),
            ));
            extra.push(Span::styled(
                st.as_str(),
                Style::default().fg(state_color(st)),
            ));
        }
        if let Some(st) = &snap.homelab.playit_state {
            extra.push(Span::styled(
                " playit: ",
                Style::default().fg(theme::SUBTEXT),
            ));
            extra.push(Span::styled(
                st.as_str(),
                Style::default().fg(state_color(st)),
            ));
        }
        lines.push(Line::from(extra));
    }

    // World size / .mca / backup
    if let Some(size) = snap.world.size_bytes {
        let size_mib = size as f64 / (1024.0 * 1024.0);
        let mut world_spans = vec![
            Span::styled(" World: ", Style::default().fg(theme::SUBTEXT)),
            Span::styled(
                format!("{size_mib:.0} MiB"),
                Style::default().fg(theme::MAUVE),
            ),
        ];
        if let Some(mca) = snap.world.region_files {
            world_spans.push(Span::styled(
                format!(" ({mca} .mca)"),
                Style::default().fg(theme::MUTED),
            ));
        }
        lines.push(Line::from(world_spans));
    }
    if let Some(bk) = &snap.world.last_backup {
        lines.push(Line::from(vec![
            Span::styled(" Backup: ", Style::default().fg(theme::SUBTEXT)),
            Span::styled(bk.as_str(), Style::default().fg(theme::SUBTEXT)),
        ]));
    }

    let p = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    frame.render_widget(p, area);
}

fn format_gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn state_color(state: &str) -> ratatui::style::Color {
    if state == "active" {
        theme::GREEN
    } else {
        theme::RED
    }
}
