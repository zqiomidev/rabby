//! Incremental row-signature cache for heuristic scroll detection.
//!
//! The protocol carries only the visible viewport, so `TerminalGrid` infers a
//! normal scroll by finding a shift `k` where the surviving rows of the new
//! frame equal the previous frame's rows `k..rows`. Previously this rebuilt
//! every row's `(char, style)` signature twice per candidate delta and compared
//! them character-by-character (O(rows²·cols)). Here each row's signature is
//! cached and updated only for damaged rows, with a 64-bit hash as a fast
//! pre-filter before the exact slice comparison.

use std::sync::Arc;

use crate::CellSlot;

#[derive(Debug, Clone)]
pub(crate) struct RowSignature {
    pub(crate) hash: u64,
    pub(crate) blank: bool,
    pub(crate) cells: Arc<[(char, u32)]>,
}

impl RowSignature {
    pub(crate) fn from_slots(slots: &[CellSlot]) -> Self {
        let mut cells = Vec::with_capacity(slots.len());
        let mut hash: u64 = 0xcbf29ce484222325;
        let mut blank = true;
        for slot in slots {
            if slot.wide_spacer {
                continue;
            }
            cells.push((slot.ch, slot.style));
            // FNV-1a over (char, style) as a cheap pre-filter; exact equality
            // is still checked before declaring a scroll shift.
            hash ^= u64::from(slot.ch as u32);
            hash = hash.wrapping_mul(0x100000001b3);
            hash ^= u64::from(slot.style);
            hash = hash.wrapping_mul(0x100000001b3);
            if slot.ch != ' ' || slot.style != 0 {
                blank = false;
            }
        }
        Self {
            hash,
            blank,
            cells: Arc::from(cells),
        }
    }

    pub(crate) fn equals(&self, other: &Self) -> bool {
        self.hash == other.hash && self.cells == other.cells
    }

    /// Trailing default-space cells trimmed, for history line construction.
    pub(crate) fn trimmed(&self) -> &[(char, u32)] {
        let mut end = self.cells.len();
        while end > 0 {
            let (ch, style) = self.cells[end - 1];
            if ch == ' ' && style == 0 {
                end -= 1;
            } else {
                break;
            }
        }
        &self.cells[..end]
    }
}

/// Find the smallest upward scroll shift `k` in `1..rows` whose surviving rows
/// match between `new[0..rows-k]` and `old[k..rows]` and contain real content.
pub(crate) fn detect_shift(
    old: &[RowSignature],
    new: &[RowSignature],
    updated_rows: usize,
) -> Option<usize> {
    let rows = old.len();
    if rows < 2 || updated_rows == 0 || new.len() != rows {
        return None;
    }
    for k in 1..rows {
        // A scroll touches (nearly) every row: rows - k surviving rows must
        // be covered by the delta plus the k new rows at the bottom.
        if updated_rows + k < rows {
            continue;
        }
        let overlap = rows - k;
        let matches = (0..overlap).all(|i| new[i].equals(&old[i + k]));
        if !matches {
            continue;
        }
        // The surviving rows must contain real content: a single unchanged
        // blank row could otherwise match an absurd shift on a full-screen
        // repaint of a mostly blank grid, polluting local scrollback.
        if !(0..overlap).any(|i| !old[i + k].blank) {
            continue;
        }
        return Some(k);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> RowSignature {
        let slots: Vec<CellSlot> = text
            .chars()
            .chain(std::iter::repeat(' ').take(4usize.saturating_sub(text.chars().count())))
            .map(|ch| CellSlot {
                ch,
                ..CellSlot::default()
            })
            .collect();
        RowSignature::from_slots(&slots)
    }

    #[test]
    fn detects_single_and_multi_row_shift() {
        let old = vec![row("a   "), row("b   "), row("c   "), row("d   ")];
        let new = vec![row("b   "), row("c   "), row("d   "), row("e   ")];
        assert_eq!(detect_shift(&old, &new, 4), Some(1));

        let new2 = vec![row("c   "), row("d   "), row("e   "), row("f   ")];
        assert_eq!(detect_shift(&old, &new2, 4), Some(2));
    }

    #[test]
    fn rejects_blank_survivors_and_partial_updates() {
        let old = vec![row("a   "), row("    "), row("    "), row("    ")];
        let new = vec![row("    "), row("    "), row("    "), row("    ")];
        assert_eq!(detect_shift(&old, &new, 4), None);
        // Too few updated rows cannot represent a scroll.
        let full = vec![row("b   "), row("c   "), row("d   "), row("e   ")];
        assert_eq!(detect_shift(&old, &full, 1), None);
    }

    #[test]
    fn signature_equality_checks_content_not_only_hash() {
        let a = row("ab  ");
        let b = row("ab  ");
        assert!(a.equals(&b));
        assert_eq!(a.trimmed(), &[('a', 0), ('b', 0)]);
    }
}
