//! His own editor, for a file at a line or for what he is writing.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;

/// As git finds it: `$VISUAL`, `$EDITOR`, or vi. Its words may hold options, so a shell reads them.
fn name() -> String {
    let set = |v| std::env::var(v).ok().filter(|e| !e.trim().is_empty());
    set("VISUAL").or_else(|| set("EDITOR")).unwrap_or_else(|| "vi".into())
}

/// How that editor is told a line.
fn at(editor: &str, file: &str, line: usize) -> Vec<String> {
    let program = editor.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("");
    match program {
        "code" | "cursor" | "codium" | "windsurf" => vec!["-g".into(), format!("{file}:{line}")],
        "hx" | "helix" | "zed" | "subl" => vec![format!("{file}:{line}")],
        _ => vec![format!("+{line}"), file.into()],
    }
}

fn run(editor: &str, args: &[String]) -> Result<(), String> {
    let mut child = Command::new("/bin/sh")
        .args(["-c", &format!("{editor} \"$@\""), "sh"])
        .args(args)
        .spawn()
        .map_err(|e| format!("The editor {editor:?} did not start: {e}"))?;
    // Ctrl-C there is meant for it alone. It has its own way with it already.
    let (int, quit) =
        unsafe { (libc::signal(libc::SIGINT, libc::SIG_IGN), libc::signal(libc::SIGQUIT, libc::SIG_IGN)) };
    let done = child.wait();
    unsafe {
        libc::signal(libc::SIGINT, int);
        libc::signal(libc::SIGQUIT, quit);
    }
    match done.map(|s| s.code()) {
        Ok(Some(0)) => Ok(()),
        Ok(Some(127)) => Err(format!("There is no editor {editor:?}. Set EDITOR to yours.")),
        _ => Err(format!("{editor} ended with an error, so nothing was changed here.")),
    }
}

pub fn open(file: &Path, line: usize) -> Result<(), String> {
    let editor = name();
    let file = file.to_str().ok_or("The name of this file is not plain text.")?;
    run(&editor, &at(&editor, file, line))
}

/// What he made of a text there. It is in a file that only he can read, and only meanwhile.
pub fn write(text: &str) -> Result<String, String> {
    let file = std::env::temp_dir().join(format!("skein-{}.md", std::process::id()));
    let _ = fs::remove_file(&file);
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    let made = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file);
    made.and_then(|mut f| f.write_all(text.as_bytes())).map_err(failed)?;
    let done = run(&name(), &[file.to_string_lossy().into_owned()]);
    let new = fs::read(&file).map_err(failed);
    let _ = fs::remove_file(&file);
    done?;
    Ok(String::from_utf8_lossy(&new?).replace("\r\n", "\n").trim_end().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_editor_is_told_the_line_in_its_own_way() {
        for (editor, args) in [
            ("vi", vec!["+7", "/a b.rs"]),
            ("/opt/bin/nvim -p", vec!["+7", "/a b.rs"]),
            ("code --wait", vec!["-g", "/a b.rs:7"]),
            ("hx", vec!["/a b.rs:7"]),
        ] {
            assert_eq!(super::at(editor, "/a b.rs", 7), args, "{editor}");
        }
    }
}
