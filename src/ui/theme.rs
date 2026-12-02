//! Obsidian-dark palette (the only theme). The accent is Obsidian purple;
//! red is never a theme colour (only the Urgent priority dot).

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

pub const BG: u32 = 0x1A1A1A; // window background, dark buttons
pub const WORKSPACE: u32 = 0x3E3E3E; // active tab + page surface
pub const COLUMN: u32 = 0x2A2A2A; // kanban column, inputs, inactive tab
pub const CARD: u32 = 0x1E1E1E;
pub const BORDER: u32 = 0x5B5B5B;
pub const TEXT: u32 = 0xFFFFFF;
pub const TEXT_SOFT: u32 = 0xE6E6E6;
pub const TEXT_DIM: u32 = 0xB3B3B3;
pub const TEXT_MUTED: u32 = 0x808080;
pub const ACCENT: u32 = 0x8A5CF5;
pub const ACCENT_HOVER: u32 = 0x9B73F7;
/// Warnings that aren't errors: late habit ticks, missing Pocket files.
pub const ORANGE: u32 = 0xE07A1F;
pub const SCRIM: u32 = 0x000000A6; // rgba

pub const FONT: &str = "Bahnschrift";

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn ca(hex_rgba: u32) -> Hsla {
    rgba(hex_rgba).into()
}

/// Dark mode plus our palette on top of gpui-component's theme, so built-in
/// controls (inputs, switches, buttons) match the design.
pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let t = Theme::global_mut(cx);
    t.font_family = FONT.into();
    t.radius = px(0.);
    t.radius_lg = px(0.);
    t.shadow = false;

    let col = &mut t.colors;
    col.background = c(WORKSPACE);
    col.foreground = c(TEXT);
    col.border = c(BORDER);
    col.input = c(BORDER);
    col.ring = c(ACCENT);
    col.caret = c(TEXT);
    col.selection = ca(0x8A5CF566);
    col.muted = c(COLUMN);
    col.muted_foreground = c(TEXT_DIM);
    col.accent = c(COLUMN);
    col.accent_foreground = c(TEXT);
    col.popover = c(BG);
    col.popover_foreground = c(TEXT);
    col.primary = c(ACCENT);
    col.primary_hover = c(ACCENT_HOVER);
    col.primary_active = c(ACCENT);
    col.primary_foreground = c(TEXT);
    col.button_primary = c(ACCENT);
    col.button_primary_hover = c(ACCENT_HOVER);
    col.button_primary_active = c(ACCENT);
    col.button_primary_foreground = c(TEXT);
    col.secondary = c(BG);
    col.secondary_hover = c(COLUMN);
    col.secondary_active = c(COLUMN);
    col.secondary_foreground = c(TEXT);
    col.switch = c(BORDER);
    col.progress_bar = c(ACCENT);
    col.slider_bar = c(ACCENT);
    col.link = c(ACCENT_HOVER);
    col.scrollbar_thumb = c(BORDER);
    col.list_active = ca(0x8A5CF533);
    col.list_active_border = c(ACCENT);
}
