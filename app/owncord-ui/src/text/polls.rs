//! Polls: the card in the chat and the dialog that posts one. The wording
//! follows J3vb/OwnCord (AGPL-3.0) `Client/src/i18n/pollCard.ts` and
//! `Client/src/i18n/pollComposer.ts`.

keys! {
    /// Over the answers of a poll that takes one.
    PollHintOne = "Select one answer";
    /// Over the answers of a poll that takes several.
    PollHintMany = "Select one or more answers";
    /// Over the results of a poll that is over.
    PollFinal = "Poll ended \u{b7} Final results";
    /// At the foot of a poll that is over, after the votes.
    PollOver = "Poll ended";
    /// Beside the answer with the most votes.
    PollWinner = "Winner";
    /// Beside each of several answers with the most votes.
    PollTied = "Tied";
    /// The check mark's tooltip.
    PollYourVote = "Your vote";
    /// Sends the answers picked.
    PollVote = "Vote";
    /// Takes the vote back.
    PollRemoveVote = "Remove vote";
    /// Shows the counts before voting.
    PollShowResults = "Show results";
    /// Back to the answers to pick.
    PollBackToVoting = "Back to voting";
    /// Closes the poll for everyone.
    PollEnd = "End poll";
    /// One voter.
    PollVoteOne = "1 vote";
    /// How many voted: "{n} votes".
    PollVotes = "{n} votes";
    /// An answer's share and count.
    PollShare = "{percent}% \u{b7} {n}";
    /// The countdown's last minute.
    PollEndsSoon = "Ends in under a minute";
    /// "Ends in 1 minute".
    PollEndsMinute = "Ends in 1 minute";
    /// "Ends in {n} minutes".
    PollEndsMinutes = "Ends in {n} minutes";
    /// "Ends in 1 hour".
    PollEndsHour = "Ends in 1 hour";
    /// "Ends in {n} hours".
    PollEndsHours = "Ends in {n} hours";
    /// "Ends in 1 day".
    PollEndsDay = "Ends in 1 day";
    /// "Ends in {n} days".
    PollEndsDays = "Ends in {n} days";
    /// The confirm dialog's title.
    PollEndTitle = "End this poll?";
    /// The confirm dialog's text.
    PollEndBody = "Voting closes now and everyone sees the final results.";
    /// The poll was deleted, or its channel cannot be read any more.
    PollGone = "This poll is no longer available";
    /// Too late to vote.
    PollHasEnded = "This poll has ended";
    /// Voting too fast.
    PollRateLimited = "Too many votes in a row. Wait a moment.";
    /// No permission.
    PollForbidden = "You can't do that here";
    /// The viewer is timed out.
    PollTimedOut = "You're timed out";
    /// Never sent.
    PollOffline = "Not connected";
    /// No answer came.
    PollUnconfirmed = "Not confirmed. Check the poll and try again.";
    /// Any other refusal.
    PollFailed = "Couldn't update the poll";

    /// The dialog's title, and its row in the "+" menu.
    PollCreateTitle = "Create a poll";
    /// Over the question.
    PollQuestion = "Question";
    /// In the empty question.
    PollQuestionHint = "What do you want to ask?";
    /// Over the answers.
    PollAnswers = "Answers";
    /// In an empty answer: "Answer {n}".
    PollAnswerHint = "Answer {n}";
    /// The emoji button beside an answer.
    PollAnswerEmoji = "Choose an emoji";
    /// Takes an answer's emoji off.
    PollAnswerNoEmoji = "Remove the emoji";
    /// Takes an answer off.
    PollAnswerRemove = "Remove this answer";
    /// Adds an empty answer.
    PollAnswerAdd = "Add an answer";
    /// Over the durations.
    PollDuration = "Duration";
    /// "1 hour".
    PollHourOne = "1 hour";
    /// "{n} hours".
    PollHours = "{n} hours";
    /// "{n} days".
    PollDays = "{n} days";
    /// Seven days.
    PollWeek = "1 week";
    /// Lets a voter pick several.
    PollMulti = "Allow multiple answers";
    /// Posts the poll.
    PollPost = "Post";
    /// Posts it again after no answer came.
    PollRetry = "Retry";
    /// No question.
    PollNoQuestion = "Add a question";
    /// The question is over the limit.
    PollLongQuestion = "The question is too long";
    /// Fewer than two answers.
    PollFewAnswers = "Add at least two answers";
    /// An answer is over the limit.
    PollLongAnswer = "An answer is too long";
    /// A text the server refuses.
    PollControl = "Line breaks and control characters aren't allowed";
    /// The server did not take the poll as it is.
    PollRefused = "The server refused this poll. Check the question and answers.";
    /// No permission to post.
    PollPostForbidden = "You can't post a poll here";
    /// Five polls in ten minutes.
    PollPostRateLimited = "You've posted too many polls. Try again in a few minutes.";
    /// The channel's slow mode.
    PollPostSlowMode = "Slow mode is on in this channel";
    /// No answer came; the same poll is never posted twice.
    PollPostUnconfirmed = "Posting wasn't confirmed. Retrying is safe.";
    /// Any other refusal.
    PollPostFailed = "Couldn't post the poll";
}
