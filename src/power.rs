//! Estado da bateria, lido de /sys.

#[cfg(unix)]
use std::{fs, path::Path};

#[cfg(windows)]
pub fn on_battery() -> bool {
    use windows_sys::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: preenche a estrutura local.
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0 }
}

#[cfg(unix)]
pub fn on_battery() -> bool {
    on_battery_in(Path::new("/sys/class/power_supply"))
}

#[cfg(unix)]
fn on_battery_in(dir: &Path) -> bool {
    let read = |p: &Path, f: &str| fs::read_to_string(p.join(f)).unwrap_or_default().trim().to_string();
    let Ok(entries) = fs::read_dir(dir) else { return false };
    let mut discharging = false;
    for p in entries.flatten().map(|e| e.path()) {
        match read(&p, "type").as_str() {
            "Mains" | "USB" if read(&p, "online") == "1" => return false,
            // "scope = Device" são periféricos, como mouse sem fio
            "Battery" if read(&p, "scope") != "Device" => discharging |= read(&p, "status") == "Discharging",
            _ => {}
        }
    }
    discharging
}
