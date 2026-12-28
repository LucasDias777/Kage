//! Coisas pequenas do computador: discos, Lixeira, bateria, fusos horários e nomes.

use std::collections::HashMap;

use kage_skins::{Battery, DateTime, Drive, Info};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS, SetSuspendState};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetSystemTime;
use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx};
use windows::Win32::UI::Shell::{SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW};
use windows_core::{HSTRING, PCWSTR, w};

/// GetDriveTypeW: removível e fixo.
const REMOVABLE: u32 = 2;
const FIXED: u32 = 3;

/// Discos fixos e removíveis com mídia, na ordem das letras.
pub fn drives() -> Vec<Drive> {
    let present = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| present & (1 << i) != 0)
        .filter_map(|i| {
            let letter = format!("{}:", (b'A' + i) as char);
            let root = HSTRING::from(format!("{letter}\\"));
            if !matches!(unsafe { GetDriveTypeW(&root) }, REMOVABLE | FIXED) {
                return None;
            }
            let mut name = [0u16; 64];
            unsafe { GetVolumeInformationW(&root, Some(&mut name), None, None, None, None) }.ok()?;
            let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            Some(Drive { letter, label: String::from_utf16_lossy(&name[..end]) })
        })
        .collect()
}

/// Itens e bytes na Lixeira, somando todos os discos.
pub fn recycle_bin() -> (f64, f64) {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    match unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) } {
        Ok(()) => (info.i64NumItems as f64, info.i64Size as f64),
        Err(_) => (0.0, 0.0),
    }
}

/// Esvazia a Lixeira com a pergunta do próprio Windows. Roda noutra thread: a janela da pergunta
/// ficaria no caminho do vídeo.
pub fn empty_recycle_bin() {
    std::thread::spawn(|| unsafe {
        let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOSOUND);
    });
}

/// Os botões da skin Energia. Reiniciar e desligar vão pelo próprio Windows, que ainda avisa se algum
/// programa tem coisa por salvar.
pub fn power(action: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let shutdown = |mode: &str| {
        let _ = std::process::Command::new("shutdown.exe").args([mode, "/t", "0"]).creation_flags(CREATE_NO_WINDOW).spawn();
    };
    match action.trim().to_ascii_lowercase().as_str() {
        "lock" => unsafe {
            let _ = LockWorkStation();
        },
        // Noutra thread: a chamada só volta quando o computador acorda.
        "sleep" => {
            std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) });
        }
        "restart" => shutdown("/r"),
        "shutdown" => shutdown("/s"),
        _ => {}
    }
}

pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    // 128 = sem bateria; 255 = não sabe.
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery {
        percent: f64::from(s.BatteryLifePercent),
        plugged: s.ACLineStatus == 1,
        charging: s.BatteryFlag & 8 != 0,
        seconds_left: (s.BatteryLifeTime != u32::MAX).then(|| f64::from(s.BatteryLifeTime)),
    })
}

/// Fusos já procurados, pelo nome do Windows.
#[derive(Default)]
pub struct Zones(HashMap<String, Option<DYNAMIC_TIME_ZONE_INFORMATION>>);

impl Zones {
    pub fn now_in(&mut self, name: &str) -> Option<DateTime> {
        let zone = (*self.0.entry(name.to_string()).or_insert_with(|| find_zone(name)))?;
        let utc = unsafe { GetSystemTime() };
        let mut there = SYSTEMTIME::default();
        unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&zone), &utc, &mut there) }.ok()?;
        Some(datetime(&there))
    }
}

fn find_zone(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    (0..).map_while(|i| {
        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        (unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } == 0).then_some(zone)
    })
    .find(|zone| {
        let end = zone.TimeZoneKeyName.iter().position(|c| *c == 0).unwrap_or(zone.TimeZoneKeyName.len());
        String::from_utf16_lossy(&zone.TimeZoneKeyName[..end]).eq_ignore_ascii_case(name)
    })
}

pub fn datetime(t: &SYSTEMTIME) -> DateTime {
    let (year, month, day) = (i32::from(t.wYear), u32::from(t.wMonth), u32::from(t.wDay));
    DateTime {
        year,
        month,
        day,
        weekday: u32::from(t.wDayOfWeek),
        hour: t.wHour.into(),
        minute: t.wMinute.into(),
        second: t.wSecond.into(),
        day_of_year: (DateTime::days(year, month, day) - DateTime::days(year, 1, 1) + 1) as u32,
    }
}

pub fn info(what: Info) -> String {
    match what {
        Info::UserName => std::env::var("USERNAME").unwrap_or_default(),
        Info::ComputerName => std::env::var("COMPUTERNAME").unwrap_or_default(),
        Info::IpAddress => super::net::local_ip().unwrap_or_default(),
        Info::CpuName => cpu_name(),
        Info::Cores => std::thread::available_parallelism().map_or(1, |n| n.get()).to_string(),
    }
}

/// "AMD Ryzen 7 5700X 8-Core Processor" vira "Ryzen 7 5700X".
fn cpu_name() -> String {
    let mut buffer = [0u16; 128];
    let mut size = size_of_val(&buffer) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return String::new();
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    short_cpu(&String::from_utf16_lossy(&buffer[..end]))
}

fn short_cpu(name: &str) -> String {
    let clean = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words = clean
        .split_whitespace()
        .take_while(|w| !w.ends_with("-Core") && !w.starts_with('@') && *w != "with")
        .filter(|w| !matches!(*w, "AMD" | "Intel" | "CPU" | "Processor"));
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_get_short() {
        assert_eq!(short_cpu("AMD Ryzen 7 5700X 8-Core Processor             "), "Ryzen 7 5700X");
        assert_eq!(short_cpu("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz"), "Core i5-10400F");
        assert_eq!(short_cpu("AMD Ryzen 5 5600G with Radeon Graphics"), "Ryzen 5 5600G");
    }

    #[test]
    fn the_system_drive_is_listed() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        assert!(drives().iter().any(|d| d.letter.eq_ignore_ascii_case(&system)));
    }

    #[test]
    fn time_zones_answer_by_the_windows_name() {
        let mut zones = Zones::default();
        let (tokyo, brasilia) = (zones.now_in("Tokyo Standard Time").unwrap(), zones.now_in("E. South America Standard Time").unwrap());
        let hours = (tokyo.seconds() - brasilia.seconds()) as f64 / 3600.0;
        assert!((hours - 12.0).abs() < 1.01, "Tóquio fica 12 h na frente (11 no horário de verão): {hours}");
        assert_eq!(zones.now_in("Lua Standard Time"), None);
    }
}
