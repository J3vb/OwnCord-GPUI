//! Which server tabs fit in their row (`docs/design/UI-08.md`): all of them,
//! or the shown server's with as many others as there is room for. The rest
//! move into a `+N` menu.
//!
//! Copied from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/server-rail/tabFit.ts`.

/// What the row has besides the tabs, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabRow {
    /// The place of the shown server's tab, which always stays.
    pub pinned: Option<usize>,
    /// The width the tabs may take.
    pub room: f32,
    /// The `+N` button.
    pub more: f32,
    /// The gap between two tabs.
    pub gap: f32,
}

/// The result of fitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted {
    /// Per tab: whether it shows, or is in the `+N` menu.
    pub shown: Vec<bool>,
}

impl Fitted {
    /// The tabs in the `+N` menu, in the order of the row.
    pub fn overflow(&self) -> Vec<usize> {
        let tabs = self.shown.iter().enumerate();
        tabs.filter_map(|(i, shown)| (!shown).then_some(i))
            .collect()
    }
}

/// How wide `count` tabs are that are `sum` wide together.
fn row_width(sum: f32, count: usize, gap: f32) -> f32 {
    sum + gap * count.saturating_sub(1) as f32
}

/// Fits tabs that are `widths` wide. The `+N` button and the pinned tab take
/// their room first, then the others in order up to the first that does not
/// fit, so the row never skips one.
pub fn fit_tabs(widths: &[f32], row: &TabRow) -> Fitted {
    let total: f32 = widths.iter().sum();
    if row_width(total, widths.len(), row.gap) <= row.room {
        return Fitted {
            shown: vec![true; widths.len()],
        };
    }
    let room = row.room - row.more - row.gap;
    let pinned = row.pinned.filter(|at| *at < widths.len());
    let mut shown: Vec<bool> = (0..widths.len()).map(|i| Some(i) == pinned).collect();
    let mut used = pinned.map_or(0., |at| widths[at]);
    let mut count = usize::from(pinned.is_some());
    for (i, width) in widths.iter().enumerate() {
        if Some(i) == pinned {
            continue;
        }
        if row_width(used + width, count + 1, row.gap) > room {
            break;
        }
        shown[i] = true;
        used += width;
        count += 1;
    }
    Fitted { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(room: f32, pinned: Option<usize>) -> TabRow {
        TabRow {
            pinned,
            room,
            more: 48.,
            gap: 4.,
        }
    }

    #[test]
    fn tabs_that_fit_all_show() {
        // 3 x 120 and 2 gaps are 368.
        let f = fit_tabs(&[120.; 3], &row(368., Some(1)));
        assert_eq!(f.shown, vec![true; 3]);
        assert!(f.overflow().is_empty());
    }

    #[test]
    fn what_does_not_fit_goes_into_the_menu_in_order() {
        // The menu's 48, the pinned 120, one more 120 and 2 gaps are 296.
        let f = fit_tabs(&[120.; 6], &row(296., Some(4)));
        assert_eq!(f.shown, vec![true, false, false, false, true, false]);
        assert_eq!(f.overflow(), vec![1, 2, 3, 5]);
        let f = fit_tabs(&[120.; 6], &row(295., Some(4)));
        assert_eq!(f.overflow(), vec![0, 1, 2, 3, 5]);
    }

    #[test]
    fn a_tab_that_does_not_fit_is_not_skipped_for_a_later_one() {
        let f = fit_tabs(&[40., 160., 40.], &row(200., Some(0)));
        assert_eq!(f.shown, vec![true, false, false]);
    }

    #[test]
    fn with_no_room_only_the_pinned_tab_and_the_menu_remain() {
        let f = fit_tabs(&[120., 120.], &row(100., Some(0)));
        assert_eq!(f.shown, vec![true, false]);
        let f = fit_tabs(&[120., 120.], &row(0., None));
        assert_eq!(f.overflow(), vec![0, 1]);
    }
}
