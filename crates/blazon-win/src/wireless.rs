//! Wi-Fi y Bluetooth. Como en `media`, se usa desde un hilo aparte.

use std::{cmp::Reverse, ptr};

use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
        Radios::{Radio, RadioAccessStatus, RadioKind, RadioState},
    },
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS, HANDLE, WIN32_ERROR},
        NetworkManagement::WiFi::{
            WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_LIST,
            WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST, WlanCloseHandle, WlanConnect,
            WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
            WlanOpenHandle, WlanScan, dot11_BSS_type_any, wlan_connection_mode_profile,
        },
    },
    core::{GUID, HSTRING, PCWSTR, Result},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wireless {
    /// `None` si no hay adaptador.
    pub wifi: Option<Wifi>,
    pub bluetooth: Option<Bluetooth>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub on: bool,
    /// De la señal más fuerte a la más débil, y primero la conectada.
    pub networks: Vec<Network>,
    /// Windows exige permiso de ubicación para ver las redes.
    pub denied: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    /// De 0 a 100.
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    /// Windows ya sabe conectarse. Si no, hay que pedir la contraseña.
    pub profile: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub on: bool,
    /// Emparejados, primero los conectados.
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
}

pub fn read() -> Wireless {
    Wireless {
        wifi: radio(RadioKind::WiFi).map(|on| {
            let found = if on { networks() } else { Ok(Vec::new()) };
            Wifi {
                on,
                denied: found == Err(ERROR_ACCESS_DENIED),
                networks: found.unwrap_or_default(),
            }
        }),
        bluetooth: radio(RadioKind::Bluetooth).map(|on| Bluetooth {
            on,
            devices: if on {
                devices().unwrap_or_default()
            } else {
                Vec::new()
            },
        }),
    }
}

pub fn set_wifi(on: bool) {
    let _ = set_radio(RadioKind::WiFi, on);
}

pub fn set_bluetooth(on: bool) {
    let _ = set_radio(RadioKind::Bluetooth, on);
}

/// Pide buscar redes; tardan unos segundos en aparecer.
pub fn scan() {
    let _ = with_interface(|client, interface| {
        // SAFETY: El cliente está abierto y el identificador es local.
        unsafe { WIN32_ERROR(WlanScan(client, interface, None, None, None)) }
    });
}

/// `profile` es el de [`Network::profile`].
pub fn connect(profile: &str) {
    let name = HSTRING::from(profile);
    let request = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: PCWSTR(name.as_ptr()),
        dot11BssType: dot11_BSS_type_any,
        ..Default::default()
    };
    let _ = with_interface(|client, interface| {
        // SAFETY: La petición y su texto viven durante la llamada.
        unsafe { WIN32_ERROR(WlanConnect(client, interface, &request, None)) }
    });
}

pub fn disconnect() {
    let _ = with_interface(|client, interface| {
        // SAFETY: Igual que en `scan`.
        unsafe { WIN32_ERROR(WlanDisconnect(client, interface, None)) }
    });
}

fn find_radio(kind: RadioKind) -> Result<Option<Radio>> {
    let radios = Radio::GetRadiosAsync()?.join()?;
    Ok(radios
        .into_iter()
        .find(|radio| radio.Kind().is_ok_and(|found| found == kind)))
}

/// Si está encendida; `None` si no existe.
fn radio(kind: RadioKind) -> Option<bool> {
    let state = find_radio(kind).ok()??.State().ok()?;
    Some(state == RadioState::On)
}

fn set_radio(kind: RadioKind, on: bool) -> Result<()> {
    if Radio::RequestAccessAsync()?.join()? == RadioAccessStatus::Allowed
        && let Some(radio) = find_radio(kind)?
    {
        let state = if on { RadioState::On } else { RadioState::Off };
        radio.SetStateAsync(state)?.join()?;
    }
    Ok(())
}

fn devices() -> Result<Vec<Device>> {
    let mut found: Vec<Device> = Vec::new();
    let mut add = |name: String, status: Result<BluetoothConnectionStatus>| {
        let connected = status.is_ok_and(|status| status == BluetoothConnectionStatus::Connected);
        // Algunos aparecen dos veces, por Bluetooth clásico y de bajo consumo.
        if let Some(known) = found.iter_mut().find(|known| known.name == name) {
            known.connected |= connected;
        } else if !name.is_empty() {
            found.push(Device { name, connected });
        }
    };
    let classic = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
    for info in DeviceInformation::FindAllAsyncAqsFilter(&classic)?.join()? {
        let device = BluetoothDevice::FromIdAsync(&info.Id()?)?.join();
        let status = device.and_then(|device| device.ConnectionStatus());
        add(info.Name()?.to_string_lossy(), status);
    }
    let low_energy = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?;
    for info in DeviceInformation::FindAllAsyncAqsFilter(&low_energy)?.join()? {
        let device = BluetoothLEDevice::FromIdAsync(&info.Id()?)?.join();
        let status = device.and_then(|device| device.ConnectionStatus());
        add(info.Name()?.to_string_lossy(), status);
    }
    found.sort_by_cached_key(|device| (!device.connected, device.name.to_lowercase()));
    Ok(found)
}

fn networks() -> std::result::Result<Vec<Network>, WIN32_ERROR> {
    let mut found: Vec<Network> = Vec::new();
    with_interface(|client, interface| {
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = ptr::null_mut();
        // SAFETY: Si tiene éxito, la lista tiene `dwNumberOfItems` elementos; se
        // copia lo necesario y se libera aquí.
        unsafe {
            let error = WlanGetAvailableNetworkList(client, interface, 0, None, &mut list);
            if error != ERROR_SUCCESS.0 {
                return WIN32_ERROR(error);
            }
            let items = std::slice::from_raw_parts(
                (&raw const (*list).Network).cast::<WLAN_AVAILABLE_NETWORK>(),
                (*list).dwNumberOfItems as usize,
            );
            for item in items {
                add_network(&mut found, item);
            }
            WlanFreeMemory(list.cast());
        }
        ERROR_SUCCESS
    })?;
    found.sort_by_key(|network| (!network.connected, Reverse(network.signal)));
    Ok(found)
}

/// Una red con perfil llega dos veces: con él y sin él.
fn add_network(found: &mut Vec<Network>, item: &WLAN_AVAILABLE_NETWORK) {
    let length = (item.dot11Ssid.uSSIDLength as usize).min(item.dot11Ssid.ucSSID.len());
    let name = String::from_utf8_lossy(&item.dot11Ssid.ucSSID[..length]).into_owned();
    let profile = String::from_utf16_lossy(&item.strProfileName);
    let profile = profile.trim_end_matches('\0');
    let network = Network {
        signal: item.wlanSignalQuality,
        secured: item.bSecurityEnabled.as_bool(),
        connected: item.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
        profile: (!profile.is_empty()).then(|| profile.to_owned()),
        name,
    };
    if network.name.is_empty() {
        return;
    }
    match found.iter_mut().find(|known| known.name == network.name) {
        Some(known) if known.profile.is_none() => *known = network,
        Some(_) => {}
        None => found.push(network),
    }
}

/// Primer adaptador Wi-Fi.
fn with_interface(
    use_it: impl FnOnce(HANDLE, *const GUID) -> WIN32_ERROR,
) -> std::result::Result<(), WIN32_ERROR> {
    let check = |error: WIN32_ERROR| {
        if error == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(error)
        }
    };
    let (mut client, mut version) = (HANDLE::default(), 0);
    // SAFETY: El cliente y la lista se cierran en todos los caminos.
    unsafe {
        check(WIN32_ERROR(WlanOpenHandle(
            2,
            None,
            &mut version,
            &mut client,
        )))?;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = ptr::null_mut();
        let mut result = check(WIN32_ERROR(WlanEnumInterfaces(client, None, &mut list)));
        if result.is_ok() {
            if (*list).dwNumberOfItems > 0 {
                let interface = &raw const (*list).InterfaceInfo[0].InterfaceGuid;
                result = check(use_it(client, interface));
            }
            WlanFreeMemory(list.cast());
        }
        WlanCloseHandle(client, None);
        result
    }
}
