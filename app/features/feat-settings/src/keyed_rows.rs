//! Rows with a button each, whose row goes away when it is used: the focus
//! goes to the row that takes its place, at last to the list itself.

use std::sync::Arc;

use gpui::{App, FocusHandle, Window};

/// The rows as last drawn, each with its button's focus.
pub(crate) struct KeyedRows {
    rows: Vec<(Arc<str>, FocusHandle)>,
    /// Takes the focus when the last button goes.
    list: FocusHandle,
}

impl KeyedRows {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            rows: Vec::new(),
            list: cx.focus_handle(),
        }
    }

    /// The whole list's focus.
    pub(crate) fn list(&self) -> &FocusHandle {
        &self.list
    }

    /// Each row's key and focus, in order.
    pub(crate) fn rows(&self) -> &[(Arc<str>, FocusHandle)] {
        &self.rows
    }

    /// The key of the row whose button has the focus.
    pub(crate) fn focused(&self, window: &Window) -> Option<Arc<str>> {
        let (key, _) = self.rows.iter().find(|(_, f)| f.is_focused(window))?;
        Some(Arc::clone(key))
    }

    /// Takes the rows there are now.
    pub(crate) fn sync(&mut self, keys: Vec<Arc<str>>, window: &mut Window, cx: &mut App) {
        if keys.iter().eq(self.rows.iter().map(|(key, _)| key)) {
            return;
        }
        let focused = self.rows.iter().position(|(_, f)| f.is_focused(window));
        let before = std::mem::take(&mut self.rows);
        self.rows = keys
            .into_iter()
            .map(|key| {
                let known = before.iter().find(|(k, _)| *k == key);
                let focus =
                    known.map_or_else(|| cx.focus_handle().tab_stop(true), |(_, f)| f.clone());
                (key, focus)
            })
            .collect();
        let Some(at) = focused else {
            return;
        };
        let stays = |(key, _): &&(Arc<str>, FocusHandle)| self.rows.iter().any(|(k, _)| k == key);
        if before.get(at).as_ref().is_some_and(stays) {
            return;
        }
        let next = before.iter().skip(at + 1).find(stays);
        let to = next.or(self.rows.last()).map_or(&self.list, |(_, f)| f);
        window.focus(to, cx);
    }
}
