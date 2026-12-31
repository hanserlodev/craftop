//! btop-inspired Catppuccin Mocha color palette and styling helpers.

use crate::backend::ServiceStatus;
use ratatui::style::{Color, Modifier, Style};

pub const TEXT: Color = Color::Rgb(205, 214, 244);
pub const SUBTEXT: Color = Color::Rgb(166, 173, 200);
pub const MUTED: Color = Color::Rgb(108, 112, 134);
pub const BORDER: Color = Color::Rgb(69, 71, 90);
pub const BORDER_ACTIVE: Color = Color::Rgb(137, 180, 250);

pub const GREEN: Color = Color::Rgb(166, 227, 161);
pub const YELLOW: Color = Color::Rgb(249, 226, 175);
pub const RED: Color = Color::Rgb(243, 139, 168);
pub const BLUE: Color = Color::Rgb(137, 180, 250);
pub const CYAN: Color = Color::Rgb(148, 226, 213);
pub const MAUVE: Color = Color::Rgb(203, 166, 247);

pub fn title_style() -> Style {
    Style::default().fg(BLUE).add_modifier(Modifier::BOLD)
}

pub fn border_style(active: bool) -> Style {
    if active {
        Style::default().fg(BORDER_ACTIVE)
    } else {
        Style::default().fg(BORDER)
    }
}

pub fn tps_color(tps: f64) -> Color {
    if tps >= 19.0 {
        GREEN
    } else if tps >= 16.0 {
        YELLOW
    } else {
        RED
    }
}

pub fn status_color(status: &ServiceStatus) -> Color {
    match status {
        ServiceStatus::Online { .. } => GREEN,
        ServiceStatus::Sleeping => YELLOW,
        ServiceStatus::Offline => RED,
        ServiceStatus::Unknown(_) => MUTED,
    }
}
