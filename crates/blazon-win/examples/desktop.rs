//! Prueba a mano: cuenta los iconos del escritorio, los oculta un momento, los
//! vuelve a contar y los devuelve. No enseña los nombres.

use std::{collections::HashMap, thread::sleep, time::Duration};

use blazon_core::groups::classify;
use blazon_win::{desktop_icons as icons, shell_items::Shelf, signal::Signal};
use windows::Win32::Foundation::HWND;

fn main() {
    let shelf = Shelf::follow(Signal::new(HWND::default(), 0, 0)).expect("sin hilo");
    let count = |shelf: &Shelf| {
        sleep(Duration::from_secs(1));
        let mut classes = HashMap::new();
        for item in shelf.receive().map(|found| found.items).unwrap_or_default() {
            let class = classify(&item.path, item.folder, item.target.as_deref());
            *classes.entry(format!("{class:?}")).or_insert(0) += 1;
        }
        println!("{classes:?}");
    };
    count(&shelf);
    println!("ocultar: {:?}", icons::hide());
    sleep(Duration::from_millis(300));
    println!("a la vista: {}", icons::are_shown());
    shelf.refresh();
    count(&shelf);
    icons::restore();
    sleep(Duration::from_millis(300));
    println!("devueltos, a la vista: {}", icons::are_shown());
}
