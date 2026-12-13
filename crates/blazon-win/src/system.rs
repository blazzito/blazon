//! Uso de procesador, memoria y disco.

use windows::{
    Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    },
    core::w,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// De 0 a 100; cero en la primera lectura, que no tiene con qué comparar.
    pub cpu: u32,
    pub memory_used: u64,
    pub memory_total: u64,
    /// Del disco C.
    pub disk_used: u64,
    pub disk_total: u64,
}

#[derive(Default)]
pub struct Meter {
    idle: u64,
    total: u64,
}

impl Meter {
    /// El uso de procesador es el medio desde la lectura anterior.
    pub fn read(&mut self) -> Usage {
        let (mut idle, mut kernel, mut user) = Default::default();
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let (mut free, mut disk) = (0, 0);
        // SAFETY: Estructuras locales.
        unsafe {
            let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
            let _ = GlobalMemoryStatusEx(&mut memory);
            let _ = GetDiskFreeSpaceExW(w!(r"C:\"), None, Some(&mut disk), Some(&mut free));
        }
        // El tiempo del sistema ya incluye el de reposo.
        let (idle, total) = (ticks(idle), ticks(kernel) + ticks(user));
        let first = self.total == 0;
        let rested = idle.saturating_sub(self.idle);
        let passed = total.saturating_sub(self.total);
        *self = Self { idle, total };
        Usage {
            cpu: if first || passed == 0 {
                0
            } else {
                (passed.saturating_sub(rested) * 100 / passed) as u32
            },
            memory_used: memory.ullTotalPhys - memory.ullAvailPhys,
            memory_total: memory.ullTotalPhys,
            disk_used: disk.saturating_sub(free),
            disk_total: disk,
        }
    }
}

const fn ticks(time: FILETIME) -> u64 {
    ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64
}
