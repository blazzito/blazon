//! Estado de la conexión a la red.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::HANDLE,
    NetworkManagement::IpHelper::{
        GetBestInterface, GetIfEntry2, GetNetworkConnectivityHint, IF_TYPE_IEEE80211, MIB_IF_ROW2,
        NotifyNetworkConnectivityHintChange,
    },
    Networking::WinSock::{
        NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintConstrainedInternetAccess,
        NetworkConnectivityLevelHintInternetAccess,
    },
};

use crate::signal::Signal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Offline,
    Wifi,
    Wired,
}

pub fn read() -> Network {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    // SAFETY: Las estructuras son locales.
    unsafe {
        let online = GetNetworkConnectivityHint(&mut hint).is_ok()
            && [
                NetworkConnectivityLevelHintInternetAccess,
                NetworkConnectivityLevelHintConstrainedInternetAccess,
            ]
            .contains(&hint.ConnectivityLevel);
        if !online {
            return Network::Offline;
        }
        // Interfaz por la que saldría el tráfico a Internet. Solo consulta la
        // tabla de rutas: no envía nada.
        let anywhere = u32::from_ne_bytes([8, 8, 8, 8]);
        let mut row = MIB_IF_ROW2::default();
        let found = GetBestInterface(anywhere, &mut row.InterfaceIndex) == 0
            && GetIfEntry2(&mut row).is_ok();
        if found && row.Type == IF_TYPE_IEEE80211 {
            Network::Wifi
        } else {
            Network::Wired
        }
    }
}

pub fn watch(signal: Signal) {
    let context: *const Signal = Box::leak(Box::new(signal));
    let mut handle = HANDLE::default();
    // SAFETY: El contexto no se libera nunca, así que siempre es válido.
    unsafe {
        let _ = NotifyNetworkConnectivityHintChange(
            Some(changed),
            Some(context.cast()),
            false,
            &mut handle,
        );
    }
}

unsafe extern "system" fn changed(context: *const c_void, _: NL_NETWORK_CONNECTIVITY_HINT) {
    // SAFETY: Es el Signal de `watch`.
    unsafe { *context.cast::<Signal>() }.send();
}
