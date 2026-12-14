//! Cola de eventos del shell.
//!
//! Windows puede llamar a los procedimientos de ventana desde dentro de otras
//! API. Tocar el shell ahí lo haría reentrante, así que solo anotan lo que ha
//! pasado y el bucle principal lo atiende después.

use std::cell::{Cell, RefCell};

use blazon_core::scale;
use blazon_win::{signal::Signal, tray::OWN_BROADCAST};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Controls::WM_MOUSELEAVE,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            VIRTUAL_KEY, VK_CONTROL, VK_SHIFT,
        },
        Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED},
        WindowsAndMessaging::{
            DefWindowProcW, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
            EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
            EndMenu, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HTCAPTION,
            HTCLIENT, KillTimer, MA_NOACTIVATE, PostMessageW, PostQuitMessage,
            RegisterShellHookWindow, RegisterWindowMessageW, SPI_SETWORKAREA, SWP_NOACTIVATE,
            SWP_NOZORDER, SetTimer, SetWindowPos, WA_INACTIVE, WINDOWPOS, WINEVENT_OUTOFCONTEXT,
            WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED,
            WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN,
            WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
            WM_NCHITTEST, WM_NULL, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE,
            WM_SYSCOLORCHANGE, WM_TIMECHANGE, WM_TIMER, WM_WINDOWPOSCHANGING,
        },
    },
};
use windows::core::w;

use crate::{menu, settings, window};

/// Avisos de Explorer a una barra (`ABN_*`).
pub const WM_APPBAR: u32 = WM_APP;
/// Avisos de otros hilos; `wParam` es uno de los códigos de [`signal`].
const WM_SIGNAL: u32 = WM_APP + 1;
/// Pide abrir o cerrar el launcher.
pub const WM_LAUNCHER: u32 = WM_APP + 2;

/// Aviso de `SHELLHOOK`: una ventana parpadea para pedir atención.
const HSHELL_FLASH: u32 = 0x8006;

/// `MK_LBUTTON`: el botón izquierdo, en los mensajes del ratón.
const LEFT_HELD: usize = 0x0001;

const TIMER_CLOCK: usize = 1;
const TIMER_WINDOWS: usize = 2;
const TIMER_CONFIG: usize = 3;
const TIMER_HIDE: usize = 4;
const TIMER_APPEARANCE: usize = 5;
const TIMER_TICK: usize = 6;

/// Identificadores de los atajos de teclado.
pub const HOTKEY_LAUNCHER: i32 = 1;
pub const HOTKEY_WINDOWS_KEY: i32 = 2;
pub const HOTKEY_VOLUME_UP: i32 = 3;
pub const HOTKEY_VOLUME_DOWN: i32 = 4;
pub const HOTKEY_VOLUME_MUTE: i32 = 5;

/// Los cambios de ventanas y archivos llegan en ráfagas: se espera a que
/// terminen para atenderlas una sola vez.
const WINDOWS_SETTLE_MS: u32 = 30;
const CONFIG_SETTLE_MS: u32 = 120;
const APPEARANCE_SETTLE_MS: u32 = 300;
const HIDE_DELAY_MS: u32 = 400;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Clock,
    Displays,
    ExplorerRestarted,
    Windows,
    Flash(HWND),
    Desktops,
    Level,
    AudioDevice,
    Network,
    Config,
    Icons,
    /// Ha llegado la lista de aplicaciones.
    Apps,
    /// Iconos de la bandeja y avisos sobre las aplicaciones.
    Tray,
    Badges,
    /// Abrir o cerrar el launcher.
    Launcher,
    /// Una tecla de volumen, si Blazon las atiende.
    VolumeKey(VolumeKey),
    Text(char),
    Key(Key),
    /// Ha llegado una consulta de un panel.
    Panel,
    /// Lo mismo, para los widgets.
    WidgetData,
    /// Ha llegado lo que hay en el escritorio.
    Desktop,
    /// Se ha soltado algo arrastrado en un grupo.
    Dropped,
    /// El usuario ha cambiado qué iconos de la bandeja están siempre a la vista.
    Promoted,
    /// Claude ha contestado, o Claude Code pide algo.
    Claude,
    /// Se sabe si hay una versión nueva, o cómo va.
    Update,
    /// Ha llegado lo que suena, para el notch.
    Notch,
    /// Se arrastran o se sueltan archivos en el notch.
    Stowed,
    /// Se ha elegido un archivo, o se ha cancelado.
    Files,
    /// Toca refrescar o cerrar una ventana.
    Tick(HWND),
    /// Se ha pulsado el botón izquierdo, aún sin soltar.
    Press(HWND, i32, i32),
    /// Una ventana ha perdido el foco, o se le pide que se cierre.
    Dismiss(HWND),
    /// El usuario ha cogido la ventana de otro programa.
    Grabbed(HWND),
    /// La mueve.
    Carried(HWND),
    /// La suelta.
    Released(HWND),
    /// Ha cambiado algo del aspecto de Windows, como el fondo o el acento.
    Appearance,
    /// Explorer ha movido el espacio reservado de una barra.
    Place(HWND),
    Pointer(HWND, i32, i32),
    PointerLeft(HWND),
    /// El puntero se mueve sin el botón pulsado.
    Unheld(HWND),
    HideDue(HWND),
    Click(HWND, Button, i32, i32),
    /// Muescas de la rueda sobre una barra, en unidades de `WHEEL_DELTA`.
    Wheel(HWND, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Código `VK_*`.
    pub code: u16,
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeKey {
    Up,
    Down,
    Mute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// Avisos que llegan desde otros hilos.
#[derive(Clone, Copy)]
pub enum Source {
    Desktops = 1,
    Level,
    AudioDevice,
    Network,
    Config,
    Icons,
    Wallpaper,
    Seed,
    Apps,
    Tray,
    Badges,
    Panel,
    Widgets,
    Files,
    Desktop,
    Notch,
    Promoted,
    Claude,
    Update,
}

thread_local! {
    static QUEUE: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    /// Primera mitad de un carácter que ocupa dos mensajes, como un emoji.
    static SURROGATE: Cell<u16> = const { Cell::new(0) };
    /// Aviso de cada movimiento de la ventana que arrastra el usuario.
    static FOLLOWING: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    /// Lo mismo de la ventana activa: un juego puede ocupar la pantalla cuando
    /// ya lleva un rato abierto.
    static WATCHING: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static CONTROLLER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static MESSAGES: Cell<Registered> = const { Cell::new(Registered { explorer: 0, shell: 0 }) };
}

/// Mensajes cuyo número asigna Windows al arrancar.
#[derive(Clone, Copy)]
struct Registered {
    explorer: u32,
    shell: u32,
}

/// Empieza a recibir los avisos del sistema en la ventana de control.
pub fn listen(controller: HWND) {
    CONTROLLER.set(controller);
    // SAFETY: Registros a nombre de una ventana de este hilo, que los atiende
    // con su bucle de mensajes hasta que termina el proceso.
    unsafe {
        MESSAGES.set(Registered {
            explorer: RegisterWindowMessageW(w!("TaskbarCreated")),
            shell: RegisterWindowMessageW(w!("SHELLHOOK")),
        });
        let _ = RegisterShellHookWindow(controller);
        for (first, last) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            SetWinEventHook(
                first,
                last,
                None,
                Some(window_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
        }
        watch(GetForegroundWindow());
    }
}

pub fn signal(source: Source) -> Signal {
    Signal::new(CONTROLLER.get(), WM_SIGNAL, source as usize)
}

/// Saca todos los eventos pendientes.
pub fn take() -> Vec<Event> {
    QUEUE.take()
}

/// Programa el siguiente cambio del reloj.
pub fn schedule_clock(milliseconds: u32) {
    set_timer(CONTROLLER.get(), TIMER_CLOCK, milliseconds);
}

pub fn schedule_hide(bar: HWND) {
    set_timer(bar, TIMER_HIDE, HIDE_DELAY_MS);
}

/// Repite [`Event::Tick`] hasta que se destruya la ventana.
pub fn schedule_tick(window: HWND, milliseconds: u32) {
    set_timer(window, TIMER_TICK, milliseconds);
}

pub fn stop_tick(window: HWND) {
    // SAFETY: Ventana de este hilo.
    unsafe {
        let _ = KillTimer(Some(window), TIMER_TICK);
    }
}

pub fn windows_may_have_changed() {
    set_timer(CONTROLLER.get(), TIMER_WINDOWS, WINDOWS_SETTLE_MS);
}

fn set_timer(hwnd: HWND, id: usize, milliseconds: u32) {
    // SAFETY: Ventana de este hilo. Repetir el mismo `id` reinicia la espera.
    unsafe { SetTimer(Some(hwnd), id, milliseconds, None) };
}

/// Para lo que suelta Windows fuera de un procedimiento de ventana.
pub fn dropped() {
    push(Event::Dropped);
}

pub fn stowed() {
    push(Event::Stowed);
}

fn push(event: Event) -> LRESULT {
    QUEUE.with_borrow_mut(|queue| {
        // De la posición del puntero solo interesa la última.
        if let Event::Pointer(bar, ..) = event {
            queue.retain(|old| !matches!(old, Event::Pointer(other, ..) if *other == bar));
        }
        let repeats = matches!(
            event,
            Event::Press(..)
                | Event::Click(..)
                | Event::Wheel(..)
                | Event::Text(_)
                | Event::Key(_)
                | Event::Launcher
                | Event::VolumeKey(_)
        );
        if repeats || !queue.contains(&event) {
            queue.push(event);
        }
    });
    // Los mensajes enviados, al contrario que los encolados, no despiertan el
    // bucle principal: este sí.
    // SAFETY: Solo encola un mensaje vacío.
    unsafe {
        let _ = PostMessageW(Some(CONTROLLER.get()), WM_NULL, WPARAM(0), LPARAM(0));
    }
    LRESULT(0)
}

unsafe extern "system" fn window_changed(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // Cero es la ventana misma, no una parte de ella.
    if object != 0 {
        return;
    }
    match event {
        EVENT_SYSTEM_FOREGROUND => watch(hwnd),
        EVENT_SYSTEM_MOVESIZESTART => {
            follow(Some(hwnd));
            push(Event::Grabbed(hwnd));
            return;
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            follow(None);
            push(Event::Released(hwnd));
        }
        _ => {}
    }
    windows_may_have_changed();
}

/// Sigue a la ventana que el usuario mueve, y solo mientras la mueve.
fn follow(hwnd: Option<HWND>) {
    let hook = hwnd.map(|hwnd| on_move(hwnd, window_moved));
    unhook(FOLLOWING.replace(hook));
}

/// Vigila el sitio de la ventana activa, y solo el de esa.
fn watch(hwnd: HWND) {
    let hook = (!hwnd.is_invalid()).then(|| on_move(hwnd, active_moved));
    unhook(WATCHING.replace(hook));
}

type Moved = unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32);

fn on_move(hwnd: HWND, moved: Moved) -> HWINEVENTHOOK {
    let mut process = 0;
    // SAFETY: Las funciones que se pasan no tienen estado.
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut process));
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(moved),
            process,
            thread,
            WINEVENT_OUTOFCONTEXT,
        )
    }
}

fn unhook(hook: Option<HWINEVENTHOOK>) {
    if let Some(hook) = hook {
        // SAFETY: Lo puso este hilo.
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
}

unsafe extern "system" fn active_moved(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // También llegan los del cursor y los de las ventanas que lleva dentro.
    // SAFETY: Consulta de solo lectura.
    if object == 0 && !hwnd.is_invalid() && hwnd == unsafe { GetForegroundWindow() } {
        windows_may_have_changed();
    }
}

unsafe extern "system" fn window_moved(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && !hwnd.is_invalid() {
        push(Event::Carried(hwnd));
    }
}

pub unsafe extern "system" fn controller_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => match wparam.0 {
            TIMER_CLOCK => push(Event::Clock),
            id @ (TIMER_WINDOWS | TIMER_CONFIG | TIMER_APPEARANCE) => {
                // SAFETY: Temporizador de esta ventana.
                unsafe {
                    let _ = KillTimer(Some(hwnd), id);
                }
                push(match id {
                    TIMER_WINDOWS => Event::Windows,
                    TIMER_CONFIG => Event::Config,
                    _ => Event::Appearance,
                })
            }
            _ => LRESULT(0),
        },
        WM_HOTKEY => push(match wparam.0 as i32 {
            HOTKEY_VOLUME_UP => Event::VolumeKey(VolumeKey::Up),
            HOTKEY_VOLUME_DOWN => Event::VolumeKey(VolumeKey::Down),
            HOTKEY_VOLUME_MUTE => Event::VolumeKey(VolumeKey::Mute),
            _ => Event::Launcher,
        }),
        WM_LAUNCHER => push(Event::Launcher),
        WM_TIMECHANGE => push(Event::Clock),
        WM_POWERBROADCAST => {
            // Al despertar, los temporizadores pueden llegar tarde.
            push(Event::Clock);
            push(Event::Displays);
            LRESULT(1)
        }
        WM_DISPLAYCHANGE => push(Event::Displays),
        WM_SETTINGCHANGE if wparam.0 as u32 == SPI_SETWORKAREA.0 => {
            windows_may_have_changed();
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
            set_timer(hwnd, TIMER_APPEARANCE, APPEARANCE_SETTLE_MS);
            LRESULT(0)
        }
        WM_SIGNAL => match wparam.0 {
            code if code == Source::Desktops as usize => {
                windows_may_have_changed();
                push(Event::Desktops)
            }
            code if code == Source::Level as usize => push(Event::Level),
            code if code == Source::AudioDevice as usize => push(Event::AudioDevice),
            code if code == Source::Network as usize => push(Event::Network),
            code if code == Source::Icons as usize => push(Event::Icons),
            code if code == Source::Tray as usize => push(Event::Tray),
            code if code == Source::Promoted as usize => push(Event::Promoted),
            code if code == Source::Badges as usize => push(Event::Badges),
            code if code == Source::Panel as usize => push(Event::Panel),
            code if code == Source::Widgets as usize => push(Event::WidgetData),
            code if code == Source::Apps as usize => push(Event::Apps),
            code if code == Source::Files as usize => push(Event::Files),
            code if code == Source::Desktop as usize => push(Event::Desktop),
            code if code == Source::Claude as usize => push(Event::Claude),
            code if code == Source::Update as usize => push(Event::Update),
            code if code == Source::Notch as usize => push(Event::Notch),
            code if code == Source::Seed as usize => push(Event::Appearance),
            code if code == Source::Wallpaper as usize => {
                set_timer(hwnd, TIMER_APPEARANCE, APPEARANCE_SETTLE_MS);
                LRESULT(0)
            }
            _ => {
                set_timer(hwnd, TIMER_CONFIG, CONFIG_SETTLE_MS);
                LRESULT(0)
            }
        },
        WM_ENDSESSION => {
            // Windows puede terminar el proceso en cuanto esto vuelva.
            if wparam.0 != 0 {
                blazon_win::taskbar::restore();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: Termina el bucle de este hilo. Un menú abierto tiene el
            // suyo, que se tragaría el aviso: hay que cerrarlo antes.
            unsafe {
                let _ = EndMenu();
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ if message == MESSAGES.get().explorer && message != 0 => {
            // El que envía Blazon para recuperar los iconos no cuenta.
            if wparam.0 == OWN_BROADCAST {
                return LRESULT(0);
            }
            push(Event::ExplorerRestarted)
        }
        _ if message == MESSAGES.get().shell && message != 0 => {
            if wparam.0 as u32 == HSHELL_FLASH {
                push(Event::Flash(HWND(lparam.0 as _)));
            } else {
                windows_may_have_changed();
            }
            LRESULT(0)
        }
        // SAFETY: Se reenvía sin cambios.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub unsafe extern "system" fn corner_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Se reenvía sin cambios.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

pub unsafe extern "system" fn bar_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) = menu::message(message, lparam) {
        return result;
    }
    match message {
        WM_LBUTTONUP => {
            // SAFETY: La tomó este hilo al pulsar, o no la tiene nadie.
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        WM_MOUSEMOVE if wparam.0 & LEFT_HELD == 0 => {
            push(Event::Unheld(hwnd));
        }
        _ => {}
    }
    if let Some(result) = pointer_message(hwnd, message, wparam, lparam) {
        return result;
    }
    match message {
        WM_LBUTTONDOWN => {
            // Para seguir un icono que se arrastra fuera de la barra.
            // SAFETY: Ventana de este hilo.
            unsafe { SetCapture(hwnd) };
            let (x, y) = position(lparam);
            push(Event::Press(hwnd, x, y))
        }
        WM_APPBAR => match wparam.0 as u32 {
            ABN_POSCHANGED => push(Event::Place(hwnd)),
            ABN_FULLSCREENAPP => {
                windows_may_have_changed();
                LRESULT(0)
            }
            _ => LRESULT(0),
        },
        WM_TIMER => {
            // SAFETY: Temporizador de esta ventana.
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            push(Event::HideDue(hwnd))
        }
        // Pulsar la barra no le quita el foco a la aplicación activa.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // Al activarse para enseñar un menú, Windows la subiría por encima del
        // notch. Solo valen los cambios de capa de `Window::set_on_top`.
        WM_WINDOWPOSCHANGING => {
            // SAFETY: Con este mensaje, `lparam` apunta a un WINDOWPOS que se
            // puede cambiar.
            unsafe {
                let place = &mut *(lparam.0 as *mut WINDOWPOS);
                if !window::is_layering() {
                    place.flags |= SWP_NOZORDER;
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        // Una barra no se cierra por su cuenta (Alt+F4).
        WM_CLOSE => LRESULT(0),
        // SAFETY: Se reenvía sin cambios.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Launcher, paneles e indicador.
pub unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_LBUTTONUP {
        // SAFETY: La tomó este hilo al pulsar, o no la tiene nadie.
        unsafe {
            let _ = ReleaseCapture();
        }
    }
    if let Some(result) = menu::message(message, lparam) {
        return result;
    }
    if let Some(result) = pointer_message(hwnd, message, wparam, lparam) {
        return result;
    }
    match message {
        WM_KEYDOWN => {
            // SAFETY: Estado del teclado cuando se envió este mensaje.
            let held = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
            push(Event::Key(Key {
                code: wparam.0 as u16,
                ctrl: held(VK_CONTROL),
                shift: held(VK_SHIFT),
            }))
        }
        WM_CHAR => {
            let unit = wparam.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                SURROGATE.set(unit);
                return LRESULT(0);
            }
            let units = [SURROGATE.take(), unit];
            let letters = char::decode_utf16(units).flatten();
            for letter in letters.filter(|&letter| letter != '\0') {
                push(Event::Text(letter));
            }
            LRESULT(0)
        }
        WM_TIMER => push(Event::Tick(hwnd)),
        WM_LBUTTONDOWN => {
            // Para seguir el arrastre aunque el puntero salga de la ventana.
            // SAFETY: Ventana de este hilo.
            unsafe { SetCapture(hwnd) };
            let (x, y) = position(lparam);
            push(Event::Press(hwnd, x, y))
        }
        WM_ACTIVATE if wparam.0 as u32 & 0xFFFF == WA_INACTIVE => push(Event::Dismiss(hwnd)),
        WM_CLOSE => push(Event::Dismiss(hwnd)),
        // SAFETY: Se reenvía sin cambios.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// La ventana de ajustes: como un panel, pero se puede mover y no se cierra al
/// pasar a otra.
pub unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // SAFETY: Se reenvía sin cambios.
        WM_ACTIVATE => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        WM_MOUSEMOVE if wparam.0 & LEFT_HELD == 0 => {
            push(Event::Unheld(hwnd));
            // SAFETY: Se reenvía sin cambios.
            unsafe { popup_proc(hwnd, message, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let (x, y) = position(lparam);
            let mut area = RECT::default();
            // SAFETY: Ventana de este hilo y estructura local.
            let dpi = unsafe {
                let _ = GetWindowRect(hwnd, &mut area);
                GetDpiForWindow(hwnd)
            };
            let header = y < area.top + scale(settings::HEADER, dpi);
            let title = header && x < area.right - scale(settings::CLOSE, dpi);
            LRESULT(if title { HTCAPTION } else { HTCLIENT } as isize)
        }
        WM_DPICHANGED => {
            // SAFETY: Windows entrega el sitio que le corresponde.
            unsafe {
                let area = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            push(Event::Place(hwnd))
        }
        // SAFETY: Igual.
        _ => unsafe { popup_proc(hwnd, message, wparam, lparam) },
    }
}

pub unsafe extern "system" fn widget_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Pulsarlo no le quita el foco a nadie; las notas lo piden ellas.
    if message == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: Se reenvía sin cambios.
    unsafe { popup_proc(hwnd, message, wparam, lparam) }
}

const fn position(lparam: LPARAM) -> (i32, i32) {
    (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32)
}

/// Lo que hacen igual todas las ventanas que atienden al ratón.
fn pointer_message(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let (x, y) = position(lparam);
    Some(match message {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: Estructura local.
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            push(Event::Pointer(hwnd, x, y))
        }
        WM_MOUSELEAVE => push(Event::PointerLeft(hwnd)),
        WM_LBUTTONUP => push(Event::Click(hwnd, Button::Left, x, y)),
        WM_MBUTTONUP => push(Event::Click(hwnd, Button::Middle, x, y)),
        WM_RBUTTONUP => push(Event::Click(hwnd, Button::Right, x, y)),
        WM_MOUSEWHEEL => push(Event::Wheel(hwnd, i32::from((wparam.0 >> 16) as i16))),
        _ => return None,
    })
}
