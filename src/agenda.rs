//! One device-local meeting. The editor owns drafts, the island holds saved values.
use crate::Island;
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::{fs, io, path::PathBuf};
use url::Url;

const FORMAT: &str = "%Y-%m-%d %H:%M";
// Keep Join available for a late arrival. Expiry never deletes the saved entry.
const GRACE_MINUTES: i64 = 15;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
struct Meeting {
    title: String,
    when: String,
    #[serde(default)]
    link: String,
}

#[derive(Debug, PartialEq)]
enum Problem {
    Title,
    Time,
    Past,
    Link,
    Load,
    Write,
    Open,
}

impl Problem {
    fn message(&self, arabic: bool) -> &'static str {
        let (en, ar) = match self {
            Self::Title => (
                "Enter a title of 1–100 characters.",
                "أدخل عنوانًا من 1 إلى 100 حرف.",
            ),
            Self::Time => (
                "Use a valid local time · YYYY-MM-DD HH:MM",
                "أدخل وقتًا محليًا صالحًا بصيغة YYYY-MM-DD HH:MM",
            ),
            Self::Past => ("Choose a time in the future.", "اختر موعدًا قادمًا."),
            Self::Link => (
                "Enter an HTTPS link without credentials.",
                "أدخل رابط HTTPS دون بيانات دخول.",
            ),
            Self::Load => (
                "Could not read the saved meeting.",
                "تعذّرت قراءة الموعد المحفوظ.",
            ),
            Self::Write => (
                "Could not save changes on this device.",
                "تعذّر حفظ التغييرات على هذا الجهاز.",
            ),
            Self::Open => ("Could not open the link.", "تعذّر فتح الرابط."),
        };
        if arabic { ar } else { en }
    }
}

fn https(link: &str) -> Option<Url> {
    if link.len() > 4096
        || !link.get(..8)?.eq_ignore_ascii_case("https://")
        || link.contains(['\\', '"', '<', '>'])
        || link.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let authority = link[8..].split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = Url::parse(link).ok()?;
    (url.scheme() == "https" && url.has_host() && url.port() != Some(0)).then_some(url)
}

fn parse_time(raw: &str) -> Option<NaiveDateTime> {
    if !(16..=32).contains(&raw.trim().len()) {
        return None;
    }
    let digits: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            _ => c,
        })
        .collect();
    let date = NaiveDateTime::parse_from_str(&digits, FORMAT).ok()?;
    (date.format(FORMAT).to_string() == digits).then_some(date)
}

fn local_time(when: &str) -> Option<DateTime<Local>> {
    // An ambiguous or skipped wall-clock minute needs a different user selection.
    Local.from_local_datetime(&parse_time(when)?).single()
}

impl Meeting {
    fn checked(title: &str, when: &str, link: &str) -> Result<Self, Problem> {
        let title = title.trim();
        let link = link.trim();
        if title.is_empty() || title.chars().count() > 100 || title.contains(char::is_control) {
            return Err(Problem::Title);
        }
        let start = local_time(when).ok_or(Problem::Time)?;
        if !link.is_empty() && https(link).is_none() {
            return Err(Problem::Link);
        }
        Ok(Self {
            title: title.into(),
            when: start.format(FORMAT).to_string(),
            link: link.into(),
        })
    }

    fn apply(self, ui: &Island) {
        ui.set_agenda_title(self.title.into());
        ui.set_agenda_when(self.when.into());
        ui.set_agenda_link(self.link.into());
        ui.set_agenda_error(Default::default());
        refresh(ui);
    }
}

fn path() -> io::Result<PathBuf> {
    ProjectDirs::from("dev", "Marqaba", "Marqaba")
        .map(|dirs| dirs.data_local_dir().join("agenda.json"))
        .ok_or_else(|| io::Error::other("Missing local data directory"))
}

fn load() -> Result<Meeting, Problem> {
    match fs::read(path().map_err(|_| Problem::Load)?) {
        Ok(bytes) => parse_saved(&bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Meeting::default()),
        Err(_) => Err(Problem::Load),
    }
}

fn parse_saved(bytes: &[u8]) -> Result<Meeting, Problem> {
    let saved: Meeting = serde_json::from_slice(bytes).map_err(|_| Problem::Load)?;
    Meeting::checked(&saved.title, &saved.when, &saved.link)
}

fn persist(meeting: Option<&Meeting>) -> io::Result<()> {
    let file = path()?;
    let Some(meeting) = meeting else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(meeting)?;
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&tmp)?;
    let result = io::Write::write_all(&mut out, &bytes);
    drop(out);
    if let Err(err) = result.and_then(|_| fs::rename(&tmp, file)) {
        let _ = fs::remove_file(tmp);
        return Err(err);
    }
    Ok(())
}

fn date_text(date: NaiveDate, ar: bool) -> String {
    if !ar {
        return date.format("%b %-d, %Y").to_string();
    }
    let month = [
        "يناير",
        "فبراير",
        "مارس",
        "أبريل",
        "مايو",
        "يونيو",
        "يوليو",
        "أغسطس",
        "سبتمبر",
        "أكتوبر",
        "نوفمبر",
        "ديسمبر",
    ][date.month0() as usize];
    format!("{} {month} {}", date.day(), date.year())
}

fn weekday(date: NaiveDate, ar: bool) -> String {
    if !ar {
        return date.format("%A").to_string();
    }
    [
        "الأحد",
        "الاثنين",
        "الثلاثاء",
        "الأربعاء",
        "الخميس",
        "الجمعة",
        "السبت",
    ][date.weekday().num_days_from_sunday() as usize]
        .into()
}

fn detail(date: NaiveDate, minutes: i64, ar: bool) -> String {
    match minutes {
        ..=0 => if ar { "الآن" } else { "Now" }.into(),
        1 if ar => "بعد دقيقة".into(),
        2 if ar => "بعد دقيقتين".into(),
        3..=10 if ar => format!("بعد {minutes} دقائق"),
        1..=59 if ar => format!("بعد {minutes} دقيقة"),
        1..=59 => format!("in {minutes} min"),
        _ => date_text(date, ar),
    }
}

fn upcoming(when: &str, now: DateTime<Local>) -> Option<(DateTime<Local>, i64)> {
    let start = local_time(when)?;
    let minutes = start.timestamp().div_euclid(60) - now.timestamp().div_euclid(60);
    (minutes > -GRACE_MINUTES).then_some((start, minutes))
}

// Reuse the desktop clock tick across screens, without a timer per window.
pub fn refresh(ui: &Island) {
    let now = Local::now();
    let ar = ui.get_arabic();
    ui.set_date_label(
        if ar {
            format!("{} {}", weekday(now.date_naive(), true), now.day())
        } else {
            now.format("%a %-d").to_string()
        }
        .into(),
    );
    if let Some((start, minutes)) = upcoming(&ui.get_agenda_when(), now) {
        ui.set_meeting_soon(minutes <= 15);
        ui.set_meeting_title(ui.get_agenda_title());
        ui.set_meeting_time(start.format("%H:%M").to_string().into());
        ui.set_meeting_detail(detail(start.date_naive(), minutes, ar).into());
        ui.set_meeting_joinable(https(&ui.get_agenda_link()).is_some());
    } else {
        ui.set_meeting_title(weekday(now.date_naive(), ar).into());
        ui.set_meeting_detail(date_text(now.date_naive(), ar).into());
        ui.set_meeting_time(Default::default());
        ui.set_meeting_soon(false);
        ui.set_meeting_joinable(false);
    }
}

fn open_failed(ui: &Island) {
    let message = Problem::Open.message(ui.get_arabic());
    ui.set_meeting_detail(message.into());
    ui.set_agenda_error(message.into());
}

#[cfg(windows)]
fn open(ui: &Island, url: Url) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let target: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
    // SAFETY: The validated HTTPS URL is a live NUL-terminated file argument.
    // No parameters, command interpreter, or shell command string are involved.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        open_failed(ui);
    }
}

#[cfg(not(windows))]
fn open(ui: &Island, url: Url) {
    let handler = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let weak = ui.as_weak();
    if std::thread::Builder::new()
        .spawn(move || {
            let status = std::process::Command::new(handler)
                .arg(url.as_str())
                .status();
            if !status.is_ok_and(|s| s.success()) {
                let _ = weak.upgrade_in_event_loop(|ui| open_failed(&ui));
            }
        })
        .is_err()
    {
        open_failed(ui);
    }
}

fn commit(ui: &Island, meeting: Option<Meeting>) -> Result<(), Problem> {
    if let Some(m) = &meeting
        && local_time(&m.when).ok_or(Problem::Time)? <= Local::now()
    {
        return Err(Problem::Past);
    }
    persist(meeting.as_ref()).map_err(|_| Problem::Write)?;
    meeting.unwrap_or_default().apply(ui);
    ui.set_page(0);
    ui.invoke_agenda_changed();
    Ok(())
}

pub fn reload(ui: &Island) {
    match load() {
        Ok(meeting) => meeting.apply(ui),
        Err(problem) => {
            refresh(ui);
            ui.set_agenda_error(problem.message(ui.get_arabic()).into());
        }
    }
}

pub fn bind(ui: &Island) {
    reload(ui);
    let weak = ui.as_weak();
    ui.on_agenda_save(move |title, when, link| {
        let ui = weak.unwrap();
        if let Err(problem) =
            Meeting::checked(&title, &when, &link).and_then(|m| commit(&ui, Some(m)))
        {
            ui.set_agenda_error(problem.message(ui.get_arabic()).into());
        }
    });
    let weak = ui.as_weak();
    ui.on_agenda_clear(move || {
        let ui = weak.unwrap();
        if let Err(problem) = commit(&ui, None) {
            ui.set_agenda_error(problem.message(ui.get_arabic()).into());
        }
    });
    let weak = ui.as_weak();
    ui.on_agenda_join(move || {
        let ui = weak.unwrap();
        if ui.get_expanded()
            && ui.get_meeting_joinable()
            && upcoming(&ui.get_agenda_when(), Local::now()).is_some()
            && let Some(url) = https(&ui.get_agenda_link())
        {
            open(&ui, url);
        } else {
            refresh(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEN: &str = "2026-12-27 14:05";

    #[test]
    fn strict_wall_clock_supports_arabic_digits() {
        assert_eq!(parse_time("٢٠٢٦-١٢-٢٧ ١٤:٠٥"), parse_time(WHEN));
        assert_eq!(parse_time("۲۰۲۶-۱۲-۲۷ ۱۴:۰۵"), parse_time(WHEN));
        assert!(parse_time("2028-02-29 00:00").is_some());
        for value in [
            "2026-02-29 09:00",
            "2026-12-27 24:00",
            "2026-12-27 09:60",
            "2026-12-27 9:00",
            "2026-12-27 09:00Z",
            "",
        ] {
            assert!(parse_time(value).is_none(), "{value}");
        }
    }

    #[test]
    fn only_absolute_https_links_without_credentials_are_joinable() {
        let url = "https://meet.example.org:8443/room?token=abc&lang=ar#join";
        assert_eq!(https(url).unwrap().as_str(), url);
        assert!(https("HTTPS://example.org").is_some());
        for bad in [
            "",
            "http://example.org",
            "file:///path",
            "javascript:alert(1)",
            "https:///example.org",
            "https://",
            "https://?join",
            "https://host:65536",
            "https://user:pass@host",
            "https://@host",
            "https://host\\path",
            "https://host/\0",
            "https://host/\n",
            "https://host/\" -arg",
        ] {
            assert!(https(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn saved_json_is_validated_before_reuse() {
        let meeting = Meeting::checked("  اجتماع  ", WHEN, "").unwrap();
        assert_eq!(meeting.title, "اجتماع");
        assert_eq!(
            parse_saved(&serde_json::to_vec(&meeting).unwrap()),
            Ok(meeting)
        );
        assert_eq!(parse_saved(b"{"), Err(Problem::Load));
        assert_eq!(
            parse_saved(br#"{"title":"a","when":"2026-12-27 14:05","link":"file:///a"}"#),
            Err(Problem::Link)
        );
        assert_eq!(Meeting::checked("  ", WHEN, ""), Err(Problem::Title));
        assert_eq!(
            Meeting::checked(&"a".repeat(101), WHEN, ""),
            Err(Problem::Title)
        );
    }

    #[test]
    fn countdown_changes_at_minute_boundaries_and_expires() {
        let start = local_time(WHEN).unwrap();
        let now = start - chrono::TimeDelta::seconds(241);
        assert_eq!(upcoming(WHEN, now).unwrap().1, 5);
        assert_eq!(upcoming(WHEN, start).unwrap().1, 0);
        let cutoff = start + chrono::TimeDelta::minutes(GRACE_MINUTES);
        assert!(upcoming(WHEN, cutoff - chrono::TimeDelta::seconds(1)).is_some());
        assert!(upcoming(WHEN, cutoff).is_none());
    }

    #[test]
    fn card_labels_follow_language_and_date() {
        let date = parse_time(WHEN).unwrap().date();
        assert_eq!(weekday(date, true), "الأحد");
        assert_eq!(weekday(date, false), "Sunday");
        assert_eq!(date_text(date, true), "27 ديسمبر 2026");
        assert_eq!(date_text(date, false), "Dec 27, 2026");
        assert_eq!(detail(date, 5, true), "بعد 5 دقائق");
        assert_eq!(detail(date, 5, false), "in 5 min");
        assert_eq!(detail(date, 0, true), "الآن");
    }
}
