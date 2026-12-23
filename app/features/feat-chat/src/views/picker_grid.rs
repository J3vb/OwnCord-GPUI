//! The rows of a picker's grid (emoji, stickers, GIFs): a heading, or up to
//! so many cells, and how the arrow keys go through them while the search
//! field keeps the focus.

use std::ops::Range;

/// One row: a heading, or the cells of these numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GridRow<H> {
    Heading(H),
    Cells(Range<usize>),
}

/// The rows of a grid.
#[derive(Debug)]
pub(super) struct GridRows<H> {
    pub(super) rows: Vec<GridRow<H>>,
    cells: usize,
}

impl<H> Default for GridRows<H> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            cells: 0,
        }
    }
}

impl<H> GridRows<H> {
    /// Adds `count` cells, `columns` to a row, under `heading`; nothing
    /// without cells.
    pub(super) fn push(&mut self, heading: Option<H>, count: usize, columns: usize) {
        if count == 0 {
            return;
        }
        self.rows.extend(heading.map(GridRow::Heading));
        let end = self.cells + count;
        while self.cells < end {
            let next = (self.cells + columns).min(end);
            self.rows.push(GridRow::Cells(self.cells..next));
            self.cells = next;
        }
    }

    /// The cell an arrow key goes to from `at` (none: still in the search
    /// field), with its row. Up from the first row goes back to the field.
    /// `None` when the key stays with the field.
    pub(super) fn step(&self, at: Option<usize>, key: &str) -> Option<Option<(usize, usize)>> {
        let rows = || {
            (self.rows.iter().enumerate()).filter_map(|(ix, r)| match r {
                GridRow::Cells(c) => Some((ix, c.clone())),
                GridRow::Heading(_) => None,
            })
        };
        let row_of = |n: usize| rows().find(|(_, c)| c.contains(&n));
        let Some(n) = at else {
            let (ix, first) = rows().next()?;
            return (key == "down").then_some(Some((first.start, ix)));
        };
        let (row, cells) = row_of(n)?;
        let in_row = |(ix, c): (usize, Range<usize>)| {
            let column = n - cells.start;
            ((c.start + column).min(c.end - 1), ix)
        };
        let to = match key {
            "down" => rows().find(|(ix, _)| *ix > row).map(in_row),
            "up" => return Some(rows().take_while(|(ix, _)| *ix < row).last().map(in_row)),
            "left" => n.checked_sub(1).and_then(|n| Some((n, row_of(n)?.0))),
            "right" => row_of(n + 1).map(|(ix, _)| (n + 1, ix)),
            _ => return None,
        };
        Some(Some(to.unwrap_or((n, row))))
    }
}

#[cfg(test)]
mod tests {
    use super::GridRows;

    #[test]
    fn arrow_keys_skip_headings_and_keep_to_short_rows() {
        let mut g = GridRows::default();
        // Rows: heading 0, 0..8 in row 1, 8..10 in row 2; heading 3, 10..12
        // in row 4.
        g.push(Some('x'), 10, 8);
        g.push(Some('y'), 2, 8);
        g.push(Some('z'), 0, 8);
        assert_eq!(g.rows.len(), 5);
        assert_eq!(g.step(None, "down"), Some(Some((0, 1))));
        assert_eq!(g.step(None, "up"), None);
        assert_eq!(g.step(Some(6), "down"), Some(Some((9, 2))));
        assert_eq!(g.step(Some(9), "right"), Some(Some((10, 4))));
        assert_eq!(g.step(Some(9), "down"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(11), "down"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(11), "right"), Some(Some((11, 4))));
        assert_eq!(g.step(Some(10), "up"), Some(Some((8, 2))));
        assert_eq!(g.step(Some(3), "up"), Some(None));
        assert_eq!(g.step(Some(3), "a"), None);
        assert_eq!(GridRows::<char>::default().step(None, "down"), None);
    }
}
