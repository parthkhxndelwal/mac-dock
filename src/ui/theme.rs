//! Light and dark, following Windows.

use crate::system::desktop::reg_dword;
use crate::ui::design;
use crate::ui::render::Rgba;
use windows::core::w;

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub panel: Rgba,
    pub border: Rgba,
    pub ink: Rgba,
    pub label: Rgba,
    pub card: Rgba,
    pub card_edge: Rgba,
}

pub fn theme() -> Theme {
    theme_for(
        reg_dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("SystemUsesLightTheme"))
            == Some(1),
    )
}

pub fn look_of(t: &Theme) -> design::Look {
    design::Look { panel: t.panel, border: t.border, ink: t.ink, card: t.card, card_edge: t.card_edge, pop: t.label }
}

pub fn theme_for(light: bool) -> Theme {
    if light {
        Theme {
            panel: (0.90, 0.90, 0.92, 0.97),
            border: (1.0, 1.0, 1.0, 0.7),
            ink: (0.1, 0.1, 0.12, 1.0),
            label: (0.97, 0.97, 0.98, 0.97),
            card: (1.0, 1.0, 1.0, 0.80),
            card_edge: (0.0, 0.0, 0.0, 0.07),
        }
    } else {
        Theme {
            panel: (0.055, 0.052, 0.050, 0.97),
            border: (1.0, 1.0, 1.0, 0.13),
            ink: (0.96, 0.96, 0.97, 1.0),
            label: (0.18, 0.18, 0.2, 0.97),
            card: (1.0, 1.0, 1.0, 0.085),
            card_edge: (1.0, 1.0, 1.0, 0.10),
        }
    }
}
