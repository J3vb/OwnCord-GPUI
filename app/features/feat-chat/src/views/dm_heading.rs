//! What stands above a DM's messages (design UI-54): the picture and the
//! name; in the main pane also the status, or a group's members.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_services::{Person, opens_profile};
use owncord_ui::{Key, Text, Theme};
use owncord_ui::{opens_person, play_on_hover};
use owncord_viewmodel::{ViewModels, now_unix};

use super::dm_bar::{DmPictures, dm_face};
use super::dm_data::{ChatLine, chat_line};
use super::group_dm::group_view;
use super::rich::NameIndex;
use super::shell::ServerShell;
use super::status_menu::status_name;
use crate::actions::ToggleMembers;

pub(crate) struct DmHeading {
    line: ChatLine,
    /// The status line: a presence, or a group's "3 members: You, ann, bo".
    below: SharedString,
    /// Who a 1:1 DM is with.
    person: Option<Person>,
    /// Their profile stands beside the messages: the name shows and hides it.
    beside: bool,
}

impl DmHeading {
    /// The heading of the DM `channel` of `session`, `None` when it is no
    /// open DM.
    pub(super) fn of(
        m: &ViewModels,
        session: SessionId,
        channel: ChannelId,
        names: &NameIndex,
        cx: &App,
    ) -> Option<Self> {
        let entry = m.direct.read(cx).entry(session, channel)?;
        let line = chat_line(m, session, entry, names, now_unix(), cx);
        let below = group_view(m, session, channel, cx).map_or_else(
            || status_name(line.status),
            |group| {
                let you = Text::new(Key::GroupYou).resolve();
                let people: Vec<&str> = group
                    .members
                    .iter()
                    .map(|p| if p.me { &*you } else { &*p.name })
                    .collect();
                let words = match people.len() {
                    1 => Key::DmHeadingMember,
                    _ => Key::DmHeadingMembers,
                };
                Text::new(words)
                    .arg("n", people.len().to_string())
                    .arg("names", people.join(", "))
                    .resolve()
            },
        );
        let person = (entry.row.peers.first())
            .filter(|_| !entry.row.is_group)
            .map(|p| Person {
                session,
                user: p.id,
            });
        Some(Self {
            line,
            below,
            person,
            beside: false,
        })
    }

    pub(super) fn is_group(&self) -> bool {
        self.line.members.is_some()
    }

    pub(super) fn title(&self) -> SharedString {
        self.line.title.clone()
    }

    /// The status line, or a group's members.
    pub(super) fn below(&self) -> String {
        self.below.to_string()
    }

    fn title_element(
        &self,
        name: &'static str,
        shell: WeakEntity<ServerShell>,
        cx: &App,
    ) -> AnyElement {
        let c = Theme::of(cx).colors;
        let channel = self.line.id;
        let (rename, beside) = (shell.clone(), self.beside);
        div()
            .id(name)
            .debug_selector(move || name.into())
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::BOLD)
            .text_color(c.header_primary)
            .child(self.title())
            .when(self.line.members.is_some(), |d| {
                owncord_ui::pressable(d, cx)
                    .cursor_pointer()
                    .hover(gpui::Styled::underline)
                    .tooltip(owncord_ui::kit::tooltip(
                        Text::new(Key::DmRenameGroup).resolve(),
                    ))
                    .on_click(move |_, window, cx| {
                        drop(rename.update(cx, |s, cx| s.open_rename(channel, window, cx)));
                    })
            })
            .when_some(self.person, |d, person| {
                let d = d.hover(gpui::Styled::underline);
                if beside {
                    d.cursor_pointer().on_click(move |_, window, cx| {
                        let toggle = &ToggleMembers;
                        drop(shell.update(cx, |s, cx| s.toggle_members(toggle, window, cx)));
                    })
                } else {
                    opens_person(d, opens_profile(person))
                }
            })
            .into_any_element()
    }

    /// The main pane's heading: the picture and name, a line, the status.
    pub(super) fn parts(
        &self,
        name: &'static str,
        shell: WeakEntity<ServerShell>,
        cx: &App,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let pictures = DmPictures::of(&self.line, [name, "dm-heading-2"]);
        let who = play_on_hover(div().id("dm-heading"), pictures.all())
            .min_w_0()
            .max_w(relative(0.7))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.lg)
            .child(dm_face(&self.line, pictures, px(28.), c.bg_primary))
            .child(self.title_element(name, shell, cx));
        let line = div().flex_none().w(px(1.)).h(px(24.)).bg(c.border);
        let below = div()
            .debug_selector(move || format!("{name}-below"))
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(self.below.clone());
        vec![
            who.into_any_element(),
            line.into_any_element(),
            below.into_any_element(),
        ]
    }

    /// The popup's heading: a small picture and the name.
    pub(super) fn compact(
        &self,
        name: &'static str,
        shell: WeakEntity<ServerShell>,
        cx: &App,
    ) -> AnyElement {
        let surface = Theme::of(cx).colors.bg_secondary;
        let pictures = DmPictures::of(&self.line, [name, "dm-heading-2"]);
        play_on_hover(div().id("dm-heading"), pictures.all())
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(dm_face(&self.line, pictures, px(24.), surface))
            .child(self.title_element(name, shell, cx))
            .into_any_element()
    }
}

impl ServerShell {
    /// The heading of the main pane's DM, `None` for a channel.
    pub(super) fn dm_heading(&self, cx: &App) -> Option<DmHeading> {
        let open = self.open.as_ref()?;
        let names = self.names.borrow();
        let (session, channel) = (open.session, open.channel);
        let mut heading = DmHeading::of(self.models.read(cx), session, channel, &names, cx)?;
        heading.beside = self.dm_partner(cx).is_some();
        Some(heading)
    }

    /// The two lines above the main pane's DM (tests).
    pub fn dm_heading_text(&self, cx: &App) -> Option<(String, String)> {
        let h = self.dm_heading(cx)?;
        Some((h.title().to_string(), h.below()))
    }
}
