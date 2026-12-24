//! What stands above a DM's messages (design UI-54): the picture and two
//! lines, the name and below it the presence and activity, or a group's
//! members. The main pane and the popup show the same one.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px,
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
    /// The lower line without the activity: a presence, or a group's
    /// "3 members: You, ann, bo".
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

    pub(super) fn title(&self) -> SharedString {
        self.line.title.clone()
    }

    /// The lower line as words.
    pub(super) fn below(&self) -> String {
        match &self.line.activity {
            Some(activity) => format!("{} · {activity}", self.below),
            None => self.below.to_string(),
        }
    }

    /// The picture and the two lines. `name` is the title's selector; a
    /// click on a group's title renames the group, one on a person's shows
    /// their profile.
    pub(super) fn render(
        &self,
        name: &'static str,
        shell: WeakEntity<ServerShell>,
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let channel = self.line.id;
        let (rename, beside) = (shell.clone(), self.beside);
        let title = div()
            .id(name)
            .debug_selector(move || name.into())
            .truncate()
            .text_size(t.text.lg)
            .line_height(px(20.))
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
            });
        let pictures = DmPictures::of(&self.line, [name, "dm-heading-2"]);
        play_on_hover(div().id("dm-heading"), pictures.all())
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(dm_face(&self.line, pictures, px(34.), c.bg_primary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(title.max_w_full())
                    .child(
                        div()
                            .debug_selector(move || format!("{name}-below"))
                            .max_w_full()
                            .flex()
                            .text_size(t.text.xs)
                            .line_height(px(15.))
                            .text_color(c.text_muted)
                            .child(
                                div()
                                    .when(self.line.activity.is_some(), gpui::Styled::flex_none)
                                    .min_w_0()
                                    .truncate()
                                    .child(self.below.clone()),
                            )
                            .when_some(self.line.activity.clone(), |d, activity| {
                                d.child(div().flex_none().px(px(4.)).child("·")).child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(c.text_positive)
                                        .child(activity),
                                )
                            }),
                    ),
            )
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
