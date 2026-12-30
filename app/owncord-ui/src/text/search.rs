//! Message search and "Jump to".

keys! {
    /// The search field's placeholder while it jumps (UI-09).
    SearchJumpPlaceholder = "Jump to a channel or server (Ctrl+K)";
    /// "Jump to" results heading.
    SearchJumpTo = "Jump to";
    /// No result matched.
    SearchNoResults = "No matches";
    /// The search field's placeholder (UI-09).
    SearchMessagesPlaceholder = "Search messages";
    /// The box in the channel's header that opens it.
    HeaderSearch = "Search...";
    /// Heading of the part under "Jump to" that searches messages.
    SearchMessagesHeading = "Search messages";
    /// Beside the words in its row.
    SearchInServer = "in this server";
    /// The key of that row.
    SearchMessagesKey = "Ctrl+Enter";
    /// The key hint under it.
    SearchKeys = "Ctrl+K jumps \u{b7} Ctrl+F searches messages \u{b7} results open on the right";
    /// Enter with too few characters.
    SearchTooShort = "Type at least {count} characters";
    /// The results panel's title (UI-32).
    SearchResultsTitle = "Search results";
    /// Scope: every channel.
    SearchScopeServer = "Whole server";
    /// Scope: the current channel.
    SearchScopeChannel = "in #{channel}";
    /// Scope: the current direct message, "{name}".
    SearchScopeDm = "in {name}";
    /// Sort: newest first.
    SearchSortNewest = "Newest";
    /// Sort: best match first.
    SearchSortBest = "Best";
    /// A filter chip's remove button (tooltip).
    SearchRemoveFilter = "Remove filter";
    /// The count line for one hit.
    SearchCountOne = "1 result";
    /// The count line.
    SearchCount = "{count} results";
    /// The count line while more pages exist.
    SearchCountMore = "{count}+ results";
    /// A channel group's header.
    SearchGroupHeader = "# {name} \u{b7} {count}";
    /// The header of the hits in a direct message or group.
    SearchGroupDirect = "{name} \u{b7} {count}";
    /// A direct message that is not in the list any more, over its hits.
    SearchClosedDirect = "Direct message";
    /// The line of a hit in a thread.
    SearchInThread = "in thread {name}";
    /// Stands for the words of a hit from a blocked user.
    BlockedMessage = "Blocked message";
    /// Loads the next page of hits.
    SearchLoadMore = "Load more";
    /// Nothing matched.
    SearchNone = "No results found";
    /// Under the no-results line.
    SearchNoneHint = "Try fewer words or remove a filter.";
    /// The search could not be done.
    SearchFailed = "Couldn't search the messages.";
    /// Asks again after a failure.
    SearchRetry = "Retry";
    /// The server's search limit was hit.
    SearchRateLimited = "Too many searches. Try again in a moment.";
    /// Best-match order shows one page only.
    SearchTooBroad = "Showing the best {count} matches. Add words or a filter to narrow it down.";
    /// The server refused the query.
    SearchBadFilter = "That filter isn't valid yet. Finish or remove it.";
    /// Under the list when a further page failed.
    SearchMoreFailed = "Couldn't load more results.";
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
