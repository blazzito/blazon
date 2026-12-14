#![windows_subsystem = "windows"]

mod bar;
mod blur;
mod catalog;
mod claude;
mod clock;
mod corners;
mod docking;
mod events;
mod groups;
mod guard;
mod habits;
mod icons;
mod indicator;
mod launcher;
mod memo;
mod menu;
mod modules;
mod notch;
mod panel;
mod preview;
mod render;
mod settings;
mod shell;
mod state;
mod surface;
mod theme;
mod update;
mod widgets;
mod window;
mod worker;

use anyhow::{Result, bail};
use windows::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Ole::OleInitialize, Threading::CreateMutexW},
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, CreateWindowExW, DispatchMessageW, FindWindowW,
                GetMessageW, GetWindowThreadProcessId, IDC_ARROW, LoadCursorW, MSG, PostMessageW,
                RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WM_CLOSE, WNDCLASSW, WS_POPUP,
            },
        },
    },
    core::{PCWSTR, w},
};

use shell::Shell;

pub const BAR_CLASS: PCWSTR = w!("BlazonBar");
/// Piezas decorativas, que no atienden nada.
pub const CORNER_CLASS: PCWSTR = w!("BlazonCorner");
pub const LAUNCHER_CLASS: PCWSTR = w!("BlazonLauncher");
pub const PANEL_CLASS: PCWSTR = w!("BlazonPanel");
pub const WIDGET_CLASS: PCWSTR = w!("BlazonWidget");
pub const SETTINGS_CLASS: PCWSTR = w!("BlazonSettings");
pub const INDICATOR_CLASS: PCWSTR = w!("BlazonIndicator");
pub const PREVIEW_CLASS: PCWSTR = w!("BlazonPreview");
pub const NOTCH_CLASS: PCWSTR = w!("BlazonNotch");
pub const GROUP_CLASS: PCWSTR = w!("BlazonGroup");
pub const CONTROLLER_CLASS: PCWSTR = w!("BlazonShell");

fn main() {
    if let Err(error) = run() {
        log(&format!("{error:#}"));
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => run_shell(),
        [guard::FLAG, pid] => {
            guard::run(pid.parse()?);
            Ok(())
        }
        // SAFETY: Busca la ventana de control y le pide que cierre.
        ["--quit"] => unsafe {
            let controller = FindWindowW(CONTROLLER_CLASS, None)?;
            PostMessageW(Some(controller), WM_CLOSE, WPARAM(0), LPARAM(0))?;
            Ok(())
        },
        // Para abrirlo desde otro programa o con un atajo ajeno.
        // SAFETY: Como `--quit`. Además cede al shell el permiso de pasar a
        // primer plano.
        ["--launcher"] => unsafe {
            let controller = FindWindowW(CONTROLLER_CLASS, None)?;
            let mut shell = 0;
            GetWindowThreadProcessId(controller, Some(&mut shell));
            let _ = AllowSetForegroundWindow(shell);
            PostMessageW(Some(controller), events::WM_LAUNCHER, WPARAM(0), LPARAM(0))?;
            Ok(())
        },
        [claude::hook::FLAG] => {
            claude::hook::run();
            Ok(())
        }
        // Lo usa el desinstalador: quita lo que apunta a Blazon fuera de su carpeta.
        ["--forget"] => {
            let _ = blazon_win::startup::set(false);
            if claude::connect::is_connected() {
                claude::connect::set(false)?;
            }
            Ok(())
        }
        ["--restore"] => {
            guard::restore();
            Ok(())
        }
        _ => bail!("uso: blazon [--launcher | --quit | --restore]"),
    }
}

fn run_shell() -> Result<()> {
    // SAFETY: Preparación del proceso antes de crear ninguna barra.
    let (instance, controller) = unsafe {
        // El mutex no se cierra: dura lo que el proceso.
        let _ = CreateMutexW(None, true, w!("Local\\Blazon.Shell"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        // Inicia COM y, además, el arrastre de archivos.
        OleInitialize(None)?;
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        register(instance, BAR_CLASS, events::bar_proc)?;
        register(instance, CORNER_CLASS, events::corner_proc)?;
        register(instance, LAUNCHER_CLASS, events::popup_proc)?;
        register(instance, PANEL_CLASS, events::popup_proc)?;
        register(instance, WIDGET_CLASS, events::widget_proc)?;
        register(instance, GROUP_CLASS, events::widget_proc)?;
        register(instance, NOTCH_CLASS, events::widget_proc)?;
        register(instance, PREVIEW_CLASS, events::widget_proc)?;
        register(instance, SETTINGS_CLASS, events::settings_proc)?;
        register(instance, INDICATOR_CLASS, events::popup_proc)?;
        register(instance, CONTROLLER_CLASS, events::controller_proc)?;
        // Invisible, pero de nivel superior: las ventanas que son solo de
        // mensajes no reciben los avisos que Windows difunde a todas.
        let controller = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CONTROLLER_CLASS,
            w!("Blazon"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        events::listen(controller);
        (instance, controller)
    };
    guard::spawn()?;
    let mut shell = Shell::new(instance, controller)?;

    let mut message = MSG::default();
    // SAFETY: Bucle de mensajes estándar; duerme mientras no llega ninguno.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: GetMessageW acaba de rellenar `message`.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let events = events::take();
        if events.is_empty() {
            continue;
        }
        if let Err(error) = shell.handle(events) {
            log(&format!("se recrea el dibujo: {error:#}"));
            shell.recover()?;
        }
    }
    Ok(())
}

type WindowProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// `class` y `proc` deben ser válidos durante todo el proceso.
unsafe fn register(instance: HINSTANCE, class: PCWSTR, proc: WindowProc) -> Result<()> {
    // SAFETY: Lo garantiza quien llama.
    let atom = unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        })
    };
    if atom == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok(())
}

/// Añade una línea a `%LOCALAPPDATA%\Blazon\blazon.log`.
pub fn log(line: &str) {
    use std::io::Write;
    let folder = blazon_win::data_folder();
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("blazon.log"))
    {
        let _ = writeln!(file, "{line}");
    }
}
