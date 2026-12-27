use crate::Island;
use slint::ComponentHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
enum Status {
    Unknown,
    Ac,
    Charging,
    PluggedIn,
    Discharging,
    Battery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Power {
    status: Status,
    percent: Option<u8>,
}

impl Power {
    const UNKNOWN: Self = Self {
        status: Status::Unknown,
        percent: None,
    };
    #[cfg(any(windows, target_os = "linux", test))]
    const AC: Self = Self {
        status: Status::Ac,
        percent: None,
    };

    #[cfg(any(windows, target_os = "linux", test))]
    fn battery(status: Status, percent: u8) -> Self {
        Self {
            status,
            percent: (percent <= 100).then_some(percent),
        }
    }

    fn text(self, arabic: bool) -> (&'static str, &'static str) {
        let local = |en, ar| if arabic { ar } else { en };
        let detail = match self.status {
            Status::Unknown => return (local("Power", "الطاقة"), local("Unavailable", "غير متاح")),
            Status::Ac => {
                return (
                    local("AC power", "تيار كهربائي"),
                    local("Connected", "متصل"),
                );
            }
            Status::Charging => local("Charging", "قيد الشحن"),
            Status::PluggedIn if self.percent == Some(100) => local("Fully charged", "مكتمل الشحن"),
            Status::PluggedIn => local("Plugged in", "موصول بالكهرباء"),
            Status::Discharging => local("On battery", "تعمل بالبطارية"),
            Status::Battery => local("Status unknown", "الحالة غير معروفة"),
        };
        (local("Battery", "البطارية"), detail)
    }

    fn apply(self, ui: &Island) {
        let (label, detail) = self.text(ui.get_arabic());
        ui.set_power_label(label.into());
        ui.set_power_detail(detail.into());
        ui.set_power_percent(self.percent.map_or(-1, i32::from));
        ui.set_charging(self.status == Status::Charging);
    }
}

pub fn bind(ui: &Island) {
    let weak = ui.as_weak();
    #[cfg(target_os = "linux")]
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    ui.on_refresh_power(move || {
        let Some(ui) = weak.upgrade() else { return };
        #[cfg(windows)]
        windows_power().apply(&ui);
        #[cfg(not(any(windows, target_os = "linux")))]
        Power::UNKNOWN.apply(&ui);
        #[cfg(target_os = "linux")]
        {
            use std::sync::atomic::Ordering;
            if busy.swap(true, Ordering::Relaxed) {
                return;
            }
            // A driver can block sysfs reads. Allow at most one outstanding request per island.
            let done = busy.clone();
            let target = ui.as_weak();
            if std::thread::Builder::new()
                .spawn(move || {
                    let power = linux_power(std::path::Path::new("/sys/class/power_supply"));
                    let _ = target.upgrade_in_event_loop(move |ui| power.apply(&ui));
                    done.store(false, Ordering::Relaxed);
                })
                .is_err()
            {
                busy.store(false, Ordering::Relaxed);
                Power::UNKNOWN.apply(&ui);
            }
        }
    });
}

#[cfg(windows)]
fn windows_power() -> Power {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut raw = SYSTEM_POWER_STATUS::default();
    // SAFETY: raw is a writable, correctly sized output buffer for this synchronous call.
    if unsafe { GetSystemPowerStatus(&mut raw) } == 0 {
        return Power::UNKNOWN;
    }
    decode_windows(raw.ACLineStatus, raw.BatteryFlag, raw.BatteryLifePercent)
}

#[cfg(any(windows, test))]
fn decode_windows(ac: u8, flags: u8, percent: u8) -> Power {
    // 255 means unknown, even though every bit (including charging) is set.
    let known = flags != 255;
    if (known && flags & 128 != 0) || (!known && percent > 100) {
        return if ac == 1 { Power::AC } else { Power::UNKNOWN };
    }
    let status = match ac {
        0 => Status::Discharging,
        _ if known && flags & 8 != 0 => Status::Charging,
        1 => Status::PluggedIn,
        _ => Status::Battery,
    };
    Power::battery(status, percent)
}

#[cfg(any(target_os = "linux", test))]
fn linux_power(root: &std::path::Path) -> Power {
    use std::fs;
    let Ok(supplies) = fs::read_dir(root) else {
        return Power::UNKNOWN;
    };
    let mut online = false;
    let mut battery = None;
    for entry in supplies.flatten() {
        let path = entry.path();
        let read = |name: &str| fs::read_to_string(path.join(name)).unwrap_or_default();
        if read("scope").trim() == "Device" {
            continue;
        }
        match read("type").trim() {
            "Battery" if battery.is_none() && read("present").trim() != "0" => {
                let percent = read("capacity").trim().parse().unwrap_or(255);
                let status = match read("status").trim() {
                    "Charging" => Status::Charging,
                    "Discharging" => Status::Discharging,
                    _ => Status::Battery,
                };
                battery = Some(Power::battery(status, percent));
            }
            "Mains" | "USB" | "USB_C" | "USB_PD" | "Wireless" => {
                online |= read("online").trim() == "1";
            }
            _ => {}
        }
    }
    match battery {
        Some(mut power) => {
            if online && power.status == Status::Battery {
                power.status = Status::PluggedIn;
            }
            power
        }
        None if online => Power::AC,
        None => Power::UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_ignores_spurious_charge_and_level() {
        assert_eq!(decode_windows(1, 128 | 8, 100), Power::AC);
        assert_eq!(decode_windows(1, 128, 255).text(false).0, "AC power");
        assert_eq!(decode_windows(0, 128, 255), Power::UNKNOWN);
    }

    #[test]
    fn unknown_flags_are_not_a_charging_battery() {
        assert_eq!(decode_windows(255, 255, 255), Power::UNKNOWN);
        assert_eq!(decode_windows(1, 255, 255), Power::AC);
        assert_eq!(
            decode_windows(0, 255, 0),
            Power::battery(Status::Discharging, 0)
        );
        assert_eq!(decode_windows(255, 255, 42).status, Status::Battery);
    }

    #[test]
    fn charging_is_independent_of_level_and_ac_presence() {
        assert_eq!(
            decode_windows(1, 8 | 2, 14),
            Power::battery(Status::Charging, 14)
        );
        assert_eq!(decode_windows(1, 8, 255).percent, None);
        assert_eq!(decode_windows(1, 1, 100).text(false).1, "Fully charged");
        assert_eq!(decode_windows(1, 1, 80).status, Status::PluggedIn);
        assert_eq!(decode_windows(0, 8, 80).status, Status::Discharging);
    }

    #[test]
    fn labels_fit_the_card_and_leave_percent_to_the_view() {
        for power in [
            Power::UNKNOWN,
            Power::AC,
            decode_windows(1, 8, 23),
            decode_windows(1, 1, 80),
            decode_windows(1, 1, 100),
            decode_windows(0, 0, 23),
            decode_windows(255, 255, 23),
        ] {
            assert_ne!(power.text(false), power.text(true));
            for arabic in [false, true] {
                let (label, detail) = power.text(arabic);
                assert!(!label.contains('%') && !label.contains('٪'));
                assert!(label.chars().count() <= 18 && detail.chars().count() <= 18);
            }
        }
    }

    #[test]
    fn sysfs_ignores_peripherals_and_absent_packs() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("marqaba-power-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        assert_eq!(linux_power(&root), Power::UNKNOWN);
        let ac = root.join("AC");
        let bat = root.join("BAT0");
        fs::create_dir(&ac).unwrap();
        fs::create_dir(&bat).unwrap();
        fs::write(ac.join("type"), "Mains\n").unwrap();
        fs::write(ac.join("online"), "1\n").unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("scope"), "Device\n").unwrap();
        fs::write(bat.join("capacity"), "62\n").unwrap();
        assert_eq!(linux_power(&root), Power::AC);
        fs::write(bat.join("scope"), "System\n").unwrap();
        fs::write(bat.join("present"), "0\n").unwrap();
        assert_eq!(linux_power(&root), Power::AC);
        fs::write(bat.join("present"), "1\n").unwrap();
        fs::write(bat.join("status"), "Charging\n").unwrap();
        assert_eq!(linux_power(&root), Power::battery(Status::Charging, 62));
        fs::write(bat.join("capacity"), "101\n").unwrap();
        fs::write(bat.join("status"), "Not charging\n").unwrap();
        assert_eq!(linux_power(&root), Power::battery(Status::PluggedIn, 255));
        fs::remove_dir_all(root).unwrap();
    }
}
