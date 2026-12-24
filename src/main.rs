//! The `skein` command. What it does is in `skein.1`; here is only how it is read.

mod ask;
mod desk;
mod voice;

use ask::Fail;
use std::collections::{BTreeMap, HashSet};

struct Command {
    name: &'static str,
    /// As in the manual.
    usage: &'static str,
    /// With a colon, an option takes a value. `--after` and `--typed` are the application's: they
    /// keep the same request from counting twice, and say whose words come through the pipe.
    options: &'static [&'static str],
    takes: &'static [&'static str],
    run: fn(&Given) -> Result<i32, Fail>,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "ask",
        usage: "[-d] [-m route] [-n name] [-r role] question",
        options: &["-d", "-m:", "-n:", "-r:", "--after:", "--typed"],
        takes: &["a question"],
        run: ask::ask,
    },
    Command { name: "fork", usage: "thread", options: &[], takes: &["a thread"], run: ask::fork },
    Command { name: "list", usage: "[-j]", options: &["-j"], takes: &[], run: desk::list },
    Command {
        name: "reply",
        usage: "[-d] [-C dir] [-m route] [--accept-unknown-cost] thread question",
        options: &["-d", "-C:", "-m:", "--accept-unknown-cost", "--after:", "--typed"],
        takes: &["a thread", "a question"],
        run: ask::reply,
    },
    Command {
        name: "retry",
        usage: "[-d] [-C dir] [-m route] [--accept-unknown-cost] thread",
        options: &["-d", "-C:", "-m:", "--accept-unknown-cost", "--after:"],
        takes: &["a thread"],
        run: ask::retry,
    },
    Command { name: "search", usage: "string", options: &[], takes: &["a string"], run: desk::search },
    Command {
        name: "show",
        usage: "[-fjl] thread",
        options: &["-f", "-j", "-l"],
        takes: &["a thread"],
        run: desk::show,
    },
    Command { name: "stop", usage: "thread", options: &[], takes: &["a thread"], run: desk::stop },
];

/// The options and operands of a command.
#[derive(Default)]
pub struct Given {
    on: HashSet<String>,
    values: BTreeMap<String, String>,
    pub operands: Vec<String>,
}

impl Given {
    pub fn has(&self, option: &str) -> bool {
        self.on.contains(option)
    }

    pub fn value(&self, option: &str) -> Option<&str> {
        self.values.get(option).map(String::as_str)
    }

    /// As getopt(3) reads them, wherever they stand. What begins with a dash is an option, except a
    /// lone `-` and what follows `--`: a typo must never be sent to a model and paid for.
    fn read(args: &[String], known: &[&str]) -> Result<Self, String> {
        let mut out = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                out.operands.extend(args.by_ref().cloned());
            } else if arg.len() < 2 || !arg.starts_with('-') {
                out.operands.push(arg.clone());
            } else {
                // One long option, or some short ones of which the last may have its value attached.
                let mut rest = if arg.starts_with("--") { "" } else { &arg[1..] };
                loop {
                    let letter = rest.chars().next();
                    let name = letter.map_or_else(|| arg.clone(), |c| format!("-{c}"));
                    rest = &rest[letter.map_or(0, char::len_utf8)..];
                    if known.contains(&format!("{name}:").as_str()) {
                        let value = match rest {
                            "" => args.next().filter(|v| v.len() < 2 || !v.starts_with('-')).cloned(),
                            _ => Some(rest.to_string()),
                        };
                        let value = value.ok_or_else(|| format!("option {name} needs a value"))?;
                        if out.values.insert(name.clone(), value).is_some() {
                            return Err(format!("option {name} was given twice"));
                        }
                        break;
                    }
                    if !known.contains(&name.as_str()) && !["-h", "--help"].contains(&name.as_str()) {
                        return Err(format!("unknown option {arg}"));
                    }
                    out.on.insert(name);
                    if rest.is_empty() {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }
}

fn usage() -> String {
    let all: String = COMMANDS.iter().map(|c| format!("       skein {} {}\n", c.name, c.usage)).collect();
    format!("usage: skein [-hV]\n{all}See skein(1).\n")
}

fn command(c: &Command, args: &[String]) -> Result<i32, Fail> {
    let help = |error: String| Fail::from(error).hint(format!("skein {} -h", c.name));
    let given = Given::read(args, c.options).map_err(help)?;
    if given.has("-h") || given.has("--help") {
        return voice::say(&format!("usage: skein {} {}\n", c.name, c.usage)).map(|()| 0).map_err(Into::into);
    }
    if given.operands.len() != c.takes.len() {
        let takes = if c.takes.is_empty() { "nothing".to_string() } else { c.takes.join(" and ") };
        let quotes =
            if given.operands.len() > c.takes.len() && c.takes.contains(&"a question") { ", in quotes" } else { "" };
        return Err(help(format!("{} takes {takes}{quotes}", c.name)));
    }
    (c.run)(&given)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        None if desk::is_for_a_person() => desk::app(&[]),
        None => Err(Fail::from("the application needs a terminal").hint("skein -h")),
        Some("-h" | "--help") => voice::say(&usage()).map(|()| 0).map_err(Into::into),
        Some("-V") => voice::say(concat!("skein ", env!("CARGO_PKG_VERSION"), "\n")).map(|()| 0).map_err(Into::into),
        Some(word) => match COMMANDS.iter().find(|c| c.name == word) {
            Some(c) => command(c, &args[1..]),
            None if word.starts_with('-') => Err(Fail::from(format!("unknown option {word}")).hint("skein -h")),
            None => Err(Fail::from(format!("unknown command {word:?}")).hint("skein -h")),
        },
    };
    std::process::exit(done.unwrap_or_else(|f| {
        eprintln!("{f}");
        f.code
    }));
}
