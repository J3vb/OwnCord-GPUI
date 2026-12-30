//! The results in the search window: a head per conversation and a line per
//! hit, then what loads the rest.
//!
//! The rows follow the current client's `features/navigation/searchGroups.ts`,
//! `searchResultItem.ts` and `styles/app/deck-search.css` (J3vb/OwnCord,
//! AGPL-3.0).

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{SEARCH_PAGE, SearchHit, UserId};
use owncord_ui::components::AuthorTag;
use owncord_ui::{Key, Text, Theme, UserText, streamer};
use owncord_viewmodel::{SearchStatus, hit_time};

use super::plain::say_time;
use super::search_hits::group_header;
use super::search_run::SearchWindow;
use super::shell::ServerShell;

/// The widest a row lets its author's name be.
const AUTHOR_W: f32 = 120.;

/// The members among the authors of `hits`, by their names of now.
fn authors(shell: &ServerShell, hits: &[SearchHit], cx: &App) -> HashMap<UserId, SharedString> {
    let members = shell.models.read(cx).shown_members().read(cx);
    let wrote: HashSet<UserId> = hits.iter().map(|h| h.user.id).collect();
    let all = members.members().iter();
    all.filter(|m| wrote.contains(&m.user))
        .map(|m| (m.user, SharedString::from(m.name.to_string())))
        .collect()
}

fn author_of(hit: &SearchHit, known: &HashMap<UserId, SharedString>) -> SharedString {
    if let Some(w) = &hit.webhook_author {
        return SharedString::from(w.name.clone());
    }
    if let Some(i) = &hit.imported_author {
        return SharedString::from(i.name.clone());
    }
    let named = known.get(&hit.user.id).cloned();
    named.unwrap_or_else(|| SharedString::from(hit.user.username.clone()))
}

/// What a hit says. The server sends no files with one, so `attachment`
/// stands for a message that has only those.
fn words_of<'a>(hit: &'a SearchHit, attachment: &'a str) -> &'a str {
    match &hit.sticker {
        _ if !hit.content.is_empty() => &hit.content,
        Some(sticker) => &sticker.name,
        None => attachment,
    }
}

/// The label of a hit whose author is no member, by the same choice as
/// [`author_of`].
fn tag_of(hit: &SearchHit, index: usize) -> Option<AuthorTag> {
    let id = ("search-hit-tag", index);
    if hit.webhook_author.is_some() {
        Some(AuthorTag::webhook(id))
    } else {
        hit.imported_author
            .is_some()
            .then(|| AuthorTag::imported(id))
    }
}

/// The line that a page of best matches is all there is.
fn too_broad(cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let text = Text::new(Key::SearchTooBroad).arg("count", SEARCH_PAGE.to_string());
    div()
        .debug_selector(|| "search-too-broad".into())
        .flex_none()
        .px(px(10.))
        .py(px(6.))
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(text.resolve())
        .into_any_element()
}

/// A conversation's name and how many hits it has.
fn head(at: usize, name: SharedString, count: usize, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .debug_selector(move || format!("search-group-{at}"))
        .flex_none()
        .flex()
        .justify_between()
        .gap(t.space.s2)
        .px(px(10.))
        .py(px(4.))
        .border_b_1()
        .border_color(c.border)
        .bg(c.bg_secondary)
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(c.text_muted)
        .child(div().min_w_0().truncate().child(name.to_uppercase()))
        .child(div().flex_none().child(count.to_string()))
        .into_any_element()
}

/// What every row of one drawing needs.
struct Rows<'a> {
    shell: &'a ServerShell,
    window: &'a SearchWindow,
    known: HashMap<UserId, SharedString>,
    attachment: SharedString,
}

impl Rows<'_> {
    /// When hit `hit` was written.
    fn time(&self, hit: &SearchHit, cx: &App) -> Option<String> {
        let models = self.shell.models.read(cx);
        let local = hit_time(hit, models.tz())?;
        let times = models.times.read(cx);
        Some(format!(
            "{} {}",
            times.medium_date(local.date()),
            times.clock(local)
        ))
    }

    /// The words of hit `i` on one line, those searched for marked.
    fn words(&self, i: usize, hit: &SearchHit, cx: &mut Context<ServerShell>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let models = self.shell.models.read(cx);
        let blocks = models.blocks.read(cx);
        let hidden = blocks.is_blocked(self.window.session, hit.user.id);
        let blocked = hidden.then(|| Text::new(Key::BlockedMessage).resolve());
        let content = match &blocked {
            Some(words) => words.as_ref(),
            None => words_of(hit, &self.attachment),
        };
        // No mark in the stand-in: its words are not the hit's.
        let terms = if hidden {
            &[]
        } else {
            self.window.results.terms()
        };
        let on = Some((&self.window.clock, cx.entity_id()));
        let time = say_time(models, on, cx);
        let names = self.shell.names.borrow();
        let asked = (content, terms);
        let preview = (self.window.words).preview(asked, streamer::on(cx), &names, &time);
        let mark = HighlightStyle {
            background_color: Some(c.text_warning.opacity(0.35)),
            color: Some(c.header_primary),
            ..HighlightStyle::default()
        };
        let text = StyledText::new(SharedString::from(preview.text.clone()))
            .with_highlights(preview.hits.iter().map(|r| (r.clone(), mark)));
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(c.text_muted)
            .when(hidden, |d| {
                d.debug_selector(move || format!("search-hit-blocked-{i}"))
                    .italic()
            })
            .child(text)
            .into_any_element()
    }

    fn row(&self, i: usize, hit: &SearchHit, cx: &mut Context<ServerShell>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let selected = i == self.window.pick;
        let words = self.words(i, hit, cx);
        let name = author_of(hit, &self.known);
        div()
            .id(("search-hit", i))
            .debug_selector(move || format!("search-hit-{i}"))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(6.))
            .text_size(t.text.sm)
            .cursor_pointer()
            .when(selected, |d| d.bg(c.bg_active))
            .when(!selected, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .on_click(cx.listener(move |this, _, window, cx| this.open_hit(i, window, cx)))
            .when(selected, |d| {
                let bar = div().absolute().left_0().top_0().bottom_0().w(px(3.));
                d.child(
                    bar.debug_selector(|| "search-hit-selected".into())
                        .bg(c.text_normal),
                )
            })
            .children(
                self.time(hit, cx)
                    .map(|w| div().flex_none().text_color(c.text_muted).child(w)),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(AUTHOR_W))
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(UserText::new(name).0),
            )
            .children(tag_of(hit, i).map(|tag| {
                div()
                    .debug_selector(move || format!("search-hit-tag-{i}"))
                    .flex_none()
                    .child(tag)
            }))
            .child(words)
            .into_any_element()
    }
}

/// The line under the hits: the next page, or that it could not be had.
fn more(window: &SearchWindow, cx: &mut Context<ServerShell>) -> Option<AnyElement> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let status = window.results.status();
    if matches!(status, SearchStatus::MoreFailed(_)) {
        return Some(super::search_window::failed("search-more-failed", cx));
    }
    if !window.results.has_more() {
        return None;
    }
    let label = if status == SearchStatus::LoadingMore {
        Key::SearchLoadingMore
    } else {
        Key::SearchLoadMore
    };
    let row = owncord_ui::pressable(div().id("search-load-more"), cx)
        .debug_selector(|| "search-load-more".into())
        .flex_none()
        .flex()
        .justify_center()
        .px(px(20.))
        .py(px(10.))
        .border_t_1()
        .border_color(c.border)
        .text_size(t.text.sm)
        .text_color(c.accent_text)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(cx.listener(|this, _, _, cx| this.load_more_hits(cx)))
        .child(Text::new(label).resolve());
    Some(row.into_any_element())
}

/// The hits under their conversations, as the children of the results' list
/// ([`super::search_run`] scrolls to one by its place among them).
pub(super) fn hit_list(
    shell: &ServerShell,
    window: &SearchWindow,
    cx: &mut Context<ServerShell>,
) -> Vec<AnyElement> {
    let hits = window.results.hits();
    let rows = Rows {
        shell,
        window,
        known: authors(shell, hits, cx),
        attachment: Text::new(Key::ReplyAttachment).resolve(),
    };
    let mut out: Vec<AnyElement> = Vec::new();
    if window.results.too_broad() {
        out.push(too_broad(cx));
    }
    for (at, group) in window.results.groups().into_iter().enumerate() {
        let name = group_header(shell, &group, cx).resolve();
        out.push(head(at, name, group.hits.len(), cx));
        for i in group.hits.clone() {
            if let Some(hit) = hits.get(i) {
                out.push(rows.row(i, hit, cx));
            }
        }
    }
    out.extend(more(window, cx));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_with_only_a_file_says_so() {
        let hit = |text| owncord_viewmodel::fixtures::search_hit(1, 1, "general", 1, text);
        assert_eq!(words_of(&hit(""), "Attachment"), "Attachment");
        assert_eq!(words_of(&hit("hi"), "Attachment"), "hi");
    }
}
