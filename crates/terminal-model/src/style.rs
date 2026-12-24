//! Deterministic style packing for [`dotterm_protocol::GlyphRun::style`].
//!
//! Inline layout (bit 31 == 0):
//! - bits 0..=4: foreground (0 = default, 1..=16 = ANSI 0..15)
//! - bits 5..=9: background (0 = default, 1..=16 = ANSI 0..15)
//! - bits 10..=17: style flags (8 bits, see [`style_flags`])
//!
//! Extended layout (bit 31 == 1): low 31 bits are a 1-based id into [`StyleTable`],
//! used for 256-color / TrueColor / exotic attributes that cannot fit inline.

use std::collections::HashMap;

use alacritty_terminal::{
    term::cell::{Cell, Flags},
    vte::ansi::{Color as VteColor, NamedColor},
};
pub use dotterm_protocol::{CellStyle, StyleColor};

const EXTENDED_FLAG: u32 = 1 << 31;

/// Interns extended styles so their ids stay stable within a session.
#[derive(Debug, Clone, Default)]
pub struct StyleTable {
    entries: Vec<CellStyle>,
    index: HashMap<CellStyle, u32>,
}

impl StyleTable {
    /// Returns a 1-based id for `style`.
    pub fn intern(&mut self, style: CellStyle) -> u32 {
        if let Some(&id) = self.index.get(&style) {
            return id;
        }
        let id = self.entries.len() as u32 + 1;
        self.entries.push(style);
        self.index.insert(style, id);
        id
    }

    pub fn get(&self, id: u32) -> Option<CellStyle> {
        if id == 0 {
            return None;
        }
        self.entries.get((id - 1) as usize).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = (u32, CellStyle)> + '_ {
        self.entries.iter().copied().enumerate().map(|(i, s)| (i as u32 + 1, s))
    }
}

/// Map Alacritty cell flags to the 8 bits stored in packed styles.
pub fn style_flags(flags: Flags) -> u8 {
    let mut out = 0u8;
    if flags.contains(Flags::INVERSE) { out |= 1 << 0; }
    if flags.contains(Flags::BOLD) { out |= 1 << 1; }
    if flags.contains(Flags::ITALIC) { out |= 1 << 2; }
    if flags.contains(Flags::DIM) { out |= 1 << 4; }
    if flags.contains(Flags::HIDDEN) { out |= 1 << 5; }
    if flags.contains(Flags::STRIKEOUT) { out |= 1 << 6; }
    // Underline kind uses the two bits together (bit3 = UNDERLINE, bit7 =
    // ALL_UNDERLINES): single = bit3, double = bit7, wavy/dotted/dashed = both.
    let double = flags.contains(Flags::DOUBLE_UNDERLINE);
    let wavy = flags.contains(Flags::UNDERCURL)
        || flags.contains(Flags::DOTTED_UNDERLINE)
        || flags.contains(Flags::DASHED_UNDERLINE);
    if double {
        out |= 1 << 7;
    } else if wavy {
        out |= (1 << 3) | (1 << 7);
    } else if flags.contains(Flags::UNDERLINE) {
        out |= 1 << 3;
    }
    out
}

fn color_to_inline(color: VteColor) -> Option<u8> {
    match color {
        VteColor::Named(NamedColor::Foreground) | VteColor::Named(NamedColor::Background) => Some(0),
        VteColor::Named(n) if (n as u16) <= 15 => Some(n as u8 + 1),
        _ => None,
    }
}

fn color_to_style(color: VteColor) -> StyleColor {
    match color {
        VteColor::Named(NamedColor::Foreground) | VteColor::Named(NamedColor::Background) => {
            StyleColor::Default
        }
        VteColor::Named(n) if (n as u16) <= 15 => StyleColor::Ansi(n as u8),
        VteColor::Named(n) => StyleColor::Ansi((n as u16).min(255) as u8),
        VteColor::Indexed(i) => StyleColor::Indexed(i),
        VteColor::Spec(rgb) => StyleColor::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

/// Pack a cell's attributes into a [`dotterm_protocol::GlyphRun::style`] value.
pub fn pack_cell_style(cell: &Cell, styles: &mut StyleTable) -> u32 {
    let flags = style_flags(cell.flags);
    if let (Some(fg), Some(bg)) = (color_to_inline(cell.fg), color_to_inline(cell.bg)) {
        return (fg as u32) | ((bg as u32) << 5) | ((flags as u32) << 10);
    }
    let style = CellStyle {
        fg: color_to_style(cell.fg),
        bg: color_to_style(cell.bg),
        flags,
    };
    EXTENDED_FLAG | styles.intern(style)
}

/// Returns true if `style` is an extended (interned) style id.
pub const fn is_extended(style: u32) -> bool {
    style & EXTENDED_FLAG != 0
}

/// Extract the 1-based [`StyleTable`] id from an extended style, if any.
pub const fn extended_id(style: u32) -> Option<u32> {
    if is_extended(style) { Some(style & !EXTENDED_FLAG) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_packing_distinguishes_colors_and_flags() {
        let mut styles = StyleTable::default();
        let default = Cell::default();
        let s0 = pack_cell_style(&default, &mut styles);
        assert_eq!(s0, 0);
        assert!(!is_extended(s0));
        assert!(styles.is_empty());

        let mut red = Cell::default();
        red.fg = VteColor::Named(NamedColor::Red);
        let s1 = pack_cell_style(&red, &mut styles);
        assert_eq!(s1, 2); // ANSI red = 1 -> code 2

        let mut blue_bg = Cell::default();
        blue_bg.bg = VteColor::Named(NamedColor::Blue);
        let s2 = pack_cell_style(&blue_bg, &mut styles);
        assert_eq!(s2, 5 << 5); // ANSI blue = 4 -> code 5
        assert_ne!(s1, s2);
    }

    #[test]
    fn underline_variants_pack_into_distinct_bit_combinations() {
        let mut styles = StyleTable::default();
        let pack = |flags: Flags| {
            let mut cell = Cell::default();
            cell.flags = flags;
            style_flags(cell.flags)
        };
        let single = pack(Flags::UNDERLINE);
        let double = pack(Flags::DOUBLE_UNDERLINE);
        let curly = pack(Flags::UNDERCURL);
        let dotted = pack(Flags::DOTTED_UNDERLINE);
        let dashed = pack(Flags::DASHED_UNDERLINE);
        assert_eq!(single, 1 << 3, "single underline = bit3 only");
        assert_eq!(double, 1 << 7, "double underline = bit7 only");
        assert_eq!(curly, (1 << 3) | (1 << 7), "curly uses both underline bits");
        assert_eq!(dotted, curly);
        assert_eq!(dashed, curly);
        assert_ne!(single, double);
        assert_ne!(double, curly);
        assert_ne!(single, curly);
        let _ = &mut styles;
    }

    #[test]
    fn extended_packing_interns_truecolor() {
        let mut styles = StyleTable::default();
        let mut cell = Cell::default();
        cell.fg = VteColor::Spec(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 });
        let s = pack_cell_style(&cell, &mut styles);
        assert!(is_extended(s));
        let id = extended_id(s).unwrap();
        assert_eq!(id, 1);
        assert_eq!(styles.get(id), Some(CellStyle {
            fg: StyleColor::Rgb(1, 2, 3),
            bg: StyleColor::Default,
            flags: 0,
        }));
        assert_eq!(pack_cell_style(&cell, &mut styles), s);
        assert_eq!(styles.len(), 1);
    }
}
