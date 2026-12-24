//! Listing the cards through DXGI.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/gpu_adapter.rs`.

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
        let adapter: Result<IDXGIAdapter1, _> =
            unsafe { factory.EnumAdapterByGpuPreference(n, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) };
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
