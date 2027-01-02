//! Message search and "Jump to".

keys! {
    /// The placeholder of the box of Ctrl+K.
    SearchJumpPlaceholder = "Where do you want to go?";
    /// The button over the channels of a phone.
    SidebarSearch = "Find or start a conversation";
    /// No result matched in it.
    SearchNoResults = "No results";
    /// The search button in the top bar.
    SearchLabel = "Search messages";
    /// The placeholder of the search window's field (UI-09).
    SearchMessagesPlaceholder = "Search messages...";
    /// The box in the channel's header that opens it.
    HeaderSearch = "Search...";
    /// The button of a phone's channel header that opens what has no room.
    HeaderMore = "More options";
    /// Beside the words in the row of Ctrl+K that searches messages.
    SearchInServer = "in this server";
    /// Fewer characters than a search takes.
    SearchTooShort = "Type at least {count} characters";
    /// Over the choice of what to search.
    SearchScopeHeading = "Scope";
    /// Over the filter words.
    SearchFilterHeading = "Filter";
    /// Scope: every channel.
    SearchScopeServer = "Whole server";
    /// Scope: the channel it was opened on.
    SearchScopeChannel = "in #{channel}";
    /// Scope: the direct message it was opened on, "{name}".
    SearchScopeDm = "in @{name}";
    /// Sort: newest first.
    SearchSortNewest = "Newest";
    /// Sort: best match first.
    SearchSortBest = "Best";
    /// The first results are on their way.
    SearchSearching = "Searching...";
    /// The name over a channel's hits.
    SearchGroupHeader = "#{name}";
    /// The name over the hits in a direct message or group.
    SearchGroupDirect = "@{name}";
    /// A direct message that is not in the list any more, over its hits.
    SearchClosedDirect = "Direct message";
    /// Stands for the words of a hit from a blocked user.
    BlockedMessage = "Blocked message";
    /// Loads the next page of hits.
    SearchLoadMore = "Load more";
    /// While that page is on its way.
    SearchLoadingMore = "Loading...";
    /// Nothing matched.
    SearchNone = "No results found";
    /// The search could not be done.
    SearchFailed = "Search failed";
    /// Asks again after a failure.
    SearchRetry = "Retry";
    /// Best-match order shows one page only.
    SearchTooBroad = "Showing the best {count} matches. Add words or a filter to narrow it down.";
    /// The server refused the query.
    SearchBadFilter = "That filter isn't valid yet. Finish or remove it.";
    /// Above the members a filter takes: "from: members".
    SuggestMembers = "{key}: members";
    /// The same while a name is typed.
    SuggestMembersMatching = "{key}: members matching \"{query}\"";
    /// Above the channels `in:` takes.
    SuggestChannels = "{key}: channels";
    /// The same while a name is typed.
    SuggestChannelsMatching = "{key}: channels matching \"{query}\"";
    /// Above the fixed values of `has:` and `pinned:`.
    SuggestValues = "{key}: one of";
    /// In place of values: how a date is typed.
    SuggestDate = "{key}: a date, year-month-day";
    /// Above the filter words.
    SuggestAddFilter = "Add a filter";
    /// Beside `from:` and `mentions:`.
    SuggestHintMember = "a member";
    /// Beside `in:`.
    SuggestHintChannel = "a channel";
    /// Beside `has:`.
    SuggestHintHas = "link, image, file, video, sound";
    /// Beside `before:`, `after:` and `during:`.
    SuggestHintDate = "a date, like 2026-03-14";
    /// Beside `pinned:`.
    SuggestHintPinned = "true or false";
    /// The key hint under the filter list.
    SuggestKeys = "Tab completes \u{b7} Enter searches";
}
