// Modified for OwnCord-GPUI (see patches/README.md): the preedit is kept as a
// buffer that applies each PreeditDraw delta and reports the caret,
// PreeditDone and PreeditCaret are handled, and an Escape that IBus 1.5.29
// swallows without a preedit update ends the composition.

use std::default::Default;

use x11rb::protocol::{Event, xproto};
use xim::{
    AHashMap, AttributeName, CaretDirection, CaretStyle, Client, ClientError, ClientHandler,
    Feedback, InputStyle, PreeditDrawStatus,
};

pub enum XimCallbackEvent {
    XimXEvent(x11rb::protocol::Event),
    /// The whole preedit and its caret in UTF-16 code units.
    XimPreeditEvent(xproto::Window, String, Option<usize>),
    XimCommitEvent(xproto::Window, String),
}

/// The preedit as the input method drew it, in characters (XIM counts
/// characters in `caret`, `chg_first` and `chg_length`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PreeditBuffer {
    chars: Vec<char>,
    feedback: Vec<Feedback>,
    caret: usize,
}

impl PreeditBuffer {
    /// Applies one PreeditDraw: replaces `chg_len` characters at `chg_first`
    /// with `text` and its feedback. Out-of-range values are clamped.
    pub(crate) fn draw(
        &mut self,
        caret: i32,
        chg_first: i32,
        chg_len: i32,
        status: PreeditDrawStatus,
        text: &str,
        feedbacks: &[Feedback],
    ) {
        let len = self.chars.len();
        let first = usize::try_from(chg_first).unwrap_or(0).min(len);
        let end = first
            .saturating_add(usize::try_from(chg_len).unwrap_or(0))
            .min(len);
        // No string but feedback: only the highlight of those characters
        // changes (XIM PreeditDraw), the text stays.
        if status.contains(PreeditDrawStatus::NO_STRING)
            && !status.contains(PreeditDrawStatus::NO_FEEDBACK)
            && !feedbacks.is_empty()
        {
            for (slot, fb) in self.feedback[first..end].iter_mut().zip(feedbacks) {
                *slot = *fb;
            }
            self.caret = Self::caret_from(caret, &self.chars, &self.feedback);
            return;
        }
        let new: Vec<char> = if status.contains(PreeditDrawStatus::NO_STRING) {
            Vec::new()
        } else {
            text.chars().collect()
        };
        let new_feedback: Vec<Feedback> = (0..new.len())
            .map(|i| {
                if status.contains(PreeditDrawStatus::NO_FEEDBACK) {
                    Feedback::UNDERLINE
                } else {
                    feedbacks.get(i).copied().unwrap_or(Feedback::UNDERLINE)
                }
            })
            .collect();
        self.chars.splice(first..end, new);
        self.feedback.splice(first..end, new_feedback);
        self.caret = Self::caret_from(caret, &self.chars, &self.feedback);
    }

    /// Fcitx5 reports caret 0 for every draw and marks the text before its
    /// cursor with REVERSE feedback. A caret of 0 is read that way when a
    /// leading REVERSE run ends inside the text; with no such run the caret
    /// stays at the end, as before this patch.
    fn caret_from(caret: i32, chars: &[char], feedback: &[Feedback]) -> usize {
        let len = chars.len();
        let caret = usize::try_from(caret).unwrap_or(0).min(len);
        if caret != 0 || len == 0 {
            return caret;
        }
        let run = feedback
            .iter()
            .take_while(|f| f.contains(Feedback::REVERSE))
            .count();
        if run > 0 && run < len { run } else { len }
    }

    /// Moves the caret as a PreeditCaret request asks; returns the new
    /// position.
    pub(crate) fn move_caret(&mut self, position: i32, direction: CaretDirection) -> usize {
        let len = self.chars.len();
        self.caret = match direction {
            CaretDirection::AbsolutePosition => usize::try_from(position).unwrap_or(0).min(len),
            CaretDirection::ForwardChar => (self.caret + 1).min(len),
            CaretDirection::BackwardChar => self.caret.saturating_sub(1),
            CaretDirection::LineStart => 0,
            CaretDirection::LineEnd => len,
            _ => self.caret,
        };
        self.caret
    }

    pub(crate) fn clear(&mut self) {
        self.chars.clear();
        self.feedback.clear();
        self.caret = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub(crate) fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// The caret in UTF-16 code units of [`Self::text`].
    pub(crate) fn caret_utf16(&self) -> usize {
        self.chars[..self.caret].iter().map(|c| c.len_utf16()).sum()
    }
}

/// IBus 1.5.29 in its default synchronous mode drops the "hide preedit"
/// signal an engine sends while it handles a key, so an Escape that cancels
/// a composition reaches the client as nothing at all. Fixed in IBus
/// 1.5.32. When an Escape press went to IBus during a composition and the
/// next thing IBus sends back is that Escape's release, with no draw,
/// commit or done in between, the composition ended without a word.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscapeWatch {
    #[default]
    Idle,
    /// An Escape press (this keycode) went to the input method while the
    /// preedit was not empty.
    Pressed(xproto::Keycode),
}

pub struct XimHandler {
    pub im_id: u16,
    pub ic_id: u16,
    pub connected: bool,
    pub window: xproto::Window,
    pub last_callback_event: Option<XimCallbackEvent>,
    pub(crate) preedit: PreeditBuffer,
    pub(crate) escape: EscapeWatch,
    /// Whether the input method is IBus (`XMODIFIERS` names `@im=ibus`).
    pub(crate) is_ibus: bool,
}

impl XimHandler {
    pub fn new() -> Self {
        let is_ibus = std::env::var("XMODIFIERS")
            .map(|m| m.split('@').any(|part| part.trim() == "im=ibus"))
            .unwrap_or(false);
        Self {
            im_id: Default::default(),
            ic_id: Default::default(),
            connected: false,
            window: Default::default(),
            last_callback_event: None,
            preedit: PreeditBuffer::default(),
            escape: EscapeWatch::Idle,
            is_ibus,
        }
    }

    fn preedit_event(&self) -> XimCallbackEvent {
        let caret = (!self.preedit.is_empty()).then(|| self.preedit.caret_utf16());
        XimCallbackEvent::XimPreeditEvent(self.window, self.preedit.text(), caret)
    }

    /// An Escape press (`keycode`) is about to go to the input method.
    pub(crate) fn escape_sent(&mut self, keycode: xproto::Keycode) {
        if self.is_ibus && !self.preedit.is_empty() {
            self.escape = EscapeWatch::Pressed(keycode);
        }
    }

    /// A key release came back from the input method. When it is the
    /// release of the Escape press it consumed, with nothing drawn since,
    /// the composition is over: clears the preedit and returns true.
    pub(crate) fn escape_released(&mut self, keycode: xproto::Keycode) -> bool {
        let EscapeWatch::Pressed(pressed) = self.escape else {
            return false;
        };
        self.escape_reset();
        if keycode != pressed || self.preedit.is_empty() {
            return false;
        }
        self.preedit.clear();
        true
    }

    /// Forgets a pending Escape (focus change, reset, any other key).
    pub(crate) fn escape_reset(&mut self) {
        self.escape = EscapeWatch::Idle;
    }
}

impl<C: Client<XEvent = xproto::KeyPressEvent>> ClientHandler<C> for XimHandler {
    fn handle_connect(&mut self, client: &mut C) -> Result<(), ClientError> {
        client.open("C")
    }

    fn handle_open(&mut self, client: &mut C, input_method_id: u16) -> Result<(), ClientError> {
        self.im_id = input_method_id;

        client.get_im_values(input_method_id, &[AttributeName::QueryInputStyle])
    }

    fn handle_get_im_values(
        &mut self,
        client: &mut C,
        input_method_id: u16,
        _attributes: AHashMap<AttributeName, Vec<u8>>,
    ) -> Result<(), ClientError> {
        let ic_attributes = client
            .build_ic_attributes()
            .push(AttributeName::InputStyle, InputStyle::PREEDIT_CALLBACKS)
            .push(AttributeName::ClientWindow, self.window)
            .push(AttributeName::FocusWindow, self.window)
            .build();
        client.create_ic(input_method_id, ic_attributes)
    }

    fn handle_create_ic(
        &mut self,
        _client: &mut C,
        _input_method_id: u16,
        input_context_id: u16,
    ) -> Result<(), ClientError> {
        self.connected = true;
        self.ic_id = input_context_id;
        Ok(())
    }

    fn handle_commit(
        &mut self,
        _client: &mut C,
        _input_method_id: u16,
        _input_context_id: u16,
        text: &str,
    ) -> Result<(), ClientError> {
        self.preedit.clear();
        self.escape_reset();
        self.last_callback_event = Some(XimCallbackEvent::XimCommitEvent(
            self.window,
            String::from(text),
        ));
        Ok(())
    }

    fn handle_forward_event(
        &mut self,
        client: &mut C,
        input_method_id: u16,
        input_context_id: u16,
        _flag: xim::ForwardEventFlag,
        xev: C::XEvent,
    ) -> Result<(), ClientError> {
        match xev.response_type {
            x11rb::protocol::xproto::KEY_PRESS_EVENT => {
                self.escape_reset();
                self.last_callback_event = Some(XimCallbackEvent::XimXEvent(Event::KeyPress(xev)));
            }
            x11rb::protocol::xproto::KEY_RELEASE_EVENT => {
                if self.escape_released(xev.detail) {
                    self.last_callback_event = Some(self.preedit_event());
                    // Tell the input method too, so it drops what it may
                    // still hold and both sides agree the composition ended.
                    return client.reset_ic(input_method_id, input_context_id);
                }
                self.last_callback_event =
                    Some(XimCallbackEvent::XimXEvent(Event::KeyRelease(xev)));
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_close(&mut self, client: &mut C, _input_method_id: u16) -> Result<(), ClientError> {
        client.disconnect()
    }

    fn handle_preedit_draw(
        &mut self,
        _client: &mut C,
        _input_method_id: u16,
        _input_context_id: u16,
        caret: i32,
        chg_first: i32,
        chg_len: i32,
        status: xim::PreeditDrawStatus,
        preedit_string: &str,
        feedbacks: Vec<xim::Feedback>,
    ) -> Result<(), ClientError> {
        self.escape_reset();
        self.preedit
            .draw(caret, chg_first, chg_len, status, preedit_string, &feedbacks);
        self.last_callback_event = Some(self.preedit_event());
        Ok(())
    }

    fn handle_preedit_caret(
        &mut self,
        _client: &mut C,
        _input_method_id: u16,
        _input_context_id: u16,
        position: &mut i32,
        direction: CaretDirection,
        _style: CaretStyle,
    ) -> Result<(), ClientError> {
        self.escape_reset();
        let caret = self.preedit.move_caret(*position, direction);
        *position = i32::try_from(caret).unwrap_or(i32::MAX);
        if !self.preedit.is_empty() {
            self.last_callback_event = Some(self.preedit_event());
        }
        Ok(())
    }

    fn handle_preedit_done(
        &mut self,
        _client: &mut C,
        _input_method_id: u16,
        _input_context_id: u16,
    ) -> Result<(), ClientError> {
        self.escape_reset();
        if !self.preedit.is_empty() {
            self.preedit.clear();
            self.last_callback_event = Some(self.preedit_event());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(b: &mut PreeditBuffer, caret: i32, first: i32, len: i32, text: &str, fb: &[Feedback]) {
        b.draw(caret, first, len, PreeditDrawStatus::empty(), text, fb);
    }

    #[test]
    fn a_full_redraw_replaces_the_preedit() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 1, 0, 0, "你", &[]);
        draw(&mut b, 2, 0, 1, "你好", &[]);
        assert_eq!(b.text(), "你好");
        assert_eq!(b.caret_utf16(), 2);
    }

    #[test]
    fn a_delta_changes_only_its_range() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 3, 0, 0, "abc", &[]);
        draw(&mut b, 2, 1, 1, "XY", &[]);
        assert_eq!(b.text(), "aXYc");
        assert_eq!(b.caret_utf16(), 2);
    }

    #[test]
    fn out_of_range_deltas_are_clamped() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 99, 7, 50, "ab", &[]);
        assert_eq!(b.text(), "ab");
        assert_eq!(b.caret_utf16(), 2);
        draw(&mut b, -4, -1, -1, "", &[]);
        assert_eq!(b.text(), "ab");
    }

    #[test]
    fn feedback_only_draws_keep_the_text() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 3, 0, 0, "abc", &[]);
        b.draw(
            0,
            0,
            2,
            PreeditDrawStatus::NO_STRING,
            "",
            &[Feedback::REVERSE, Feedback::REVERSE],
        );
        assert_eq!(b.text(), "abc");
        assert_eq!(b.caret_utf16(), 2);
    }

    #[test]
    fn no_string_erases_the_range() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 2, 0, 0, "ab", &[]);
        b.draw(0, 0, 2, PreeditDrawStatus::NO_STRING, "", &[]);
        assert!(b.is_empty());
    }

    #[test]
    fn caret_zero_with_a_leading_reverse_run_sits_after_the_run() {
        let r = Feedback::REVERSE | Feedback::UNDERLINE;
        let u = Feedback::UNDERLINE;
        let mut b = PreeditBuffer::default();
        draw(&mut b, 0, 0, 0, "zhong guo", &[r, r, r, r, r, r, r, u, u]);
        assert_eq!(b.caret_utf16(), 7);
        // All reversed (a converted segment): the caret is at the end.
        draw(&mut b, 0, 0, 9, "中国", &[r, r]);
        assert_eq!(b.caret_utf16(), 2);
        // No reverse at all: the end, as before.
        draw(&mut b, 0, 0, 2, "zhong", &[u; 5]);
        assert_eq!(b.caret_utf16(), 5);
    }

    fn ibus_with_preedit() -> XimHandler {
        let mut h = XimHandler::new();
        h.is_ibus = true;
        h.preedit.draw(2, 0, 0, PreeditDrawStatus::empty(), "你好", &[]);
        h
    }

    #[test]
    fn a_swallowed_escape_ends_the_composition() {
        let mut h = ibus_with_preedit();
        h.escape_sent(9);
        assert!(h.escape_released(9));
        assert!(h.preedit.is_empty());
    }

    #[test]
    fn a_redraw_after_escape_keeps_the_composition() {
        // Mozc: Escape turns a conversion back into kana and redraws.
        let mut h = ibus_with_preedit();
        h.escape_sent(9);
        h.escape_reset(); // what every draw, commit and done does
        h.preedit.draw(4, 0, 2, PreeditDrawStatus::empty(), "にほんご", &[]);
        assert!(!h.escape_released(9));
        assert_eq!(h.preedit.text(), "にほんご");
    }

    #[test]
    fn only_the_escape_release_counts() {
        let mut h = ibus_with_preedit();
        h.escape_sent(9);
        assert!(!h.escape_released(38));
        // The watch is spent: the Escape release after another key does nothing.
        assert!(!h.escape_released(9));
        assert_eq!(h.preedit.text(), "你好");
    }

    #[test]
    fn other_input_methods_are_never_watched() {
        let mut h = ibus_with_preedit();
        h.is_ibus = false;
        h.escape_sent(9);
        assert!(!h.escape_released(9));
        assert_eq!(h.preedit.text(), "你好");
    }

    #[test]
    fn caret_counts_utf16_units() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 1, 0, 0, "😀a", &[]);
        assert_eq!(b.caret_utf16(), 2);
    }

    #[test]
    fn preedit_caret_requests_move_the_caret() {
        let mut b = PreeditBuffer::default();
        draw(&mut b, 3, 0, 0, "abc", &[]);
        assert_eq!(b.move_caret(0, CaretDirection::BackwardChar), 2);
        assert_eq!(b.move_caret(1, CaretDirection::AbsolutePosition), 1);
        assert_eq!(b.move_caret(0, CaretDirection::LineEnd), 3);
        assert_eq!(b.move_caret(0, CaretDirection::ForwardChar), 3);
        assert_eq!(b.move_caret(9, CaretDirection::AbsolutePosition), 3);
    }
}
