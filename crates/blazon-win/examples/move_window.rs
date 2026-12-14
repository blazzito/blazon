//! Prueba manual: `move_window <título exacto> <escritorio desde 0>`.
fn main() {
    let mut args = std::env::args().skip(1);
    let (title, index) = (args.next().unwrap(), args.next().unwrap().parse().unwrap());
    // SAFETY: Se inicia COM una vez en el único hilo.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        let title = windows::core::HSTRING::from(title);
        let hwnd =
            windows::Win32::UI::WindowsAndMessaging::FindWindowW(None, &title).expect("ventana");
        println!("{:?}", blazon_win::desktop_moves::move_window(hwnd, index));
    }
}
