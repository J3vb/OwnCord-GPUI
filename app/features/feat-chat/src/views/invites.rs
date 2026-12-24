//! "Invite people" (UI-108): a link to hand out, a new one with other
//! terms, and the links there are. The rules are J3vb/OwnCord's (AGPL-3.0):
//! `Client/src/features/invites/InviteManager.ts` and
//! `inviteManagerController.ts`.

use std::collections::BTreeSet;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, FocusHandle,
    FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Point,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Task, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::invites::{Invite, InviteCall};
use owncord_client::moderation::ModerationError;
use owncord_ui::dialog::{card, close_later, present, title};
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::kit::{IconName, MenuItem};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::streamer;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, Toast, ToastKind, UserText};
use owncord_viewmodel::Right;
use owncord_viewmodel::invites::{InviteState, invite_to_share};
use owncord_viewmodel::time::now_unix;

use super::channel_fields::label;
use super::channel_menu::MenuSource;
use super::refused::{close_without, invite_change};

/// The hours a link can last; 0 is for good.
const HOURS: [u32; 7] = [1, 6, 12, 24, 168, 720, 0];
/// A week, unless the user picks something else.
const DEFAULT_HOURS: u32 = 168;
/// How often a link can be used; 0 is no limit.
const MAX_USES: [u32; 7] = [0, 1, 5, 10, 25, 50, 100];
/// How long "Sure?" waits for the second click.
const SURE: Duration = Duration::from_secs(4);
/// The end of a code that a row shows.
const SHORT_CODE: usize = 8;

/// `code` as a row shows it: its last characters.
fn short_code(code: &str) -> String {
    match code.char_indices().nth_back(SHORT_CODE - 1) {
        Some((cut, _)) if cut > 0 => format!("\u{2026}{}", code.split_at(cut).1),
        _ => code.to_owned(),
    }
}

impl MenuSource {
    /// "Invite People", for those who may.
    pub(super) fn invite_item(&self, cx: &App) -> Option<MenuItem> {
        let rights = self.models.read(cx).rights(self.session, cx);
        let source = self.clone();
        let item = MenuItem::new(Text::new(Key::InviteMenu), move |window, cx| {
            source.open_invites(window, cx);
        });
        (rights.has(Right::MANAGE_INVITES)).then(|| item.icon(IconName::UserPlus))
    }

    pub(super) fn open_invites(&self, window: &mut Window, cx: &mut App) {
        let dialog = cx.new(|cx| {
            let mut dialog = Invites {
                source: self.clone(),
                window: window.window_handle(),
                links: Links::Loading,
                hours: DEFAULT_HOURS,
                max_uses: 0,
                creating: false,
                sure: None,
                revoking: BTreeSet::new(),
                copy: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                _subs: close_without(
                    &self.models,
                    self.session,
                    Right::MANAGE_INVITES,
                    Invites::close,
                    cx,
                ),
            };
            dialog.load(cx);
            dialog
        });
        present(&self.overlay, &dialog, window, cx);
    }
}

/// The server's links.
enum Links {
    Loading,
    Failed,
    Known {
        all: Vec<Invite>,
        /// The one on top.
        shared: Option<i64>,
    },
}

/// The window.
struct Invites {
    source: MenuSource,
    window: AnyWindowHandle,
    links: Links,
    /// The terms of a new link.
    hours: u32,
    max_uses: u32,
    creating: bool,
    /// The link whose "Revoke" was clicked once, until the time is over.
    sure: Option<(i64, Task<()>)>,
    revoking: BTreeSet<i64>,
    /// The button that copies the link on top.
    copy: FocusHandle,
    /// The list of links.
    scroll: ScrollHandle,
    _subs: [gpui::Subscription; 2],
}

/// "3 days", "1 hour".
fn duration(hours: i64) -> Text {
    let (one, many, count) = if hours >= 24 {
        (Key::InviteDay, Key::InviteDays, (hours + 12) / 24)
    } else {
        (Key::InviteHour, Key::InviteHours, hours)
    };
    match count {
        ..=1 => Text::new(one),
        n => Text::new(many).arg("count", n.to_string()),
    }
}

fn hours_label(hours: u32) -> UserText {
    let text = match hours {
        0 => Text::new(Key::InviteNever),
        h => duration(h.into()),
    };
    UserText::new(text.resolve())
}

fn uses_label(most: u32) -> UserText {
    match most {
        0 => UserText::new(Text::new(Key::InviteNoLimit).resolve()),
        n => UserText::new(n.to_string()),
    }
}

/// "Made by ann · 1 use · Expires in 7 days"; the maker only when `maker`.
fn about(invite: &Invite, state: InviteState, maker: bool) -> String {
    let made = (maker && !invite.made_by.is_empty())
        .then(|| Text::new(Key::InviteMadeBy).arg("name", invite.made_by.clone()));
    let used = match (invite.max_uses, invite.uses) {
        (Some(most), n) => Text::new(Key::InviteUsesOfMax)
            .arg("count", n.to_string())
            .arg("max", most.to_string()),
        (None, 0) => Text::new(Key::InviteNotUsed),
        (None, 1) => Text::new(Key::InviteUse),
        (None, n) => Text::new(Key::InviteUses).arg("count", n.to_string()),
    };
    let ends = match state {
        InviteState::Lasting => Some(Text::new(Key::InviteNeverExpires)),
        InviteState::Until(left) => {
            let when = duration((left + 1800) / 3600).resolve();
            Some(Text::new(Key::InviteExpiresIn).arg("when", when.to_string()))
        }
        // The mark says it.
        InviteState::UsedUp | InviteState::Expired => None,
    };
    let parts = made.into_iter().chain([used]).chain(ends);
    let parts: Vec<String> = parts.map(|t| t.resolve().to_string()).collect();
    parts.join(" \u{b7} ")
}

fn copy(link: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(link.to_owned()));
    Toast::new(ToastKind::Success, Text::new(Key::InviteCopied)).show(cx);
}

/// Says that `what` failed, or why.
fn failed(what: Key, error: ModerationError, cx: &mut App) {
    Toast::new(ToastKind::Error, Text::new(invite_change(error, what))).show(cx);
}

impl Invites {
    fn close(&self, cx: &mut Context<Self>) {
        let host = self.source.overlay.downgrade();
        close_later(&host, cx.entity_id(), self.window, cx);
    }

    /// The user's name to sign in with, as the server names who made a link.
    fn me(&self, cx: &App) -> String {
        let m = self.source.models.read(cx);
        let user = m.servers.read(cx).user(self.source.session);
        let name = user.and_then(|u| m.username(self.source.session, u, cx));
        name.map(|n| n.to_string()).unwrap_or_default()
    }

    fn call(
        &self,
        call: InviteCall,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<Invite>, ModerationError>> {
        (self.source.chat).invites(self.source.session, call, cx)
    }

    /// Reads the links. Without one to hand out it makes one, so that there
    /// is a link to copy at once.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.links = Links::Loading;
        cx.notify();
        let answer = self.call(InviteCall::List, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            // A window closed meanwhile makes no link.
            let made = this.update(cx, |d, cx| {
                let now = now_unix();
                let mut all = answer.map_err(|_| {
                    d.links = Links::Failed;
                    cx.notify();
                })?;
                all.retain(|i| InviteState::of(i, now) != InviteState::Expired);
                let shared = invite_to_share(&all, &d.me(cx), now);
                if shared.is_some() {
                    d.links = Links::Known { all, shared };
                    d.focus_copy(cx);
                    return Err(());
                }
                let new = InviteCall::Create {
                    hours: DEFAULT_HOURS,
                    max_uses: 0,
                };
                Ok((all, d.call(new, cx)))
            });
            let Ok(Ok((all, made))) = made else {
                return;
            };
            let made = made.await;
            this.update(cx, |d, cx| {
                d.links = Links::Known { all, shared: None };
                match made {
                    Ok(new) => {
                        let id = new.first().map(|i| i.id);
                        d.add(new, cx);
                        if let Links::Known { shared, .. } = &mut d.links {
                            *shared = id;
                        }
                    }
                    Err(e) => failed(Key::InviteCreateFailed, e, cx),
                }
                d.focus_copy(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Enter copies the link as soon as there is one.
    fn focus_copy(&self, cx: &mut Context<Self>) {
        let (copy, window) = (self.copy.clone(), self.window);
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| window.focus(&copy, cx))
                .ok();
        });
        cx.notify();
    }

    /// Links the user just made, at the top as the server lists them. It does
    /// not say by whom.
    fn add(&mut self, mut new: Vec<Invite>, cx: &App) {
        let me = self.me(cx);
        for i in &mut new {
            if i.made_by.is_empty() {
                i.made_by.clone_from(&me);
            }
        }
        if let Links::Known { all, .. } = &mut self.links {
            all.splice(0..0, new);
            self.scroll.set_offset(Point::default());
        }
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.creating {
            return;
        }
        self.creating = true;
        cx.notify();
        let new = InviteCall::Create {
            hours: self.hours,
            max_uses: self.max_uses,
        };
        let answer = self.call(new, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |d, cx| {
                d.creating = false;
                match answer {
                    Ok(new) => d.add(new, cx),
                    Err(e) => failed(Key::InviteCreateFailed, e, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The first click asks, the second one ends the link.
    fn revoke(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.revoking.contains(&id) {
            return;
        }
        cx.notify();
        if self.sure.take_if(|(asked, _)| *asked == id).is_none() {
            let over = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SURE).await;
                this.update(cx, |d, cx| {
                    d.sure = None;
                    cx.notify();
                })
                .ok();
            });
            self.sure = Some((id, over));
            return;
        }
        let Links::Known { all, .. } = &self.links else {
            return;
        };
        let Some(code) = all.iter().find(|i| i.id == id).map(|i| i.code.clone()) else {
            return;
        };
        self.revoking.insert(id);
        let answer = self.call(InviteCall::Revoke { id, code }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |d, cx| {
                d.revoking.remove(&id);
                match answer {
                    // Somebody else ended it first.
                    Ok(_) | Err(ModerationError::Gone) => {
                        if let Links::Known { all, .. } = &mut d.links {
                            all.retain(|i| i.id != id);
                        }
                    }
                    Err(e) => failed(Key::InviteRevokeFailed, e, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Anyone with this link can join Friends."
    fn lead(&self, cx: &App) -> StyledText {
        let m = self.source.models.read(cx);
        let entry = m.servers.read(cx).entry(self.source.session);
        let name = entry.map(|e| e.name.to_string()).unwrap_or_default();
        let text = Text::new(Key::InviteLead).arg("server", name.clone());
        let text = text.resolve();
        let at = text.rfind(&name).unwrap_or_default();
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        let named = (!name.is_empty()).then_some((at..at + name.len(), bold));
        StyledText::new(text).with_highlights(named)
    }

    /// The link on top.
    fn shared(&self, invite: &Invite, now: i64, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let link = invite.link.clone();
        div()
            .debug_selector(|| "invite-shared".into())
            .mt(t.space.s2)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(t.space.s3)
                            .py(t.space.s2)
                            .rounded(t.radius.md)
                            .border_1()
                            .border_color(c.border_control)
                            .bg(c.bg_tertiary)
                            .font_family(MONO_FONT)
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .truncate()
                            .child(streamer::cover(SharedString::from(link.clone()), cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "invite-copy-link".into())
                            .child(
                                Button::new(
                                    "invite-copy-link",
                                    ButtonKind::Primary,
                                    Text::new(Key::InviteCopyLink),
                                )
                                .leading_icon(IconName::Copy)
                                .track_focus(&self.copy)
                                .on_click(move |_, cx| copy(&link, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(about(invite, InviteState::of(invite, now), false)),
            )
            .into_any_element()
    }

    /// A choice for a new link.
    fn terms(
        id: &'static str,
        now: u32,
        choices: [u32; 7],
        name: fn(u32) -> UserText,
        put: fn(&mut Self, u32),
        cx: &Context<Self>,
    ) -> AnyElement {
        let items = choices.map(|value| {
            let me = cx.entity().downgrade();
            MenuItem::user(name(value), move |_, cx| {
                me.update(cx, |d, cx| {
                    put(d, value);
                    cx.notify();
                })
                .ok();
            })
            .picked(value == now)
        });
        div()
            .debug_selector(move || id.into())
            .child(
                Button::user(id, ButtonKind::Secondary, name(now))
                    .full_width()
                    .caret()
                    .with_menu(items.to_vec()),
            )
            .into_any_element()
    }

    fn new_link(&self, cx: &Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let hours = Self::terms(
            "invite-expires",
            self.hours,
            HOURS,
            hours_label,
            |d, v| d.hours = v,
            cx,
        );
        let uses = Self::terms(
            "invite-max-uses",
            self.max_uses,
            MAX_USES,
            uses_label,
            |d, v| d.max_uses = v,
            cx,
        );
        let choice = |text, button| {
            let label = label(&t, text, None);
            div().flex_1().min_w_0().child(label).child(button)
        };
        div()
            .mt(t.space.s4)
            .pt(t.space.s4)
            .border_t_1()
            .border_color(t.colors.border)
            .child(label(&t, Key::InviteNewLink, None).mb(t.space.s2))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(t.space.s3)
                    .child(choice(Key::InviteExpiresAfter, hours))
                    .child(choice(Key::InviteMaxUses, uses))
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(|| "invite-create".into())
                            .child(
                                Button::new(
                                    "invite-create",
                                    ButtonKind::Secondary,
                                    Text::new(Key::InviteCreate),
                                )
                                .loading(self.creating)
                                .on_click(move |_, cx| {
                                    me.update(cx, |d, cx| d.create(cx)).ok();
                                }),
                            ),
                    ),
            )
    }

    fn row(&self, invite: &Invite, first: bool, now: i64, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = invite.id;
        let key = id.unsigned_abs();
        let state = InviteState::of(invite, now);
        let code = invite.code.as_str();
        let short = short_code(code);
        let mark = match state {
            InviteState::UsedUp => Some(Key::InviteUsedUp),
            InviteState::Expired => Some(Key::InviteExpired),
            _ => None,
        };
        let sure = self.sure.as_ref().is_some_and(|(asked, _)| *asked == id);
        let revoke = if sure {
            let sure = Text::new(Key::InviteRevokeSure);
            Button::new(("invite-revoke", key), ButtonKind::Danger, sure)
        } else {
            let revoke = Text::new(Key::InviteRevoke);
            Button::new(("invite-revoke", key), ButtonKind::Ghost, revoke)
                .label_color(c.text_danger)
        };
        let (me, link) = (cx.entity().downgrade(), invite.link.clone());
        let part = |name: &str| {
            let name = format!("{name}-{id}");
            div().flex_none().debug_selector(move || name)
        };
        part("invite")
            .py(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .when(!first, |d| d.border_t_1().border_color(c.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s2)
                            .font_family(MONO_FONT)
                            .text_size(t.text.sm)
                            .text_color(if state.works() {
                                c.text_normal
                            } else {
                                c.text_muted
                            })
                            .child(streamer::cover(short, cx))
                            .children(mark.map(|m| {
                                div()
                                    .px(px(7.))
                                    .border_1()
                                    .border_color(c.border_strong)
                                    .rounded_full()
                                    .text_size(t.text.xs)
                                    .text_color(c.text_muted)
                                    .child(Text::new(m).resolve())
                            })),
                    )
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(about(invite, state, true)),
                    ),
            )
            .when(state.works(), |d| {
                let text = Text::new(Key::InviteCopy);
                d.child(
                    part("invite-copy").child(
                        Button::new(("invite-copy", key), ButtonKind::Secondary, text)
                            .small()
                            .on_click(move |_, cx| copy(&link, cx)),
                    ),
                )
            })
            .child(
                part("invite-revoke").child(
                    revoke
                        .small()
                        .loading(self.revoking.contains(&id))
                        .on_click(move |_, cx| {
                            me.update(cx, |d, cx| d.revoke(id, cx)).ok();
                        }),
                ),
            )
            .into_any_element()
    }

    /// What is there: the link on top, a new one, the others.
    fn known(&self, all: &[Invite], shared: Option<i64>, cx: &Context<Self>) -> gpui::Div {
        let t = *Theme::of(cx);
        let now = now_unix();
        let shared = all
            .iter()
            .find(|i| Some(i.id) == shared && InviteState::of(i, now).works());
        let others: Vec<&Invite> = (all.iter())
            .filter(|i| shared.is_none_or(|s| s.id != i.id))
            .collect();
        let heading = match shared {
            Some(_) => Key::InviteOtherLinks,
            None => Key::InviteActiveLinks,
        };
        let heading = Text::new(heading).arg("count", others.len().to_string());
        div()
            .children(shared.map(|i| self.shared(i, now, cx)))
            .when(all.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "invite-empty".into())
                        .mt(t.space.s2)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(Key::InviteEmpty).resolve()),
                )
            })
            .child(self.new_link(cx))
            .when(!others.is_empty(), |d| {
                d.child(
                    div()
                        .mt(t.space.s4)
                        .pt(t.space.s4)
                        .border_t_1()
                        .border_color(t.colors.border)
                        .text_size(t.text.xs)
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.colors.text_muted)
                        .child(heading.resolve().to_uppercase()),
                )
                .child(
                    div()
                        .id("invite-list")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .children(
                            (others.iter().enumerate())
                                .map(|(at, i)| self.row(i, at == 0, now, cx)),
                        )
                        .with_bar_of(&self.scroll, Bar::List),
                )
            })
    }
}

impl Render for Invites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (host, view, window) = (self.source.overlay.downgrade(), cx.entity_id(), self.window);
        let body = match &self.links {
            Links::Loading => div()
                .debug_selector(|| "invite-loading".into())
                .text_color(t.colors.text_muted)
                .child(Text::new(Key::InviteLoading).resolve()),
            Links::Failed => {
                let me = cx.entity().downgrade();
                let retry = Text::new(Key::InviteRetry);
                div()
                    .debug_selector(|| "invite-failed".into())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Text::new(Key::InviteLoadFailed).resolve())
                    .child(div().debug_selector(|| "invite-retry".into()).child(
                        Button::new("invite-retry", ButtonKind::Secondary, retry).on_click(
                            move |_, cx| {
                                me.update(cx, |d, cx| d.load(cx)).ok();
                            },
                        ),
                    ))
            }
            Links::Known { all, shared } => {
                let lead = div().text_size(t.text.md).child(self.lead(cx));
                div().child(lead).child(self.known(all, *shared, cx))
            }
        };
        card(&t)
            .debug_selector(|| "invites".into())
            .w(px(520.))
            .text_color(t.colors.text_normal)
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(title(&t, Text::new(Key::InviteTitle)))
                    .child(
                        Button::icon("invites-close", IconName::X, Text::new(Key::Close))
                            .small()
                            .on_click(move |_, cx| close_later(&host, view, window, cx)),
                    ),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::short_code;

    // Edge case: the code is the server's text, so its last eight bytes may
    // start in the middle of a character.
    #[test]
    fn a_row_shows_the_end_of_a_code() {
        assert_eq!(short_code("abcd1234"), "abcd1234");
        assert_eq!(short_code("xyabcd1234"), "\u{2026}abcd1234");
        assert_eq!(short_code("aaaa\u{e9}bcd1234"), "\u{2026}\u{e9}bcd1234");
        assert_eq!(short_code(""), "");
    }
}
