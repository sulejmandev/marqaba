//! Device-local checklist. Keep unfinished and completed work until explicitly removed.
use crate::{Island, TaskItem};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAX_TASKS: usize = 100;
const MAX_TITLE: usize = 120;
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    title: String,
    done: bool,
}

enum Edit<'a> {
    Add(&'a str),
    Toggle(i32),
    Remove(i32),
}

#[derive(Debug, PartialEq)]
enum Problem {
    Title,
    Full,
    Load,
    Save,
    Missing,
}

impl Problem {
    fn message(&self, arabic: bool) -> &'static str {
        let (en, ar) = match self {
            Self::Title => (
                "Use 1–120 characters on one line.",
                "اكتب من ١ إلى ١٢٠ حرفًا في سطر واحد.",
            ),
            Self::Full => (
                "100 tasks reached. Remove one to add more.",
                "وصلت إلى ١٠٠ مهمة. احذف مهمة للإضافة.",
            ),
            Self::Load => ("Couldn’t read saved tasks.", "تعذّرت قراءة المهام المحفوظة."),
            Self::Save => (
                "Couldn’t save changes. Try again.",
                "تعذّر الحفظ. حاول مجددًا.",
            ),
            Self::Missing => ("Task no longer available.", "لم تعد المهمة موجودة."),
        };
        if arabic { ar } else { en }
    }
}

fn valid(title: &str) -> bool {
    !title.is_empty()
        && title.trim() == title
        && title.len() <= MAX_TITLE * 4
        && title.chars().count() <= MAX_TITLE
        && !title.contains(char::is_control)
        && !title.contains(['\u{2028}', '\u{2029}'])
}

fn edit(tasks: &mut Vec<Task>, change: Edit<'_>) -> Result<(), Problem> {
    match change {
        Edit::Add(raw) => {
            let title = raw.trim();
            if !valid(title) {
                return Err(Problem::Title);
            }
            if tasks.len() >= MAX_TASKS {
                return Err(Problem::Full);
            }
            tasks.push(Task {
                title: title.into(),
                done: false,
            });
        }
        Edit::Toggle(index) => {
            let task = tasks.get_mut(index as usize).ok_or(Problem::Missing)?;
            task.done = !task.done;
        }
        Edit::Remove(index) => {
            if index as usize >= tasks.len() {
                return Err(Problem::Missing);
            }
            tasks.remove(index as usize);
        }
    }
    Ok(())
}

fn path() -> Result<PathBuf, Problem> {
    ProjectDirs::from("dev", "Marqaba", "Marqaba")
        .map(|dirs| dirs.data_local_dir().join("tasks.json"))
        .ok_or(Problem::Load)
}

fn load(file: &Path) -> Result<Vec<Task>, Problem> {
    let input = match fs::File::open(file) {
        Ok(input) => input,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(Problem::Load),
    };
    let mut bytes = Vec::new();
    let size = input
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Problem::Load)?;
    if size as u64 > MAX_BYTES {
        return Err(Problem::Load);
    }
    let tasks: Vec<Task> = serde_json::from_slice(&bytes).map_err(|_| Problem::Load)?;
    if tasks.len() > MAX_TASKS || tasks.iter().any(|task| !valid(&task.title)) {
        return Err(Problem::Load);
    }
    Ok(tasks)
}

fn save(file: &Path, tasks: &[Task]) -> io::Result<()> {
    fs::create_dir_all(
        file.parent()
            .ok_or_else(|| io::Error::other("Missing task directory"))?,
    )?;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = fs::File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let bytes = serde_json::to_vec(tasks)?;
    let mut out = options.open(&tmp)?;
    let written = out.write_all(&bytes).and_then(|()| out.sync_all());
    drop(out);
    if let Err(error) = written.and_then(|()| fs::rename(&tmp, file)) {
        let _ = fs::remove_file(tmp);
        return Err(error);
    }
    Ok(())
}

fn commit(file: &Path, change: Edit<'_>) -> Result<Vec<Task>, Problem> {
    // Never replace a damaged or unreadable checklist with a new, empty one.
    let mut tasks = load(file)?;
    edit(&mut tasks, change)?;
    save(file, &tasks).map_err(|_| Problem::Save)?;
    Ok(tasks)
}

fn apply(ui: &Island, tasks: Vec<Task>) {
    let remaining = tasks.iter().filter(|task| !task.done).count();
    let items: Vec<_> = tasks
        .into_iter()
        .map(|task| TaskItem {
            title: task.title.into(),
            done: task.done,
        })
        .collect();
    ui.set_task_count(remaining as i32);
    ui.set_daily_tasks(ModelRc::from(items.as_slice()));
    ui.set_task_error(Default::default());
}

fn update(ui: &Island, change: Edit<'_>) {
    match path().and_then(|file| commit(&file, change)) {
        Ok(tasks) => {
            apply(ui, tasks);
            ui.invoke_tasks_changed();
        }
        Err(problem) => ui.set_task_error(problem.message(ui.get_arabic()).into()),
    }
}

pub fn reload(ui: &Island) {
    match path().and_then(|file| load(&file)) {
        Ok(tasks) => apply(ui, tasks),
        Err(problem) => ui.set_task_error(problem.message(ui.get_arabic()).into()),
    }
}

pub fn bind(ui: &Island) {
    reload(ui);
    let weak = ui.as_weak();
    ui.on_task_add(move |title| update(&weak.unwrap(), Edit::Add(&title)));
    let weak = ui.as_weak();
    ui.on_task_toggle(move |index| update(&weak.unwrap(), Edit::Toggle(index)));
    let weak = ui.as_weak();
    ui.on_task_remove(move |index| update(&weak.unwrap(), Edit::Remove(index)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_validate_titles_indices_and_capacity() {
        let mut tasks = Vec::new();
        for bad in ["  ", "a\nb", "a\u{2028}b", &"م".repeat(MAX_TITLE + 1)] {
            assert_eq!(edit(&mut tasks, Edit::Add(bad)), Err(Problem::Title));
        }
        for _ in 0..MAX_TASKS {
            edit(&mut tasks, Edit::Add(&"م".repeat(MAX_TITLE))).unwrap();
        }
        assert_eq!(edit(&mut tasks, Edit::Add("extra")), Err(Problem::Full));
        assert_eq!(edit(&mut tasks, Edit::Toggle(-1)), Err(Problem::Missing));
        assert_eq!(
            edit(&mut tasks, Edit::Remove(MAX_TASKS as i32)),
            Err(Problem::Missing)
        );
        assert_eq!(tasks.len(), MAX_TASKS);
    }

    #[test]
    fn checklist_round_trips_and_preserves_unreadable_data() {
        let dir = std::env::temp_dir().join(format!("marqaba-checklist-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("tasks.json");
        assert!(load(&file).unwrap().is_empty());
        commit(&file, Edit::Add("  مراجعة اليوم  ")).unwrap();
        commit(&file, Edit::Add("Read")).unwrap();
        commit(&file, Edit::Toggle(0)).unwrap();
        commit(&file, Edit::Remove(1)).unwrap();
        let tasks = load(&file).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "مراجعة اليوم");
        assert!(tasks[0].done);

        // A failed write must leave the last saved checklist and any existing temp file intact.
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, b"existing").unwrap();
        assert_eq!(commit(&file, Edit::Toggle(0)), Err(Problem::Save));
        assert_eq!(load(&file).unwrap(), tasks);
        assert_eq!(fs::read(&tmp).unwrap(), b"existing");
        fs::remove_file(tmp).unwrap();
        assert!(!commit(&file, Edit::Toggle(0)).unwrap()[0].done);
        assert!(commit(&file, Edit::Remove(0)).unwrap().is_empty());

        for bad in [
            b"[".to_vec(),
            br#"[{"title":" ","done":false}]"#.to_vec(),
            serde_json::to_vec(&vec![&tasks[0]; MAX_TASKS + 1]).unwrap(),
            [b"[]".to_vec(), vec![b' '; MAX_BYTES as usize]].concat(),
        ] {
            fs::write(&file, &bad).unwrap();
            assert_eq!(commit(&file, Edit::Add("Read")), Err(Problem::Load));
            assert_eq!(fs::read(&file).unwrap(), bad);
        }
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
