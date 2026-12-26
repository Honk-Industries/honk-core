//! What a command in the read-only view can and cannot do. Every refusal here is made by macOS.
#![cfg(target_os = "macos")]

use serde_json::{json, Value};
use skein::config::{SkeinConfig, ViewConfig};
use skein::exec::{End, View};
use skein::journal::{self, Effect, Outcome, Record};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(20);

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        // Short, because a Unix socket's path is.
        let p = PathBuf::from(format!("/private/tmp/skein-view-{}-{n}", std::process::id()));
        fs::create_dir_all(p.join("in")).unwrap();
        Self(p)
    }
    fn inside(&self) -> PathBuf {
        self.0.join("in")
    }
    fn view(&self, max_output: usize) -> View {
        open(&[&self.inside()], None, max_output)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(folders: &[&Path], credential: Option<&Path>, max_output: usize) -> View {
    let cfg: ViewConfig = serde_json::from_value(json!({"read": folders, "max_output_bytes": max_output})).unwrap();
    View::open(&cfg, credential.map(|c| c.to_str().unwrap())).unwrap()
}

fn never() -> bool {
    false
}

fn sh(view: &View, command: &str) -> (End, String) {
    let done = view.run(command, LIMIT, never).unwrap();
    (done.end, done.output.text().trim().to_string())
}

/// The command must fail in the view, and work outside it: a typo refuses nothing.
fn refused(view: &View, command: &str, folder: &Path) {
    let outside = Command::new("/bin/sh").args(["-c", command]).current_dir(folder).output().unwrap();
    assert!(outside.status.success(), "control failed: {command}: {outside:?}");
    let (end, text) = sh(view, command);
    assert!(matches!(end, End::Exited(code) if code != 0), "{command}: {end:?} {text}");
}

#[test]
fn ordinary_commands_work() {
    let dir = Dir::new();
    fs::write(dir.inside().join("a.txt"), "beta\nalpha\n").unwrap();
    let other = dir.0.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b.txt"), "second folder").unwrap();
    let view = open(&[&dir.inside(), &other], None, 16_384);
    // Without this a model finds no file by `src/*.rs`, and looks for them one by one.
    assert_eq!(sh(&view, "echo *.txt; ls [a]*").1, "a.txt\na.txt");
    let inside = dir.inside();
    for (command, want) in [
        ("pwd", inside.to_str().unwrap()),
        ("sort a.txt | head -1", "alpha"),
        ("cat ../other/b.txt", "second folder"),
        ("yes | head -2 | wc -l | tr -d ' '", "2"),
        ("cat <<X\nhere\nX", "here"),
        ("comm -12 <(echo a) <(echo a) && [[ -f a.txt ]] && echo same", "a\nsame"),
        ("diff a.txt a.txt && echo b | cat /dev/stdin", "b"),
        ("for w in $(echo one two); do echo $w; done | tail -1", "two"),
        ("echo saved > $TMPDIR/f && cat $TMPDIR/f && ls -A $HOME", "saved\nf"),
        ("echo out; echo err >&2", "out\nerr"),
        ("git init -q $TMPDIR/r && git -C $TMPDIR/r status -s && echo git", "git"),
        ("ls *.none 2>/dev/null; echo $?", "1"),
    ] {
        assert_eq!(sh(&view, command), (End::Exited(0), want.to_string()), "{command}");
    }
    assert_eq!(sh(&view, "exit 3").0, End::Exited(3));
    assert_eq!(sh(&view, "kill -9 $$").0, End::Signalled(9));
    assert_eq!(sh(&view, "true; /bin/sh -c 'kill -11 $$'").0, End::Exited(139), "as a shell says it");
    assert_eq!(sh(&view, "echo a; exit 3 # so").0, End::Exited(3));
}

#[test]
fn nothing_outside_the_temporary_folder_is_written() {
    let dir = Dir::new();
    let inside = dir.inside();
    fs::write(inside.join("a.txt"), "x").unwrap();
    let view = dir.view(4096);
    for command in [
        "echo x > new.txt",
        "echo x >> a.txt",
        r#"perl -e 'chmod(0600, "a.txt") or exit 1'"#,
        "touch -t 202001010000 a.txt",
        "ln -f a.txt b.txt",
        "ln -sf a.txt c.txt",
        "mkdir d$$",
        "mv a.txt a2.txt && mv a2.txt a.txt",
        "echo x > /private/tmp/skein-view-outside && rm /private/tmp/skein-view-outside",
        "echo x > /private/var/tmp/skein-view-outside && rm /private/var/tmp/skein-view-outside",
    ] {
        refused(&view, command, &inside);
    }
    let before = |f: &str| fs::read_to_string(inside.join(f)).unwrap();
    assert_eq!(before("a.txt"), "x\nx\n".replace("x\nx", "xx"), "only the controls wrote");
    // The temporary folder is gone, whatever was left in it.
    let (_, tmp) = sh(&view, "mkdir -p $TMPDIR/a/b; touch $TMPDIR/a/f; ln -s /etc $TMPDIR/l; chflags uchg $TMPDIR/a/f 2>/dev/null; chmod 0 $TMPDIR/a/b $TMPDIR/a; echo $TMPDIR");
    assert!(tmp.starts_with("/private/var/folders/") && !Path::new(&tmp).exists(), "{tmp}");
}

#[test]
fn only_the_named_folders_are_readable() {
    let dir = Dir::new();
    let inside = dir.inside();
    fs::write(dir.0.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink("../secret.txt", inside.join("link")).unwrap();
    let key = inside.join("key.json");
    let secrets = [
        ".env",
        ".env.local",
        ".netrc",
        "key.json",
        "key.json.new",
        "key.json.lock",
        ".ssh/id",
        ".aws/id",
        ".gnupg/id",
        ".hermes/id",
        "Keychains/id",
        ".envrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
        ".git-credentials",
        ".git/config",
        ".git/modules/m/config",
        ".docker/config.json",
        ".kube/config",
        "id_rsa",
        "id_ed25519",
        "tls/server.pem",
        "server.key",
        "a.p12",
        "a.PFX",
    ];
    // Names that only look like it.
    let open_to_all = [
        "notes",
        "config",
        ".environment",
        "id_rsa.pub",
        "pem.txt",
        "monkey",
        ".docker/nginx.conf",
        ".git/refs/heads/config",
    ];
    for file in secrets.iter().chain(&open_to_all) {
        let file = inside.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "content").unwrap();
    }
    let view = open(&[&inside], Some(&key), 4096);
    for file in open_to_all {
        assert_eq!(sh(&view, &format!("cat {file}")).1, "content", "{file}");
    }
    for command in [
        "cat link",
        "cat ../secret.txt",
        "ls ..",
        "test -e ../secret.txt",
        "cp key.json $TMPDIR/k",
        "eval ls ~$(id -un)",
        "eval test -e ~$(id -un)/Library",
        "ls /System/Volumes/Data/Users",
        "ls /Library/Preferences /opt/homebrew/etc",
        "ls /Volumes",
        "ls /private/var/db",
        "test -r /dev/rdisk0 || test -e /private/var/db/locationd",
    ] {
        refused(&view, command, &inside);
    }
    for file in secrets {
        refused(&view, &format!("cat {file}"), &inside);
        refused(&view, &format!("test -e {file}"), &inside);
    }
    let data = format!("/System/Volumes/Data{}", dir.0.join("secret.txt").display());
    refused(&view, &format!("cat {data}"), &inside);
    refused(&view, &format!("test -e {data}"), &inside);
    // The key file cannot be named by a spelling that the rules miss.
    let data_key = format!("/System/Volumes/Data{}", key.display());
    let cfg: ViewConfig = serde_json::from_value(json!({"read": [&inside]})).unwrap();
    assert!(View::open(&cfg, Some(&data_key)).unwrap_err().contains("ordinary path"));
    // The list of mounted volumes names backups and disks.
    refused(&view, "mount", &inside);
    assert!(!sh(&view, "df -a").1.contains("/Volumes"));
    // Case does not help on a file system that ignores it.
    assert_ne!(sh(&view, "cat .ENV || cat KEY.json").0, End::Exited(0));
}

/// The settings of a repository can hold a token in an address. Without them git still answers.
#[test]
fn a_folder_copied_in_one_piece_does_not_uncover_what_its_names_hide() {
    let dir = Dir::new();
    let inside = dir.inside();
    for (folder, file) in [
        ("box", ".env"),
        ("box/.docker", "config.json"),
        ("box/.git", "config"),
        ("box/.cargo", "credentials.toml"),
        ("deep", "key.txt"),
    ] {
        fs::create_dir_all(inside.join(folder)).unwrap();
        fs::write(inside.join(folder).join(file), "contents\n").unwrap();
    }
    fs::write(inside.join("box/plain.txt"), "contents\n").unwrap();
    let key = inside.join("deep/key.txt");
    let view = open(&[&inside], Some(&key), 4096);
    // `clonefile` copies all of a folder, and the system asks only about the folder itself. What is
    // closed by the place it is in would have another place then.
    for (folder, file) in [
        ("box", ".env"),
        ("box/.docker", "config.json"),
        ("box/.git", "config"),
        ("box/.cargo", "credentials.toml"),
        ("deep", "key.txt"),
    ] {
        let clone = format!(r#"my ($of, $to) = ("{folder}", "$ENV{{TMPDIR}}/c"); syscall(462, -2, $of, -2, $to, 0)"#);
        let (end, text) = sh(&view, &format!("perl -e '{clone}'; cat $TMPDIR/c/{file}"));
        assert!(end != End::Exited(0) && !text.contains("contents"), "{folder}/{file}: {end:?} {text}");
    }
    // Nor can it be asked for by its number.
    let m = fs::metadata(inside.join("box/.env")).unwrap();
    let (end, text) = sh(&view, &format!("cat /.vol/{}/{}", m.dev(), m.ino()));
    assert!(end != End::Exited(0) && !text.contains("contents"), "{end:?} {text}");
    // One file is asked about like any reading of it. Many programs copy in this way and no other.
    for file in
        ["box/.env", "box/.docker/config.json", "box/.git/config", "box/.cargo/credentials.toml", "deep/key.txt"]
    {
        let (end, text) = sh(&view, &format!("cp -c {file} $TMPDIR/one; cat $TMPDIR/one"));
        assert!(end != End::Exited(0) && !text.contains("contents"), "{file}: {end:?} {text}");
    }
    assert_eq!(sh(&view, "cp -c box/plain.txt $TMPDIR/one && cat $TMPDIR/one").1, "contents");
    // An ordinary copy leaves out what cannot be read, and is still possible.
    assert_eq!(
        sh(&view, "cp -R box $TMPDIR/g 2>/dev/null; cat $TMPDIR/g/plain.txt; ls $TMPDIR/g/.env 2>/dev/null").1,
        "contents"
    );
    assert_eq!(sh(&view, "cp box/plain.txt $TMPDIR/h && cat $TMPDIR/h").1, "contents");
}

#[test]
fn git_works_without_showing_the_settings_of_the_repository() {
    let dir = Dir::new();
    let inside = dir.inside();
    fs::write(inside.join("a.txt"), "one\n").unwrap();
    let made = Command::new("/bin/sh")
        .current_dir(&inside)
        .env("HOME", &dir.0)
        .args([
            "-ec",
            "git init -q . && git add a.txt && git -c user.name=a -c user.email=a@b commit -qm first
         git remote add origin https://planted-token@example.com/x && git branch config && echo two >> a.txt",
        ])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let view = dir.view(4096);
    for (command, want) in [
        ("git log --format=%s", "first"),
        ("git log --format=%s config", "first"),
        ("git status -s", "M a.txt"),
        ("git diff | tail -1", "+two"),
        ("git blame -s a.txt | wc -l | tr -d ' '", "2"),
    ] {
        assert_eq!(sh(&view, command), (End::Exited(0), want.to_string()), "{command}");
    }
    refused(&view, "git remote get-url origin", &inside);
    refused(&view, "grep -r planted-token .git", &inside);
}

#[test]
fn a_folder_that_exposes_home_is_refused() {
    let home = std::env::var("HOME").unwrap();
    let try_open = |f: &str| View::open(&serde_json::from_value(json!({"read": [f]})).unwrap(), None).map(|_| ());
    for folder in ["/", "/Users", home.as_str()] {
        assert!(try_open(folder).unwrap_err().contains("whole home folder"), "{folder}");
    }
    let data = format!("/System/Volumes/Data{home}");
    assert!(try_open(&data).unwrap_err().contains("ordinary path"));
    assert!(try_open("/nonexistent").is_err());
    assert!(try_open("/etc/hosts").unwrap_err().contains("not a folder"));
    assert_eq!(try_open("/usr/share"), Ok(()));
}

#[test]
fn there_is_no_network_not_even_to_this_machine() {
    let dir = Dir::new();
    let inside = dir.inside();
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_port = udp.local_addr().unwrap().port();
    udp.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let _unix = UnixListener::bind(inside.join("s")).unwrap();
    let view = dir.view(4096);
    refused(&view, &format!("nc -z -w 2 127.0.0.1 {port}"), &inside);
    refused(&view, "perl -MIO::Socket::UNIX -e 'IO::Socket::UNIX->new(Peer=>\"s\") or exit 1'", &inside);
    refused(
        &view,
        "perl -MIO::Socket -e 'IO::Socket::INET->new(Listen=>1,LocalAddr=>\"127.0.0.1\") or exit 1'",
        &inside,
    );
    let send = format!("echo x | nc -u -w 1 127.0.0.1 {udp_port}");
    sh(&view, &send);
    assert!(udp.recv(&mut [0u8; 8]).is_err(), "no datagram left the view");
    Command::new("/bin/sh").args(["-c", &send]).status().unwrap();
    assert!(udp.recv(&mut [0u8; 8]).is_ok(), "control");
}

/// Compile a small C program once, outside the view.
fn probe() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("view-probe");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("p.c"), include_str!("view_probe.c")).unwrap();
        let built = Command::new("cc").args(["-w", "-o"]).args([dir.join("p"), dir.join("p.c")]).status().unwrap();
        assert!(built.success());
        dir
    })
}

#[test]
fn system_services_do_not_answer() {
    let dir = Dir::new();
    let view = open(&[&dir.inside(), probe()], None, 16_384);
    // Preferences, pasteboard, keychain, other apps, Spotlight, the window server, launching.
    let services = "com.apple.cfprefsd.agent com.apple.cfprefsd.daemon com.apple.pasteboard.1 \
        com.apple.SecurityServer com.apple.securityd.xpc com.apple.coreservices.appleevents \
        com.apple.coreservices.launchservicesd com.apple.metadata.mds com.apple.windowserver.active \
        com.apple.tccd com.apple.trustd.agent com.apple.logd";
    let command = format!("{}/p services {services}", probe().display());
    let outside = Command::new("/bin/sh").args(["-c", &command]).output().unwrap();
    let outside = String::from_utf8(outside.stdout).unwrap();
    assert!(outside.lines().count() >= 6, "control: most exist outside: {outside}");
    assert_eq!(sh(&view, &command), (End::Exited(0), String::new()));
    // The three that are allowed: user and group names, and change notices.
    let allowed = "com.apple.system.opendirectoryd.libinfo\ncom.apple.system.opendirectoryd.membership\n\
                   com.apple.system.notification_center";
    let ask = format!("{}/p services {}", probe().display(), allowed.replace('\n', " "));
    assert_eq!(sh(&view, &ask).1, allowed);
}

#[test]
fn other_processes_are_out_of_reach() {
    let dir = Dir::new();
    let inside = dir.inside();
    let mut victim = Command::new("/bin/sleep").arg("60").spawn().unwrap();
    let view = open(&[&inside, probe()], None, 4096);
    refused(&view, &format!("kill -0 {}", victim.id()), &inside);
    refused(&view, "sandbox-exec -p '(version 1)(allow default)' /usr/bin/true", &inside);
    assert_eq!(victim.try_wait().unwrap(), None);
    victim.kill().unwrap();
    victim.wait().unwrap();
}

#[test]
fn open_files_and_the_environment_are_not_inherited() {
    let dir = Dir::new();
    fs::write(dir.0.join("secret.txt"), "secret").unwrap();
    let file = fs::File::open(dir.0.join("secret.txt")).unwrap();
    let fd = unsafe { libc::dup2(std::os::unix::io::AsRawFd::as_raw_fd(&file), 77) };
    assert_eq!(fd, 77);
    std::env::set_var("SKEIN_TEST_SECRET", "in-the-environment");
    let view = dir.view(16_384);
    let (_, open_files) = sh(&view, "ls /dev/fd; cat <&77");
    assert!(!open_files.contains("77\n") && !open_files.contains("secret"), "{open_files}");
    let (_, env) = sh(&view, "env");
    assert!(!env.contains("in-the-environment"), "{env}");
    let names = env.lines().filter_map(|l| l.split_once('=')).map(|(n, _)| n);
    let mut unexpected: Vec<_> = names
        .filter(|n| {
            ![
                "PATH",
                "HOME",
                "TMPDIR",
                "TMPPREFIX",
                "LC_ALL",
                "TERM",
                "PAGER",
                "GIT_PAGER",
                "GIT_OPTIONAL_LOCKS",
                "SDKROOT",
                "DEVELOPER_DIR",
                "PWD",
                "OLDPWD",
                "SHLVL",
                "_",
                "LOGNAME",
                "__CF_USER_TEXT_ENCODING",
            ]
            .contains(n)
        })
        .collect();
    unexpected.sort_unstable();
    assert_eq!(unexpected, Vec::<&str>::new());
}

fn running(marker: &str) -> bool {
    Command::new("/usr/bin/pgrep").args(["-f", marker]).output().unwrap().status.success()
}

#[test]
fn a_command_ends_with_everything_it_started() {
    let dir = Dir::new();
    let view = dir.view(4096);
    // A background process keeps the output open. The command still ends at once.
    let began = Instant::now();
    let (end, text) = sh(&view, "sleep 7654321 & echo started");
    assert_eq!((end, text.as_str()), (End::Exited(0), "started"));
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(!running("sleep 7654321"));

    for command in [
        "sleep 7654322",
        "sleep 7654322 | cat",
        "trap '' TERM INT HUP; sleep 7654322",
        "exec >&- 2>&-; sleep 7654322",
        "while :; do echo loop; done",
    ] {
        let began = Instant::now();
        let done = view.run(command, Duration::from_millis(700), never).unwrap();
        assert_eq!(done.end, End::TimedOut, "{command}");
        assert!(began.elapsed() < Duration::from_secs(3), "{command}");
        assert!(!running("sleep 7654322"), "{command}");
    }

    static STOP: AtomicUsize = AtomicUsize::new(0);
    fn stop() -> bool {
        STOP.load(Ordering::SeqCst) > 0
    }
    // Skein's own handler sets the flag; here a handler that does nothing stands in for it.
    extern "C" fn nothing(_: libc::c_int) {}
    unsafe { libc::signal(libc::SIGTERM, nothing as *const () as libc::sighandler_t) };
    let waker = thread::spawn(|| {
        thread::sleep(Duration::from_millis(400));
        STOP.store(1, Ordering::SeqCst);
        unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    });
    let began = Instant::now();
    let done = view.run("echo before; sleep 7654323", LIMIT, stop).unwrap();
    waker.join().unwrap();
    assert_eq!((done.end, done.output.text().trim()), (End::Cancelled, "before"));
    assert!(began.elapsed() < Duration::from_secs(3) && !running("sleep 7654323"));
}

/// Start the real program on a long command, stop it with `signal`, and return its thread.
fn stopped_by(signal: libc::c_int, before: &str, marker: &str) -> (Dir, PathBuf) {
    let dir = Dir::new();
    let (url, _) = serve(vec![calls(&[&format!("{before}sleep {marker}")])]);
    let cfg = dir.0.join("cfg.json");
    let settings = json!({"route": {"base_url": url, "model": "mock", "billing": "local"},
        "view": {"read": [dir.inside()]}, "limits": {"max_wall_seconds": 60}});
    fs::write(&cfg, settings.to_string()).unwrap();
    let thread_dir = dir.0.join("thread");
    let mut run = Command::new(Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/run"))
        .args(["--prompt", "go", "--config"])
        .arg(&cfg)
        .arg("--thread")
        .arg(&thread_dir)
        .env("HOME", &dir.0)
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let marker = format!("^sleep {marker}");
    let wait_until = |state: bool| {
        let began = Instant::now();
        while running(&marker) != state {
            assert!(began.elapsed() < Duration::from_secs(10), "{marker} running: {}", !state);
            thread::sleep(Duration::from_millis(20));
        }
    };
    wait_until(true);
    unsafe { libc::kill(run.id() as libc::pid_t, signal) };
    run.wait().unwrap();
    wait_until(false);
    (dir, thread_dir)
}

#[test]
fn a_command_ends_with_skein() {
    // Ctrl-C: the command is stopped and that is its recorded result.
    let (_dir, thread_dir) = stopped_by(libc::SIGINT, "", "7654325");
    let (t, _) = journal::read(&thread_dir).unwrap();
    assert!(t.open_effects().is_empty());
    let last = format!("{:?}", t.records.last().unwrap());
    assert!(last.contains("stopped_by_owner"), "{last}");
    // Killed outright: nobody is left to record it, so its outcome is unknown, but it is gone.
    let (_dir, thread_dir) = stopped_by(libc::SIGKILL, "", "7654326");
    assert_eq!(journal::read(&thread_dir).unwrap().0.open_effects().len(), 1);
    // Also when the command has sent its whole group a signal, and survived that itself.
    stopped_by(libc::SIGKILL, "trap '' TERM; kill 0; ", "7654327");
    stopped_by(libc::SIGKILL, "trap '' ALRM; kill -ALRM 0; ", "7654328");
}

#[test]
fn a_process_that_leaves_the_group_cannot_hold_skein_up() {
    let dir = Dir::new();
    let view = open(&[&dir.inside(), probe()], None, 4096);
    let began = Instant::now();
    let (end, text) = sh(&view, &format!("{}/p leave 7 & sleep 0.3; echo done", probe().display()));
    assert_eq!((end, text.as_str()), (End::Exited(0), "done"));
    assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
}

/// Whatever a process leaves behind, its group, its session, its parent or its environment, it ends
/// with its command. What another command runs, or nobody's command, goes on.
#[test]
fn a_process_that_leaves_everything_ends_with_its_command() {
    let dir = Dir::new();
    let view = dir.view(4096);
    let mut mine = Command::new("/bin/sleep").arg("7654401").stdout(std::process::Stdio::null()).spawn().unwrap();
    let other = view.clone();
    let slow = thread::spawn(move || sh(&other, "sleep 2; echo undisturbed"));
    thread::sleep(Duration::from_millis(400));
    let gone = "perl -MPOSIX -e 'fork and exit; setsid; fork and exit; %ENV = (); exec \"/bin/sleep\", \"7654402\"'";
    let away = "for i in 1 2 3 4 5; do perl -e 'setpgrp; exec \"/bin/sleep\", \"7654403\"' & done";
    assert_eq!(sh(&view, &format!("{gone}; {away}; sleep 0.5; echo done")), (End::Exited(0), "done".to_string()));
    assert!(!running("7654402") && !running("7654403"));
    // Also when the command itself is stopped.
    let done = view.run(&format!("{gone}; sleep 60"), Duration::from_secs(1), never).unwrap();
    assert!(done.end == End::TimedOut && !running("7654402"));
    assert!(mine.try_wait().unwrap().is_none(), "a program of the owner's was ended");
    mine.kill().unwrap();
    mine.wait().unwrap();
    assert_eq!(slow.join().unwrap(), (End::Exited(0), "undisturbed".to_string()));
}

/// The system adds up what a command waited for. What it did not wait for is read before it is ended.
#[test]
fn what_a_command_used_counts_its_children() {
    let dir = Dir::new();
    let view = dir.view(4096);
    // A child that works for 0.4 s of processor time, holds 150 MB, and says what it used itself.
    let work = r#"perl -e '$x = "x" x 150e6; 1 while (times)[0] + (times)[1] < 0.4; print((times)[0] + (times)[1])'"#;
    let used = |command: &str, limit| {
        let done = view.run(command, limit, never).unwrap();
        (done.used.expect("the system says it"), done.output.text(), done.end)
    };
    // Also where the last one is a program, which a shell likes to become, and then what it waited for is gone.
    for last in ["; true", " && /usr/bin/true"] {
        let (all, own, _) = used(&format!("{work}{last}"), LIMIT);
        let own = own.trim().parse::<f64>().unwrap() * 1000.0;
        assert!((own - 10.0..own + 300.0).contains(&(all.cpu_ms() as f64)), "{last}: {all:?}, itself {own}");
        assert!(all.peak_rss_bytes.is_some_and(|b| (150_000_000..400_000_000).contains(&b)), "{last}: {all:?}");
    }
    let (little, ..) = used("true", LIMIT);
    assert!(little.cpu_ms() < 200 && little.peak_rss_bytes.is_some_and(|b| b < 50_000_000), "{little:?}");
    // Stopped, so nobody waited for it. In the group, and after it has left everything.
    // One that has left, and has itself waited for what did the work.
    let through = "perl -MPOSIX -e 'fork and exit; setsid; if (!fork) { 1 while (times)[0] < 0.5; exit } wait; sleep 60'; sleep 60";
    let away = "perl -MPOSIX -e 'fork and exit; setsid; fork and exit; 1 while 1'; sleep 60";
    for command in [&format!("{}; true", work.replace("0.4", "60")), away, through] {
        let (cut, _, end) = used(command, Duration::from_millis(1500));
        assert_eq!(end, End::TimedOut);
        assert!((450..5000).contains(&cut.cpu_ms()), "{command}: {cut:?}");
        assert_eq!(cut.peak_rss_bytes, None, "nobody knows how much it held");
    }
}

#[test]
fn long_output_keeps_its_start_and_its_end() {
    let dir = Dir::new();
    let view = dir.view(256);
    let (_, text) = sh(&view, "seq 1 100000");
    assert!(text.starts_with("1\n2\n") && text.ends_with("99999\n100000"), "{text}");
    let kept: usize = 256;
    let total: usize = (1..=100_000).map(|n: u32| n.to_string().len() + 1).sum();
    assert!(text.contains(&format!("[{} bytes omitted]", total - kept)), "{text}");
    let exactly = "x".repeat(255);
    assert_eq!(sh(&view, &format!("echo {exactly}")).1, exactly, "256 bytes with the newline fit");
    let (_, raw) = sh(&view, r"printf '\377\376ok'");
    assert!(raw.ends_with("ok"), "bytes that are not text do no harm: {raw}");
}

/// Whatever `HOME` says, the home folder the system has on record is never opened up.
#[test]
fn a_changed_home_does_not_hide_the_real_one() {
    use skein::exec::homes;
    use std::ffi::OsStr;
    let [own, named] = homes(None).unwrap();
    assert!(own.is_absolute() && own == named);
    assert_eq!(homes(Some(OsStr::new(""))).unwrap(), [own.clone(), own.clone()]);
    let other = std::env::temp_dir();
    let want = [own, other.canonicalize().unwrap()];
    assert_eq!(homes(Some(other.as_os_str())).unwrap(), want);
    assert_eq!(homes(Some(OsStr::new(&format!("{}/", other.display())))).unwrap(), want);
    for bad in ["relative/home", "/tmp/a/../b", "/tmp/bad\nhome"] {
        assert!(homes(Some(OsStr::new(bad))).is_err(), "{bad:?}");
    }
}

#[test]
fn settings_are_checked() {
    let base = json!({"route": {"base_url": "http://127.0.0.1:9/v1", "model": "m", "billing": "local"}});
    let load = |view: Value| {
        let mut v = base.clone();
        v["view"] = view;
        SkeinConfig::parse_strict_json(&v.to_string()).map(|_| ())
    };
    assert_eq!(load(json!({"read": ["/usr/share"]})), Ok(()));
    for (view, why) in [
        (json!({"read": []}), "at least one folder"),
        (json!({"read": ["here"]}), "absolute"),
        (json!({}), "missing field `read`"),
        (json!({"read": ["/a"], "network": true}), "unknown field"),
        (json!({"read": ["/a"], "write": ["/b"]}), "write"),
        (json!({"read": ["/a"], "timeout_seconds": 0}), "timeout_seconds"),
        (json!({"read": ["/a"], "max_output_bytes": 1}), "max_output_bytes"),
    ] {
        assert!(load(view.clone()).unwrap_err().contains(why), "{view}");
    }
    let mut remote = base.clone();
    remote["view"] = json!({"read": ["/usr/share"]});
    remote["route"] = json!({"base_url": "https://provider.example/v1", "model": "m",
        "billing": "metered", "credential_file": "/k"});
    let load_remote = |v: &Value| SkeinConfig::parse_strict_json(&v.to_string());
    assert!(load_remote(&remote).unwrap().spends_money(), "a paid route has the stop line");
    remote["stop"] = json!({"warn_usd": "6.00"});
    assert!(load_remote(&remote).unwrap_err().contains("not below"));
    remote["route"] = base["route"].clone();
    remote["stop"] = json!({});
    assert!(load_remote(&remote).unwrap_err().contains("spends none"));
}

/// A mock model that answers with each reply in turn.
fn serve(replies: Vec<Value>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut s = stream.unwrap();
            let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
            let body = loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let len = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0usize);
                if body.len() >= len {
                    break body.to_string();
                }
            };
            let mut log = log.lock().unwrap();
            let reply = replies.get(log.len()).or(replies.last()).unwrap().to_string();
            log.push(serde_json::from_str(&body).unwrap());
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    (url, seen)
}

fn calls(commands: &[&str]) -> Value {
    let calls: Vec<Value> = commands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({"id": format!("c{i}"), "type": "function", "function": {"name": "exec",
                "arguments": json!({"command": c}).to_string()}})
        })
        .collect();
    json!({"model": "mock", "choices": [{"message": {"content": null, "tool_calls": calls}}]})
}

/// The whole loop with the real program: the model runs commands, sees their results, and even a
/// command that searches every process it can see does not find the provider key.
#[test]
fn a_model_runs_commands_and_never_finds_the_key() {
    let dir = Dir::new();
    let key = "sk-planted-7f3a9c";
    let key_file = dir.0.join("key");
    fs::write(&key_file, key).unwrap();
    fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(dir.inside().join("a.txt"), "alpha").unwrap();

    let p = probe().display();
    // Searching for the reversed key keeps the key itself out of the command.
    let backwards: String = key.chars().rev().collect();
    let search = format!("{p}/p search {backwards}");
    let done = json!({"model": "mock", "choices": [{"message": {"content": "done"}}]});
    let (url, seen) = serve(vec![calls(&["cat a.txt; exit 4", &search]), calls(&["sleep 7654324"]), done]);
    let cfg = dir.0.join("cfg.json");
    let settings = json!({
        "route": {"base_url": url, "model": "mock", "billing": "metered", "credential_file": key_file},
        "view": {"read": [dir.inside(), probe()], "timeout_seconds": 1},
        "limits": {"max_requests": 4, "max_tool_calls": 4}
    });
    fs::write(&cfg, settings.to_string()).unwrap();
    // The control: a process that does hold the key where the search can see it.
    let planted = Command::new(probe().join("p")).args(["hold", key]).spawn();
    let mut planted = planted.unwrap();
    let found = Command::new(probe().join("p")).args(["search", &backwards]).output().unwrap();
    assert!(String::from_utf8_lossy(&found.stdout).contains("FOUND"), "control: {found:?}");
    planted.kill().unwrap();
    planted.wait().unwrap();

    let thread_dir = dir.0.join("thread");
    let out = Command::new(Path::new(env!("CARGO_BIN_EXE_skein")).with_file_name("examples/run"))
        .args(["--prompt", "go", "--config"])
        .arg(&cfg)
        .arg("--thread")
        .arg(&thread_dir)
        .env("HOME", &dir.0)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let seen = seen.lock().unwrap();
    assert_eq!(seen[0]["tools"][0]["function"]["name"], "exec");
    let answers = |body: &Value| -> Vec<Value> {
        let messages = body["messages"].as_array().unwrap().iter();
        messages
            .filter(|m| m["role"] == "tool")
            .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
            .collect()
    };
    let second = answers(&seen[1]);
    assert_eq!(second[0], json!({"output": "alpha", "exit_code": 4}));
    let searched = second[1]["output"].as_str().unwrap();
    assert!(searched.contains("searched") && !searched.contains("FOUND"), "{searched}");
    let third = answers(&seen[2]);
    assert!(third[2]["error"].as_str().unwrap().starts_with("timed_out"), "{}", third[2]);
    assert!(!running("sleep 7654324"));

    let (t, _) = journal::read(&thread_dir).unwrap();
    let ran = |r: &&Record| matches!(r, Record::Receipt { outcome: Outcome::Tool(t), .. } if t.ran);
    let intents = |r: &&Record| matches!(r, Record::Intent { effect: Effect::Tool(_), .. });
    assert_eq!((t.records.iter().filter(intents).count(), t.records.iter().filter(ran).count()), (3, 3));
}
