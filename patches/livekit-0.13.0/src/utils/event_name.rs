// Modified for OwnCord-GPUI: not in upstream. See patches/README.md.

use std::fmt::{self, Debug, Write};

/// The name of the kind of `event`, without what it holds.
pub fn event_name(event: &impl Debug) -> String {
    struct Name(String);

    impl Write for Name {
        /// Ends the writing at the first sign that is not part of a name.
        fn write_str(&mut self, text: &str) -> fmt::Result {
            for c in text.chars() {
                if !(c.is_alphanumeric() || c == '_') {
                    return Err(fmt::Error);
                }
                self.0.push(c);
            }
            Ok(())
        }
    }

    let mut name = Name(String::new());
    let _ = write!(name, "{event:?}");
    name.0
}

#[cfg(test)]
mod tests {
    use super::event_name;
    use livekit_protocol::signal_response::Message;

    #[derive(Debug)]
    enum Event {
        Plain,
        #[allow(dead_code)]
        Named {
            text: &'static str,
        },
    }

    #[test]
    fn an_event_is_named_without_what_it_holds() {
        assert_eq!(event_name(&Event::Plain), "Plain");
        assert_eq!(event_name(&Event::Named { text: "content" }), "Named");
        assert_eq!(event_name(&Box::new(Message::RefreshToken("content".into()))), "RefreshToken");
    }
}
