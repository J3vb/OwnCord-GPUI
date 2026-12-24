//! The name of a sound device.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use cpal::DeviceDescription;

/// The name in what `describe` gives. cpal panics when Windows does not open
/// the properties of a device (0.18.2), as it may for one that is just being
/// unplugged: such a device has no name, and the thread that plays the call
/// goes on.
pub(super) fn device_name(
    describe: impl FnOnce() -> Result<DeviceDescription, cpal::Error>,
) -> Option<Arc<str>> {
    let described = catch_unwind(AssertUnwindSafe(describe)).ok()?;
    described.ok().map(|d| Arc::from(d.name()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_that_breaks_off_while_it_is_asked_has_no_name() {
        let headset = || Ok(cpal::DeviceDescriptionBuilder::new("Headset").build());
        assert_eq!(device_name(headset).as_deref(), Some("Headset"));
        let gone = || Err(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        assert_eq!(device_name(gone), None);
        assert_eq!(
            device_name(|| panic!("could not open property store")),
            None
        );
    }
}
