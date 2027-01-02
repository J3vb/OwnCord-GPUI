//! The column of settings and what is around it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::dialog::{buttons, closable_title, error_line};
use owncord_ui::kit::{Button, ButtonKind, CheckBox, MenuItem};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, Text, TextField, Theme};

use super::{EditChannel, Password, Picked, SLOW, TEXT_CHAT, slow_label};
use crate::views::channel_fields::{label, name_hint};
use crate::views::create_channel::{category_button, type_label};

impl EditChannel {
    /// The settings every channel has.
    fn general(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let name = self.name.value(cx).trim().chars().count();
        let me = cx.entity().downgrade();
        let tree = self.source.models.read(cx).tree_of(self.source.session, cx);
        let kind = div()
            .px(t.space.s3)
            .py(t.space.s2)
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border_control)
            .text_color(c.text_muted)
            .child(type_label(self.row.kind).resolve());
        let category = category_button(
            "edit-channel-category",
            tree,
            self.category(cx),
            move |category, cx| {
                (me.update(cx, |d, cx| {
                    d.picked.category = category;
                    cx.notify();
                }))
                .ok();
            },
        );
        let now = self.picked.slow_mode;
        let mut choices = SLOW.to_vec();
        // One set another way keeps its place in the list.
        choices.extend([now, self.row.slow_mode]);
        choices.sort_unstable();
        choices.dedup();
        let choices = choices.into_iter().map(|s| (s, slow_label(s)));
        let slow = Self::choice("edit-slow-mode", now, choices, |p, v| p.slow_mode = v, cx);
        let nsfw = Self::tick(
            "edit-nsfw",
            Key::ChannelNsfw,
            self.picked.nsfw,
            |p, on| p.nsfw = on,
            cx,
        );
        vec![
            group(&t, Key::ChannelType, kind, None),
            div()
                .child(label(&t, Key::ChannelName, None))
                .child(self.name.render("edit-channel-name".into()))
                .child(name_hint(&t, name)),
            group(
                &t,
                Key::ChannelTopic,
                self.topic.render("edit-channel-topic".into()),
                None,
            ),
            group(&t, Key::ChannelCategory, category, None),
            group(
                &t,
                Key::ChannelSlowMode,
                slow,
                Some(Key::ChannelSlowModeHint),
            ),
            div().child(nsfw).child(hint(&t, Key::ChannelNsfwHint)),
        ]
    }

    /// A button that lists `choices` and puts the one picked in place.
    fn choice<T: Copy + PartialEq + 'static>(
        id: &'static str,
        now: T,
        choices: impl IntoIterator<Item = (T, Text)>,
        put: fn(&mut Picked, T),
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut shown = Text::new(Key::ChannelSlowOff);
        let mut items = Vec::new();
        for (value, text) in choices {
            if value == now {
                shown = text.clone();
            }
            let me = cx.entity().downgrade();
            let item = MenuItem::new(text, move |_, cx| {
                me.update(cx, |d, cx| {
                    put(&mut d.picked, value);
                    cx.notify();
                })
                .ok();
            });
            items.push(item.picked(value == now));
        }
        div()
            .debug_selector(move || id.into())
            .child(
                Button::new(id, ButtonKind::Secondary, shown)
                    .full_width()
                    .caret()
                    .with_menu(items),
            )
            .into_any_element()
    }

    fn tick(
        id: &'static str,
        text: Key,
        on: bool,
        put: fn(&mut Picked, bool),
        cx: &Context<Self>,
    ) -> gpui::Div {
        let me = cx.entity().downgrade();
        let tick = CheckBox::new(id, Text::new(text))
            .checked(on)
            .on_change(move |on, _, cx| {
                me.update(cx, |d, cx| {
                    put(&mut d.picked, on);
                    cx.notify();
                })
                .ok();
            });
        // The row would stretch the box past what is drawn.
        div()
            .flex()
            .child(div().debug_selector(move || id.into()).child(tick))
    }

    /// The settings of a voice channel, under a heading of their own.
    fn voice(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let t = *Theme::of(cx);
        let number = |field: &TextField, id: &'static str| {
            div()
                .debug_selector(move || id.into())
                .child(field.render(id.into()))
        };
        let chat = Self::choice(
            "edit-text-chat",
            self.picked.text_chat,
            TEXT_CHAT.map(|(v, key)| (v, Text::new(key))),
            |p, v| p.text_chat = v,
            cx,
        );
        let heading = div()
            .pt(t.space.s3)
            .border_t_1()
            .border_color(t.colors.border)
            .child(label(&t, Key::ChannelVoiceLimits, None));
        let mut rows = vec![
            heading,
            group(
                &t,
                Key::ChannelUserLimit,
                number(&self.users, "edit-user-limit"),
                Some(Key::ChannelUserLimitHint),
            ),
            group(
                &t,
                Key::ChannelVideoLimit,
                number(&self.video, "edit-video-limit"),
                Some(Key::ChannelVideoLimitHint),
            ),
            group(
                &t,
                Key::ChannelTextChat,
                chat,
                Some(Key::ChannelTextChatHint),
            ),
            self.password_row(cx),
        ];
        // A temporary room and the AFK channel cannot be one.
        if !self.row.voice.temporary && !self.row.voice.afk {
            let hub = Self::tick(
                "edit-join-to-create",
                Key::ChannelJoinToCreate,
                self.picked.join_to_create,
                |p, on| p.join_to_create = on,
                cx,
            );
            rows.push(
                div()
                    .child(hub)
                    .child(hint(&t, Key::ChannelJoinToCreateHint)),
            );
        }
        rows
    }

    fn password_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let button = |id: &'static str, text: Key, to: Password| {
            let me = cx.entity().downgrade();
            div().debug_selector(move || id.into()).child(
                Button::new(id, ButtonKind::Secondary, Text::new(text)).on_click(
                    move |window, cx| {
                        (me.update(cx, |d, cx| d.set_password(to, window, cx))).ok();
                    },
                ),
            )
        };
        let locked = self.row.voice.locked;
        let keep = || {
            button(
                "edit-password-keep",
                Key::ChannelPasswordKeep,
                Password::Keep,
            )
        };
        let (says, controls) = match self.on_password {
            Password::Keep if locked => (
                Key::ChannelPasswordIsSet,
                vec![
                    button(
                        "edit-password-type",
                        Key::ChannelPasswordChange,
                        Password::Type,
                    ),
                    button(
                        "edit-password-remove",
                        Key::ChannelPasswordRemove,
                        Password::Remove,
                    ),
                ],
            ),
            Password::Keep => (
                Key::ChannelPasswordHint,
                vec![button(
                    "edit-password-type",
                    Key::ChannelPasswordSet,
                    Password::Type,
                )],
            ),
            Password::Type => (Key::ChannelPasswordTyping, vec![keep()]),
            Password::Remove => (Key::ChannelPasswordGone, vec![keep()]),
        };
        let typing = self.on_password == Password::Type;
        div()
            .child(label(&t, Key::ChannelPasswordLabel, None))
            .child(div().flex().gap(t.space.s2).children(controls))
            .when(typing, |d| {
                let field = self.password.render_password("edit-password-field".into());
                d.child(div().mt(t.space.s2).child(field))
            })
            .child(hint(&t, says))
    }
}

/// What a setting does, under it.
fn hint(t: &ThemeTokens, text: Key) -> gpui::Div {
    div()
        .mt(t.space.s1)
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(Text::new(text).resolve())
}

/// A setting: its name, the control, and what it does.
fn group(t: &ThemeTokens, name: Key, control: impl IntoElement, does: Option<Key>) -> gpui::Div {
    div()
        .child(label(t, name, None))
        .child(control)
        .children(does.map(|does| hint(t, does)))
}

impl Render for EditChannel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let mut rows = self.general(cx);
        if self.is_voice() {
            rows.extend(self.voice(cx));
        }
        if let Some(forum) = &self.forum {
            rows.push(div().child(forum.view.clone()));
        }
        let (shut, cancel, save) = (
            cx.entity().downgrade(),
            cx.entity().downgrade(),
            cx.entity().downgrade(),
        );
        let title = Text::new(Key::ChannelEdit);
        let head = closable_title(&t, title, "edit-channel-close", move |_, cx| {
            shut.update(cx, |d, cx| d.leave(cx)).ok();
        });
        let footer = div()
            .border_t_1()
            .border_color(c.border)
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    error_line(&t, "edit-channel-error", e)
                        .px(t.space.s6)
                        .pb(t.space.s2),
                )
            })
            .child(
                buttons(
                    &t,
                    "edit-channel",
                    Text::new(Key::ChannelSave.or_busy(self.busy, Key::BusySaving)),
                    true,
                    self.busy,
                    move |_, cx| {
                        cancel.update(cx, |d, cx| d.leave(cx)).ok();
                    },
                    move |window, cx| {
                        save.update(cx, |d, cx| d.submit(window, cx)).ok();
                    },
                )
                .m_0()
                .rounded_b(t.radius.md),
            );
        div()
            .debug_selector(|| "edit-channel".into())
            .track_focus(&self.focus)
            .w(px(440.))
            .max_w_full()
            .rounded(t.radius.md)
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border)
            .child(div().px(t.space.s6).pt(t.space.s5).child(head))
            .child(
                div()
                    .id("edit-channel-body")
                    .max_h(owncord_ui::room(window).height - px(220.))
                    .overflow_y_scroll()
                    .px(t.space.s6)
                    .pb(t.space.s4)
                    .flex()
                    .flex_col()
                    .gap(t.space.s4)
                    // A row keeps its own height in a column that scrolls.
                    .children(rows.into_iter().map(|row| row.flex_none()))
                    .with_bar_of(&self.scroll, Bar::Page),
            )
            .child(footer)
    }
}
