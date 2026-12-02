//! File operations through the shell's `IFileOperation`: the system progress window, conflict
//! prompts and the Recycle Bin come for free. Names the Finder invents ("untitled folder",
//! "report copy.txt") are made here, where they are tested.
//!
//! Every function must run on a thread with COM initialised (`crate::ensure_com`).

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use windows::{
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, FileOperation, IFileOperation,
            IShellItem, SHCreateItemFromParsingName,
        },
    },
    core::{HSTRING, PCWSTR},
};

use crate::{ensure_com, tags};

/// Whether the shell may show its own dialogs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ui {
    /// Progress, conflict and error windows, owned by the Finder window.
    System,
    /// Nothing is shown; conflicts and errors fail the operation (used by the tests).
    Silent,
}

type Result<T> = std::result::Result<T, String>;

fn item(path: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None) }
        .map_err(|error| format!("\u{201c}{}\u{201d} cannot be found ({error})", path.display()))
}

fn new_operation(ui: Ui, owner: Option<HWND>, undo: bool) -> Result<IFileOperation> {
    ensure_com();
    let operation: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }.map_err(|error| error.to_string())?;
    let mut flags = FOF_NOCONFIRMMKDIR;
    if undo {
        flags |= FOF_ALLOWUNDO;
    }
    if ui == Ui::Silent {
        flags |= FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI;
    }
    unsafe {
        operation.SetOperationFlags(flags).map_err(|error| error.to_string())?;
        if let Some(owner) = owner {
            let _ = operation.SetOwnerWindow(owner);
        }
    }
    Ok(operation)
}

fn perform(operation: &IFileOperation) -> Result<()> {
    unsafe {
        operation.PerformOperations().map_err(|error| error.message())?;
        if operation.GetAnyOperationsAborted().map(|aborted| aborted.as_bool()).unwrap_or(false) {
            return Err("The operation was cancelled".into());
        }
    }
    Ok(())
}

// ---- names ------------------------------------------------------------------------------------

/// Why `name` cannot name a file on Windows, in words for the rename field.
pub fn check_name(name: &str) -> Result<()> {
    const BAD: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    const RESERVED: &[&str] =
        &["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];
    if name.trim().is_empty() {
        return Err("The name cannot be empty".into());
    }
    if let Some(bad) = name.chars().find(|c| BAD.contains(c) || c.is_control()) {
        return Err(format!("The name cannot contain \u{201c}{}\u{201d}", if bad.is_control() { ' ' } else { bad }));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("The name cannot end with a dot or a space".into());
    }
    let stem = name.split('.').next().unwrap_or(name).to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err(format!("\u{201c}{name}\u{201d} is a reserved name in Windows"));
    }
    if name.chars().count() > 255 {
        return Err("The name is too long".into());
    }
    Ok(())
}

/// The first of "name", "name 2", "name 3", ... that `taken` does not claim. The number goes before the extension.
pub fn numbered(name: &str, is_dir: bool, taken: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = split_ext(name, is_dir);
    if !taken(name) {
        return name.to_owned();
    }
    (2..).map(|n| format!("{stem} {n}{ext}")).find(|candidate| !taken(candidate)).expect("an unbounded range ends")
}

/// "report.txt" -> "report copy.txt", then "report copy 2.txt", ...
pub fn copy_name(name: &str, is_dir: bool, taken: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = split_ext(name, is_dir);
    let first = format!("{stem} copy{ext}");
    if !taken(&first) {
        return first;
    }
    (2..).map(|n| format!("{stem} copy {n}{ext}")).find(|candidate| !taken(candidate)).expect("an unbounded range ends")
}

fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name, ""),
    }
}

fn free_in(dir: &Path) -> impl Fn(&str) -> bool + '_ {
    move |name| dir.join(name).exists()
}

// ---- undo -------------------------------------------------------------------------------------

/// What undoes the last thing the Finder did (Edit > Undo). Deleting is undone from the Recycle Bin, not here.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// Rename `to` back to the name `from`.
    Rename { from: PathBuf, to: PathBuf },
    /// Move every `now` back to where it was (`original`).
    Move { pairs: Vec<(PathBuf, PathBuf)> },
    /// Throw the created items (copies, new folders) away.
    Remove { items: Vec<PathBuf> },
    /// Give every `now` of a batch rename its `original` name back, all at once.
    Renames { pairs: Vec<(PathBuf, PathBuf)> },
}

static UNDO: Mutex<Vec<(String, Undo)>> = Mutex::new(Vec::new());

pub(crate) fn remember(label: &str, undo: Undo) {
    let mut stack = UNDO.lock().unwrap();
    stack.push((label.to_owned(), undo));
    if stack.len() > 30 {
        stack.remove(0);
    }
}

/// The label of what Undo would do ("Rename", "Move", ...), if anything.
pub fn undo_label() -> Option<String> {
    UNDO.lock().unwrap().last().map(|(label, _)| label.clone())
}

/// Undo the last operation. Returns what was undone.
pub fn undo(ui: Ui, owner: Option<HWND>) -> Result<String> {
    let (label, step) = UNDO.lock().unwrap().pop().ok_or("Nothing to undo")?;
    match step {
        Undo::Rename { from, to } => {
            let name = from.file_name().ok_or("bad name")?.to_string_lossy().into_owned();
            rename_inner(&to, &name, ui, owner, false)?;
        }
        Undo::Move { pairs } => {
            for (original, now) in pairs {
                let target = original.parent().ok_or("bad path")?;
                move_inner(&[now], target, ui, owner, false)?;
            }
        }
        Undo::Remove { items } => trash_inner(&items, ui, owner)?,
        Undo::Renames { pairs } => {
            let now: Vec<PathBuf> = pairs.iter().map(|(_, now)| now.clone()).collect();
            let names: Vec<String> = pairs.iter().filter_map(|(original, _)| original.file_name()).map(|name| name.to_string_lossy().into_owned()).collect();
            crate::batch::rename_all(&now, &names, ui, owner)?;
        }
    }
    Ok(label)
}

// ---- operations -------------------------------------------------------------------------------

pub(crate) fn rename_inner(path: &Path, new_name: &str, ui: Ui, owner: Option<HWND>, record: bool) -> Result<PathBuf> {
    check_name(new_name)?;
    let target = path.with_file_name(new_name);
    let old_name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    if old_name == new_name {
        return Ok(path.to_path_buf());
    }
    // Case-only changes name the same file on Windows; anything else must not clobber a neighbour.
    if target.exists() && old_name.to_lowercase() != new_name.to_lowercase() {
        return Err(format!("A file named \u{201c}{new_name}\u{201d} already exists here"));
    }
    let operation = new_operation(ui, owner, false)?;
    unsafe { operation.RenameItem(&item(path)?, &HSTRING::from(new_name), None) }.map_err(|error| error.message())?;
    perform(&operation)?;
    tags::global().lock().unwrap().moved(path, &target);
    if record {
        remember("Rename", Undo::Rename { from: path.to_path_buf(), to: target.clone() });
    }
    Ok(target)
}

/// Rename one item. `new_name` is the whole new file name.
pub fn rename(path: &Path, new_name: &str, ui: Ui, owner: Option<HWND>) -> Result<PathBuf> {
    rename_inner(path, new_name, ui, owner, true)
}

/// A new empty folder in `dir`: "untitled folder", "untitled folder 2", ...
pub fn new_folder(dir: &Path, ui: Ui, owner: Option<HWND>) -> Result<PathBuf> {
    let name = numbered("untitled folder", true, &free_in(dir));
    let operation = new_operation(ui, owner, false)?;
    unsafe { operation.NewItem(&item(dir)?, FILE_ATTRIBUTE_DIRECTORY.0, &HSTRING::from(name.as_str()), PCWSTR::null(), None) }
        .map_err(|error| error.message())?;
    perform(&operation)?;
    let created = dir.join(&name);
    remember("New Folder", Undo::Remove { items: vec![created.clone()] });
    Ok(created)
}

/// Copy `items` into `dir`. A copy next to its original (same folder) becomes "name copy.ext".
/// Returns the paths that are new. What was already there under the same name is not among them, whatever the
/// person chose in the shell's conflict window, so Undo never throws it away.
pub fn copy_to(items: &[PathBuf], dir: &Path, ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>> {
    let created = copy_inner(items, dir, ui, owner)?;
    if !created.is_empty() {
        remember("Copy", Undo::Remove { items: created.clone() });
    }
    Ok(created)
}

fn copy_inner(items: &[PathBuf], dir: &Path, ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>> {
    let operation = new_operation(ui, owner, false)?;
    let destination = item(dir)?;
    let mut created = Vec::new();
    for source in items {
        let name = source.file_name().ok_or("bad path")?.to_string_lossy().into_owned();
        let is_dir = source.is_dir();
        let clashes = dir.join(&name).exists();
        // Into the folder it already lives in: "name copy"; into another folder with the same name: the shell asks.
        let same_folder = source.parent().is_some_and(|parent| parent.as_os_str().eq_ignore_ascii_case(dir.as_os_str()));
        let target_name = if same_folder && clashes { copy_name(&name, is_dir, &free_in(dir)) } else { name.clone() };
        unsafe { operation.CopyItem(&item(source)?, &destination, &HSTRING::from(target_name.as_str()), None) }
            .map_err(|error| error.message())?;
        let target = dir.join(&target_name);
        if !target.exists() {
            created.push(target);
        }
    }
    perform(&operation)?;
    created.retain(|path| path.exists());
    Ok(created)
}

/// File > Duplicate: a copy of each item beside it.
pub fn duplicate(items: &[PathBuf], ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>> {
    let mut made = Vec::new();
    for source in items {
        let dir = source.parent().ok_or("bad path")?;
        made.extend(copy_inner(std::slice::from_ref(source), dir, ui, owner)?);
    }
    remember("Duplicate", Undo::Remove { items: made.clone() });
    Ok(made)
}

fn move_inner(items: &[PathBuf], dir: &Path, ui: Ui, owner: Option<HWND>, record: bool) -> Result<Vec<PathBuf>> {
    let operation = new_operation(ui, owner, false)?;
    let destination = item(dir)?;
    let mut pairs = Vec::new();
    for source in items {
        let name = source.file_name().ok_or("bad path")?;
        let target = dir.join(name);
        if source.parent().is_some_and(|parent| parent.as_os_str().eq_ignore_ascii_case(dir.as_os_str())) {
            continue; // already there
        }
        if target.starts_with(source) {
            return Err("A folder cannot be moved into itself".into());
        }
        unsafe { operation.MoveItem(&item(source)?, &destination, PCWSTR::null(), None) }.map_err(|error| error.message())?;
        let taken = target.exists();
        pairs.push((source.clone(), target, taken));
    }
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let outcome = perform(&operation);
    let moved: Vec<PathBuf> = pairs.iter().map(|(_, to, _)| to.clone()).collect();
    // Only what certainly moved is remembered, also after a cancel. Where the name was taken the person may have
    // skipped it or kept both, and the item under that name can be the old one: Undo must not carry it away.
    let done: Vec<(PathBuf, PathBuf)> =
        pairs.into_iter().filter(|(from, to, taken)| !taken && !from.exists() && to.exists()).map(|(from, to, _)| (from, to)).collect();
    if !done.is_empty() {
        let mut store = tags::global().lock().unwrap();
        for (from, to) in &done {
            store.moved(from, to);
        }
        drop(store);
        if record {
            remember("Move", Undo::Move { pairs: done });
        }
    }
    outcome?;
    Ok(moved)
}

/// Move `items` into `dir`. Returns the new paths.
pub fn move_to(items: &[PathBuf], dir: &Path, ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>> {
    move_inner(items, dir, ui, owner, true)
}

fn trash_inner(items: &[PathBuf], ui: Ui, owner: Option<HWND>) -> Result<()> {
    let operation = new_operation(ui, owner, true)?;
    for path in items {
        unsafe { operation.DeleteItem(&item(path)?, None) }.map_err(|error| error.message())?;
    }
    perform(&operation)?;
    let mut store = tags::global().lock().unwrap();
    for path in items {
        store.removed(path);
    }
    Ok(())
}

/// Move to Trash (the Recycle Bin).
pub fn trash(items: &[PathBuf], ui: Ui, owner: Option<HWND>) -> Result<()> {
    trash_inner(items, ui, owner)
}

/// Delete without the Recycle Bin. Only for things the Finder made itself and the tests.
pub fn delete_forever(items: &[PathBuf], ui: Ui, owner: Option<HWND>) -> Result<()> {
    let operation = new_operation(ui, owner, false)?;
    for path in items {
        unsafe { operation.DeleteItem(&item(path)?, None) }.map_err(|error| error.message())?;
    }
    perform(&operation)?;
    let mut store = tags::global().lock().unwrap();
    for path in items {
        store.removed(path);
    }
    Ok(())
}

/// Open a file with its default app, or a folder in Explorer.
pub fn open(path: &Path) {
    macify_winshell::apps::open(&path.to_string_lossy());
}

/// Show the item selected in an Explorer window.
pub fn reveal(path: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{}", path.display())).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    #[test]
    fn names_are_checked_the_way_windows_does() {
        assert!(check_name("report.txt").is_ok());
        assert!(check_name("untitled folder 2").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("   ").is_err());
        assert!(check_name("a/b").is_err());
        assert!(check_name("what?").is_err());
        assert!(check_name("ends.").is_err());
        assert!(check_name("con").is_err());
        assert!(check_name("NUL.txt").is_err());
        assert!(check_name("console").is_ok());
        assert!(check_name(&"x".repeat(256)).is_err());
    }

    #[test]
    fn numbering_puts_the_number_before_the_extension() {
        let taken = |names: &'static [&'static str]| move |name: &str| names.contains(&name);
        assert_eq!(numbered("untitled folder", true, &taken(&[])), "untitled folder");
        assert_eq!(numbered("untitled folder", true, &taken(&["untitled folder"])), "untitled folder 2");
        assert_eq!(numbered("untitled folder", true, &taken(&["untitled folder", "untitled folder 2"])), "untitled folder 3");
        assert_eq!(copy_name("report.txt", false, &taken(&[])), "report copy.txt");
        assert_eq!(copy_name("report.txt", false, &taken(&["report copy.txt"])), "report copy 2.txt");
        assert_eq!(copy_name("archive.tar.gz", false, &taken(&[])), "archive.tar copy.gz");
        assert_eq!(copy_name("Photos", true, &taken(&[])), "Photos copy");
        assert_eq!(copy_name(".gitignore", false, &taken(&[])), ".gitignore copy");
    }

    #[test]
    fn rename_move_copy_and_delete_work_on_real_files_and_undo_steps_back() {
        let scratch = Scratch::new("ops");
        let (silent, none) = (Ui::Silent, None);
        let file = scratch.file("a.txt", "hello");
        let folder = scratch.dir("Folder");
        let deeper = scratch.dir("Folder/deeper");
        let other = scratch.dir("Other");

        // rename
        let renamed = rename(&file, "b.txt", silent, none).unwrap();
        assert!(renamed.exists() && !file.exists());
        assert!(rename(&renamed, "Folder", silent, none).is_err(), "an existing name is refused");
        assert!(rename(&renamed, "bad?name", silent, none).is_err());

        // new folder, numbered
        let first = new_folder(&scratch.0, silent, none).unwrap();
        let second = new_folder(&scratch.0, silent, none).unwrap();
        assert_eq!(first.file_name().unwrap(), "untitled folder");
        assert_eq!(second.file_name().unwrap(), "untitled folder 2");
        assert!(second.is_dir());

        // move into a folder, and not into itself
        let moved = move_to(std::slice::from_ref(&renamed), &folder, silent, none).unwrap();
        assert_eq!(moved, [folder.join("b.txt")]);
        assert!(moved[0].exists() && !renamed.exists());
        assert!(move_to(std::slice::from_ref(&folder), &deeper, silent, none).is_err(), "a folder cannot move into itself");

        // copy to another folder keeps the name; duplicate makes "copy" siblings
        let copied = copy_to(&moved, &other, silent, none).unwrap();
        assert_eq!(copied, [other.join("b.txt")]);
        let duplicated = duplicate(&moved, silent, none).unwrap();
        assert_eq!(duplicated, [folder.join("b copy.txt")]);
        assert_eq!(std::fs::read_to_string(&duplicated[0]).unwrap(), "hello");
        let again = duplicate(&moved, silent, none).unwrap();
        assert_eq!(again, [folder.join("b copy 2.txt")]);

        // the last thing done is on top of the undo stack
        assert_eq!(undo_label().as_deref(), Some("Duplicate"));
        delete_forever(&again, silent, none).unwrap();
        delete_forever(&duplicated, silent, none).unwrap();
        delete_forever(&copied, silent, none).unwrap();
        // forget the undo steps that now point at deleted items, then undo the move
        UNDO.lock().unwrap().retain(|(label, _)| label == "Move");
        assert_eq!(undo(silent, none).unwrap(), "Move");
        assert!(renamed.exists() && !folder.join("b.txt").exists());

        delete_forever(&[renamed, folder, other, first, second], silent, none).unwrap();
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 0);
    }

    #[test]
    fn a_case_only_rename_is_allowed_and_a_clash_is_not() {
        let scratch = Scratch::new("ops-case");
        let file = scratch.file("notes.txt", "x");
        scratch.file("taken.txt", "y");
        // (the global undo stack is left alone here: tests run in parallel)
        let upper = rename_inner(&file, "NOTES.txt", Ui::Silent, None, false).unwrap();
        assert!(std::fs::read_dir(&scratch.0).unwrap().any(|e| e.unwrap().file_name() == "NOTES.txt"));
        assert!(rename_inner(&upper, "taken.txt", Ui::Silent, None, false).is_err());
    }
}
