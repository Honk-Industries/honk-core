//! What commands changed, so that it can be shown and taken back.
//!
//! Before the first command of a turn that may change files, each file it could change is copied,
//! which on this file system takes no room and hardly any time. What is different after a command
//! goes into the thread, as it was before and after. Only the system decides what may be changed
//! (`exec`); nothing here does.
//!
//! Not seen: files that git ignores or whose names say that they are secret, and an empty folder.
//! Commands of two threads take turns in a folder, so neither is taken for the other. What anybody
//! else changes while a command runs counts as the command's.

use crate::config::ViewConfig;
use crate::durability::{durable_sync_dir, random_hex, sha256_hex, stage_blob, verify_blob_readonly, ExclusiveLock};
use crate::exec::{is_hidden, End, View, PATH};
use crate::helpers;
use crate::http_client::ReplyStatus;
use crate::interrupt::is_cancelled;
use crate::journal::{Journal, Outcome, Record, Speaker, FILE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{symlink, DirBuilderExt, DirEntryExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The copies of a turn, in the thread's folder. Afterwards they are gone, unless Skein was killed.
const COPIES: &str = "before";
const LIST: &str = "list.json";
/// A larger file is not kept, and so cannot be brought back. No command can write one.
const LARGE: u64 = 64 << 20;
/// Without git nobody says which files matter.
const MOST: usize = 20_000;
/// Of a patch in the record, in bytes, and of all patches of one command.
const PATCH: usize = 64 << 10;
const PATCHES: usize = 1 << 20;
/// What takes longer to compare is compared when somebody asks for it.
const LONG: u64 = 8 << 20;
const MORE: &str = "(there is more: skein diff)\n";
const LINK: u32 = libc::S_IFLNK as u32;

/// A file as it was. A link's content is where it leads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    /// `None`: it was too large, or could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    pub len: u64,
    /// Its kind and its permissions.
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub path: String,
    /// `None`: it was not there.
    pub before: Option<Kept>,
    pub after: Option<Kept>,
    /// Lines.
    pub added: u64,
    pub removed: u64,
    /// What `diff -u` says of it, up to a limit, so that it can be shown from the record alone.
    pub patch: String,
}

/// By this a file that was touched is told from one that was not. No program can set the last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    ino: u64,
    len: u64,
    mode: u32,
    changed: (i64, i64),
}

/// What stands where, by the names as the disk spells them. Several spellings can lead to one file:
/// upper and lower case, or an accent in two ways.
struct Disk {
    /// Below these no link is followed.
    folders: Vec<PathBuf>,
    /// The names in each folder that was looked at. `None`: it is no folder.
    known: HashMap<PathBuf, Option<HashMap<OsString, u64>>>,
}

impl Disk {
    fn new(folders: &[String]) -> Self {
        Self { folders: folders.iter().map(PathBuf::from).collect(), known: HashMap::new() }
    }

    fn names(&mut self, folder: &Path) -> io::Result<Option<&HashMap<OsString, u64>>> {
        if !self.known.contains_key(folder) {
            let is_folder = there(fs::symlink_metadata(folder))?.is_some_and(|m| m.is_dir());
            let names = match is_folder {
                true => {
                    Some(fs::read_dir(folder)?.map(|e| e.map(|e| (e.file_name(), e.ino()))).collect::<Result<_, _>>()?)
                }
                false => None,
            };
            self.known.insert(folder.to_path_buf(), names);
        }
        Ok(self.known[folder].as_ref())
    }

    /// The same path in the spelling of the disk. `None`: nothing is there, or a link is on the way.
    fn spelled(&mut self, path: &Path) -> io::Result<Option<PathBuf>> {
        if self.folders.iter().any(|f| f == path) {
            return Ok(Some(path.to_path_buf()));
        }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Ok(None) };
        let Some(parent) = self.spelled(parent)? else { return Ok(None) };
        let Some(names) = self.names(&parent)? else { return Ok(None) };
        if names.contains_key(name) {
            return Ok(Some(parent.join(name)));
        }
        let Some(m) = there(fs::symlink_metadata(parent.join(name)))? else { return Ok(None) };
        Ok(names.iter().find(|(_, ino)| **ino == m.ino()).map(|(n, _)| parent.join(n)))
    }
}

/// `None`, if nothing is there.
fn there<T>(got: io::Result<T>) -> io::Result<Option<T>> {
    match got {
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)) => Ok(None),
        got => got.map(Some),
    }
}

impl Stamp {
    /// Of an ordinary file or a link with exactly this name. An error: nobody can say what is there.
    fn of(path: &str, disk: &mut Disk) -> io::Result<Option<Self>> {
        if disk.spelled(Path::new(path))?.is_none_or(|p| p != Path::new(path)) {
            return Ok(None);
        }
        Self::at(path)
    }

    /// Of whatever the system finds there, however it spells it.
    fn at(path: &str) -> io::Result<Option<Self>> {
        let Some(m) = there(fs::symlink_metadata(path))? else { return Ok(None) };
        let kind = m.file_type();
        Ok((kind.is_file() || kind.is_symlink()).then(|| Self {
            ino: m.ino(),
            len: m.len(),
            mode: m.mode(),
            changed: (m.ctime(), m.ctime_nsec()),
        }))
    }

    fn is_link(&self) -> bool {
        self.mode & libc::S_IFMT as u32 == LINK
    }

    fn content(&self, path: &Path) -> Option<Vec<u8>> {
        match self.is_link() {
            true => fs::read_link(path).ok().map(|l| l.into_os_string().into_vec()),
            false if self.len > LARGE => None,
            false => fs::read(path).ok(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct List {
    folders: Vec<String>,
    /// Each file, and the number of its copy.
    files: BTreeMap<String, (Stamp, u64)>,
    next: u64,
    /// What git ignores, or what can be made again. A folder of which that is all is one name, with a `/` at its end.
    ignored: BTreeSet<String>,
}

/// The files as they were before the next command.
pub struct Before {
    thread: PathBuf,
    list: List,
    view: View,
}

impl Drop for Before {
    fn drop(&mut self) {
        let copies: Vec<u64> = self.list.files.values().map(|f| f.1).collect();
        let _ = side_by_side(&copies, |number| {
            let _ = fs::remove_file(self.copy(*number));
            Ok(())
        });
        let _ = fs::remove_dir_all(self.thread.join(COPIES));
    }
}

/// Lists files, and can change none.
fn reader(folders: &[String]) -> Result<View, String> {
    let cfg = ViewConfig {
        read: folders.to_vec(),
        write: Vec::new(),
        timeout_seconds: 60,
        max_output_bytes: 256 << 20,
        resolved: true,
        keys: Vec::new(),
        held: false,
        pages: false,
    };
    View::open(&cfg, None)
}

/// Most of the time for a small file is spent waiting for the disk, and four wait at once.
fn side_by_side<T: Sync, R: Send>(all: &[T], work: impl Fn(&T) -> Result<R, String> + Sync) -> Result<Vec<R>, String> {
    const FEW: usize = 64;
    let share = all.len().div_ceil(4).max(FEW);
    let done: Result<Vec<Vec<R>>, String> = std::thread::scope(|s| {
        let work = &work;
        let hands: Vec<_> = all.chunks(share).map(|some| s.spawn(move || some.iter().map(work).collect())).collect();
        hands.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("a copy was not finished".into()))).collect()
    });
    Ok(done?.into_iter().flatten().collect())
}

fn never() -> bool {
    false
}

/// What a command changed, why that may not be all, and what it made and deleted that is not followed.
struct Found {
    files: Vec<Change>,
    doubt: Option<String>,
    ignored: Vec<String>,
    lost: Vec<String>,
}

impl Before {
    fn take(thread: &Path, folders: &[String]) -> Result<Self, String> {
        let view = reader(folders)?;
        let copies = thread.join(COPIES);
        let bad = |e: std::io::Error| format!("{}: {e}", copies.display());
        fs::DirBuilder::new().mode(0o700).create(&copies).map_err(bad)?;
        let list = List { folders: folders.to_vec(), ..List::default() };
        let mut b = Self { thread: thread.to_path_buf(), list, view };
        b.renew()?;
        Ok(b)
    }

    /// Every file a command could change: those git knows or would add, or all if there is no git.
    /// Beside them, what git ignores.
    fn files(&self, disk: &mut Disk) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
        const HOW: &str = "if git rev-parse --git-dir >/dev/null 2>&1; then \
                           git ls-files -coz --exclude-standard 2>/dev/null && printf '//\\0' && \
                           git ls-files -oiz --exclude-standard --directory 2>/dev/null; \
                           else printf '/\\0'; find . -name .git -prune -o '(' -type f -o -type l ')' -print0 2>/dev/null; \
                           true; fi";
        let (mut files, mut ignored) = (BTreeSet::new(), BTreeSet::new());
        let mut folders = self.list.folders.clone();
        while let Some(folder) = folders.pop() {
            let quoted = folder.replace('\'', "'\\''");
            let done =
                self.view.run(&format!("PATH={PATH}; cd -- '{quoted}' && {HOW}"), Duration::from_secs(60), never)?;
            if done.end != End::Exited(0) || done.output.omitted() > 0 {
                return Err(format!("the files in {folder} could not be listed"));
            }
            let text = done.output.text();
            let (mut all, mut is_ignored, mut n) = (false, false, 0);
            // Where there is no git, a folder can say itself that it can be made again. Not one of
            // which something is followed already, or a command could hide what it does there.
            let is_followed = |f: &str| {
                let folder = format!("{folder}/{}", &f[2..]);
                self.list.files.range(folder.clone()..).next().is_some_and(|known| known.0.starts_with(&folder))
            };
            let tag = |name: &str| {
                let folder = name.strip_suffix("CACHEDIR.TAG").filter(|f| f.ends_with('/') && *f != "./");
                folder.filter(|f| !is_followed(f)).map(str::to_string)
            };
            let again: Vec<String> = text.split_terminator('\0').filter_map(tag).collect();
            for name in text.split_terminator('\0') {
                match name {
                    // Neither can be the name of a file.
                    "/" => all = true,
                    "//" => is_ignored = true,
                    _ => {
                        let path = Path::new(&folder).join(name.strip_prefix("./").unwrap_or(name));
                        if let Some(f) = again.iter().find(|f| all && name.starts_with(f.as_str())) {
                            ignored.insert(Path::new(&folder).join(&f[2..]).to_string_lossy().into_owned());
                            continue;
                        }
                        // The rules themselves are followed, or one could hide itself and what else is new.
                        if is_ignored && !path.ends_with(".gitignore") {
                            ignored.insert(path.to_string_lossy().into_owned());
                            continue;
                        }
                        let bad = |e: io::Error| format!("{}: {e}", path.display());
                        let is_folder = fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
                        let real = disk.spelled(&path).map_err(bad)?.unwrap_or(path);
                        let real = real.to_string_lossy().trim_end_matches('/').to_string();
                        // A repository within this one is listed as a folder.
                        if is_folder {
                            folders.push(real);
                        } else {
                            files.insert(real);
                        }
                        n += 1;
                    }
                }
            }
            if all && n > MOST {
                return Err(format!("{folder} is no git repository and holds more than {MOST} files"));
            }
        }
        files.extend(self.list.files.keys().cloned());
        // A folder says it for what is in it.
        let folders: Vec<String> = ignored.iter().filter(|i| i.ends_with('/')).cloned().collect();
        ignored.retain(|i| !folders.iter().any(|f| i != f && i.starts_with(f.as_str())));
        files.retain(|f| !is_hidden(Path::new(f)));
        Ok((files, ignored))
    }

    fn copy(&self, number: u64) -> PathBuf {
        self.thread.join(COPIES).join(number.to_string())
    }

    /// Copy what is new or different since the last look.
    fn renew(&mut self) -> Result<(), String> {
        let mut disk = Disk::new(&self.list.folders);
        let (files, ignored) = self.files(&mut disk)?;
        // Also if there is nothing yet, or after a kill nobody could tell what is new.
        let file = self.thread.join(COPIES).join(LIST);
        let mut news = self.list.ignored != ignored || !file.exists();
        self.list.ignored = ignored;
        let mut new = Vec::new();
        for path in files {
            // What cannot be looked at now is as good as not known.
            let now = Stamp::of(&path, &mut disk).unwrap_or(None);
            let old = self.list.files.get(&path);
            if old.map(|o| &o.0) == now.as_ref() {
                continue;
            }
            if let Some((_, number)) = old {
                let _ = fs::remove_file(self.copy(*number));
            }
            news = true;
            self.list.files.remove(&path);
            if now.is_some() {
                new.push((path, self.list.next));
                self.list.next += 1;
            }
        }
        let made = side_by_side(&new, |(path, number)| self.copy_one(path, *number))?;
        let made = new.into_iter().zip(made).filter_map(|((path, number), stamp)| Some((path, (stamp?, number))));
        self.list.files.extend(made);
        if news {
            let list = serde_json::to_vec(&self.list).map_err(|e| e.to_string())?;
            let new = file.with_extension("new");
            fs::write(&new, list).and_then(|()| fs::rename(&new, &file)).map_err(|e| format!("{LIST}: {e}"))?;
        }
        Ok(())
    }

    /// What it is right before it is copied, so that whatever the owner does later is seen as such.
    /// `None`: it is gone by now, as the temporary files of an editor are.
    fn copy_one(&self, path: &str, number: u64) -> Result<Option<Stamp>, String> {
        let bad = |e: io::Error| format!("{path} could not be copied: {e}");
        let Some(now) = Stamp::at(path).map_err(bad)? else { return Ok(None) };
        let to = self.copy(number);
        let made = match now.is_link() {
            true => fs::read_link(path).and_then(|l| symlink(l, &to)),
            // What takes no room may be large.
            false => fs::copy(path, &to).map(|_| ()),
        };
        match made {
            // A command cannot read it either. It could still put another in its place.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(Some(now)),
            other => Ok(there(other).map_err(bad)?.map(|()| now)),
        }
    }

    /// What is different now, why that may not be all, and what is new but ignored by git. `until`: only
    /// what was touched up to then, in seconds since 1970.
    fn changes(&self, until: Option<i64>) -> Result<Found, String> {
        let (mut out, mut doubt, mut room) = (Vec::new(), None, PATCHES);
        let mut disk = Disk::new(&self.list.folders);
        let (files, ignored) = self.files(&mut disk)?;
        for path in files {
            let old = self.list.files.get(&path);
            // It was there before, and only now it is no longer ignored. So it is the owner's.
            let was_ignored = |i: &String| path == *i || i.ends_with('/') && path.starts_with(i.as_str());
            if old.is_none() && self.list.ignored.iter().any(was_ignored) {
                continue;
            }
            let now = match Stamp::of(&path, &mut disk) {
                Ok(now) => now,
                Err(e) => {
                    doubt = old.map(|_| format!("nobody can tell what is in {path}: {e}")).or(doubt);
                    continue;
                }
            };
            let late = |s: &Stamp| until.is_some_and(|u| s.changed.0 > u);
            if old.map(|o| &o.0) == now.as_ref() || now.as_ref().is_some_and(late) {
                continue;
            }
            let was = old.map(|(s, number)| (s, s.content(&self.copy(*number))));
            let is = now.as_ref().map(|s| (s, s.content(Path::new(&path))));
            if let (Some((a, Some(x))), Some((b, Some(y)))) = (&was, &is) {
                if a.mode == b.mode && x == y {
                    continue;
                }
            }
            let keep = |of: Option<(&Stamp, Option<Vec<u8>>)>| -> Result<Option<Kept>, String> {
                let Some((stamp, content)) = of else { return Ok(None) };
                let kept = content.map(|c| stage_blob(&self.thread, &c)).transpose();
                let kept = kept.map_err(|e| format!("{path} could not be kept: {e}"))?;
                let len = kept.as_ref().map_or(stamp.len, |k| k.1);
                Ok(Some(Kept { blob: kept.map(|k| k.0), len, mode: stamp.mode }))
            };
            let (before, after) = (keep(was)?, keep(is)?);
            let mut change = Change { path, before, after, added: 0, removed: 0, patch: String::new() };
            let long = [&change.before, &change.after].into_iter().flatten().any(|k| k.len > LONG);
            if long || room == 0 {
                change.patch = MORE.into();
                out.push(change);
                continue;
            }
            // Behind its two lines of names.
            for line in change.unified(&self.thread, "").lines().skip(2) {
                change.added += u64::from(line.starts_with('+'));
                change.removed += u64::from(line.starts_with('-'));
                if change.patch.len() + line.len() < PATCH.min(room) {
                    change.patch += &format!("{line}\n");
                } else if !change.patch.ends_with(MORE) {
                    change.patch += MORE;
                }
            }
            room = room.saturating_sub(change.patch.len());
            out.push(change);
        }
        if !out.is_empty() {
            durable_sync_dir(&self.thread.join("blobs")).map_err(|e| format!("the changes could not be kept: {e}"))?;
        }
        // One that is followed, or holds one that is, was there before.
        let known = |new: &String| self.list.files.range(new.clone()..).next().is_some_and(|f| f.0.starts_with(new));
        let mut new: Vec<String> =
            ignored.into_iter().filter(|i| !self.list.ignored.contains(i) && !known(i)).collect();
        new.retain(|i| !is_hidden(Path::new(i)));
        let is_gone = |i: &&String| there(fs::symlink_metadata(i.trim_end_matches('/'))).is_ok_and(|m| m.is_none());
        let lost = self.list.ignored.iter().filter(is_gone).cloned().collect();
        Ok(Found { files: out, doubt, ignored: new, lost })
    }
}

/// What `diff -u` says of a file that is new, or gone.
fn whole(sign: char, text: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(text).ok().filter(|t| !t.is_empty() && !t.contains('\0'))?;
    let lines: Vec<&str> = text.split_terminator('\n').collect();
    let range = if lines.len() == 1 { "1".into() } else { format!("1,{}", lines.len()) };
    let mut out = if sign == '+' { format!("@@ -0,0 +{range} @@\n") } else { format!("@@ -{range} +0,0 @@\n") };
    lines.iter().for_each(|l| out += &format!("{sign}{l}\n"));
    if !text.ends_with('\n') {
        out += "\\ No newline at end of file\n";
    }
    Some(out)
}

impl Kept {
    fn read(&self, thread: &Path) -> Option<Vec<u8>> {
        verify_blob_readonly(thread, self.blob.as_ref()?, self.len).ok()
    }
}

impl Change {
    /// A patch, as `diff -u` writes it, with the path below `folder`.
    pub fn unified(&self, thread: &Path, folder: &str) -> String {
        // A name with a line end in it would write lines of the patch itself.
        let name = below(&self.path, Path::new(folder)).replace(|c: char| c.is_control(), "?");
        let name = name.trim_start_matches('/');
        let side = |k: &Option<Kept>, s: &str| k.as_ref().map_or("/dev/null".to_string(), |_| format!("{s}/{name}"));
        let (a, b) = (side(&self.before, "a"), side(&self.after, "b"));
        let file = |k: &Option<Kept>| match k {
            None => Some(PathBuf::from("/dev/null")),
            Some(k) => k.blob.as_ref().map(|b| thread.join("blobs").join(b)),
        };
        let text = match (&self.before, &self.after) {
            (None, Some(k)) => k.read(thread).and_then(|t| whole('+', &t)),
            (Some(k), None) => k.read(thread).and_then(|t| whole('-', &t)),
            _ => None,
        };
        if let Some(text) = text {
            return format!("--- {a}\n+++ {b}\n{text}");
        }
        if let (Some(from), Some(to)) = (file(&self.before), file(&self.after)) {
            let mut diff = Command::new("/usr/bin/diff");
            let done = diff.args(["-u", "-L", &a, "-L", &b]).args([from, to]).stdin(Stdio::null()).output();
            let out = done.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            if out.starts_with("--- ") {
                return out;
            }
        }
        let what = match (&self.before, &self.after) {
            (None, _) => "empty, or not text",
            (_, None) => "was empty, or not text",
            (Some(x), Some(y)) if x.blob == y.blob && x.blob.is_some() => "other permissions",
            _ => "not text, or too large to show",
        };
        format!("--- {a}\n+++ {b}\n{what}\n")
    }
}

/// A path as it is seen from a folder.
fn below(path: &str, folder: &Path) -> String {
    Path::new(path).strip_prefix(folder).unwrap_or(Path::new(path)).to_string_lossy().into_owned()
}

/// Two threads that change files in one folder, or in a folder and one below it, take turns. The lock
/// is the folder itself, and those above it are held together with others. `None`: somebody else is at
/// it, still at the time `until`.
fn hold(folders: &[String], until: Option<Instant>) -> Result<Option<Vec<ExclusiveLock>>, String> {
    let mut all: BTreeMap<&Path, bool> = BTreeMap::new();
    for folder in folders {
        for up in Path::new(folder).ancestors().skip(1) {
            all.entry(up).or_insert(false);
        }
        all.insert(Path::new(folder), true);
    }
    // Always in the same order, so that no two wait for each other.
    let mut held = Vec::new();
    for (folder, alone) in all {
        loop {
            match ExclusiveLock::try_folder(folder, alone) {
                Ok(Some(lock)) => break held.push(lock),
                Ok(None) if until.is_none_or(|u| Instant::now() >= u) || is_cancelled() => return Ok(None),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                // One that he cannot look into is not one that he works in.
                Err(_) if !alone => break,
                Err(e) => return Err(format!("{}: {e}", folder.display())),
            }
        }
    }
    Ok(Some(held))
}

/// Run one command and put on record what it changed.
pub fn around<T>(
    before: &mut Option<Before>,
    view: &View,
    j: &mut Journal,
    id: &str,
    wall: Duration,
    run: impl FnOnce() -> (T, Option<String>),
) -> Result<(T, Option<String>), String> {
    if view.writes().is_empty() {
        return Ok((run().0, None));
    }
    let turn = if view.held() { Ok(Some(Vec::new())) } else { hold(view.writes(), Some(Instant::now() + wall)) };
    let _held = match turn? {
        Some(held) => held,
        // It sees that itself, and does not run.
        None if is_cancelled() => return Ok((run().0, None)),
        None => return Err("another thread was changing files in this folder all the time".into()),
    };
    match before {
        Some(b) => b.renew()?,
        None => {
            let thread = j.dir().ok_or("files are changed only in a thread that is kept")?;
            *before = Some(Before::take(thread, view.writes())?);
        }
    }
    // For whoever finds this after a kill: it began now, and not when it was asked for.
    let list = j.dir().map(|d| d.join(COPIES).join(LIST)).and_then(|l| fs::File::options().write(true).open(l).ok());
    let _ = list.map(|l| l.set_modified(std::time::SystemTime::now()));
    let (done, doubt) = run();
    // It has run, so whatever is wrong now does not undo that.
    let trouble = before.as_ref().map_or(Ok(()), |b| record(b, j, id.to_string(), None, doubt));
    Ok((done, trouble.err().map(|e| format!("changes_not_kept: {e}"))))
}

fn record(b: &Before, j: &mut Journal, id: String, until: Option<i64>, doubt: Option<String>) -> Result<(), String> {
    match b.changes(until) {
        Ok(Found { files, doubt: unsure, ignored, lost }) => match doubt.or(unsure) {
            None if files.is_empty() && ignored.is_empty() && lost.is_empty() => Ok(()),
            // After a kill, and nothing is different.
            Some(_) if until.is_some() && files.is_empty() => Ok(()),
            doubt => j.append(Record::Changed { id, files, doubt, ignored, lost }),
        },
        Err(e) => {
            let doubt = Some(format!("what a command changed could not be told: {e}"));
            j.append(Record::Changed { id, files: Vec::new(), doubt, ignored: Vec::new(), lost: Vec::new() })
                .and(Err(e))
        }
    }
}

/// If Skein was killed during a command, put on record what that had changed.
pub fn recover(j: &mut Journal) -> Result<(), String> {
    const KILLED: &str =
        "Skein was killed while a command ran, so what was changed soon after that may not be its work";
    let Some(thread) = j.dir().map(Path::to_path_buf) else { return Ok(()) };
    let copies = thread.join(COPIES);
    if fs::symlink_metadata(&copies).is_err() {
        return Ok(());
    }
    let list = fs::read(copies.join(LIST)).ok().and_then(|l| serde_json::from_slice::<List>(&l).ok());
    let known = |id: &str| j.thread().records.iter().any(|r| matches!(r, Record::Changed { id: i, .. } if i == id));
    let open = j.thread().open_command().filter(|(id, _)| !known(id));
    if let (Some(list), Some((id, at))) = (list, open) {
        // A command runs for ten minutes at most, but it may have waited for the folder before that, and
        // a helper works for as long as it writes to its own record.
        let written = |f: &Path| fs::metadata(f).map_or(0, |m| m.mtime());
        let of_helpers = helpers::of(&thread).into_iter().map(|h| written(&h.join(FILE)));
        let last = of_helpers.fold(written(&copies.join(LIST)), i64::max);
        let until = Some(at.map_or(i64::MAX, |ms| last.max((ms / 1000) as i64) + 600));
        match reader(&list.folders) {
            // That nothing can be told is on record then, and is no reason not to go on.
            Ok(view) => drop(record(&Before { thread, list, view }, j, id, until, Some(KILLED.into()))),
            Err(e) => j.append(Record::Changed {
                id,
                files: Vec::new(),
                doubt: Some(format!("{KILLED}: {e}")),
                ignored: Vec::new(),
                lost: Vec::new(),
            })?,
        }
    }
    match fs::remove_dir_all(&copies) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", copies.display())),
        _ => Ok(()),
    }
}

/// What one turn changed.
#[derive(Default)]
pub struct Work {
    /// The first words of what he had asked for.
    pub asked: String,
    /// It was not he who asked, but the thread that sent this helper.
    pub for_lead: bool,
    /// Those of its commands that changed something.
    pub commands: Vec<String>,
    /// Each file once, from first to last.
    pub files: Vec<Change>,
    /// Why this may not be all, or not only the work of its commands.
    pub doubt: Option<String>,
    /// What its commands made that git ignores. That stays.
    pub ignored: Vec<String>,
    /// What they deleted of that kind. It stays away.
    pub lost: Vec<String>,
    /// Why a later turn may have changed something as well, of which nothing is known.
    pub later: Option<String>,
    /// The folders its commands could change, whatever the thread may change now.
    pub writes: Vec<String>,
    pub undone: bool,
}

/// The first words, however much he wrote.
fn first_words(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.chars().count() + word.chars().count() > 27 {
            // One that is longer than all of this is a path or an address.
            let begin = if out.is_empty() { word.chars().take(27).collect() } else { String::new() };
            return out + &begin + " …";
        }
        out += if out.is_empty() { "" } else { " " };
        out += word;
    }
    out
}

/// The last turn that changed anything and was not taken back yet. If there is none, the one that was
/// taken back last. `folder`: the thread's.
pub fn last(records: &[Record], folder: &Path) -> Option<Work> {
    #[derive(Default)]
    struct Turn<'a> {
        asked: &'a str,
        for_lead: bool,
        commands: Vec<String>,
        files: BTreeMap<&'a str, Change>,
        doubt: Option<String>,
        ignored: Vec<String>,
        lost: Vec<String>,
        writes: Vec<String>,
    }
    let mut writes: &[String] = &[];
    let is_empty = |t: &Turn| t.files.is_empty();
    let (mut turns, mut undone) = (vec![Turn::default()], None);
    let mut answered = false;
    for r in records {
        match r {
            Record::Receipt { outcome: Outcome::Model(m), .. } => {
                answered = m.status == ReplyStatus::Completed && m.tool_calls.is_empty();
            }
            // What he says while it works belongs to the same turn.
            Record::Say { note, text, by, .. } if note.is_none() || answered => {
                turns.push(Turn { asked: text, for_lead: *by == Some(Speaker::Lead), ..Turn::default() });
            }
            Record::Terms(t) => writes = &t.writes,
            Record::Changed { id, files, doubt, ignored, lost } => {
                let Some(turn) = turns.last_mut() else { continue };
                turn.commands.push(id.clone());
                let new: Vec<_> = writes.iter().filter(|w| !turn.writes.contains(w)).cloned().collect();
                turn.writes.extend(new);
                turn.ignored.extend_from_slice(ignored);
                turn.lost.extend_from_slice(lost);
                turn.doubt = turn.doubt.take().or(doubt.clone());
                for f in files {
                    let known = turn.files.entry(&f.path).or_insert_with(|| Change {
                        added: 0,
                        removed: 0,
                        patch: String::new(),
                        after: f.before.clone(),
                        ..f.clone()
                    });
                    // Between two commands it was his to change, and that must not be lost.
                    if known.after != f.before {
                        let what = format!("{} was also changed by someone else meanwhile", below(&f.path, folder));
                        turn.doubt.get_or_insert(what);
                    }
                    known.after.clone_from(&f.after);
                    known.added += f.added;
                    known.removed += f.removed;
                }
                // One that came to nothing in the end is no change.
                turn.files.retain(|_, c| c.before != c.after);
            }
            Record::Undone { .. } => {
                while let Some(turn) = turns.pop() {
                    if !is_empty(&turn) {
                        undone = Some(turn);
                        break;
                    }
                }
                turns.push(Turn::default());
            }
            _ => {}
        }
    }
    let later = turns.iter().rev().take_while(|t| is_empty(t)).find_map(|t| t.doubt.clone());
    let left = turns.into_iter().rev().find(|t| !is_empty(t));
    let is_undone = left.is_none();
    left.or(undone).map(|t| Work {
        asked: first_words(t.asked),
        for_lead: t.for_lead,
        commands: t.commands,
        files: t.files.into_values().collect(),
        doubt: t.doubt,
        ignored: t.ignored,
        lost: t.lost,
        later,
        writes: t.writes,
        undone: is_undone,
    })
}

/// A file now, beside what a turn made of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Now {
    AsBefore,
    AsAfter,
    /// Where a file was is a folder.
    Folder,
    Other,
}

fn now(c: &Change, disk: &mut Disk) -> io::Result<(Now, Option<Stamp>)> {
    let now = Stamp::of(&c.path, disk)?;
    let other = now.is_none() && disk.spelled(Path::new(&c.path))?.is_some_and(|p| p == Path::new(&c.path));
    let digest = now.as_ref().and_then(|s| s.content(Path::new(&c.path))).map(|b| sha256_hex(&b));
    let is = |k: &Option<Kept>| match (k, &now) {
        (None, None) => !other,
        (Some(k), Some(s)) => k.mode == s.mode && k.blob.is_some() && k.blob == digest,
        _ => false,
    };
    let how = match () {
        () if is(&c.before) => Now::AsBefore,
        () if is(&c.after) => Now::AsAfter,
        () if other => Now::Folder,
        () => Now::Other,
    };
    Ok((how, now))
}

impl Work {
    /// Whether it still stands, by the files as they are now and not by what is on record.
    pub fn standing(&self, folder: &Path) -> String {
        let (mut back, mut other) = (Vec::new(), Vec::new());
        let mut disk = Disk::new(&self.writes);
        for c in &self.files {
            match now(c, &mut disk) {
                Ok((Now::AsBefore, _)) => back.push(below(&c.path, folder)),
                Ok((Now::AsAfter, _)) => {}
                _ => other.push(below(&c.path, folder)),
            }
        }
        let all_back = back.len() == self.files.len();
        match self.doubt.as_ref().filter(|_| !self.undone) {
            _ if self.undone && all_back => "undone: the files are as they were before".into(),
            _ if self.undone => "undone, and other changes were made since".into(),
            Some(doubt) => format!("undo will not touch this: {doubt}"),
            None if all_back => "not in place any more: the files are as they were before".into(),
            None if !other.is_empty() => {
                format!("changed since, so undo will not touch any of it: {}", other.join(", "))
            }
            None if !back.is_empty() => {
                format!("in place, except what is as it was before already: {}", back.join(", "))
            }
            None => "in place: undo takes all of it back".into(),
        }
    }
}

pub const FOR_LEAD: &str = "what a helper changed for the thread that sent it is undone with that thread";

/// Bring back the files as they were before the last turn that changed any. None is touched unless all
/// are as that turn left them, and it is known that nobody else had a hand in them. Broken off, it can
/// simply be done again: what is back already counts as done. So it is on record once all is.
/// What was done, file by file.
pub fn undo(j: &mut Journal) -> Result<(Work, Vec<String>), String> {
    recover(j)?;
    let thread = j.dir().ok_or("this thread is not kept")?.to_path_buf();
    let folder = j.thread().terms().map_or(PathBuf::new(), |t| PathBuf::from(&t.folder));
    let work = last(&j.thread().records, &folder).filter(|w| !w.undone);
    let work = work.ok_or("no change of this thread is left to undo")?;
    if work.for_lead {
        // They are on record there too, and that model has to be told.
        return Err(FOR_LEAD.into());
    }
    let refuse = |why: String| Err(format!("nothing was undone: {why}"));
    let Some(_held) = hold(&work.writes, None)? else {
        return refuse("another thread is changing files in this folder. Try again when its command is done".into());
    };
    let (mut back, mut todo) = (Vec::new(), Vec::new());
    let mut done = Vec::new();
    let mut disk = Disk::new(&work.writes);
    for c in &work.files {
        let name = below(&c.path, &folder);
        let now = match now(c, &mut disk) {
            Err(e) => return refuse(format!("{name}: {e}")),
            Ok((Now::Folder, _)) => return refuse(format!("{name} is a folder now. Move it away, and try again")),
            Ok((Now::Other, _)) => return refuse(format!("{name} was changed since")),
            Ok((Now::AsBefore, _)) => {
                done.push(format!("as before already: {name}"));
                back.push(name);
                continue;
            }
            Ok((Now::AsAfter, now)) => now,
        };
        let content = match &c.before {
            None => None,
            Some(Kept { blob: Some(b), len, .. }) => Some(verify_blob_readonly(&thread, b, *len)?),
            Some(_) => return refuse(format!("{name} was too large to be kept")),
        };
        todo.push((name, c, now, content));
    }
    if let Some(doubt) = work.doubt.as_ref().filter(|_| !todo.is_empty()) {
        return refuse(doubt.clone());
    }
    // First what goes. Two names that differ in case only are one file to the disk.
    todo.sort_by_key(|t| t.3.is_some());
    let mut left = todo.into_iter();
    while let Some((name, c, was, content)) = left.next() {
        let what = if content.is_some() { "restored" } else { "removed" };
        // Nobody else had time to change it, or it is not touched.
        let result = match Stamp::at(&c.path) {
            Ok(now) if now == was => put(c, content).map_err(|e| e.to_string()),
            Ok(_) => Err("it was changed just now".to_string()),
            Err(e) => Err(e.to_string()),
        };
        if let Err(e) = result {
            if back.is_empty() {
                return refuse(format!("{name}: {e}"));
            }
            let rest: Vec<_> = std::iter::once(name.clone()).chain(left.map(|l| l.0)).collect();
            return Err(format!(
                "only a part was undone. {name}: {e}. As before: {}. Not yet: {}. Undo it again for the rest",
                back.join(", "),
                rest.join(", ")
            ));
        }
        done.push(format!("{what} {name}"));
        back.push(name);
    }
    let files = work.files.iter().map(|c| c.path.clone()).collect();
    j.append(Record::Undone { files, asked: work.asked.clone(), commands: work.commands.clone() })?;
    Ok((work, done))
}

fn put(c: &Change, content: Option<Vec<u8>>) -> io::Result<()> {
    let path = Path::new(&c.path);
    let (Some(kept), Some(content)) = (&c.before, content) else { return fs::remove_file(path) };
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    if parent.canonicalize()? != parent {
        return Err(io::Error::other("a link leads to another folder now"));
    }
    let new = parent.join(format!(".skein-{}", random_hex().map_err(io::Error::other)?));
    let made = match kept.mode & libc::S_IFMT as u32 == LINK {
        true => symlink(std::ffi::OsStr::from_bytes(&content), &new),
        false => fs::write(&new, content)
            .and_then(|()| fs::set_permissions(&new, fs::Permissions::from_mode(kept.mode & 0o777))),
    };
    made.and_then(|()| fs::rename(&new, path)).inspect_err(|_| drop(fs::remove_file(&new)))
}
