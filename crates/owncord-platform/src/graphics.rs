//! The graphics cards of this PC (D-284), for the card the app draws and
//! plays video with. Windows only: elsewhere the list is empty and the
//! system's own choice stands.
//!
//! A card's LUID changes with every start of Windows, so a card is kept by
//! [`GraphicsCard::id`] and its LUID is read again at each start. After
//! J3vb/OwnCord `Client/src-tauri/src/gpu_adapter.rs` (AGPL-3.0).

/// What Windows calls a card until it starts again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardLuid {
    /// The high half.
    pub high: i32,
    /// The low half.
    pub low: u32,
}

/// A graphics card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsCard {
    /// Vendor, model and name: the same after a restart. Two identical
    /// cards have the same one.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its handle now.
    pub luid: CardLuid,
}

/// The cards, the fastest first as Windows sees it, each id once. May take
/// some tens of milliseconds.
#[must_use]
pub fn cards() -> Vec<GraphicsCard> {
    #[cfg(windows)]
    {
        let mut cards = dxgi::cards().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the graphics cards were not listed");
            Vec::new()
        });
        let mut seen = std::collections::HashSet::new();
        cards.retain(|c| seen.insert(c.id.clone()));
        cards
    }
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(windows)]
mod dxgi {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        IDXGIAdapter1, IDXGIFactory6,
    };

    use super::{CardLuid, GraphicsCard};

    /// Microsoft, the maker of the software card.
    const SOFTWARE_VENDOR: u32 = 0x1414;

    pub(super) fn cards() -> windows::core::Result<Vec<GraphicsCard>> {
        // SAFETY: a plain COM constructor; the factory is owned here.
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }?;
        let mut cards = Vec::new();
        for n in 0.. {
            // SAFETY: a call on a live factory; it fails past the last card.
            let adapter: Result<IDXGIAdapter1, _> = unsafe {
                factory.EnumAdapterByGpuPreference(n, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            };
            let Ok(adapter) = adapter else {
                break;
            };
            // SAFETY: only writes the description it returns.
            let Ok(about) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let software = DXGI_ADAPTER_FLAG_SOFTWARE.0.cast_unsigned();
            if about.Flags & software != 0 || about.VendorId == SOFTWARE_VENDOR {
                continue;
            }
            let text = &about.Description;
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            let name = String::from_utf16_lossy(text.get(..end).unwrap_or(text));
            cards.push(GraphicsCard {
                id: format!("{:04x}:{:04x}:{name}", about.VendorId, about.DeviceId),
                name,
                luid: CardLuid {
                    high: about.AdapterLuid.HighPart,
                    low: about.AdapterLuid.LowPart,
                },
            });
        }
        Ok(cards)
    }
}
