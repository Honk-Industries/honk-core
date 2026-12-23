//! A prototype of Skein's interface. Everything it shows is pretend: it has no model, runs no
//! command and reaches no network. See README.md.

mod app;
mod cited;
mod code;
mod dogs;
mod engine;
mod goose;
mod model;
mod real;
mod script;
mod talk;
mod term;
mod text;
mod view;

use engine::{now, Act, World};
use model::{Agent, Entry, Model, State};
use serde_json::json;
use std::io::{IsTerminal, Read};
use text::{Look, Row, S};

/// One word, one meaning, in the shell and after a slash.
pub struct Verb {
    pub name: &'static str,
    pub args: &'static str,
    pub does: &'static str,
}

const fn v(name: &'static str, args: &'static str, does: &'static str) -> Verb {
    Verb { name, args, does }
}

pub const VERBS: &[Verb] = &[
    v("new", "WORDS", "start an assignment"),
    v("open", "NAME", "open a conversation or a worker"),
    v("workers", "[NAME]", "the workers of an assignment, by question"),
    v("later", "WORDS", "say something that is read only when the work is done"),
    v("unsend", "", "take back the last thing that was not read yet"),
    v("stop", "[NAME]", "stop the work, and its workers"),
    v("again", "[NAME]", "go on after a stop or a failure"),
    v("report", "", "what happened while you were away"),
    v("turns", "[NAME]", "a long conversation at a glance, in your own words"),
    v("model", "NAME", "let another model go on with this conversation"),
    v("cost", "[NAME]", "what was spent, what is open and what is unknown"),
    v("all", "[NAME]", "everything in a conversation, from the start"),
    v("find", "WORDS", "search all conversations, also those put away"),
    v("copy", "[code | N]", "copy the last answer, its code, or an output"),
    v("name", "WORDS", "give the assignment another name"),
    v("put-away", "[NAME]", "take finished work off the desk"),
    v("goose", "", "send Gossamer away, or call her back"),
    v("help", "", "keys and commands"),
    v("leave", "", "leave; work goes on"),
];

const SHELL: &str = "\
Usage: skein-proto [command]          Everything here is pretend.

  (nothing)                 say something, or go on where you were
  desk                      everything at work, and what needs you
  afternoon                 watch three hours of one conversation in a few minutes
  ask \"WORDS\"               start something and follow it
  new \"WORDS\"               start something and leave it alone
  open NAME                 open a conversation or a worker

  status [--json]           the desk as text. Exit code 3 if something needs you
  report                    what happened since you last left
  watch NAME                follow it as plain text until it ends or needs you
  answer NAME               read a question; it says how to decide
  tell NAME \"WORDS\"         say something before its next step
  later NAME \"WORDS\"        say something once it is done
  stop | again NAME         stop it, or let it go on
  workers | cost | all NAME
  find WORDS
  refs NAME                 whether the lines its answers name still say the same. Exit code 1 if not
  put-away NAME
  name NAME NEW-NAME

  read FILE                 show a real thread: skein export --thread DIR | skein-proto read -
  refs --file FILE          the same for a real thread
  real FILE...              open real threads in the interface
  real --play SPEED FILE... the same, played again from the start, SPEED times faster
  reset [--workers N]       a fresh pretend morning, with N workers in the swarm";

fn main() {
    // A reader that stops reading, like head, is no error.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("skein-proto: {e}");
            std::process::exit(2);
        }
    }
}

/// Never narrower than anything here can be drawn.
fn columns() -> usize {
    width_given().max(24)
}

fn width_given() -> usize {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 {
            return ws.ws_col as usize;
        }
    }
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(80)
}

fn show(rows: impl IntoIterator<Item = Row>) {
    let look = Look::detect(std::io::stdout().is_terminal());
    let mut out = String::new();
    let w = columns();
    for r in rows.into_iter().flat_map(|r| text::within(r, w)) {
        out += look.paint(&r).trim_end();
        out.push('\n');
    }
    print!("{out}");
}

fn page(p: view::Page) {
    show(p.into_iter().map(|l| l.row));
}

fn run(args: &[String]) -> Result<i32, String> {
    let word = args.first().map_or("", String::as_str);
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let w = columns();
    match word {
        "help" | "--help" | "-h" => {
            println!("{SHELL}");
            return Ok(0);
        }
        "read" => {
            let mut text = String::new();
            match rest.first() {
                Some(&"-") | None => std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?,
                Some(f) => std::fs::read_to_string(f).map(|t| { text = t; 0 }).map_err(|e| format!("{f}: {e}"))?,
            };
            show(real::show(&text, w)?);
            return Ok(0);
        }
        "refs" if rest.first() == Some(&"--file") => {
            let [_, f] = rest.as_slice() else { return Err("refs --file takes one file".into()) };
            let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
            let (rows, sound) = real::refs(&text, w)?;
            show(rows);
            return Ok(i32::from(!sound));
        }
        "real" => {
            let (speed, files) = match rest.as_slice() {
                ["--play", n, files @ ..] => (Some(n.parse::<u64>().ok().filter(|n| *n > 0).ok_or("--play takes a speed of 1 or more")?), files),
                files => (None, files),
            };
            if files.is_empty() {
                return Err("which files? make them with: skein export --thread DIR > FILE".into());
            }
            let mut all = Vec::new();
            let mut last = String::new();
            for f in files {
                let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
                last = std::path::Path::new(f).file_stem().map_or("thread".into(), |s| app::slug(&s.to_string_lossy(), 24));
                all.extend(real::events(&text, &last, speed.map(|s| (now(), s))).map_err(|e| format!("{f}: {e}"))?.0);
            }
            // Its own small world, so that the pretend morning is left alone.
            let mut world = World::open(World::default_dir().join("real"), None)?;
            world.recorded = Some(all);
            let one = files.len() == 1;
            app::App::new(world, one.then_some(last))?.run()?;
            return Ok(0);
        }
        "afternoon" => {
            let mut world = World::open(World::default_dir().join("afternoon"), None)?;
            let _ = std::fs::write(world.log(), "");
            world.reload()?;
            world.recorded = Some(script::exec_limit(&world, now(), true));
            app::App::new(world, Some("exec-limit".into()))?.run()?;
            return Ok(0);
        }
        "reset" => {
            let n = match rest.as_slice() {
                [] => None,
                ["--workers", n] => Some(n.parse::<usize>().ok().filter(|n| (1..=1000).contains(n)).ok_or("--workers takes a number from 1 to 1000")?),
                _ => return Err("reset takes only --workers N".into()),
            };
            let dir = World::default_dir();
            // Only the two files this program makes.
            for f in ["world.json", "did.jsonl"] {
                let _ = std::fs::remove_file(dir.join(f));
            }
            World::open(dir, n)?;
            println!("A fresh morning. Start with: skein-proto");
            return Ok(0);
        }
        _ => {}
    }
    let mut world = World::open(World::default_dir(), None)?;
    let interface = matches!(word, "" | "desk" | "open") || (word == "ask" && std::io::stdout().is_terminal());
    if !interface {
        code::wait();
    }
    let model = |w: &World| Model::build(w, &w.events(), now());
    let m = model(&world);
    let name = || -> Result<&Agent, String> { m.find(rest.first().copied().unwrap_or("")) };
    let words = |from: usize| -> Result<String, String> {
        let t = rest.get(from..).unwrap_or(&[]).join(" ");
        if t.trim().is_empty() { Err(format!("{word} needs some words. See: skein-proto help")) } else { Ok(t) }
    };
    let alone = |n: usize| if rest.len() > n { Err(format!("{word}: too much was given. See: skein-proto help")) } else { Ok(()) };
    match word {
        "" => app::App::new(world, None)?.run()?,
        "desk" => app::App::new(world, None)?.at_desk().run()?,
        "open" => {
            alone(1)?;
            let who = name()?.who.clone();
            app::App::new(world, Some(who))?.run()?
        }
        "ask" | "new" => {
            let text = words(0)?;
            let base = app::slug(&text, 24);
            let taken = |n: &str| m.agents.iter().any(|a| a.name == n || a.who == n);
            let name = std::iter::once(base.clone()).chain((2..).map(|i| format!("{base}-{i}"))).find(|n| !taken(n)).unwrap_or(base);
            world.act(Act::Start { name: name.clone(), text })?;
            if word == "new" {
                println!("{name} is at work. Come back with: skein-proto open {name}");
            } else if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                app::App::new(world, Some(name))?.run()?;
            } else {
                return watch(world, &name, w);
            }
        }
        "status" => {
            let asks = m.asks();
            match rest.as_slice() {
                [] => page(view::desk(&m, w, 0, false)),
                ["--json"] => {
                    let ask = |a: &Agent| a.ask.as_ref().map(|q| json!({"from": a.who, "question": q.title, "choices": q.choices.iter().map(|c| &c.0).collect::<Vec<_>>()}));
                    let list: Vec<_> = m
                        .assignments()
                        .filter(|a| !m.is_earlier(a))
                        .map(|a| {
                            let s = m.total(&a.who);
                            json!({
                                "name": a.name, "id": a.who, "state": a.state.word(), "since_unix_ms": a.since, "checked": a.check.as_ref().map(|c| c.1),
                                "needs_you": m.asks_of(&a.who).into_iter().filter_map(ask).collect::<Vec<_>>(),
                                "workers": m.workers(&a.who).len(),
                                "settled_usd": s.settled as f64 / 1e9, "unknown_cost_requests": s.unknown, "plan_requests": s.plan, "open_requests": s.open,
                            })
                        })
                        .collect();
                    println!("{}", json!({"needs_you": asks.len(), "assignments": list}));
                }
                _ => return Err("status takes only --json".into()),
            }
            return Ok(if asks.is_empty() { 0 } else { 3 });
        }
        "report" => page(view::report(&m, m.left.unwrap_or(world.t0), w)),
        "workers" => {
            let a = name()?;
            if m.workers(&a.who).is_empty() {
                return Err(format!("{} has no workers", a.name));
            }
            page(view::board(&m, a, &view::Board { open: None, more: true }, w, 1000));
        }
        "cost" => page(view::cost_page(&m, name()?, w)),
        "all" => {
            let a = name()?;
            page(if a.is_worker() { view::worker(&m, a, w) } else { view::all(&m, a, w) });
        }
        "find" => page(view::found(&m, &words(0)?, w)),
        "refs" => {
            alone(1)?;
            let (p, sound) = view::refs_page(name()?, m.now, w);
            page(p);
            return Ok(i32::from(!sound));
        }
        "watch" => {
            alone(1)?;
            let who = name()?.who.clone();
            return watch(world, &who, w);
        }
        "answer" => {
            let a = name()?;
            let q = a.ask.as_ref().ok_or_else(|| {
                let inside: Vec<&str> = m.asks_of(&a.who).iter().map(|x| x.name.as_str()).collect();
                if inside.is_empty() { format!("{} has no open question", a.name) } else { format!("{} itself asks nothing; its worker does: {}", a.name, inside.join(", ")) }
            })?;
            // A decision names the text it was made on, so nobody decides unseen, or on a question
            // that has changed since.
            // The code is short, so the whole text that was shown is compared as well.
            let (seal, all) = (seal(q), format!("{q:?}"));
            let shown = world.dir.join(format!("shown-{:016x}", fnv(&q.id)));
            if rest.len() < 2 {
                std::fs::write(&shown, &all).map_err(|e| format!("{}: {e}", shown.display()))?;
                show(view::ask_rows(q, w.min(view::PROSE)));
                println!("\nTo decide: skein-proto answer {} NUMBER {seal}\nTo say something: skein-proto answer {} \"WORDS\"", a.name, a.name);
                return Ok(3);
            }
            let digits = rest[1].bytes().all(|b| b.is_ascii_digit());
            if !digits {
                let text = words(1)?;
                world.act(Act::Answer { id: q.id.clone(), pick: None, words: text })?;
                println!("{}", if model::words_settle(q) { "Answered in your words." } else { "Said. It decides nothing; a number does." });
                return Ok(0);
            }
            let pick = rest[1].parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|n| *n < q.choices.len()).ok_or_else(|| format!("there is no {} to choose; there are {}", rest[1], q.choices.len()))?;
            if rest.get(2) != Some(&seal.as_str()) || rest.len() > 3 || std::fs::read_to_string(&shown).ok() != Some(all) {
                return Err(format!("read the question first: skein-proto answer {}   It ends with the code that decides", a.name));
            }
            let (id, choice) = (q.id.clone(), q.choices[pick].0.clone());
            world.act(Act::Answer { id: id.clone(), pick: Some(pick), words: String::new() })?;
            // Said only once it is so: somebody else may have been first.
            let settled = world.events().iter().find_map(|e| match &e.ev {
                engine::Ev::Answered { id: i, text, .. } if *i == id => Some(text.clone()),
                _ => None,
            });
            match settled {
                Some(t) if t == choice => println!("Decided: {choice}"),
                Some(t) => return Err(format!("it was already decided: {t}")),
                None => return Err("the question was closed. Nothing was decided".into()),
            }
        }
        "tell" | "later" => {
            let a = name()?;
            let text = words(1)?;
            let when = if a.busy() && word == "tell" { "gets this before its next step" } else if a.busy() { "gets this when it is done" } else { "goes on with this now" };
            println!("{} {when}.", a.name);
            world.act(Act::Tell { who: a.who.clone(), text, after: word == "later" })?;
        }
        "stop" => {
            alone(1)?;
            let a = name()?;
            if !m.is_busy(&a.who) && m.asks_of(&a.who).is_empty() {
                return Err(format!("{} is not running: {}", a.name, a.state_words()));
            }
            world.act(Act::Stop { who: a.who.clone() })?;
            let m = model(&world);
            println!("{} is stopped. What is done is kept.", m.get(&a.who).map_or("It", |a| a.name.as_str()));
        }
        "again" => {
            alone(1)?;
            let a = name()?;
            if a.busy() || a.ask.is_some() {
                return Err(format!("{} is still running", a.name));
            }
            world.act(Act::Again { who: a.who.clone() })?;
            println!("{} goes on.", a.name);
        }
        "put-away" => {
            alone(1)?;
            let a = name()?;
            if a.is_worker() || m.is_busy(&a.who) || !m.asks_of(&a.who).is_empty() {
                return Err(format!("{} is not over yet", a.name));
            }
            world.act(Act::PutAway { who: a.who.clone() })?;
            println!("{} is off the desk. find still finds it.", a.name);
        }
        "name" => {
            let a = name()?;
            let new = app::slug(&words(1)?, 40);
            if a.is_worker() {
                return Err("workers keep the name their lead gave them".into());
            }
            if m.agents.iter().any(|x| x.name == new || x.who == new) {
                return Err(format!("{new} is taken"));
            }
            world.act(Act::Name { who: a.who.clone(), name: new.clone() })?;
            println!("{} is now {new}.", a.name);
        }
        other => return Err(format!("there is no command {other:?}. See: skein-proto help")),
    }
    Ok(0)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// A short code under a question, to show that it was read.
fn seal(q: &engine::Ask) -> String {
    format!("{:05x}", fnv(&format!("{q:?}")) >> 44)
}

/// Plain text, line by line, for pipes and screen readers. Nothing is ever redrawn.
fn watch(mut world: World, who: &str, w: usize) -> Result<i32, String> {
    let fd = term::watch(&world.log())?;
    let mut printed = 0;
    loop {
        world.reload()?;
        let events = world.events();
        let m = Model::build(&world, &events, now());
        let a = m.get(who).ok_or("it is gone")?;
        while printed < a.entries.len() && !matches!(a.entries[printed].1, Entry::Tool { end: None, .. }) {
            show(view::entry_rows(a, printed, w));
            printed += view::span(a, printed);
        }
        let asks = m.asks_of(who);
        if !m.is_busy(who) || a.ask.is_some() {
            for x in asks.iter().filter(|x| x.who != a.who) {
                show([vec![(S::Need, format!("? {} needs you: ", x.short())), (S::Plain, x.ask.as_ref().map_or(String::new(), |q| text::one_line(&q.title)))]]);
            }
            return Ok(if !asks.is_empty() { 3 } else if a.state == State::Finished { 0 } else { 1 });
        }
        let next = events.iter().map(|e| e.at).find(|&t| t > m.now).filter(|&t| t < u64::MAX / 4);
        let ms = next.map_or(-1, |t| t.saturating_sub(now()).clamp(50, i32::MAX as u64) as i32);
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, ms) } > 0 {
            term::drain(fd);
        }
    }
}
