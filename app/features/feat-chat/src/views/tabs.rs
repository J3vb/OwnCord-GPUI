//! How the server tabs fit the top bar (`docs/design.md` UI-08): every tab
//! shows its icon and name while they fit; then the inactive tabs shrink to
//! their icon (the active tab keeps its name); what still does not fit
//! moves into a `+N` menu, kept in list order.

/// How a visible tab is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabMode {
    /// Icon and name.
    Full,
    /// Icon only; the name is a tooltip.
    Icon,
}

/// The result of fitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted {
    /// Per tab: how it is drawn, or `None` when it is in the `+N` menu.
    pub modes: Vec<Option<TabMode>>,
}

impl Fitted {
    /// The tabs in the `+N` menu, in list order.
    pub fn overflow(&self) -> Vec<usize> {
        self.modes
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.is_none().then_some(i))
            .collect()
    }
}

/// Sizes the fitting works with, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSizes {
    /// An icon-only tab.
    pub icon: f32,
    /// The `+N` button.
    pub more: f32,
    /// The gap between tabs.
    pub gap: f32,
}

fn width(widths: impl Iterator<Item = f32>, gap: f32) -> f32 {
    let mut total = 0.0;
    let mut n = 0u16;
    for w in widths {
        total += w;
        n += 1;
    }
    total + gap * f32::from(n.saturating_sub(1))
}

/// Fits tabs whose full widths are `full` into `available`.
pub fn fit_tabs(available: f32, full: &[f32], active: Option<usize>, s: TabSizes) -> Fitted {
    let all_full = || Fitted {
        modes: vec![Some(TabMode::Full); full.len()],
    };
    if width(full.iter().copied(), s.gap) <= available {
        return all_full();
    }
    let active_w = active.and_then(|a| full.get(a)).copied();
    let mode_of = |i: usize| {
        if Some(i) == active {
            TabMode::Full
        } else {
            TabMode::Icon
        }
    };
    let shrunk = (0..full.len()).map(|i| match mode_of(i) {
        TabMode::Full => full[i],
        TabMode::Icon => s.icon,
    });
    if width(shrunk, s.gap) <= available {
        return Fitted {
            modes: (0..full.len()).map(|i| Some(mode_of(i))).collect(),
        };
    }
    // The active tab and the +N button first, then icons in list order
    // while the row (items plus the gaps between them) still fits.
    let a = usize::from(active_w.is_some());
    let mut modes = vec![None; full.len()];
    if let Some(i) = active.filter(|i| *i < full.len()) {
        modes[i] = Some(TabMode::Full);
    }
    let mut icons = 0usize;
    for (i, slot) in modes.iter_mut().enumerate() {
        if Some(i) == active {
            continue;
        }
        let n = icons + 1;
        let row = active_w.unwrap_or(0.0) + n as f32 * s.icon + s.more + s.gap * (a + n) as f32;
        if row > available {
            break;
        }
        icons = n;
        *slot = Some(TabMode::Icon);
    }
    Fitted { modes }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: TabSizes = TabSizes {
        icon: 40.0,
        more: 48.0,
        gap: 4.0,
    };

    #[test]
    fn tabs_that_fit_keep_their_names() {
        let f = fit_tabs(500.0, &[120.0, 120.0, 120.0], Some(1), S);
        assert_eq!(f.modes, vec![Some(TabMode::Full); 3]);
        assert!(f.overflow().is_empty());
    }

    #[test]
    fn inactive_tabs_shrink_to_icons_before_any_overflow() {
        // 3 x 120 + 2 gaps = 368 > 300; 120 + 2 x 40 + 2 gaps = 208 fits.
        let f = fit_tabs(300.0, &[120.0, 120.0, 120.0], Some(1), S);
        assert_eq!(
            f.modes,
            vec![
                Some(TabMode::Icon),
                Some(TabMode::Full),
                Some(TabMode::Icon)
            ]
        );
    }

    #[test]
    fn what_still_does_not_fit_goes_into_the_menu_in_order() {
        // Active 120 + more 48 = 168; each icon adds 44 (gap + icon).
        // 168 + 2 x 44 + 4 = 260 <= 260: two icons fit, the rest overflow.
        let full = [120.0; 6];
        let f = fit_tabs(260.0, &full, Some(4), S);
        assert_eq!(f.modes[4], Some(TabMode::Full), "the active tab stays");
        assert_eq!(f.modes[0], Some(TabMode::Icon));
        assert_eq!(f.modes[1], Some(TabMode::Icon));
        assert_eq!(f.overflow(), vec![2, 3, 5]);
        let shown = f.modes.iter().filter(|m| m.is_some()).count();
        let used = 120.0 + 2.0 * 40.0 + 48.0 + S.gap * shown as f32;
        assert!(used <= 260.0, "used {used}");
    }

    #[test]
    fn with_no_room_only_the_active_tab_and_the_menu_remain() {
        let f = fit_tabs(100.0, &[120.0, 120.0], Some(0), S);
        assert_eq!(f.modes, vec![Some(TabMode::Full), None]);
        let f = fit_tabs(0.0, &[120.0, 120.0], None, S);
        assert_eq!(f.overflow(), vec![0, 1]);
    }
}
