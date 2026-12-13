//! Volumen del dispositivo de salida predeterminado.

use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole,
            Endpoints::{
                IAudioEndpointVolume, IAudioEndpointVolumeCallback,
                IAudioEndpointVolumeCallback_Impl,
            },
            IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
            MMDeviceEnumerator, eConsole, eRender,
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::{PCWSTR, Result, implement},
};

use crate::signal::Signal;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// De 0 a 100.
    pub percent: u32,
    pub muted: bool,
}

pub struct Volume {
    enumerator: IMMDeviceEnumerator,
    devices: IMMNotificationClient,
    changes: IAudioEndpointVolumeCallback,
    endpoint: Option<IAudioEndpointVolume>,
}

impl Volume {
    /// `level` avisa de cambios de volumen; `device`, de que hay otro
    /// dispositivo predeterminado y hay que llamar a [`Volume::reconnect`].
    pub fn new(level: Signal, device: Signal) -> Result<Self> {
        // SAFETY: COM está iniciado en este hilo.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices: IMMNotificationClient = DeviceListener(device).into();
            enumerator.RegisterEndpointNotificationCallback(&devices)?;
            let mut volume = Self {
                enumerator,
                devices,
                changes: LevelListener(level).into(),
                endpoint: None,
            };
            volume.reconnect();
            Ok(volume)
        }
    }

    pub fn reconnect(&mut self) {
        self.disconnect();
        // SAFETY: Objetos COM válidos. Sin altavoces no hay dispositivo.
        self.endpoint = unsafe {
            self.enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
                .and_then(|endpoint| {
                    endpoint.RegisterControlChangeNotify(&self.changes)?;
                    Ok(endpoint)
                })
                .ok()
        };
    }

    pub fn level(&self) -> Option<Level> {
        let endpoint = self.endpoint.as_ref()?;
        // SAFETY: Objeto COM válido.
        unsafe {
            Some(Level {
                percent: (endpoint.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as u32,
                muted: endpoint.GetMute().ok()?.as_bool(),
            })
        }
    }

    /// Sube o baja el volumen `delta` puntos.
    pub fn change(&self, delta: i32) {
        if let Some(level) = self.level() {
            self.set((level.percent as i32 + delta).clamp(0, 100) as u32);
        }
    }

    /// Como Windows, quita el silencio.
    pub fn set(&self, percent: u32) {
        let (Some(endpoint), Some(level)) = (&self.endpoint, self.level()) else {
            return;
        };
        // SAFETY: Objeto COM válido.
        unsafe {
            let _ = endpoint
                .SetMasterVolumeLevelScalar(percent.min(100) as f32 / 100.0, std::ptr::null());
            if level.muted {
                let _ = endpoint.SetMute(false, std::ptr::null());
            }
        }
    }

    pub fn toggle_mute(&self) {
        if let (Some(endpoint), Some(level)) = (&self.endpoint, self.level()) {
            // SAFETY: Objeto COM válido.
            unsafe {
                let _ = endpoint.SetMute(!level.muted, std::ptr::null());
            }
        }
    }

    fn disconnect(&mut self) {
        if let Some(endpoint) = self.endpoint.take() {
            // SAFETY: Se registró en `reconnect`.
            unsafe {
                let _ = endpoint.UnregisterControlChangeNotify(&self.changes);
            }
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        self.disconnect();
        // SAFETY: Se registró en `new`.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.devices);
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct LevelListener(Signal);

impl IAudioEndpointVolumeCallback_Impl for LevelListener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.send();
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceListener(Signal);

impl IMMNotificationClient_Impl for DeviceListener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.0.send();
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
