//! Volumen de cada aplicación y elección del dispositivo de salida.

use std::ffi::c_void;

use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            AudioSessionStateExpired, DEVICE_STATE_ACTIVE, ERole, IAudioSessionControl2,
            IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume,
            MMDeviceEnumerator, eCommunications, eConsole, eMultimedia, eRender,
        },
        System::Com::{
            CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ,
            StructuredStorage::PropVariantToStringAlloc,
        },
    },
    core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, Result, interface},
};

use crate::{apps, tasks};

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppVolume {
    /// Identidad de la aplicación; vacía para los sonidos de Windows.
    pub app: String,
    pub name: String,
    pub percent: u32,
    pub muted: bool,
}

/// Una aplicación puede abrir varias sesiones: se ajustan todas a la vez.
#[derive(Default)]
pub struct Mixer(Vec<(AppVolume, Vec<ISimpleAudioVolume>)>);

impl Mixer {
    /// Las que usan ahora la salida predeterminada.
    pub fn read() -> Self {
        let mut mixer = Self::default();
        // Sin altavoces no hay sesiones.
        let _ = mixer.collect();
        mixer
            .0
            .sort_by_cached_key(|(app, _)| (app.app.is_empty(), app.name.to_lowercase()));
        mixer
    }

    pub fn apps(&self) -> Vec<AppVolume> {
        self.0.iter().map(|(app, _)| app.clone()).collect()
    }

    pub fn set(&mut self, app: &str, percent: u32) {
        self.each(app, |known, session| {
            known.percent = percent.min(100);
            known.muted = false;
            // SAFETY: Objetos COM válidos.
            unsafe {
                let _ = session.SetMasterVolume(percent.min(100) as f32 / 100.0, std::ptr::null());
                let _ = session.SetMute(false, std::ptr::null());
            }
        });
    }

    pub fn toggle_mute(&mut self, app: &str) {
        let muted = self
            .0
            .iter()
            .any(|(known, _)| known.app == app && known.muted);
        self.each(app, |known, session| {
            known.muted = !muted;
            // SAFETY: Objetos COM válidos.
            unsafe {
                let _ = session.SetMute(!muted, std::ptr::null());
            }
        });
    }

    fn each(&mut self, app: &str, change: impl Fn(&mut AppVolume, &ISimpleAudioVolume)) {
        for (known, sessions) in &mut self.0 {
            if known.app == app {
                sessions.iter().for_each(|session| change(known, session));
            }
        }
    }

    fn collect(&mut self) -> Result<()> {
        // SAFETY: COM está iniciado en este hilo y todos los objetos son locales.
        unsafe {
            let device = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for index in 0..sessions.GetCount()? {
                let control: IAudioSessionControl2 = sessions.GetSession(index)?.cast()?;
                if control.GetState()? == AudioSessionStateExpired {
                    continue;
                }
                let volume: ISimpleAudioVolume = control.cast()?;
                let app = if control.IsSystemSoundsSession() == HRESULT(0) {
                    String::new()
                } else {
                    // Un proceso protegido no deja saber cuál es.
                    let Some(app) = control.GetProcessId().ok().and_then(tasks::app_of) else {
                        continue;
                    };
                    app
                };
                if let Some((_, known)) = self.0.iter_mut().find(|(known, _)| known.app == app) {
                    known.push(volume);
                    continue;
                }
                let name = if app.is_empty() {
                    "Sonidos de Windows".into()
                } else {
                    apps::name(&app)
                };
                let entry = AppVolume {
                    app,
                    name,
                    percent: (volume.GetMasterVolume()? * 100.0).round() as u32,
                    muted: volume.GetMute()?.as_bool(),
                };
                self.0.push((entry, vec![volume]));
            }
        }
        Ok(())
    }
}

/// Salidas conectadas.
pub fn outputs() -> Vec<Output> {
    read_outputs().unwrap_or_default()
}

fn read_outputs() -> Result<Vec<Output>> {
    // SAFETY: Igual que en `Mixer::collect`.
    unsafe {
        let enumerator = enumerator()?;
        let current = id(&enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?)?;
        let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut found = Vec::new();
        for index in 0..devices.GetCount()? {
            let device = devices.Item(index)?;
            let id = id(&device)?;
            let store = device.OpenPropertyStore(STGM_READ)?;
            let name = PropVariantToStringAlloc(&store.GetValue(&PKEY_Device_FriendlyName)?)?;
            found.push(Output {
                current: id == current,
                id,
                name: name.to_string().unwrap_or_default(),
            });
            CoTaskMemFree(Some(name.0.cast()));
        }
        Ok(found)
    }
}

/// La hace predeterminada, también para las llamadas.
pub fn choose_output(id: &str) -> Result<()> {
    // SAFETY: La interfaz coincide con la de Windows y la cadena vive lo que
    // las llamadas.
    unsafe {
        let policy: IPolicyConfig = CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)?;
        let id = HSTRING::from(id);
        for role in [eConsole, eMultimedia, eCommunications] {
            policy
                .set_default_endpoint(PCWSTR(id.as_ptr()), role)
                .ok()?;
        }
    }
    Ok(())
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: COM está iniciado en este hilo.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

unsafe fn id(device: &IMMDevice) -> Result<String> {
    // SAFETY: La cadena se copia y se libera aquí.
    unsafe {
        let id = device.GetId()?;
        let copy = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(copy)
    }
}

/// Windows no documenta cómo elegir la salida. Esta interfaz es la de su panel
/// de sonido, sin cambios desde Windows 7.
const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

type Unused = *mut c_void;

#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn get_mix_format(&self, _a: PCWSTR, _b: Unused) -> HRESULT;
    fn get_device_format(&self, _a: PCWSTR, _b: i32, _c: Unused) -> HRESULT;
    fn reset_device_format(&self, _a: PCWSTR) -> HRESULT;
    fn set_device_format(&self, _a: PCWSTR, _b: Unused, _c: Unused) -> HRESULT;
    fn get_processing_period(&self, _a: PCWSTR, _b: i32, _c: Unused, _d: Unused) -> HRESULT;
    fn set_processing_period(&self, _a: PCWSTR, _b: Unused) -> HRESULT;
    fn get_share_mode(&self, _a: PCWSTR, _b: Unused) -> HRESULT;
    fn set_share_mode(&self, _a: PCWSTR, _b: Unused) -> HRESULT;
    fn get_property_value(&self, _a: PCWSTR, _b: Unused, _c: Unused) -> HRESULT;
    fn set_property_value(&self, _a: PCWSTR, _b: Unused, _c: Unused) -> HRESULT;
    fn set_default_endpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
}
