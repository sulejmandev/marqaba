//! Local, bilingual dashboard search. Only the display strings go into Slint.
use crate::{Dashboard, SearchResult};
use slint::{ComponentHandle, VecModel};

fn normalize(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            // Tatweel, vowel marks, superscript alef and directional marks.
            '\u{640}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{200c}'..='\u{200f}' => continue,
            'أ' | 'إ' | 'آ' | 'ٱ' => key.push('ا'),
            'ى' | 'ئ' | 'ی' => key.push('ي'),
            'ؤ' => key.push('و'),
            'ة' => key.push('ه'),
            c if c.is_alphanumeric() => key.extend(c.to_lowercase()),
            _ if !key.is_empty() && !key.ends_with(' ') => key.push(' '),
            _ => {}
        }
    }
    if key.ends_with(' ') {
        key.pop();
    }
    key
}

struct Entry {
    row: SearchResult,
    titles: [String; 2],
    keywords: String,
}

fn entry(id: &str, en: &str, ar: &str, hint_en: &str, hint_ar: &str, aliases: &str) -> Entry {
    Entry {
        row: SearchResult {
            destination: id.into(),
            title_en: en.into(),
            title_ar: ar.into(),
            hint_en: hint_en.into(),
            hint_ar: hint_ar.into(),
        },
        titles: [normalize(en), normalize(ar)],
        keywords: normalize(&format!("{id} {en} {ar} {hint_en} {hint_ar} {aliases}")),
    }
}

fn catalog() -> Vec<Entry> {
    vec![
        entry(
            "overview",
            "Overview",
            "نظرة عامة",
            "Island status, memory and CPU usage",
            "حالة الجزيرة واستهلاك الذاكرة والمعالج",
            "dashboard home summary resource usage ram processor لوحة التحكم الرئيسية ملخص الحالة الموارد",
        ),
        entry(
            "capsule",
            "Capsule",
            "الكبسولة",
            "Sources, priority and custom text cards",
            "مصادر المحتوى وترتيب الأولوية والبطاقات النصية",
            "bot agent AI Codex Claude Gemini music custom local capsule.json وكيل موسيقى بوت مخصص مصادر",
        ),
        entry(
            "island",
            "Island appearance",
            "مظهر الجزيرة",
            "Shape, accent, blur, size and transparency",
            "الشكل ولون التمييز والتمويه والحجم والشفافية",
            "color colour hex material glass light dark background backdrop scale menu size compact expanded width height roundness radius inner shadow opacity floating notch \
             island settings إعدادات الجزيرة المظهر الألوان زجاجية فاتحة داكنة الخلفية المقياس حجم القائمة المصغّرة الموسّعة العرض الارتفاع الاستدارة ظل داخلي عائمة ملتصقة",
        ),
        entry(
            "placement",
            "Island placement",
            "موضع الجزيرة",
            "Alignment and top offset",
            "المحاذاة والمسافة من الأعلى",
            "position gap margin spacing top left center centre right الموضع المكان الموقع الحافة يسار وسط يمين المسافة",
        ),
        entry(
            "assistant",
            "Assistant",
            "المساعد",
            "Symbol, eyes and motion",
            "الرمز والعيون وحركة المساعد",
            "companion style pulse blink hide icon شكل الرمش النبض إخفاء",
        ),
        entry(
            "behavior",
            "Island behavior",
            "سلوك الجزيرة",
            "Hover, click, close delay and pinning",
            "تمرير المؤشر والنقر وتأخير الإغلاق والتثبيت",
            "behaviour open animation duration pointer leave outside click hover delay pin \
             السلوك الفتح حركة مغادرة المؤشر خارج الجزيرة مدة",
        ),
        entry(
            "widgets",
            "Widgets",
            "الأدوات",
            "Home cards, auto-switch and favorite shortcuts",
            "بطاقات الرئيسية والتبديل التلقائي والمفضلة",
            "drag drop focus island layout dev developer sound reorder تخطيط الجزيرة سحب ترتيب بطاقات المطور التركيز",
        ),
        entry(
            "layout",
            "More menu",
            "قائمة المزيد",
            "Reorder the tools in More",
            "ترتيب أدوات قائمة المزيد",
            "icons tabs أيقونات تبويبات",
        ),
        entry(
            "displays",
            "Displays",
            "الشاشات",
            "Select a monitor or follow the pointer",
            "اختيار الشاشة أو تتبّع المؤشر",
            "screen mouse cursor all monitors resolution profiles دقة العرض الفأرة الماوس كل الشاشات",
        ),
        entry(
            "visibility",
            "Visibility",
            "الظهور",
            "Fullscreen games, video apps and pause",
            "ملء الشاشة والألعاب والفيديو والإيقاف المؤقت",
            "full screen hide show resume exceptions custom apps exe إخفاء إظهار استئناف مشغلات تطبيقات استثناءات إيقاف مؤقت",
        ),
        entry(
            "shortcuts",
            "Keyboard shortcuts",
            "اختصارات لوحة المفاتيح",
            "Edit or reset global shortcuts",
            "تعديل الاختصارات العامة أو استعادتها",
            "hotkeys hot keys bindings keybinds toggle ctrl alt مفاتيح أزرار اختصار تعطيل",
        ),
        entry(
            "settings",
            "General settings",
            "الإعدادات العامة",
            "Language and start at login",
            "لغة الواجهة والتشغيل عند تسجيل الدخول",
            "preferences english arabic startup auto start autostart launch windows boot sign in log in \
             اللغة العربية الإنجليزية الانجليزية انجليزي عربي بدء التشغيل تشغيل تلقائي إقلاع ويندوز",
        ),
        entry(
            "about",
            "About Marqaba",
            "حول مرقبة",
            "Version, license and repository",
            "الإصدار والرخصة والمستودع",
            "github source gpl licence معلومات ترخيص نسخة البرنامج",
        ),
        entry(
            "preview",
            "Live preview",
            "معاينة مباشرة",
            "Preview the island before and after expansion",
            "مشاهدة الجزيرة قبل التوسيع وبعده",
            "idle compact expanded collapse interactive simulate المعاينة محاكاة مصغرة موسعة خاملة تفاعلية",
        ),
        entry(
            "themes",
            "Themes",
            "السمات",
            "Apply a preset or save the current look",
            "تطبيق سمة جاهزة أو حفظ المظهر الحالي",
            "presets skins theme styles my themes delete saved ألوان أنماط ثيمات قوالب السمة سماتي حذف سمات جاهزة",
        ),
        entry(
            "notifications",
            "Notifications",
            "الإشعارات",
            "Timer alerts, file drops and sound",
            "تنبيهات المؤقت وإفلات الملفات والصوت",
            "notify test audio mute reminders drag drop countdown items received timer completed notification sound \
             الإخطارات التنبيهات إشعار تجربة الإشعار اختبار سحب كتم العد التنازلي استلام العناصر صوت التنبيه انتهاء المؤقت",
        ),
        entry(
            "backup",
            "Backup and restore",
            "النسخ الاحتياطي والاستعادة",
            "Export or import settings",
            "تصدير الإعدادات أو استيرادها",
            "back up json file preferences save نسخة احتياطية ملف حفظ استرجاع",
        ),
        entry(
            "performance",
            "Performance",
            "الأداء",
            "Eco, balanced and smooth modes",
            "أوضاع توفير الطاقة والتوازن والسلاسة",
            "power battery fps frame rate efficiency frames البطارية متوازن سلس اقتصادي معدل الإطارات",
        ),
    ]
}

fn filter(entries: &[Entry], query: &str) -> Vec<SearchResult> {
    let query = normalize(query);
    let mut matches: Vec<_> = entries
        .iter()
        .filter(|item| {
            query
                .split_whitespace()
                .all(|word| item.keywords.contains(word))
        })
        .collect();
    // Enter opens the first match. Prefer page names over incidental matches in hints.
    if !query.is_empty() {
        matches.sort_by_key(|item| {
            if item.titles.contains(&query) {
                0
            } else if item.titles.iter().any(|title| title.contains(&query)) {
                1
            } else {
                2
            }
        });
    }
    matches.into_iter().map(|item| item.row.clone()).collect()
}

pub fn bind(ui: &Dashboard) {
    use slint::winit_030::{
        EventResult, WinitWindowAccessor,
        winit::{
            event::{ElementState, WindowEvent},
            keyboard::{KeyCode, ModifiersState, PhysicalKey},
        },
    };
    let target = ui.as_weak();
    let modifiers = std::cell::Cell::new(ModifiersState::empty());
    ui.window().on_winit_window_event(move |_, event| {
        match event {
            WindowEvent::ModifiersChanged(state) => modifiers.set(state.state()),
            WindowEvent::Focused(false) => modifiers.set(ModifiersState::empty()),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyK)
                    && modifiers.get() == ModifiersState::CONTROL =>
            {
                if let Some(ui) = target.upgrade() {
                    ui.invoke_show_search();
                }
                return EventResult::PreventDefault;
            }
            _ => {}
        }
        EventResult::Propagate
    });
    let entries = catalog();
    let weak = ui.as_weak();
    ui.on_search_settings(move |query| {
        if let Some(ui) = weak.upgrade() {
            ui.set_search_results(VecModel::from_slice(&filter(&entries, &query)));
        }
    });
    ui.invoke_search_settings("".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_search_lists_each_destination_once_in_display_order() {
        let rows = filter(&catalog(), "   \t  ");
        assert_eq!(
            rows.iter()
                .map(|row| row.destination.as_str())
                .collect::<Vec<_>>(),
            [
                "overview",
                "capsule",
                "island",
                "placement",
                "assistant",
                "behavior",
                "widgets",
                "layout",
                "displays",
                "visibility",
                "shortcuts",
                "settings",
                "about",
                "preview",
                "themes",
                "notifications",
                "backup",
                "performance",
            ]
        );
        for row in rows {
            assert!(!row.title_en.is_empty() && !row.title_ar.is_empty());
            assert!(!row.hint_en.is_empty() && !row.hint_ar.is_empty());
        }
    }

    #[test]
    fn every_localized_title_finds_its_own_destination_first() {
        let entries = catalog();
        for item in &entries {
            for title in [&item.row.title_ar, &item.row.title_en] {
                assert_eq!(filter(&entries, title)[0].destination, item.row.destination);
            }
        }
    }

    #[test]
    fn arabic_spelling_and_diacritics_do_not_affect_search() {
        assert_eq!(normalize("  إِعْـدَادَاتُ اللُّغَة  "), normalize("اعدادات اللغه"));
        assert_eq!(normalize("أعلى"), normalize("اعلي"));
        assert_eq!(filter(&catalog(), "الْأَدَاء")[0].destination, "performance");
    }

    #[test]
    fn aliases_and_mixed_language_terms_open_the_expected_page_first() {
        let entries = catalog();
        for (query, destination) in [
            ("  HoT-KEYS ", "shortcuts"),
            ("start_at-login", "settings"),
            ("تشغيل تلقائي", "settings"),
            ("الإعدادات", "settings"),
            ("blur   الشفافيه", "island"),
            ("menu size", "island"),
            ("compact", "island"),
            ("حجم القائمة", "island"),
            ("المصغّرة", "island"),
            ("monitor", "displays"),
            ("مؤقت SOUND", "notifications"),
            ("JSON استيراد", "backup"),
            ("FPS", "performance"),
            ("جزيرة  سلوك", "behavior"),
        ] {
            assert_eq!(
                filter(&entries, query)[0].destination,
                destination,
                "{query}"
            );
        }
    }

    #[test]
    fn unrelated_terms_and_unknown_queries_have_no_results() {
        let entries = catalog();
        assert!(filter(&entries, "keyboard transparency").is_empty());
        assert!(filter(&entries, "xyzzy").is_empty());
    }
}
