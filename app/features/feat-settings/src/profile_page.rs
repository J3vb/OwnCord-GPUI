//! Account > Profile as saved and edited: the fields of [`ProfileEditor`]
//! and the banner swatches.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use owncord_client::types::{PicturePlace, SessionId, UserId};
use owncord_services::{change_picture, remove_picture};
use owncord_ui::OverlayHost;
use owncord_ui::kit::{icon, tooltip};
use owncord_ui::theme::parse_hex;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use owncord_ui::FieldEvent;

use crate::SettingsActions;
use crate::profile::{self, ProfileEditor, ProfileValues, SaveState};
use crate::search::marked;

mod card;
mod picture_rows;

/// The page's own state.
pub(crate) struct ProfilePage {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    overlay: Entity<OverlayHost>,
    editor: ProfileEditor,
    /// The banner swatches: "No colour", each swatch, then a current
    /// colour that is not a swatch.
    banner_focus: Vec<FocusHandle>,
    /// Edit profile is open under the card.
    open: bool,
}

impl ProfilePage {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        overlay: Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = ProfileEditor::new(window, cx);
        // A closing window takes the fields along without leaving them.
        cx.on_release(|this: &mut Self, cx| this.editor.keep_draft(cx))
            .detach();
        editor
            .name
            .subscribe(window, cx, |this: &mut Self, _: FieldEvent, _, cx| {
                this.editor.edited();
                cx.notify();
            })
            .detach();
        editor
            .about
            .subscribe(window, cx, |this: &mut Self, _, _, cx| {
                this.editor.edited();
                cx.notify();
            })
            .detach();
        let banner =
            editor
                .banner_field
                .subscribe(window, cx, |this: &mut Self, color, window, cx| {
                    let color = Some(color).filter(|c| !c.is_empty());
                    if color != this.editor.banner_color.as_deref() {
                        this.pick_banner(color, window, cx);
                    }
                });
        for subscription in banner {
            subscription.detach();
        }
        Self {
            models,
            actions,
            overlay,
            editor,
            banner_focus: (0..=profile::BANNER_SWATCHES.len() + 1)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            open: false,
        }
    }

    /// Opens Edit profile, with the keyboard on the display name.
    pub(crate) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.editor.name.focus(window, cx);
        cx.notify();
    }

    /// Shows the fields and leaves the keyboard where it is.
    pub(crate) fn unfold(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        cx.notify();
    }

    /// Folds Edit profile; what was typed stays.
    pub(crate) fn close_editor(&mut self) {
        self.open = false;
    }

    /// The fields and where a save stands.
    pub(crate) fn editor(&self) -> &ProfileEditor {
        &self.editor
    }

    /// Drops the edits.
    pub(crate) fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.discard(window, cx);
        cx.notify();
    }

    /// Fills the profile fields from the user's row: for a new user, or
    /// when the server's copy changed and nothing is being edited.
    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((session, user, row)) = self.own_row(cx) else {
            return;
        };
        let values = ProfileValues {
            display_name: row.display_name.as_deref().unwrap_or("").to_owned(),
            about: row.about.as_deref().unwrap_or("").to_owned(),
            banner_color: row.banner_color.as_deref().map(str::to_owned),
        }
        .normalized();
        let who = (session, user);
        if self.editor.loaded_for != Some(who) {
            self.editor.take_draft(who, window, cx);
            // Edits that came back are shown.
            self.open |= self.editor.loaded_for == Some(who);
        }
        let fresh = self.editor.loaded_for != Some(who);
        if fresh || (!self.editor.dirty(cx) && self.editor.saved != values) {
            self.editor.load(who, values, window, cx);
            cx.notify();
        } else if self.editor.saved != values {
            // Saved elsewhere while edits are open: untouched fields take
            // the new values, edited ones stay.
            self.editor.rebase(values, window, cx);
            cx.notify();
        }
    }

    /// Picks the banner colour `color` (`None`: no colour).
    pub(crate) fn pick_banner(
        &mut self,
        color: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let color = color.map(str::to_owned);
        self.editor.show_banner(color, window, cx);
        self.editor.edited();
        cx.notify();
    }

    /// Sends the changed profile fields.
    pub(crate) fn save_profile(&mut self, cx: &mut Context<Self>) {
        let Some((session, user)) = self.editor.loaded_for else {
            return;
        };
        // Only for the account the fields were filled for, while its row
        // is known.
        if self.own_row(cx).map(|(s, u, _)| (s, u)) != Some((session, user)) {
            return;
        }
        if self.editor.state == SaveState::Saving || self.editor.field_problem(cx).is_some() {
            return;
        }
        let changes = self.editor.changes(cx);
        if changes.is_empty() {
            return;
        }
        let sent = self.editor.current(cx);
        self.editor.state = SaveState::Saving;
        cx.notify();
        let task = self.actions.update_profile(session, changes, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.editor.loaded_for.map(|(s, _)| s) != Some(session) {
                    return;
                }
                this.editor.state = match result {
                    Ok(()) => {
                        this.editor.saved = sent.normalized();
                        SaveState::Saved
                    }
                    Err(e) => SaveState::Failed(profile::save_problem(&e)),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The banner choices: `None` (no colour), the swatches, and the
    /// current colour when it is none of them.
    fn banner_choices(&self) -> Vec<Option<String>> {
        let mut out: Vec<Option<String>> = vec![None];
        out.extend(
            profile::BANNER_SWATCHES
                .iter()
                .map(|s| Some((*s).to_owned())),
        );
        // The server's colour, so picking another swatch keeps it on offer.
        if let Some(c) = &self.editor.saved.banner_color
            && !profile::BANNER_SWATCHES.contains(&c.as_str())
        {
            out.push(Some(c.clone()));
        }
        out
    }

    fn banner_swatches(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let chosen = self.editor.banner_color.clone();
        let swatches = self
            .banner_choices()
            .into_iter()
            .enumerate()
            .map(|(i, color)| {
                let on = color == chosen;
                let focus = self.banner_focus[i].clone();
                let name = color.clone().unwrap_or_else(|| "none".to_owned());
                let id =
                    SharedString::from(format!("settings-banner-{}", name.trim_start_matches('#')));
                let sel = id.to_string();
                let fill = color.as_deref().and_then(parse_hex);
                let says = (color.clone()).map_or_else(
                    || Text::new(Key::ProfileBannerNone).resolve(),
                    SharedString::from,
                );
                let pick = color.clone();
                div()
                    .id(id)
                    .debug_selector(move || sel.clone())
                    .size(px(32.))
                    .rounded_full()
                    .cursor_pointer()
                    .track_focus(&focus)
                    .border_2()
                    .border_color(if on { c.header_primary } else { c.border })
                    .tooltip(tooltip(says))
                    .when(focus.is_focused(window), |d| d.border_color(c.accent_text))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| match fill {
                        Some(f) => d.bg(f),
                        None => d
                            .bg(c.bg_tertiary)
                            .text_color(c.text_muted)
                            .child(icon(owncord_ui::kit::IconName::X).size(px(14.))),
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_banner(pick.as_deref(), window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .children(swatches)
            .child((self.editor.banner_field).render("settings-banner-hex", window, cx))
    }

    fn field_label(label: Key, counter: Text, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .flex()
            .justify_between()
            .text_size(t.text.sm)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_normal)
                    .child(marked(Text::new(label).resolve(), cx)),
            )
            .child(
                div()
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_muted)
                    .child(counter.resolve()),
            )
    }

    /// The buttons that change and remove the user's picture at `place`;
    /// `has` tells whether there is one to remove.
    fn picture_buttons(
        &self,
        id: &'static str,
        place: PicturePlace,
        [change, away]: [Key; 2],
        has: bool,
        cx: &App,
    ) -> Div {
        let session = self.own_row(cx).map(|(session, ..)| session);
        let overlay = self.overlay.clone();
        let button = |what: &str, kind, label| {
            let id = SharedString::from(format!("{id}-{what}"));
            let sel = id.to_string();
            let button = Button::new(id, kind, Text::new(label)).disabled(session.is_none());
            (sel, button)
        };
        let shown = |(sel, button): (String, Button)| {
            div().debug_selector(move || sel.clone()).child(button)
        };
        let (sel, pick) = button("change", ButtonKind::Secondary, change);
        let pick = pick.on_click(move |window, cx| {
            if let Some(session) = session {
                change_picture(&overlay, session, place, window, cx);
            }
        });
        let (gone_sel, gone) = button("remove", ButtonKind::Ghost, away);
        let gone = gone.on_click(move |_, cx| {
            if let Some(session) = session {
                remove_picture(session, place, cx);
            }
        });
        div()
            .flex()
            .gap(px(8.))
            .child(shown((sel, pick)))
            .when(has, |d| d.child(shown((gone_sel, gone))))
    }

    fn fields(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let v = self.editor.current(cx);
        let problem = self.editor.field_problem(cx);
        let dirty = self.editor.dirty(cx);
        let saving = self.editor.state == SaveState::Saving;
        let status = match self.editor.state {
            SaveState::Saving => Some((Key::ProfileSaving, c.text_muted)),
            SaveState::Saved => Some((Key::ProfileSaved, c.text_positive)),
            SaveState::Failed(k) => Some((k, c.text_danger)),
            SaveState::Idle => problem.map(|k| (k, c.text_danger)),
        };
        let me = cx.entity().downgrade();
        let save = Button::new(
            "settings-profile-save",
            ButtonKind::Primary,
            Text::new(Key::ProfileSave),
        )
        .loading(saving)
        .disabled(!dirty || problem.is_some() || saving)
        .on_click(move |_, cx| {
            me.update(cx, |s, cx| s.save_profile(cx)).ok();
        });
        let (avatar, banner) = self.picture_rows(cx);
        let colours = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .child(marked(Text::new(Key::ProfileBannerColour).resolve(), cx)),
            )
            .child(self.banner_swatches(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(avatar)
            .child(colours)
            .child(banner)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::field_label(
                        Key::ProfileDisplayName,
                        profile::name_counter(&v.display_name),
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-name".into())
                            .child(self.editor.name.render("settings-profile-name".into())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(Self::field_label(
                        Key::ProfileAbout,
                        profile::about_counter(&v.about),
                        cx,
                    ))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-about".into())
                            .child(
                                self.editor
                                    .about
                                    .render_area("settings-profile-about".into()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .debug_selector(|| "settings-profile-save".into())
                            .child(save),
                    )
                    .children(status.map(|(k, color)| {
                        div()
                            .debug_selector(|| "settings-profile-status".into())
                            .flex_1()
                            .min_w_0()
                            .text_size(t.text.sm)
                            .text_color(color)
                            .child(Text::new(k).resolve())
                    })),
            )
    }

    /// The signed-in user of the active server: session, user and member
    /// row.
    fn own_row(
        &self,
        cx: &App,
    ) -> Option<(SessionId, UserId, Arc<owncord_client::types::MemberRow>)> {
        let m = self.models.read(cx);
        let servers = m.servers.read(cx);
        let entry = servers.active()?;
        let (session, user) = (entry.session?, entry.user?);
        let members = m.shown_members().read(cx);
        // The list may still hold another server's members.
        if members.session() != Some(session) {
            return None;
        }
        let row = members
            .members()
            .iter()
            .find(|x| x.user == user)
            .map(|x| Arc::clone(&x.row))?;
        Some((session, user, row))
    }
}
