//! The top bar's search field (`docs/design.md` UI-09): Ctrl+K focuses it,
//! typing lists JUMP TO results (text channels of the open server, then
//! servers), Up/Down pick, Enter opens, Escape leaves. Ctrl+F focuses it for
//! message search instead (`search_panel`).

use gpui::{
    AnchoredPositionMode, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    anchored, deferred, div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ChannelKind, SessionId};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::{ChannelTree, ServerList};

use super::search_panel::SearchMode;
use super::shell::ServerShell;

/// Most JUMP TO results shown.
pub const MAX_JUMP_RESULTS: usize = 8;

/// Where a result leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpTarget {
    /// A text channel of the open server.
    Channel(SessionId, ChannelId),
    /// A server with a live session.
    Server(SessionId),
}

/// One JUMP TO result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpItem {
    /// The channel or server name.
    pub label: SharedString,
    /// The channel's category, or nothing.
    pub detail: Option<SharedString>,
    /// Where it leads.
    pub target: JumpTarget,
}

/// How well `name` matches the lowercase `query`: a prefix beats a word
/// start, which beats any other substring; `None` is no match.
fn rank(name: &str, query: &str) -> Option<u8> {
    let name = name.to_lowercase();
    let at = name.find(query)?;
    Some(if at == 0 {
        0
    } else if name[..at].ends_with([' ', '-', '_']) {
        1
    } else {
        2
    })
}

/// The JUMP TO results for `query`: channels before servers, each ranked by
/// [`rank`] and then in sidebar order, at most [`MAX_JUMP_RESULTS`].
pub fn jump_results(query: &str, tree: &ChannelTree, servers: &ServerList) -> Vec<JumpItem> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, usize, JumpItem)> = Vec::new();
    if let Some(session) = tree.session() {
        let channels = tree
            .groups()
            .iter()
            .flat_map(|g| g.channels.iter().map(move |c| (g, c)));
        for (group, c) in channels {
            if !matches!(c.kind, ChannelKind::Text | ChannelKind::Announcement) {
                continue;
            }
            if let Some(r) = rank(&c.name, &query) {
                let order = found.len();
                found.push((
                    r,
                    order,
                    JumpItem {
                        label: SharedString::from(c.name.to_string()),
                        detail: group
                            .name
                            .as_ref()
                            .map(|n| SharedString::from(n.to_string())),
                        target: JumpTarget::Channel(session, c.id),
                    },
                ));
            }
        }
    }
    let channel_count = found.len();
    for e in servers.entries() {
        let (Some(session), Some(r)) = (e.session, rank(&e.name, &query)) else {
            continue;
        };
        let order = found.len();
        found.push((
            r,
            order,
            JumpItem {
                label: SharedString::from(e.name.to_string()),
                detail: None,
                target: JumpTarget::Server(session),
            },
        ));
    }
    let (channels, servers) = found.split_at_mut(channel_count);
    channels.sort_by_key(|(r, o, _)| (*r, *o));
    servers.sort_by_key(|(r, o, _)| (*r, *o));
    found
        .into_iter()
        .map(|(_, _, item)| item)
        .take(MAX_JUMP_RESULTS)
        .collect()
}

impl ServerShell {
    /// The results for the field's text now.
    pub fn jump_results(&self, cx: &gpui::App) -> Vec<JumpItem> {
        let m = self.models.read(cx);
        jump_results(&self.search.value(cx), m.tree.read(cx), m.servers.read(cx))
    }

    /// Ctrl+K: the search field takes the focus; a fresh focus starts
    /// from an empty field.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_mode != SearchMode::Jump {
            self.set_search_mode(SearchMode::Jump, window, cx);
            self.search.set_value("", window, cx);
        }
        if !self.search.is_focused(window, cx) {
            self.search_pick = 0;
            self.search.set_value("", window, cx);
        }
        self.search.focus(window, cx);
        cx.notify();
    }

    /// Opens result `index` (Enter or a click), then clears the field and
    /// gives the focus back to the composer.
    pub(crate) fn open_jump(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.jump_results(cx);
        let Some(item) = results
            .get(index.min(results.len().saturating_sub(1)))
            .cloned()
        else {
            return;
        };
        let m = self.models.read(cx);
        let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
        let session = match item.target {
            JumpTarget::Channel(s, _) | JumpTarget::Server(s) => s,
        };
        servers.update(cx, |s, cx| {
            if s.activate(session) {
                cx.notify();
            }
        });
        navigator.update(cx, |n, cx| {
            let changed = match item.target {
                JumpTarget::Channel(s, c) => n.open_channel(s, c),
                JumpTarget::Server(s) => n.open_server(s),
            };
            if changed {
                cx.notify();
            }
        });
        self.leave_search(window, cx);
    }

    /// Escape in message-search mode: the focus goes back to the composer;
    /// the words stay in the field and the panel stays open. With results
    /// open the field stays for messages, so a click into it edits them.
    fn leave_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_panel.is_none() {
            self.set_search_mode(SearchMode::Jump, window, cx);
        }
        self.composer.focus(window, cx);
        cx.notify();
    }

    /// Clears the field and gives the focus back to the composer.
    pub(crate) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_pick = 0;
        self.search.set_value("", window, cx);
        self.composer.focus(window, cx);
        cx.notify();
    }

    /// Up, Down and Escape while the field has the focus; they are taken
    /// before the field moves its caret.
    fn search_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        if self.search_mode == SearchMode::Messages {
            match k.key.as_str() {
                "down" if self.search_has_hits() => self.step_pick(1, cx),
                "up" if self.search_has_hits() => self.step_pick(-1, cx),
                "escape" => {
                    self.members_overlay = false;
                    self.sidebar_overlay = false;
                    self.leave_message_search(window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let count = self.jump_results(cx).len();
        self.search_pick = self.search_pick.min(count.saturating_sub(1));
        match k.key.as_str() {
            "down" if count > 0 => self.search_pick = (self.search_pick + 1) % count,
            "up" if count > 0 => self.search_pick = (self.search_pick + count - 1) % count,
            "escape" => {
                self.members_overlay = false;
                self.sidebar_overlay = false;
                self.leave_search(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// The field and, while it has text and the focus, the results under it.
pub fn search_field(
    shell: &ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let focused = shell.search.is_focused(window, cx);
    // UI-10: below 900 px the field is an icon until it has the focus.
    let folded = !focused && ServerShell::fold(window) == super::shell::Fold::Narrow;
    let jumping = shell.search_mode == SearchMode::Jump;
    // A field that lost the focus with no results open is for jumping again.
    if !focused && !jumping && shell.search_panel.is_none() {
        cx.defer_in(window, |this, window, cx| {
            if !this.search.is_focused(window, cx) && this.search_panel.is_none() {
                this.set_search_mode(SearchMode::Jump, window, cx);
            }
        });
    }
    let results = if focused && jumping {
        shell.jump_results(cx)
    } else {
        Vec::new()
    };
    let typed = !shell.search.value(cx).trim().is_empty();
    let pick = shell.search_pick.min(results.len().saturating_sub(1));
    let rows = results.into_iter().enumerate().map(|(i, item)| {
        let glyph = match item.target {
            JumpTarget::Channel(..) => IconName::Hash,
            JumpTarget::Server(..) => IconName::Server,
        };
        div()
            .id(("jump-result", i))
            .debug_selector(move || format!("jump-result-{i}"))
            .px(t.space.s3)
            .py(t.space.s2)
            .rounded(t.radius.sm)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .cursor_pointer()
            .when(i == pick, |d| d.bg(c.bg_active))
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, window, cx| this.open_jump(i, window, cx)))
            .child(icon(glyph).size(px(14.)).text_color(c.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c.header_primary)
                    .child(UserText::new(item.label).0),
            )
            .children(item.detail.map(|d| {
                div()
                    .flex_none()
                    .max_w(px(120.))
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_faint)
                    .child(UserText::new(d).0)
            }))
    });
    let rows: Vec<_> = rows.collect();
    let empty = rows.is_empty();
    let popup = (focused && typed && jumping).then(|| {
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .position(point(px(0.), px(32.)))
                .snap_to_window()
                .child(
                    div()
                        .id("jump-results")
                        .debug_selector(|| "jump-results".into())
                        .occlude()
                        .w(px(360.))
                        .p(t.space.s2)
                        .rounded(t.radius.md)
                        .bg(c.bg_secondary)
                        .border_1()
                        .border_color(c.border)
                        .shadow_lg()
                        .text_size(t.text.sm)
                        .child(
                            div()
                                .px(t.space.s3)
                                .py(t.space.s1)
                                .text_size(t.text.xs)
                                .font_weight(FontWeight::BOLD)
                                .text_color(c.text_faint)
                                .child(Text::new(Key::SearchJumpTo).resolve().to_uppercase()),
                        )
                        .children(rows)
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .px(t.space.s3)
                                    .py(t.space.s2)
                                    .text_color(c.text_muted)
                                    .child(Text::new(Key::SearchNoResults).resolve()),
                            )
                        }),
                ),
        )
        .with_priority(1)
    });
    let filters = (focused && !jumping)
        .then(|| super::search_suggest::filter_list(shell, cx))
        .flatten();
    div()
        .id("search")
        .debug_selector(|| "search".into())
        .top_bar_control()
        .relative()
        .map(|d| {
            if folded {
                d.w(px(28.))
                    .flex_none()
                    .overflow_hidden()
                    .pl(px(6.))
                    .cursor_pointer()
            } else {
                d.w(px(360.)).flex_shrink(1.).min_w(px(120.)).pl(t.space.s3)
            }
        })
        .on_click(cx.listener(|this, _, window, cx| {
            // A click into the words of a message search edits them.
            if this.search_mode == SearchMode::Messages {
                this.focus_message_search(window, cx);
            } else {
                this.focus_search(window, cx);
            }
        }))
        .h(px(28.))
        .flex()
        .items_center()
        .gap(t.space.s1)
        .rounded(t.radius.sm)
        .bg(c.bg_input)
        .border_1()
        .border_color(if focused { c.accent } else { c.border_control })
        .text_size(t.text.sm)
        .capture_key_down(cx.listener(ServerShell::search_key))
        .child(
            icon(IconName::Search)
                .size(px(14.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(shell.search.render_plain("search-input".into())),
        )
        .children(popup)
        .children(filters)
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn a_prefix_beats_a_word_start_beats_a_substring() {
        assert_eq!(rank("General", "gen"), Some(0));
        assert_eq!(rank("dev-general", "gen"), Some(1));
        assert_eq!(rank("regenerate", "gen"), Some(2));
        assert_eq!(rank("random", "gen"), None);
    }
}
