//! Forums (UI-92): the post list and what stands over it.
//!
//! The words are those of J3vb/OwnCord `Client/src/i18n/forums.ts`
//! (AGPL-3.0).

keys! {
    /// Opens the forum's topic under the bar.
    ForumGuidelines = "Guidelines";
    /// What the order button is for (tooltip).
    ForumSortLabel = "Sort posts";
    /// By the last message.
    ForumSortActivity = "Latest activity";
    /// The same, where the bar is narrow.
    ForumSortActivityShort = "Latest";
    /// By when the post was made.
    ForumSortCreated = "Newest";
    /// Layout: cards.
    ForumCards = "Cards";
    /// Layout: a list with columns.
    ForumList = "List";
    /// Layout: a list beside the open post.
    ForumReader = "List and reader";
    /// Layout: wide blocks.
    ForumFeed = "Feed";
    /// Takes every tag out of the filter.
    ForumClearFilter = "Clear filter";
    /// The rest of the tags, in a menu.
    ForumMoreTags = "+{n}";
    /// The heading over the archived posts.
    ForumOlder = "Older posts";
    /// A page is on its way.
    ForumLoading = "Loading posts\u{2026}";
    /// A page did not come.
    ForumFailed = "Couldn't load posts";
    /// Asks for it again.
    ForumRetry = "Retry";
    /// A forum without posts.
    ForumEmpty = "No posts yet";
    /// No post has one of the tags filtered by.
    ForumEmptyTags = "No posts with these tags";
    /// A post without replies.
    ForumNoReplies = "No replies yet";
    /// Stands for the preview of a deleted opening message.
    ForumOpeningDeleted = "The opening message was deleted";
    /// Stands for the preview of an opening message without words.
    ForumAttachment = "Attachment";
    /// Someone who left.
    ForumUnknownUser = "Unknown user";
    /// Column: the post.
    ForumColumnPost = "Post";
    /// Column: who made it.
    ForumColumnBy = "Started by";
    /// Column: how many replies.
    ForumColumnReplies = "Replies";
    /// Column: when the last one came.
    ForumColumnLast = "Last activity";
    /// Replies the user has not read.
    ForumNewReplies = "+{count} new";
    /// Beside the tags of a forum that asks for one.
    ForumPostTagsRequired = "Required: pick at least one";
    /// Beside the tags of any other forum.
    ForumPostTagsOptional = "Optional: pick up to {max}";
    /// Changes the tags of a post (menu entry and title).
    PostEditTags = "Edit tags";
    /// Saves them.
    PostTagsSave = "Save";
}
