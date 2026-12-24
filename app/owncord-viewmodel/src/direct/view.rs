//! The tabs of the Direct panel (design UI-12).

/// A tab of the Direct panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirectTab {
    /// The open conversations.
    #[default]
    Chats,
    /// The server's members, each with a "Message" button.
    People,
    /// The waiting message requests, each with its decisions (D-136).
    Requests,
}
