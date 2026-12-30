//! Forums (UI-92): the post list and what stands over it.
//!
//! The words are those of J3vb/OwnCord `Client/src/i18n/forums.ts`
//! (AGPL-3.0).

keys! {
    /// Opens the forum's topic under the bar.
    ForumGuidelines = "Guidelines";
    /// By the last message.
    ForumSortActivity = "Latest activity";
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
    /// A post answered under a minute ago.
    ForumAgoNow = "just now";
    /// The same, minutes ago.
    ForumAgoMinutes = "{count} min ago";
    /// Hours ago.
    ForumAgoHours = "{count} h ago";
    /// Days ago.
    ForumAgoDays = "{count} d ago";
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
    /// Writes a post (button), and the window's title.
    ForumNewPost = "New Post";
    /// Under "No posts yet", for who can post.
    ForumEmptyHint = "Start the first conversation with New Post.";
    /// The post's title.
    ForumPostTitle = "Title";
    /// Placeholder of the title.
    ForumPostTitleHint = "A short, descriptive title";
    /// Characters used of a field.
    ForumPostCount = "{count}/{max}";
    /// The post's tags.
    ForumPostTags = "Tags";
    /// Beside the tags of a forum that asks for one.
    ForumPostTagsRequired = "Required: pick at least one";
    /// Beside the tags of any other forum.
    ForumPostTagsOptional = "Optional: pick up to {max}";
    /// The opening message.
    ForumPostMessage = "Message";
    /// Placeholder of the message.
    ForumPostMessageHint = "Write the opening message";
    /// Opens the file picker.
    ForumPostAttach = "Attach files";
    /// Takes a file off the post (tooltip).
    ForumPostRemoveFile = "Remove {name}";
    /// A file is on its way.
    ForumPostUploading = "Uploading\u{2026}";
    /// A file did not arrive.
    ForumPostUploadFailed = "Couldn't upload it.";
    /// Sends the post.
    ForumPostSubmit = "Post";
    /// The post is on its way.
    ForumPostSending = "Posting\u{2026}";
    /// The post is there without one of its files.
    ForumPostSkippedOne = "Posted, but 1 attachment couldn't be added.";
    /// The post is there without some of its files.
    ForumPostSkipped = "Posted, but {count} attachments couldn't be added.";
    /// No title.
    ForumPostNoTitle = "Give your post a title.";
    /// A title over the limit.
    ForumPostTitleTooLong = "The title is too long. Shorten it to {max} characters or fewer.";
    /// No tag where one is asked for.
    ForumPostNoTag = "Pick at least one tag.";
    /// Neither text nor a file.
    ForumPostNoMessage = "Write a message or attach a file.";
    /// A message over the limit.
    ForumPostTooLong = "The message is too long. Shorten it to {max} characters or fewer.";
    /// A file is still on its way.
    ForumPostWaitForFiles = "Wait for the uploads to finish.";
    /// A file did not arrive.
    ForumPostFailedFile = "Remove the file that failed, or try it again.";
    /// The server did not take what was written.
    ForumPostRejected = "Check the title, tags and message, then try again.";
    /// The user may not post here.
    ForumPostForbidden = "You can't post in this forum.";
    /// The forum was deleted.
    ForumPostGone = "This forum is no longer available.";
    /// Too many posts.
    ForumPostRateLimited = "You're posting too fast. Try again in a few minutes.";
    /// The forum's slow mode.
    ForumPostSlowMode = "Slow mode is on in this forum.";
    /// The viewer is timed out.
    ForumPostTimedOut = "You're timed out.";
    /// The same post was sent again with other words.
    ForumPostConflict = "That post changed while it was being sent. Review it and post again.";
    /// No answer; sending it again is safe.
    ForumPostUnconfirmed = "No answer from the server. Post again: it won't appear twice.";
    /// Not connected.
    ForumPostOffline = "Not connected. Your post is kept. Try again when you're back online.";
    /// Changes the tags of a post (menu entry and title).
    PostEditTags = "Edit tags";
    /// Saves them.
    PostTagsSave = "Save";
    /// Any other refusal.
    ForumPostFailed = "Couldn't create the post. Your text is still here. Try again.";
    /// Saves the forum's settings.
    ForumSettingsSave = "Save forum settings";
    /// While they are on their way.
    ForumSettingsSaving = "Saving\u{2026}";
    /// They are saved.
    ForumSettingsSaved = "Forum settings saved";
    /// Another manager's change was taken in.
    ForumSettingsMerged =
        "Another admin changed these settings too. Their changes were added to yours.";
    /// The user may not change them.
    ForumSettingsForbidden = "You can't change this forum's settings.";
    /// The server did not take them.
    ForumSettingsRefused =
        "The server didn't accept these settings. Check the tags, then try again.";
    /// No answer; saving again is safe.
    ForumSettingsUnconfirmed = "No answer from the server. Save again to be sure.";
    /// Any other refusal.
    ForumSettingsFailed =
        "Couldn't save the forum settings. Your changes are still here. Try again.";
    /// Under the tags.
    ForumTagsHint =
        "Members pick up to 5 per post. Renaming a tag keeps it on its posts. Removing one takes it off them.";
    /// How many tags there are.
    ForumTagsCount = "{count}/{max} tags";
    /// A forum without tags.
    ForumTagsEmpty = "No tags yet";
    /// Adds a tag.
    ForumTagAdd = "Add tag";
    /// In an empty name field.
    ForumTagName = "Name";
    /// In an empty emoji field.
    ForumTagEmoji = "Emoji";
    /// Moves a tag.
    ForumTagUp = "Move {name} up";
    /// Moves a tag.
    ForumTagDown = "Move {name} down";
    /// Takes a tag away.
    ForumTagRemove = "Remove {name}";
    /// A tag without a name yet, in the three above.
    ForumTagUnnamed = "this tag";
    /// A post needs a tag.
    ForumTagRequire = "Require a tag on new posts";
    /// Under it.
    ForumTagRequireHint = "A post can't be created without at least one tag.";
    /// When a quiet post is archived.
    ForumArchive = "Default auto-archive";
    /// Under it.
    ForumArchiveHint = "How long a new post may sit idle before it is archived.";
    /// A tag without a name, or with a long one.
    ForumTagNameWrong = "Every tag needs a name of 1 to {max} characters.";
    /// Two tags with one name.
    ForumTagTwice = "Tag names must be different.";
    /// A tag's emoji is something else.
    ForumTagEmojiWrong = "A tag's emoji must be a single emoji.";
    /// Over the limit.
    ForumTagsTooMany = "A forum holds at most {max} tags.";
    /// A tag is asked for and there is none.
    ForumTagsNone = "Add a tag before requiring one on every post.";
}
