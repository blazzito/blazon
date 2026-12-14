//! Mover ventanas de otros programas entre escritorios virtuales.

// Los métodos llevan el nombre que les da Windows.
#![allow(non_snake_case)]

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND},
        System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
        UI::Shell::Common::IObjectArray,
    },
    core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, Ref, Result, interface},
};

/// Lleva la ventana de cualquier programa a ese escritorio, sin ir a él.
///
/// Windows solo deja mover las propias con su API pública: esta es la interna
/// de Explorer. Si una versión la cambia, cambia también su identificador, y
/// entonces falla sin llegar a llamar a nada.
pub fn move_window(hwnd: HWND, index: usize) -> Result<()> {
    // SAFETY: COM ya está iniciado en este hilo. Cada interfaz se pide por su
    // identificador, que fija el orden de sus métodos.
    unsafe {
        let shell: IServiceProvider =
            CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)?;
        let views: IApplicationViewCollection =
            shell.QueryService(&IApplicationViewCollection::IID)?;
        let manager: IVirtualDesktopManagerInternal = shell.QueryService(&DESKTOP_MANAGER)?;
        let mut view = None;
        views.GetViewForHwnd(hwnd, &mut view).ok()?;
        let view = view.ok_or(E_FAIL)?;
        let mut desktops = None;
        manager.GetDesktops(&mut desktops).ok()?;
        let desktops = desktops.ok_or(E_FAIL)?;
        let desktop: IVirtualDesktop = desktops.GetAt(index as u32)?;
        manager.MoveViewToDesktop(&view, &desktop).ok()
    }
}

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
const DESKTOP_MANAGER: GUID = GUID::from_u128(0xc5e0cdca_7b6e_41b2_9fc4_d93975cc467b);

// Solo se declaran los métodos que hacen falta y los que van antes de ellos.
#[interface("1841c6d7-4f9d-42c0-af41-8747538f10e5")]
unsafe trait IApplicationViewCollection: IUnknown {
    fn GetViews(&self, views: *mut *mut c_void) -> HRESULT;
    fn GetViewsByZOrder(&self, views: *mut *mut c_void) -> HRESULT;
    fn GetViewsByAppUserModelId(&self, id: PCWSTR, views: *mut *mut c_void) -> HRESULT;
    fn GetViewForHwnd(&self, hwnd: HWND, view: *mut Option<IUnknown>) -> HRESULT;
}

#[interface("53f5ca0b-158f-4124-900c-057158060b27")]
unsafe trait IVirtualDesktopManagerInternal: IUnknown {
    fn GetCount(&self, count: *mut u32) -> HRESULT;
    fn MoveViewToDesktop(&self, view: Ref<IUnknown>, desktop: Ref<IVirtualDesktop>) -> HRESULT;
    fn CanViewMoveDesktops(&self, view: Ref<IUnknown>, can: *mut i32) -> HRESULT;
    fn GetCurrentDesktop(&self, desktop: *mut *mut c_void) -> HRESULT;
    fn GetDesktops(&self, desktops: *mut Option<IObjectArray>) -> HRESULT;
}

#[interface("3f07f4be-b107-441a-af0f-39d82529072c")]
unsafe trait IVirtualDesktop: IUnknown {}
