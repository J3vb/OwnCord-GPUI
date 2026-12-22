//! Advanced (UI-15): the import from the current client again (UI-34) and
//! Clear image cache. The current client's other rows join once this
//! client can do what they say (no dead UI).

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Task, Window, div, px,
};
use owncord_ui::import_card::{self, ImportCard, ImportServer};
use owncord_ui::{Button, ButtonKind, Key, Text};
use owncord_viewmodel::SettingsTab;

use crate::pages::{ADVANCED_SWITCHES, row, section};
use crate::window::SettingsWindow;

/// How long the clear button shows its result.
pub const RESULT_SHOWN: Duration = Duration::from_secs(2);

/// What the clear button shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClearState {
    /// Clear.
    #[default]
    Ready,
    /// Files are being removed.
    Running,
    /// Every file went.
    Cleared,
    /// A file could not be removed.
    Failed,
}

/// The Advanced page's state.
pub struct AdvancedState {
    /// The On and Off segments of each switch.
    switch_focus: [[FocusHandle; 2]; ADVANCED_SWITCHES.len()],
    /// The current client's servers, read each time the window opens.
    offer: Vec<ImportServer>,
    card: ImportCard,
    clear: ClearState,
    /// Replaced by the next read, so an older one cannot land after it.
    read: Option<Task<()>>,
    /// Kept when the window closes: a clear always finishes.
    clearing: Option<Task<()>>,
}

impl AdvancedState {
    /// Nothing read, nothing running.
    pub fn new(cx: &App) -> Self {
        let stop = || cx.focus_handle().tab_stop(true);
        Self {
            switch_focus: std::array::from_fn(|_| [stop(), stop()]),
            offer: Vec::new(),
            card: ImportCard::default(),
            clear: ClearState::default(),
            read: None,
            clearing: None,
        }
    }

    /// The import card.
    #[must_use]
    pub fn card(&self) -> &ImportCard {
        &self.card
    }

    /// The clear button.
    #[must_use]
    pub fn clear(&self) -> ClearState {
        self.clear
    }

    /// Whether the search `query` finds the import on `tab`; only while
    /// there is something to import.
    #[must_use]
    pub fn matches(&self, tab: SettingsTab, query: &str) -> bool {
        tab == SettingsTab::Advanced
            && !self.offer.is_empty()
            && Text::new(Key::ImportLink)
                .resolve()
                .to_lowercase()
                .contains(&query.trim().to_lowercase())
    }
}

impl SettingsWindow {
    /// The Advanced page's state (tests).
    #[must_use]
    pub fn advanced(&self) -> &AdvancedState {
        &self.advanced
    }

    pub(crate) fn read_import_offer(&mut self, cx: &mut Context<Self>) {
        let read = self.actions.import_offer(cx);
        self.advanced.read = Some(cx.spawn(async move |this, cx| {
            let offer = read.await;
            this.update(cx, |this, cx| {
                this.advanced.offer = offer;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The row's button: the card with the servers found.
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        if !self.advanced.offer.is_empty() {
            self.advanced.card = ImportCard::Offer;
            cx.notify();
        }
    }

    /// Imports; the card shows the result.
    pub fn import_now(&mut self, cx: &mut Context<Self>) {
        self.advanced.card = self
            .actions
            .import_now()
            .map_or(ImportCard::Hidden, ImportCard::Done);
        cx.notify();
    }

    /// Not now, Done, or the window closed: the row is back.
    pub fn close_import(&mut self, cx: &mut Context<Self>) {
        self.advanced.card = ImportCard::Hidden;
        cx.notify();
    }

    /// Clears the image cache; one clear runs at a time.
    pub fn clear_images(&mut self, cx: &mut Context<Self>) {
        if self.advanced.clear != ClearState::Ready {
            return;
        }
        self.advanced.clear = ClearState::Running;
        let clear = self.actions.clear_image_cache(cx);
        self.advanced.clearing = Some(cx.spawn(async move |this, cx| {
            let state = if clear.await {
                ClearState::Cleared
            } else {
                ClearState::Failed
            };
            for (state, pause) in [(state, RESULT_SHOWN), (ClearState::Ready, Duration::ZERO)] {
                if this
                    .update(cx, |this, cx| {
                        this.advanced.clear = state;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(pause).await;
            }
        }));
        cx.notify();
    }

    pub(crate) fn advanced_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows: Vec<AnyElement> = ADVANCED_SWITCHES
            .iter()
            .zip(&self.advanced.switch_focus)
            .map(|(&(key, label, desc), focus)| {
                let control = self.switch(focus, key, window, cx);
                row(label, Some(Text::new(desc).resolve()), control, cx)
            })
            .collect();
        std::iter::once(section(Key::AdvancedGeneral, rows, cx))
            .chain(self.import_section(cx))
            .chain([self.storage_section(cx)])
            .collect()
    }

    fn import_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.entity().downgrade();
        let close = {
            let me = me.clone();
            move |_: &mut Window, cx: &mut App| {
                me.update(cx, |v, cx| v.close_import(cx)).ok();
            }
        };
        let content = match &self.advanced.card {
            ImportCard::Hidden if self.advanced.offer.is_empty() => return None,
            ImportCard::Hidden => {
                let open = Button::new(
                    "settings-import",
                    ButtonKind::Secondary,
                    Text::new(Key::ImportOpen),
                )
                .on_click(move |_, cx| {
                    me.update(cx, |v, cx| v.open_import(cx)).ok();
                });
                row(
                    Key::ImportLink,
                    Some(Text::new(Key::ImportDesc).resolve()),
                    div()
                        .debug_selector(|| "settings-import".into())
                        .child(open),
                    cx,
                )
            }
            ImportCard::Offer => {
                let import = move |_: &mut Window, cx: &mut App| {
                    me.update(cx, |v, cx| v.import_now(cx)).ok();
                };
                import_card::offer(&self.advanced.offer, false, close, import, cx)
            }
            ImportCard::Done(done) => import_card::done(done, close, cx),
        };
        let content = if self.advanced.card == ImportCard::Hidden {
            content
        } else {
            div()
                .max_w(px(420.))
                .pt(px(8.))
                .child(content)
                .into_any_element()
        };
        Some(section(Key::ImportHeading, [content], cx))
    }

    fn storage_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let state = self.advanced.clear;
        let label = match state {
            ClearState::Ready => Key::CacheClear,
            ClearState::Running => Key::CacheClearing,
            ClearState::Cleared => Key::CacheCleared,
            ClearState::Failed => Key::CacheClearFailed,
        };
        let clear = Button::new(
            "settings-clear-images",
            ButtonKind::Secondary,
            Text::new(label),
        )
        .disabled(state != ClearState::Ready)
        .on_click(move |_, cx| {
            me.update(cx, |v, cx| v.clear_images(cx)).ok();
        });
        let clear = div()
            .debug_selector(|| "settings-clear-images".into())
            .child(clear);
        section(
            Key::StorageHeading,
            [row(
                Key::ClearImages,
                Some(Text::new(Key::ClearImagesDesc).resolve()),
                clear,
                cx,
            )],
            cx,
        )
    }
}
