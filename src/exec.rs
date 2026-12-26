//! Shell commands in a view.
//!
//! The view is the permission. A command may do anything the operating system lets it, and it lets
//! it read the named folders and the system's own programs, write to a temporary folder that is
//! deleted afterwards, and nothing else: no network, no home folder, no key. Where the view says so,
//! it may also change the files of a folder, which `changes` puts on record.
//!
//! Known limits, all on macOS:
//! - A command can read the environment and arguments of other programs of the same user.
//!   No sandbox rule prevents it, so secrets do not belong in environments.
//! - If Skein is killed outright, a process that has left the group of its command, or that has
//!   killed the companion first, goes on. It stays confined and limited in processor time.
//! - If Skein is killed outright, the command ends with it but its temporary folder stays until
//!   macOS clears old ones.
//! - Files with secrets are known by their names only (`SECRETS`). A key in any other file can be
//!   read, and so can one that was committed, through git.
//! - The names of this computer and user, its main disk and what software it has are visible.
//! - Programs that insist on `/tmp` fail. Apple's `diff` does when it compares a pipe.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::config::ViewConfig;
use crate::journal::Used;
#[cfg(target_os = "macos")]
use crate::spawn::Mark;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Whether this system can keep a command to its folders. Nothing runs where none can.
pub const POSSIBLE: bool = cfg!(target_os = "macos");
const NOT_HERE: &str = "commands need macOS for now: nothing here would keep them to their folders. A role whose \
                        view is null only talks";

/// A view whose folders exist and were checked.
#[derive(Debug, Clone)]
pub struct View {
    folders: Vec<String>,
    /// Whose files a command may change.
    writes: Vec<String>,
    /// Skein's own, which no command can read.
    own: Vec<String>,
    /// No command can read a path that starts with one of these.
    keys: Vec<String>,
    timeout: Duration,
    max_output: usize,
    /// Whoever sent this helper has the folders to himself already.
    held: bool,
    /// It holds public pages and nothing of the owner's.
    pages: bool,
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Exited(i32),
    Signalled(i32),
    TimedOut,
    Cancelled,
}

#[derive(Debug)]
pub struct Finished {
    pub end: End,
    pub output: Output,
    /// Why something it started may still be running.
    pub left: Option<String>,
    pub used: Option<Used>,
    /// Its temporary folder, if that was not deleted, because it moved a `.git` or a secret there.
    pub kept: Option<String>,
}

/// The start and the end of what a command printed. A read-only command can simply be run again
/// for the rest.
#[derive(Debug, Default)]
pub struct Output {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: u64,
}

impl Output {
    pub(crate) fn push(&mut self, bytes: &[u8], max: usize) {
        self.total += bytes.len() as u64;
        let (first, rest) = bytes.split_at(bytes.len().min((max / 2).saturating_sub(self.head.len())));
        self.head.extend_from_slice(first);
        self.tail.extend(&rest[rest.len().saturating_sub(max - max / 2)..]);
        self.tail.drain(..self.tail.len().saturating_sub(max - max / 2));
    }

    pub fn omitted(&self) -> u64 {
        self.total - (self.head.len() + self.tail.len()) as u64
    }

    pub fn text(&self) -> String {
        let mut all = self.head.clone();
        if self.omitted() > 0 {
            all.extend(format!("\n[{} bytes omitted]\n", self.omitted()).bytes());
        }
        all.extend(&self.tail);
        String::from_utf8_lossy(&all).into_owned()
    }
}

impl View {
    pub fn open(cfg: &ViewConfig, credential_file: Option<&str>) -> Result<Self, String> {
        if !POSSIBLE {
            return Err(NOT_HERE.to_string());
        }
        let homes = homes(std::env::var_os("HOME").as_deref())?;
        let own = homes.iter().flat_map(|h| OWN.map(|o| h.join(o))).map(|o| plain_path(&o.canonicalize().unwrap_or(o)));
        let own = own.collect::<Result<Vec<_>, _>>()?;
        let mut folders = Vec::new();
        for folder in &cfg.read {
            let real = real_path("view folder", folder)?;
            if !real.is_dir() {
                return Err(format!("view folder {folder:?} is not a folder"));
            }
            if cfg.resolved && plain_path(&real)? != *folder {
                return Err(format!(
                    "view folder {folder:?} leads to {} since a moment ago; nothing was run",
                    real.display()
                ));
            }
            if homes.iter().any(|h| h.starts_with(&real)) {
                return Err(format!("view folder {folder:?} would expose the whole home folder"));
            }
            if own.iter().any(|o| real.starts_with(o)) {
                return Err(format!("view folder {folder:?} is where Skein keeps keys and other threads"));
            }
            folders.push(plain_path(&real)?);
        }
        let mut keys = Vec::new();
        if let Some(file) = credential_file {
            keys.push(plain_path(&real_path("credential_file", file)?)?);
        }
        // Those of other routes need not exist.
        for file in cfg.keys.iter().filter(|f| Path::new(f).exists()) {
            keys.push(plain_path(&real_path("credential_file", file)?)?);
        }
        let mut writes = Vec::new();
        for folder in &cfg.write {
            let real = real_path("view folder", folder)?;
            if !real.is_dir() || !folders.iter().any(|f| real.starts_with(f)) {
                return Err(format!("view.write: {folder:?} is not a folder in one that view.read names"));
            }
            if cfg.resolved && plain_path(&real)? != *folder {
                return Err(format!("view folder {folder:?} leads elsewhere since a moment ago; nothing was run"));
            }
            // A folder on the way to them could be given another name, and they would be found by it.
            if let Some(p) = own.iter().chain(&keys).find(|p| Path::new(p).starts_with(&real)) {
                return Err(format!("view.write: {folder:?} holds {p}, which no command may touch"));
            }
            writes.push(plain_path(&real)?);
        }
        Ok(Self {
            folders,
            writes,
            own,
            keys,
            timeout: Duration::from_secs(cfg.timeout_seconds),
            max_output: cfg.max_output_bytes,
            held: cfg.held,
            pages: cfg.pages,
        })
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// The folders whose files a command may change.
    pub fn writes(&self) -> &[String] {
        &self.writes
    }

    /// `requests`: how many the role allows for one turn. Whoever does not know that spends them all on
    /// reading.
    pub fn tool_schema(&self, requests: u32) -> Value {
        self.schema(
            requests,
            &format!("in {}. Readable folders: {}. {}", self.folders[0], self.folders.join(", "), self.may()),
        )
    }

    /// For the one that reads the web. The name of its folder is another one each time, and none of its
    /// business.
    pub fn pages_schema(&self, requests: u32) -> Value {
        let there = format!(
            "in the folder of the pages you opened, each a file N.txt. Beside them there is nothing to read, nothing \
             can be changed, commands have no network, and there are no programs but {}",
            READERS.join(", ")
        );
        self.schema(requests, &there)
    }

    fn may(&self) -> String {
        match self.writes.as_slice() {
            // Otherwise "I can't" is all he hears, and nothing tells him that another role can.
            [] => "Nothing there can be changed and there is no network. If the user asks for a change, say what it \
                   would be, and that they can go on in a role that may make it: /role lists them"
                .to_string(),
            some => format!(
                "Files in {} can be changed, for example with git apply, perl -pi or a here-document. Each change is \
                 kept and shown to the user, who can undo it. Nothing else can be changed, and neither can .git or \
                 the settings of editors and agents. There is no network",
                some.join(", ")
            ),
        }
    }

    fn schema(&self, requests: u32, place: &str) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": "exec",
                "description": format!(
                    "Run a shell command (sh, with [[ ]] and <( )) {place}. $TMPDIR is writable and deleted afterwards. \
                     Output beyond {} bytes loses its middle, and omitted_bytes says how much. You have not \
                     seen that part: read it in smaller pieces before you say what it holds or lacks. One turn has \
                     {requests} requests, the last of them for your answer: put commands that do not depend on \
                     each other into one reply. When it is time to answer, a message from Skein says so.",
                    self.max_output
                ),
                "parameters": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["command"],
                    "properties": {"command": {"type": "string"}}
                }
            }
        })
    }

    /// Folder names enter as parameters, never as part of the profile's text. A clone of a folder would
    /// take along what is closed by its place, since only the folder itself is looked at. One of a file
    /// is asked about like any reading of it, and many programs copy that way and no other.
    fn profile(&self) -> String {
        let params = |f: &dyn Fn(usize) -> String| -> String { (0..self.folders.len()).map(f).collect() };
        let folders = params(&|i| format!(" (subpath (param \"FOLDER{i}\"))"));
        let parents = params(&|i| format!(" (path-ancestors (param \"FOLDER{i}\"))"));
        let changes = match self.writes.len() {
            0 => String::new(),
            n => {
                let all: String = (0..n).map(|i| format!(" (subpath (param \"WRITE{i}\"))")).collect();
                // The folder itself stays where it is, and with it what is closed in it.
                let itself = all.replace("(subpath ", "(literal ");
                format!("(allow file-write*{all})\n(deny file-write-unlink{itself})\n{ELSEWHERE}")
            }
        };
        let own: String = (0..self.own.len()).map(|i| format!(" (subpath (param \"OWN{i}\"))")).collect();
        let keys: String = (0..self.keys.len()).map(|i| format!(" (prefix (param \"KEY{i}\"))")).collect();
        format!(
            r#"{BASE}
(allow file-read-metadata file-test-existence{parents} (path-ancestors (param "TMP")))
(allow file-read* file-test-existence{folders})
{GIT}
(allow file-read* file-test-existence file-write* (subpath (param "TMP")))
{changes}
(allow mach-lookup (global-name (param "MARK")))
(deny file-write-flags file-write-setugid)
(deny file-clone (vnode-type DIRECTORY))
{SECRETS}
(deny file-read* file-test-existence file-write*{own}{keys})
{}
"#,
            if self.pages { for_pages() } else { String::new() }
        )
    }
}

/// The home folders no view may hold: the one the system has on record, and the one `HOME` names,
/// which anybody can change and so cannot hide the first.
pub fn homes(named: Option<&OsStr>) -> Result<[PathBuf; 2], String> {
    let own = passwd_home()?;
    let named = named.filter(|h| !h.is_empty()).map_or_else(|| own.clone(), PathBuf::from);
    let real = |what: &str, home: PathBuf| {
        let climbs = home.components().any(|c| c == std::path::Component::ParentDir);
        if !home.is_absolute() || climbs || plain_path(&home).is_err() {
            return Err(format!("{what} is not a plain path: {home:?}"));
        }
        Ok(home.canonicalize().unwrap_or(home))
    };
    Ok([real("the home folder on record", own)?, real("HOME", named)?])
}

fn passwd_home() -> Result<PathBuf, String> {
    let mut buf = vec![0u8; 16_384];
    loop {
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let rc = unsafe { libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr().cast(), buf.len(), &mut found) };
        match rc {
            0 if !found.is_null() && !pwd.pw_dir.is_null() => {
                let dir = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) };
                return Ok(PathBuf::from(OsStr::from_bytes(dir.to_bytes())));
            }
            0 => return Err("the system has no home folder on record for this user".to_string()),
            libc::EINTR => {}
            libc::ERANGE if buf.len() < 1_048_576 => buf.resize(buf.len() * 2, 0),
            _ => return Err(format!("the home folder on record: {}", std::io::Error::from_raw_os_error(rc))),
        }
    }
}

/// The path the kernel will check. `/System/Volumes/Data` is a second spelling of every user
/// folder that resolving does not remove, and no rule here would recognize it.
fn real_path(what: &str, path: &str) -> Result<PathBuf, String> {
    let real = fs::canonicalize(path).map_err(|e| format!("{what} {path:?}: {e}"))?;
    if real.starts_with("/System/Volumes") {
        return Err(format!("{what} {path:?}: use its ordinary path"));
    }
    Ok(real)
}

pub(crate) fn plain_path(path: &Path) -> Result<String, String> {
    match path.to_str() {
        Some(p) if !p.bytes().any(|b| b.is_ascii_control()) => Ok(p.to_string()),
        _ => Err(format!("path {path:?} is not plain text")),
    }
}

/// Everything is denied, then what programs need is named. Apple's usual `system.sb` is not
/// imported: it opens services such as preferences, and a later blanket `deny` does not take back
/// an earlier `allow` that names something.
const BASE: &str = r#"(version 1)
(deny default)
(deny file-test-existence)
(import "dyld-support.sb")
(allow syscall* mach-bootstrap)
(deny syscall-unix (syscall-number SYS_getfsstat SYS_getfsstat64))
(allow sysctl-read)
(allow process-fork process-exec file-map-executable)
(allow signal (target same-sandbox))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.system.opendirectoryd.membership")
  (global-name "com.apple.system.notification_center"))
(allow ipc-posix-shm-read* (ipc-posix-name "apple.shm.notification_center"))
(allow file-read* file-test-existence file-write-data
  (literal "/dev/null") (literal "/dev/zero") (subpath "/dev/fd")
  (literal "/dev/stdin") (literal "/dev/stdout") (literal "/dev/stderr"))
(allow file-read* file-test-existence
  (literal "/") (literal "/dev/random") (literal "/dev/urandom")
  (subpath "/bin") (subpath "/sbin") (subpath "/usr") (subpath "/System") (subpath "/Library/Apple")
  (subpath "/Library/Developer") (subpath "/Applications/Xcode.app")
  (subpath "/opt/homebrew/bin") (subpath "/opt/homebrew/sbin") (subpath "/opt/homebrew/opt")
  (subpath "/opt/homebrew/lib") (subpath "/opt/homebrew/libexec") (subpath "/opt/homebrew/share")
  (subpath "/opt/homebrew/include") (subpath "/opt/homebrew/Cellar")
  (subpath "/etc") (subpath "/private/etc") (subpath "/private/var/select") (subpath "/private/var/db/timezone")
  (literal "/private/var/db/xcode_select_link") (subpath "/private/var/db/dyld"))
(deny file-read* file-test-existence (subpath "/System/Volumes/Data"))
(allow file-read-metadata file-test-existence
  (literal "/tmp") (literal "/var") (literal "/dev") (literal "/opt")
  (literal "/opt/homebrew") (literal "/Applications") (literal "/Library") (literal "/private/var/db"))
"#;

/// What a command of a web helper can start. No program that others are written in is among them: one could
/// read the arguments of the owner's other programs, which no rule of the sandbox prevents.
const READERS: [&str; 20] = [
    "awk", "cat", "comm", "cut", "diff", "echo", "egrep", "fgrep", "grep", "head", "jq", "ls", "nl", "paste", "sed",
    "sort", "tail", "tr", "uniq", "wc",
];

/// The sandbox of such a helper: a stranger may be speaking through it. So it can't tell who the owner is, what
/// this computer is called or what is installed on it.
fn for_pages() -> String {
    let mine = ["/bin/sh", "/bin/bash", "/bin/zsh"].map(String::from).into_iter();
    let all = mine.chain(READERS.iter().flat_map(|r| [format!("/bin/{r}"), format!("/usr/bin/{r}")]));
    let all: String = all.map(|p| format!(" (literal \"{p}\")")).collect();
    format!(
        r#"(deny process-exec)
(allow process-exec{all})
(deny sysctl-read)
(allow sysctl-read (sysctl-name-prefix "hw.") (sysctl-name "kern.argmax"))
(deny process-info*)
(allow process-info* (target self))
(deny mach-lookup)
(allow mach-lookup (global-name (param "MARK")))
(deny file-read-data (subpath "/private/etc") (subpath "/opt") (subpath "/usr/local") (subpath "/Applications")
  (subpath "/Library"))"#
    )
}

/// Skein's own folders in a home: settings and keys of every route, and all threads.
const OWN: [&str; 2] = [".config/skein", ".local/state/skein"];

/// The settings of a repository can hold a token in an address. Refused, every git command would
/// fail; as a file that is not there, git goes on without it. The temporary folder is exempt.
const GIT: &str = r#"(deny (with errno ENOENT) file-read* file-test-existence
  (regex #"/\.[gG][iI][tT]/([mM][oO][dD][uU][lL][eE][sS]/.*/)?[cC][oO][nN][fF][iI][gG]$"))"#;

/// What programs outside of the sandbox run or obey without being asked: git, hooks, editors and
/// agents. A command that could write there would get out by it. Any folder with a `HEAD` can be a
/// repository. `.docker` and `.cargo` hold a secret, which another name of the folder would uncover. In the
/// temporary folder too, or it could be made there and moved.
const ELSEWHERE: &str = r#"(deny file-write*
  (regex #"\.[gG][iI][tT](/|$)")
  (regex #"/[hH][eE][aA][dD]$")
  (regex #"/\.[cC][aA][rR][gG][oO]$")
  (regex #"/\.([hH][uU][sS][kK][yY]|[gG][iI][tT][hH][oO][oO][kK][sS]|[cC][lL][aA][uU][dD][eE]|[cC][oO][dD][eE][xX]|[sS][kK][eE][iI][nN]|[aA][gG][eE][nN][tT][sS]|[cC][uU][rR][sS][oO][rR]|[gG][eE][mM][iI][nN][iI]|[vV][sS][cC][oO][dD][eE]|[iI][dD][eE][aA]|[zZ][eE][dD]|[dD][eE][vV][cC][oO][nN][tT][aA][iI][nN][eE][rR]|[dD][oO][cC][kK][eE][rR]|[mM][cC][pP]\.[jJ][sS][oO][nN])(/|$)"))"#;

/// The same names, and those of `SECRETS`, for what is not asked of the system.
fn is_closed(name: &str) -> bool {
    const NAMES: [&str; 15] = [
        "head",
        ".husky",
        ".githooks",
        ".claude",
        ".codex",
        ".skein",
        ".agents",
        ".cursor",
        ".gemini",
        ".vscode",
        ".idea",
        ".zed",
        ".devcontainer",
        ".docker",
        ".mcp.json",
    ];
    let name = name.to_lowercase();
    is_secret(&name) || name.ends_with(".git") || NAMES.contains(&name.as_str())
}

/// Whether a file or folder of this name is taken to hold a secret. `SECRETS` says the same to the system.
fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    let names = [
        ".ssh",
        ".aws",
        ".gnupg",
        ".hermes",
        ".netrc",
        ".kube",
        ".docker",
        "keychains",
        ".env",
        ".envrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
        ".git-credentials",
        ".credentials.json",
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
    ];
    names.contains(&name.as_str())
        || [".env.", ".envrc."].iter().any(|s| name.starts_with(s))
        || [".pem", ".key", ".p12", ".pfx"].iter().any(|e| name.ends_with(e))
}

/// Whether no command can read or change this file, because of its name or of a folder it is in.
pub fn is_hidden(path: &Path) -> bool {
    let of_cargo = [".cargo/credentials", ".cargo/credentials.toml"];
    path.iter().any(|name| is_secret(&name.to_string_lossy())) || of_cargo.iter().any(|f| path.ends_with(f))
}

/// Something in a folder that no command can have made there.
fn holds_closed(folder: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let open = fs::read_dir(folder).or_else(|_| {
        // A command can take away the permission to look.
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        fs::read_dir(folder)
    });
    let Ok(entries) = open else { return true };
    entries.flatten().any(|e| {
        is_closed(&e.file_name().to_string_lossy())
            || e.file_type().is_ok_and(|t| t.is_dir()) && holds_closed(&e.path())
    })
}

/// Names that hold secrets by convention, wherever they are. The README lists them.
const SECRETS: &str = r#"(deny file-read* file-test-existence file-write*
  (subpath "/Library/Keychains")
  (regex #"/\.([sS][sS][hH]|[aA][wW][sS]|[gG][nN][uU][pP][gG]|[hH][eE][rR][mM][eE][sS]|[nN][eE][tT][rR][cC]|[kK][uU][bB][eE])(/|$)")
  (regex #"/\.([nN][pP][mM][rR][cC]|[pP][yY][pP][iI][rR][cC]|[pP][gG][pP][aA][sS][sS]|[gG][iI][tT]-[cC][rR][eE][dD][eE][nN][tT][iI][aA][lL][sS])(/|$)")
  (regex #"/\.[cC][rR][eE][dD][eE][nN][tT][iI][aA][lL][sS]\.[jJ][sS][oO][nN](/|$)")
  (regex #"/\.[dD][oO][cC][kK][eE][rR]/[cC][oO][nN][fF][iI][gG]\.[jJ][sS][oO][nN]$")
  (regex #"/\.[cC][aA][rR][gG][oO]/[cC][rR][eE][dD][eE][nN][tT][iI][aA][lL][sS](\.[tT][oO][mM][lL])?$")
  (regex #"/[iI][dD]_([rR][sS][aA]|[dD][sS][aA]|[eE][cC][dD][sS][aA]|[eE][dD]25519)(/|$)")
  (regex #"\.([pP][eE][mM]|[kK][eE][yY]|[pP]12|[pP][fF][xX])(/|$)")
  (regex #"/\.[eE][nN][vV]([rR][cC])?([./]|$)")
  (regex #"/[kK][eE][yY][cC][hH][aA][iI][nN][sS](/|$)"))"#;

/// A folder of its own for each command, and for Claude Code.
pub(crate) struct PrivateFolder(pub(crate) PathBuf);

impl PrivateFolder {
    pub(crate) fn new() -> Result<Self, String> {
        use std::os::unix::fs::DirBuilderExt;
        let base = fs::canonicalize(std::env::temp_dir()).map_err(|e| format!("temporary folder: {e}"))?;
        let path = base.join(format!("skein-{}", crate::durability::random_hex()?));
        fs::DirBuilder::new().mode(0o700).create(&path).map_err(|e| format!("create temporary folder: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for PrivateFolder {
    fn drop(&mut self) {
        // A command can take away the permission to delete.
        if fs::remove_dir_all(&self.0).is_err() {
            unlock(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Make every folder below this one ours to change again. Never follows a link.
fn unlock(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            unlock(&entry.path());
        }
    }
}

/// Runs first, already confined. Standard input is a pipe that Skein holds open: if Skein dies,
/// a companion process sees it close and ends the whole group. A command that signals its own group,
/// as `kill 0` does, must not end the companion instead of itself. The rest limits processor time and
/// file size, then becomes the command. Processor time adds up over threads, so the limit is what
/// all cores together can give: only a process that outlives its command ever reaches it.
/// Not `/bin/sh` for the command itself: Apple's writes here-documents outside `$TMPDIR`. There `-f`
/// would not leave out the start files but the meaning of `*`.
/// The `trap` keeps zsh from becoming the last program of the command: macOS then forgets what zsh had
/// waited for, and `make && ls` would seem to have used nothing.
#[cfg(target_os = "macos")]
const START: &str = "s='HUP INT QUIT ABRT PIPE ALRM TERM XCPU VTALRM PROF USR1 USR2'; trap '' $s; \
                     { read -r _; kill -9 0; } <&0 >&- 2>&- & trap - $s; ulimit -c 0 -f 131072 -t \"$1\" && exec /bin/zsh --emulate sh -o no_rcs -c \"trap : EXIT; $2\" </dev/null";

pub const PATH: &str = "/opt/homebrew/bin:/Library/Developer/CommandLineTools/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin";
/// Where Apple's compiler and `make` look. They would ask a service, and there is none to ask.
#[cfg(target_os = "macos")]
const SDK: &str = "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk";

#[cfg(target_os = "macos")]
impl View {
    /// The folders of the owner's `PATH` that commands may read anyway, each with a `:` behind it.
    fn programs(&self) -> String {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let real = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .filter_map(|p| plain_path(&p.canonicalize().ok()?).ok());
        real.filter(|p| !p.contains(':') && self.folders.iter().any(|f| Path::new(p).starts_with(f)))
            .map(|p| p + ":")
            .collect()
    }

    /// Run one command to its end, its time limit or the operator's Ctrl-C. When this returns,
    /// everything it started has been ended, or `left` says why not.
    pub fn run(&self, command: &str, limit: Duration, cancelled: fn() -> bool) -> Result<Finished, String> {
        let tmp = PrivateFolder::new()?;
        let tmp_path = plain_path(&tmp.0)?;
        let limit = limit.min(self.timeout);
        let mut argv = vec!["/usr/bin/sandbox-exec".to_string(), "-p".into(), self.profile()];
        let mut define = |name: String, value: &str| argv.extend(["-D".into(), format!("{name}={value}")]);
        for (i, folder) in self.folders.iter().enumerate() {
            define(format!("FOLDER{i}"), folder);
        }
        for (i, folder) in self.writes.iter().enumerate() {
            define(format!("WRITE{i}"), folder);
        }
        for (i, folder) in self.own.iter().enumerate() {
            define(format!("OWN{i}"), folder);
        }
        define("TMP".into(), &tmp_path);
        let mark = Mark::new()?;
        define("MARK".into(), mark.name.to_str().map_err(|e| e.to_string())?);
        for (i, file) in self.keys.iter().enumerate() {
            define(format!("KEY{i}"), file);
        }
        argv.extend(["--", "/bin/sh", "-c", START, "sh"].map(String::from));
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
        argv.extend([(limit.as_secs().max(1) * cores).to_string(), command.to_string()]);
        let mut env = vec![
            if self.pages { "PATH=/usr/bin:/bin".into() } else { format!("PATH={}{PATH}", self.programs()) },
            format!("HOME={tmp_path}"),
            format!("TMPDIR={tmp_path}"),
            format!("TMPPREFIX={tmp_path}/zsh"),
            "LC_ALL=en_US.UTF-8".into(),
            "TERM=dumb".into(),
            "PAGER=cat".into(),
            "GIT_PAGER=cat".into(),
            "GIT_OPTIONAL_LOCKS=0".into(),
        ];
        if Path::new(SDK).is_dir() {
            env.push(format!("SDKROOT={SDK}"));
            env.extend(SDK.split_once("/SDKs/").map(|(tools, _)| format!("DEVELOPER_DIR={tools}")));
        }
        // By its real place, or everything would be built again for each command.
        if let Some(home) = self.folders.iter().find_map(|f| Path::new(f).ancestors().find(|a| a.ends_with(".cargo"))) {
            env.extend([format!("CARGO_HOME={}", home.display()), "CARGO_NET_OFFLINE=true".into()]);
        }
        let mut done =
            crate::spawn::run_group(&argv, &env, &self.folders[0], limit, self.max_output, cancelled, &mark)?;
        // Something of the owner's was moved here in its folder. It would be deleted with this one.
        if !self.writes.is_empty() && holds_closed(&tmp.0) {
            done.kept = Some(tmp_path);
            std::mem::forget(tmp);
        }
        Ok(done)
    }
}

#[cfg(not(target_os = "macos"))]
impl View {
    pub fn run(&self, _: &str, _: Duration, _: fn() -> bool) -> Result<Finished, String> {
        Err(NOT_HERE.to_string())
    }
}
