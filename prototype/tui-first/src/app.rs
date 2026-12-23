//! The interface: where the keyboard is, what Enter will do, and nothing about the work itself.

use crate::engine::{now, Act, Event, Ms, World};
use crate::model::{words_settle, Agent, Entry, Model};
use crate::term::{Key, Term, Wake};
use crate::text::{clean, clusters, cut, prose_and_code, width, wrap_row, Row, S};
use crate::view::{self, Board, Line, Page, Target, CODE, PROSE};
use crate::VERBS;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Desk,
    /// A conversation that has not begun: the greeting and an empty line.
    Start,
    /// What the last answer rests on.
    Closer(String),
    Code(String, String),
    Turns(String),
    Turn(String, usize),
    Talk(String),
    Workers(String),
    Worker(String),
    All(String),
    Detail(String, usize),
    Cost(String),
    Report,
    Find(String),
    Help,
}

impl Place {
    /// Who typed words go to here. Nobody: they start something new.
    fn who(&self) -> Option<&str> {
        match self {
            Self::Talk(w) | Self::Workers(w) | Self::Worker(w) | Self::All(w) | Self::Detail(w, _) | Self::Cost(w) | Self::Closer(w) | Self::Code(w, _) | Self::Turns(w) | Self::Turn(w, _) => Some(w),
            _ => None,
        }
    }
}

struct Screen {
    place: Place,
    sel: Option<Target>,
    scroll: usize,
    /// The furthest line that has been on screen. A question must have been, to be answered.
    seen_to: usize,
    /// The other end of the marked lines, in a file.
    mark: Option<usize>,
}

#[derive(Default, Clone)]
struct Editor {
    text: String,
    at: usize,
    back: usize,
}

impl Editor {
    fn insert(&mut self, s: &str) {
        self.text.insert_str(self.at, s);
        self.at += s.len();
    }

    fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.at = s.len();
    }

    fn prev(&self) -> usize {
        clusters(&self.text[..self.at]).next_back().map_or(0, |c| self.at - c.0.len())
    }

    fn next(&self) -> usize {
        clusters(&self.text[self.at..]).next().map_or(self.at, |c| self.at + c.0.len())
    }

    fn line_start(&self) -> usize {
        self.text[..self.at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.at..].find('\n').map_or(self.text.len(), |i| self.at + i)
    }

    fn delete(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.at = from;
    }

    fn word_back(&self) -> usize {
        let t = self.text[..self.at].trim_end();
        t.rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8))
    }

    /// Rows and the cursor in them. Long text shows the part around the cursor.
    fn rows(&self, w: usize, most: usize, prompt: S, invite: &str) -> (Vec<Row>, (usize, usize)) {
        if self.text.is_empty() {
            return (vec![vec![(prompt, "% ".into()), (S::Dim, cut(invite, w.saturating_sub(3)))]], (0, 2));
        }
        let room = w.saturating_sub(3).max(4);
        let (mut rows, mut line, mut col, mut cur) = (Vec::new(), String::new(), 0, (0, 0));
        let mut i = 0;
        for (g, n) in clusters(&self.text) {
            if g != "\n" && col + n > room {
                rows.push(std::mem::take(&mut line));
                col = 0;
            }
            if i == self.at {
                cur = (rows.len(), col);
            }
            if g == "\n" {
                rows.push(std::mem::take(&mut line));
                col = 0;
            } else {
                line += &clean(g);
                col += n;
            }
            i += g.len();
        }
        if self.at == self.text.len() {
            cur = (rows.len(), col);
        }
        rows.push(line);
        let from = (cur.0 + 1).saturating_sub(most);
        let rows: Vec<Row> = rows
            .into_iter()
            .enumerate()
            .skip(from)
            .take(most)
            .map(|(i, t)| vec![(prompt, if i == 0 { "% ".into() } else { "  ".into() }), (S::Plain, t)])
            .collect();
        (rows, (cur.0 - from, cur.1 + 2))
    }
}

/// What Enter will do. The hint under the line is made from the same value, so it cannot differ.
#[derive(Clone, Debug, PartialEq)]
enum Do {
    Nothing,
    Act(Act),
    Go(Target),
    Show(Place),
    Unsend,
    Copy(String),
    Leave,
    PutBack(String),
}

impl Do {
    /// Must have been on screen, unchanged, before Enter counts.
    fn careful(&self) -> bool {
        matches!(self, Do::Act(Act::Answer { pick: Some(_), .. } | Act::Stop { .. } | Act::PutAway { .. }))
    }
}

pub struct App {
    world: World,
    events: Vec<Event>,
    m: Model,
    term: Term,
    stack: Vec<Screen>,
    board: Board,
    drafts: HashMap<String, Editor>,
    history: Vec<String>,
    /// Entries of each conversation that are in the scrollback, and rows of the reply under way.
    printed: HashMap<String, usize>,
    streamed: usize,
    unfinished: Vec<Row>,
    last_talk: Option<String>,
    asks: HashSet<String>,
    since: Ms,
    note: Option<String>,
    hint: String,
    hint_moved: Ms,
    by_key: bool,
    bell: bool,
    title: String,
    pub paints: u64,
}

impl App {
    pub fn new(world: World, start: Option<String>) -> Result<Self, String> {
        let term = Term::open(&world.log())?;
        let events = world.events();
        let m = Model::build(&world, &events, now());
        let since = m.left.unwrap_or(world.t0);
        let asks = m.asks().iter().filter_map(|a| a.ask.as_ref().map(|q| q.id.clone())).collect();
        let mut app = Self {
            world,
            events,
            m,
            term,
            stack: Vec::new(),
            board: Board { open: None, more: false },
            drafts: HashMap::new(),
            history: Vec::new(),
            printed: HashMap::new(),
            streamed: 0,
            unfinished: Vec::new(),
            last_talk: None,
            asks,
            since,
            note: None,
            hint: String::new(),
            hint_moved: 0,
            by_key: true,
            bell: std::env::var("SKEIN_BELL").as_deref() != Ok("0"),
            title: String::new(),
            paints: 0,
        };
        app.go(Place::Desk);
        app.go(match start {
            Some(who) if who.contains('/') => Place::Worker(who),
            Some(who) => Place::Talk(who),
            None => Place::Start,
        });
        Ok(app)
    }

    pub fn at_desk(mut self) -> Self {
        self.stack.truncate(1);
        self
    }

    pub fn run(mut self) -> Result<(), String> {
        loop {
            self.paint();
            let next = self.events.iter().map(|e| e.at).find(|&at| at > self.m.now);
            let next = [next, self.m.silent_at].into_iter().flatten().filter(|&t| t < Ms::MAX / 4).min();
            // Things that happen close together are drawn together.
            // A conversation follows closely; an overview does not have to.
            let gap = if matches!(self.place(), Place::Talk(_) | Place::Worker(_)) { 50 } else { 250 };
            let ms = next.map(|t| t.saturating_sub(now()).max(gap));
            match self.term.wait(ms) {
                Wake::Key(k) => {
                    self.by_key = true;
                    if self.key(k)? {
                        break;
                    }
                }
                Wake::Resize => self.term.resized(),
                Wake::World => {
                    self.world.reload()?;
                    self.events = self.world.events();
                    self.by_key = false;
                }
                Wake::Time => self.by_key = false,
                Wake::End => break,
            }
            let t = now();
            if next.is_some_and(|n| n <= t) || !self.by_key {
                self.by_key &= next.is_none_or(|n| n > t);
                self.refresh();
            }
        }
        let _ = self.world.act(Act::Seen { who: String::new() });
        self.refresh();
        let out = view::goodbye(&self.m);
        let look = self.term.look;
        self.term.title("");
        self.term.close();
        println!();
        for r in out {
            println!("{}", look.paint(&r));
        }
        Ok(())
    }

    fn refresh(&mut self) {
        self.m = Model::build(&self.world, &self.events, now());
        let mut new = false;
        for a in self.m.asks() {
            if let Some(q) = &a.ask {
                new |= self.asks.insert(q.id.clone());
            }
        }
        if new && self.bell {
            self.term.bell();
        }
        let n = self.m.asks().len();
        let title = if n > 0 { format!("skein: {n} need{} you", if n == 1 { "s" } else { "" }) } else { "skein".into() };
        if title != self.title {
            self.term.title(&title);
            self.title = title;
        }
    }

    fn act(&mut self, act: Act) -> Result<String, String> {
        if self.world.recorded.is_some() && !matches!(act, Act::Seen { .. } | Act::Name { .. } | Act::PutAway { .. }) {
            self.note = Some("This is a recording of a real thread. Nothing can be sent to it.".into());
            return Ok(String::new());
        }
        let did = self.world.act(act)?;
        self.events = self.world.events();
        self.refresh();
        Ok(did.id)
    }

    // ---- places ----

    fn place(&self) -> &Place {
        self.stack.last().map_or(&Place::Desk, |s| &s.place)
    }

    fn go(&mut self, place: Place) {
        // Coming back to somewhere already open returns there, scroll position and all.
        if let Some(i) = self.stack.iter().position(|s| s.place == place) {
            self.stack.truncate(i + 1);
        } else {
            if matches!(place, Place::Talk(_) | Place::Start) {
                self.stack.truncate(1);
            }
            if matches!(place, Place::Workers(_)) {
                self.board = Board { open: None, more: false };
            }
            self.stack.push(Screen { place: place.clone(), sel: None, scroll: 0, seen_to: 0, mark: None });
        }
        // In the middle of the screen, where the eye is.
        if let (Place::Code(..), Some(page)) = (&place, self.page()) {
            let h = self.body_height();
            if let Some(s) = self.stack.last_mut() {
                let at = page.iter().position(|l| l.to.is_some() && l.to == s.sel).unwrap_or(0);
                s.scroll = at.saturating_sub(h / 3);
            }
        }
        if let Place::Talk(w) | Place::Worker(w) = &place {
            if self.m.get(w).is_some_and(|a| a.last > a.seen) {
                let _ = self.act(Act::Seen { who: w.clone() });
            }
        }
    }

    fn back(&mut self) {
        if self.stack.len() > 1 {
            // What arrived while it was open has been seen.
            if let Place::Talk(w) = self.place().clone() {
                if self.m.get(&w).is_some_and(|a| a.is_new()) {
                    let _ = self.act(Act::Seen { who: w });
                }
            }
            self.stack.pop();
        }
    }

    fn follow(&mut self, t: Target) {
        match t {
            Target::Talk(w) => self.go(Place::Talk(w)),
            Target::Worker(w) => self.go(Place::Worker(w)),
            Target::Question(i) => self.board.open = if self.board.open == Some(i) { None } else { Some(i) },
            Target::More => self.board.more = true,
            Target::Detail(i) => {
                if let Some(w) = self.place().who().map(str::to_string) {
                    self.go(Place::Detail(w, i));
                }
            }
            Target::Turn(i) => {
                if let Some(w) = self.place().who().map(str::to_string) {
                    self.go(Place::Turn(w, i));
                }
            }
            Target::Code(path, line, end) => {
                if let Some(w) = self.place().who().map(str::to_string) {
                    let place = Place::Code(w, path);
                    self.stack.retain(|s| s.place != place);
                    let mark = (end > line).then_some(end);
                    self.stack.push(Screen { place: place.clone(), sel: Some(Target::Line(line)), scroll: 0, seen_to: 0, mark });
                    self.go(place);
                }
            }
            Target::Line(_) => {}
        }
    }

    fn page(&self) -> Option<Page> {
        let w = self.term.w;
        let agent = |who: &str| self.m.get(who);
        Some(match self.place() {
            Place::Talk(_) | Place::Start => return None,
            Place::Closer(a) => view::closer(agent(a)?, w),
            Place::Code(a, path) => view::source(agent(a)?, path, self.marked().filter(|m| m.0 != m.1), w),
            Place::Turns(a) => view::turns(agent(a)?, self.m.now, w),
            Place::Turn(a, i) => view::one_turn(agent(a)?, *i, w),
            Place::Desk => view::desk(&self.m, w, self.term.h),
            Place::Workers(a) => view::board(&self.m, agent(a)?, &self.board, w, self.term.h),
            Place::Worker(a) => view::worker(&self.m, agent(a)?, w),
            Place::All(a) => view::all(&self.m, agent(a)?, w),
            Place::Detail(a, i) => view::detail_page(agent(a)?, *i, w),
            Place::Cost(a) => view::cost_page(&self.m, agent(a)?, w),
            Place::Report => view::report(&self.m, self.since, w),
            Place::Find(q) => view::found(&self.m, q, w),
            Place::Help => view::help(VERBS, w),
        })
    }

    // ---- the line ----

    /// The lines of the file he is at, or has marked.
    fn marked(&self) -> Option<(usize, usize)> {
        let s = self.stack.last()?;
        let Some(Target::Line(at)) = s.sel else { return None };
        let other = s.mark.unwrap_or(at);
        Some((at.min(other), at.max(other)))
    }

    /// What typed words are about, if he is looking at source.
    fn about(&self) -> Option<String> {
        let Place::Code(_, path) = self.place() else { return None };
        let (from, to) = self.marked()?;
        Some(if from == to { format!("{path}:{from}") } else { format!("{path}:{from}-{to}") })
    }

    fn draft_key(&self) -> String {
        self.place().who().unwrap_or("").to_string()
    }

    fn editor(&mut self) -> &mut Editor {
        let k = self.draft_key();
        self.drafts.entry(k).or_default()
    }

    fn line(&self) -> &str {
        self.drafts.get(&self.draft_key()).map_or("", |e| &e.text)
    }

    /// What Enter does now, or Tab with `after`, and the words for it.
    fn intent(&self, after: bool) -> (Do, String) {
        let line = self.line().trim();
        let who = self.place().who();
        let agent = who.and_then(|w| self.m.get(w));
        if let Some(rest) = line.strip_prefix('/') {
            return self.command(rest, agent);
        }
        if line.is_empty() {
            // Said, and not read yet: Enter once more does not wait for the step to end.
            if let (Some(a), Place::Talk(_)) = (agent, self.place()) {
                if a.busy() && a.pending.iter().any(|p| !p.2) {
                    return (Do::Act(Act::Hurry { who: a.who.clone() }), "Enter again: stop this step and read it now".into());
                }
            }
            let sel = self.stack.last().and_then(|s| s.sel.clone()).filter(|t| !matches!(t, Target::Line(_)));
            return match (sel, agent) {
                (Some(t), _) => {
                    let what = match &t {
                        Target::Talk(w) => format!("Enter opens {}", self.m.get(w).map_or(w.as_str(), |a| &a.name)),
                        Target::Worker(w) => format!("Enter opens {}", w.rsplit('/').next().unwrap_or(w)),
                        Target::Question(i) if self.board.open == Some(*i) => "Enter folds it".into(),
                        Target::Question(_) => "Enter shows who says what".into(),
                        Target::More => "Enter shows them all".into(),
                        Target::Code(path, ..) => format!("Enter opens {path}"),
                        Target::Detail(_) => "Enter opens the output".into(),
                        Target::Turn(_) => "Enter opens it".into(),
                        Target::Line(_) => "Enter opens it".into(),
                    };
                    (Do::Go(t), self.legend(&what))
                }
                (None, _) => (Do::Nothing, self.legend("")),
            };
        }
        if line == "?" {
            return (Do::Show(Place::Help), "Enter shows the keys and commands".into());
        }
        let Some(a) = agent else {
            let name = self.new_name(line);
            return (Do::Act(Act::Start { name: name.clone(), text: line.into() }), format!("Enter starts this as a new assignment: {name}"));
        };
        if let Some(q) = &a.ask {
            if line.bytes().all(|b| b.is_ascii_digit()) {
                let n: usize = line.parse().unwrap_or(0);
                let Some((name, effect)) = n.checked_sub(1).and_then(|i| q.choices.get(i)) else {
                    return (Do::Nothing, format!("There is no {line} to choose here."));
                };
                if self.unread() {
                    return (Do::Nothing, "The question goes on below. Read it to the end first: Page Down.".into());
                }
                let act = Act::Answer { id: q.id.clone(), pick: Some(n - 1), words: String::new() };
                return (Do::Act(act), format!("Enter answers {n}, {name}: {effect}"));
            }
            let act = Act::Answer { id: q.id.clone(), pick: None, words: line.into() };
            let hint = if words_settle(q) { format!("Enter gives this answer to {}", a.short()) } else { format!("Enter passes this on to {}. It decides nothing; a number does.", a.short()) };
            return (Do::Act(act), hint);
        }
        // Looking at a line of source, what he types is about that line.
        let about = self.about();
        let said = about.as_ref().map_or(line.to_string(), |r| format!("{r} {line}"));
        let tell = |after| Do::Act(Act::Tell { who: a.who.clone(), text: said.clone(), after });
        if let Some(r) = about {
            return (tell(after && a.busy()), format!("Enter asks this about {r}"));
        }
        if a.busy() {
            let hint = if after { format!("{} gets this when it is done", a.short()) } else { format!("Enter: {} gets this before its next step · Tab: when it is done", a.short()) };
            (tell(after), hint)
        } else {
            (tell(false), format!("Enter sends this to {}, which goes on from there", a.short()))
        }
    }

    /// The keys worth knowing right here, and no others.
    fn legend(&self, first: &str) -> String {
        let mut t = Vec::new();
        if !first.is_empty() {
            t.push(first.to_string());
        }
        if self.stack.len() > 1 {
            t.push(if self.stack.len() == 2 { "← desk".into() } else { "← back".to_string() });
        }
        match self.place() {
            Place::Talk(w) if !self.m.workers(w).is_empty() => t.push("→ workers".into()),
            Place::Talk(w) => {
                if let Some(a) = self.m.get(w).filter(|a| !a.busy()) {
                    if a.entries.len() > 2 {
                        t.push("→ look closer".into());
                    }
                    if a.turns().len() > 4 {
                        t.push("Ctrl-T turns".into());
                    }
                }
            }
            Place::Start => {
                if let Some(a) = view::last_talk(&self.m) {
                    t.push(format!("→ go on with {}", a.name));
                }
            }
            Place::Code(..) => t.push(if self.stack.last().is_some_and(|s| s.mark.is_some()) { "Tab unmarks".into() } else { "Tab marks from here".into() }),
            _ => {}
        }
        let here = self.place().who().unwrap_or("");
        let n = self.m.asks().iter().filter(|a| a.who != here).count();
        if n > 0 && !matches!(self.place(), Place::Desk) {
            t.push(format!("Ctrl-N {}", if n == 1 { "1 more needs you".into() } else { format!("{n} more need you") }));
        }
        t.push("? help".into());
        t.join("   ")
    }

    /// What stands in the empty line, before the first letter.
    fn invitation(&self) -> String {
        let agent = self.place().who().and_then(|w| self.m.get(w));
        if let Some(r) = self.about() {
            return format!("Ask about {}", r.rsplit('/').next().unwrap_or(&r));
        }
        match agent {
            None => "What shall we do?".into(),
            Some(a) => match &a.ask {
                Some(q) if words_settle(q) => "A number, or your own words".into(),
                Some(_) => "A number decides. Words are passed on.".into(),
                None => format!("Say something to {}", a.short()),
            },
        }
    }

    /// The next open question after the one he is at, round and round.
    fn next_ask(&mut self) {
        let asks: Vec<String> = self.m.asks().iter().map(|a| a.who.clone()).collect();
        let here = self.place().who().unwrap_or("").to_string();
        let at = asks.iter().position(|w| *w == here).map_or(0, |i| i + 1);
        match asks.get(at).or(asks.first()).filter(|w| **w != here) {
            Some(w) => self.go(if w.contains('/') { Place::Worker(w.clone()) } else { Place::Talk(w.clone()) }),
            None => self.note = Some(if asks.is_empty() { "Nothing needs you.".into() } else { "This is the only one.".into() }),
        }
    }

    /// A question longer than the screen has not been scrolled through yet.
    fn unread(&self) -> bool {
        let Place::Worker(w) = self.place() else { return false };
        let Some(q) = self.m.get(w).and_then(|a| a.ask.as_ref()) else { return false };
        let end = 2 + view::ask_rows(q, self.term.w.min(PROSE)).len();
        self.stack.last().is_some_and(|s| s.seen_to < end)
    }

    fn command(&self, rest: &str, here: Option<&Agent>) -> (Do, String) {
        let no = |t: &str| (Do::Nothing, t.to_string());
        let (word, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let args = args.trim();
        if let (Ok(n), Some(a)) = (word.parse::<usize>(), here) {
            return match view::detail(a, n) {
                Some(i) => (Do::Show(Place::Detail(a.who.clone(), i)), format!("Enter shows the output of number {n}")),
                None => no("There is no output with that number here."),
            };
        }
        let fits: Vec<&crate::Verb> = VERBS.iter().filter(|v| v.name.starts_with(word)).collect();
        let verb = match (fits.iter().find(|v| v.name == word), fits.as_slice()) {
            (Some(v), _) => v.name,
            (None, [one]) => one.name,
            (None, []) => return no("There is no such command. /help lists them."),
            _ => return no("Go on typing, or Tab completes."),
        };
        // Which one is meant: the one named, or the one he is in, or the one selected.
        let named = || -> Result<&Agent, String> {
            if !args.is_empty() {
                if let Some(h) = here.filter(|_| !args.contains('/')) {
                    let top = h.who.split('/').next().unwrap_or("");
                    if let Some(a) = self.m.get(&format!("{top}/{args}")) {
                        return Ok(a);
                    }
                }
                return self.m.find(args);
            }
            let sel = match self.stack.last().and_then(|s| s.sel.as_ref()) {
                Some(Target::Talk(w) | Target::Worker(w)) => self.m.get(w),
                _ => None,
            };
            here.or(sel).ok_or_else(|| "Which one? Give its name.".to_string())
        };
        macro_rules! which {
            () => {
                match named() {
                    Ok(a) => a,
                    Err(e) => return (Do::Nothing, e),
                }
            };
        }
        match verb {
            "new" if args.is_empty() => no("Say what you want done: /new ..."),
            "new" => {
                let name = self.new_name(args);
                (Do::Act(Act::Start { name: name.clone(), text: args.into() }), format!("Enter starts this as a new assignment: {name}"))
            }
            "open" => {
                let a = which!();
                let to = if a.is_worker() { Target::Worker(a.who.clone()) } else { Target::Talk(a.who.clone()) };
                (Do::Go(to), format!("Enter opens {}", a.name))
            }
            "workers" => {
                let a = which!();
                let top = a.who.split('/').next().unwrap_or("").to_string();
                if self.m.workers(&top).is_empty() {
                    return (Do::Nothing, format!("{top} has no workers."));
                }
                (Do::Show(Place::Workers(top)), "Enter shows its workers".into())
            }
            "later" => match here {
                _ if args.is_empty() => no("Say what: /later ..."),
                Some(a) => (Do::Act(Act::Tell { who: a.who.clone(), text: args.into(), after: true }), format!("Enter: {} gets this when it is done", a.short())),
                None => no("Open the assignment it is meant for first."),
            },
            "unsend" => match here.and_then(|a| a.pending.last()) {
                Some((_, t, _)) => (Do::Unsend, format!("Enter takes back: {}", cut(&crate::text::one_line(t), 60))),
                None => no("Nothing is waiting to be read."),
            },
            "stop" => {
                let a = which!();
                if !self.m.is_busy(&a.who) && self.m.asks_of(&a.who).is_empty() {
                    return (Do::Nothing, format!("{} is not running: {}.", a.name, a.state_words()));
                }
                let n = self.m.workers(&a.who).iter().filter(|w| w.busy() || w.ask.is_some()).count();
                let with = if n > 0 { format!(" and {}", view::plural(n, "worker")) } else { String::new() };
                let sent = self.m.total(&a.who).open;
                let open = if sent > 0 { format!(" {} may still be paid for.", if sent == 1 { "1 request already sent".into() } else { format!("{sent} requests already sent") }) } else { String::new() };
                (Do::Act(Act::Stop { who: a.who.clone() }), format!("Enter stops {}{with}. What is done is kept.{open}", a.name))
            }
            "again" => {
                let a = which!();
                if a.busy() || a.ask.is_some() {
                    return (Do::Nothing, format!("{} is still running.", a.name));
                }
                (Do::Act(Act::Again { who: a.who.clone() }), format!("Enter lets {} go on from where it ended", a.name))
            }
            "model" => match here.map(|a| a.who.split('/').next().and_then(|t| self.m.get(t)).unwrap_or(a)) {
                None => no("Open a conversation first."),
                Some(a) => {
                    let list = || crate::script::ROUTES.iter().map(|r| r.split(',').next().unwrap_or(r)).collect::<Vec<_>>().join(", ");
                    let fits: Vec<&&str> = crate::script::ROUTES.iter().filter(|r| !args.is_empty() && r.contains(args)).collect();
                    match fits.as_slice() {
                        [r] if **r == a.route => (Do::Nothing, format!("{} already answers with {r}.", a.name)),
                        // He names the provider, sees what it will be sent and who pays, and says yes.
                        [r] => (Do::Act(Act::Route { who: a.who.clone(), route: r.to_string() }), format!("Enter goes on with {r}. It is sent this whole conversation, and nothing of it is cached there.")),
                        _ => (Do::Nothing, format!("This role allows: {}", list())),
                    }
                }
            },
            "turns" => {
                let a = which!();
                (Do::Show(Place::Turns(a.who.clone())), format!("Enter shows the turns of {}", a.name))
            }
            "report" => (Do::Show(Place::Report), format!("Enter shows what happened since {}", view::clock(self.since, self.m.now))),
            "cost" => {
                let a = which!();
                (Do::Show(Place::Cost(a.who.clone())), format!("Enter shows what {} has used", a.name))
            }
            "all" => {
                let a = which!();
                (Do::Show(Place::All(a.who.clone())), format!("Enter shows all of {}", a.name))
            }
            "find" if args.is_empty() => no("Say what to look for: /find ..."),
            "find" => (Do::Show(Place::Find(args.into())), "Enter searches every conversation and worker".into()),
            "name" => match here.filter(|a| !a.is_worker()) {
                _ if args.is_empty() => no("Say the new name: /name ..."),
                Some(a) => {
                    let name = slug(args, 40);
                    if self.m.agents.iter().any(|x| x.name == name || x.who == name) {
                        return (Do::Nothing, format!("{name} is taken."));
                    }
                    (Do::Act(Act::Name { who: a.who.clone(), name: name.clone() }), format!("Enter renames {} to {name}", a.name))
                }
                None => no("Open the assignment first."),
            },
            "put-away" => {
                let a = which!();
                if a.is_worker() || self.m.is_busy(&a.who) || !self.m.asks_of(&a.who).is_empty() {
                    return (Do::Nothing, format!("{} is not over yet.", a.name));
                }
                if a.away {
                    return (Do::PutBack(a.who.clone()), format!("{} is already put away.", a.name));
                }
                (Do::Act(Act::PutAway { who: a.who.clone() }), format!("Enter takes {} off the desk. /find still finds it.", a.name))
            }
            "copy" => {
                let Some(a) = here else { return no("Open a conversation first.") };
                if let Ok(n) = args.parse::<usize>() {
                    return match view::detail(a, n).map(|i| &a.entries[i].1) {
                        Some(Entry::Tool { arg, out, .. }) => (Do::Copy(if out.is_empty() { arg.clone() } else { out.join("\n") }), format!("Enter copies the output of number {n}")),
                        _ => no("There is no output with that number here."),
                    };
                }
                match (a.last_prose(), args) {
                    (None, _) => no("There is no answer to copy here."),
                    (Some(t), "") => (Do::Copy(t.to_string()), "Enter copies the last answer as it was written · /copy code takes only its code · /copy 2 an output".into()),
                    (Some(t), "code") => match code_of(t) {
                        c if c.is_empty() => no("The last answer has no code block."),
                        c => (Do::Copy(c), "Enter copies the code in the last answer".into()),
                    },
                    _ => no("/copy, /copy code or /copy and a number"),
                }
            }
            "help" => (Do::Show(Place::Help), "Enter shows the keys and commands".into()),
            "leave" => (Do::Leave, "Enter leaves. Work goes on.".into()),
            _ => no("That one is for the shell."),
        }
    }

    /// The owner's own first words, never a generated title (I-3).
    fn new_name(&self, text: &str) -> String {
        let base = slug(text, 24);
        let taken = |n: &str| self.m.agents.iter().any(|a| a.name == n || a.who == n);
        if !taken(&base) {
            return base;
        }
        (2..).map(|i| format!("{base}-{i}")).find(|n| !taken(n)).unwrap_or(base)
    }

    // ---- keys ----

    fn key(&mut self, k: Key) -> Result<bool, String> {
        let had_note = self.note.take().is_some();
        let empty = self.line().is_empty();
        match k {
            // As in every pager, where there is something to read and nothing to choose.
            Key::Text(t) if t == " " && empty && matches!(self.place(), Place::All(_) | Place::Detail(..) | Place::Help | Place::Report | Place::Worker(_)) => self.scroll(self.term.h as isize * 2 / 3),
            Key::Text(t) => self.editor().insert(&t),
            Key::Paste(t) => self.editor().insert(&t),
            Key::NewLine => self.editor().insert("\n"),
            Key::Backspace => {
                let e = self.editor();
                let from = e.prev();
                let to = e.at;
                e.delete(from, to);
            }
            Key::Delete => {
                let e = self.editor();
                let (from, to) = (e.at, e.next());
                e.delete(from, to);
            }
            Key::Left if empty => self.back(),
            Key::Right if empty => match (self.place().clone(), self.stack.last().and_then(|s| s.sel.clone())) {
                (Place::Talk(w), _) if !self.m.workers(&w).is_empty() => self.go(Place::Workers(w)),
                (Place::Talk(w), _) => self.go(Place::Closer(w)),
                (Place::Start, _) => {
                    if let Some(w) = view::last_talk(&self.m).map(|a| a.who.clone()) {
                        self.go(Place::Talk(w));
                    }
                }
                (_, None | Some(Target::Line(_))) => {}
                (_, Some(t)) => self.follow(t),
            },
            Key::Ctrl('n') => self.next_ask(),
            Key::Ctrl('t') => match self.place().who().map(|w| w.split('/').next().unwrap_or(w).to_string()) {
                Some(w) => self.go(Place::Turns(w)),
                None => self.note = Some("Open a conversation first.".into()),
            },
            Key::Ctrl('o') => {
                let who = self.place().who().map(str::to_string);
                let last = who.and_then(|w| self.m.get(&w)).and_then(|a| (0..a.entries.len()).rev().find(|&i| view::detail_no(a, i).is_some()).map(|i| Place::Detail(a.who.clone(), i)));
                match last {
                    Some(p) => self.go(p),
                    None => self.note = Some("No command has run here yet.".into()),
                }
            }
            Key::Left => self.editor().at = self.editor().prev(),
            Key::Right => self.editor().at = self.editor().next(),
            Key::Home if empty => self.scroll(isize::MIN / 2),
            Key::End if empty => self.scroll(isize::MAX / 2),
            Key::Home | Key::Ctrl('a') => self.editor().at = self.editor().line_start(),
            Key::End | Key::Ctrl('e') => self.editor().at = self.editor().line_end(),
            Key::Ctrl('u') => {
                let e = self.editor();
                let (from, to) = (e.line_start(), e.at);
                e.delete(from, to);
            }
            Key::Ctrl('k') => {
                let e = self.editor();
                let (from, to) = (e.at, e.line_end());
                e.delete(from, to);
            }
            Key::Ctrl('w') => {
                let e = self.editor();
                let (from, to) = (e.word_back(), e.at);
                e.delete(from, to);
            }
            Key::Ctrl('l') => self.term.resized(),
            Key::Ctrl('z') => self.term.suspend(),
            Key::Ctrl('c') => {
                if !empty {
                    let old = std::mem::take(self.editor()).text;
                    if !old.starts_with('/') {
                        self.history.push(old);
                        self.note = Some("Cleared. Up brings it back.".into());
                    }
                } else {
                    let who = self.place().who().map(str::to_string);
                    match who.filter(|w| self.m.is_busy(w) || !self.m.asks_of(w).is_empty()) {
                        Some(_) => self.editor().set("/stop"),
                        None => self.note = Some("Nothing to stop here. Ctrl-D leaves.".into()),
                    }
                }
            }
            Key::Ctrl('d') if empty => return Ok(true),
            Key::Esc if self.line().starts_with('/') => *self.editor() = Editor::default(),
            Key::Esc if had_note => {}
            Key::Esc => self.back(),
            Key::Up => self.up(-1),
            Key::Down => self.up(1),
            Key::PageUp => self.scroll(-(self.term.h as isize * 2 / 3)),
            Key::PageDown => self.scroll(self.term.h as isize * 2 / 3),
            Key::Tab => self.tab()?,
            Key::Enter => return self.enter(false),
            Key::Ctrl(_) => {}
        }
        Ok(false)
    }

    fn up(&mut self, by: isize) {
        if self.line().contains('\n') {
            let e = self.editor();
            let start = e.line_start();
            let col = width(&e.text[start..e.at]);
            let to = if by < 0 { start.checked_sub(1).map(|end| (e.text[..end].rfind('\n').map_or(0, |i| i + 1), end)) } else {
                let end = e.line_end();
                (end < e.text.len()).then(|| (end + 1, e.text[end + 1..].find('\n').map_or(e.text.len(), |i| end + 1 + i)))
            };
            if let Some((from, end)) = to {
                let mut w = 0;
                e.at = from + clusters(&e.text[from..end]).take_while(|c| { w += c.1; w <= col }).map(|c| c.0.len()).sum::<usize>();
            }
            return;
        }
        if !matches!(self.place(), Place::Talk(_) | Place::Start) {
            self.select(by);
            return;
        }
        let back = self.editor().back;
        let back = back.saturating_add_signed(-by).min(self.history.len());
        let text = if back == 0 { String::new() } else { self.history[self.history.len() - back].clone() };
        let e = self.editor();
        e.set(&text);
        e.back = back;
    }

    /// To the next row that leads somewhere or, on a page to read, one line on.
    fn select(&mut self, by: isize) {
        let Some(page) = self.page() else { return };
        let heads: Vec<usize> = (0..page.len()).filter(|&i| page[i].to.is_some() && !page[i].tail).collect();
        if heads.is_empty() {
            return self.scroll(by);
        }
        let Some(s) = self.stack.last_mut() else { return };
        let at = heads.iter().position(|&i| page[i].to == s.sel);
        let to = at.map_or(0, |i| i.saturating_add_signed(by).min(heads.len() - 1));
        s.sel = page[heads[to]].to.clone();
        if at == Some(to) && by < 0 {
            s.scroll = 0;
        }
        self.show_selected(&page);
    }

    fn scroll(&mut self, by: isize) {
        let Some(page) = self.page() else { return };
        let h = self.body_height();
        let Some(s) = self.stack.last_mut() else { return };
        s.scroll = s.scroll.saturating_add_signed(by).min(page.len().saturating_sub(h));
        // The selection stays on the screen.
        let heads: Vec<usize> = (0..page.len()).filter(|&i| page[i].to.is_some() && !page[i].tail).collect();
        let at = heads.iter().find(|&&i| page[i].to == s.sel).copied();
        let fits = |i: usize| i >= s.scroll && i < s.scroll + h;
        if at.is_some_and(|i| !fits(i)) || by.unsigned_abs() > page.len() {
            let on: Vec<usize> = heads.into_iter().filter(|&i| fits(i)).collect();
            if let Some(&i) = if by < 0 { on.first() } else { on.last() } {
                s.sel = page[i].to.clone();
            }
        }
    }

    /// Rows at the top that stay when the rest scrolls, and cover what would be there.
    fn pin(&self, h: usize) -> usize {
        match self.place() {
            Place::Desk => view::pinned(&self.m, self.term.w).min(h / 2),
            Place::Code(..) | Place::Turns(_) if h > 8 => 2,
            _ => 0,
        }
    }

    fn show_selected(&mut self, page: &[Line]) {
        let h = self.body_height().saturating_sub(1).max(1);
        let pin = self.pin(h);
        let Some(s) = self.stack.last_mut() else { return };
        let Some(from) = page.iter().position(|l| l.to.is_some() && l.to == s.sel) else { return };
        let to = from + page[from..].iter().take_while(|l| l.to == s.sel).count();
        if from < s.scroll + pin {
            s.scroll = from.saturating_sub(pin);
            if s.scroll <= 1 {
                s.scroll = 0;
            }
        } else if to > s.scroll + h {
            s.scroll = (to - h).min(from.saturating_sub(pin));
        }
    }

    fn body_height(&self) -> usize {
        self.term.h.saturating_sub(self.bottom().0.len()).max(1)
    }

    fn tab(&mut self) -> Result<(), String> {
        let line = self.line().to_string();
        if line.is_empty() && matches!(self.place(), Place::Code(..)) {
            if let Some(s) = self.stack.last_mut() {
                s.mark = match (&s.sel, s.mark) {
                    (Some(Target::Line(n)), None) => Some(*n),
                    _ => None,
                };
            }
            return Ok(());
        }
        if let Some((at, start)) = self.file_start() {
            let fits = crate::code::complete(&start);
            if let Some(first) = fits.first() {
                let same = (0..first.len()).take_while(|&i| first.is_char_boundary(i + 1) && fits.iter().all(|f| f.get(..i + 1) == first.get(..i + 1))).count();
                let text = if fits.len() == 1 { format!("{first} ") } else { first[..same].to_string() };
                if fits.len() == 1 || same > start.len() {
                    let e = self.editor();
                    let to = e.at;
                    e.delete(at, to);
                    e.insert(&text);
                }
            }
            return Ok(());
        }
        if let Some(word) = line.strip_prefix('/').filter(|l| !l.contains(' ')) {
            let fits: Vec<&str> = VERBS.iter().map(|v| v.name).filter(|n| n.starts_with(word)).collect();
            if let Some(first) = fits.first() {
                let same = (0..first.len()).take_while(|&i| fits.iter().all(|f| f.as_bytes().get(i) == first.as_bytes().get(i))).count();
                let text = format!("/{}{}", &first[..same], if fits.len() == 1 { " " } else { "" });
                self.editor().set(&text);
            }
            return Ok(());
        }
        if let Some((verb, part)) = line.split_once(' ').filter(|(v, _)| v.starts_with('/')) {
            let names: Vec<String> = self.m.agents.iter().map(|a| a.name.clone()).filter(|n| n.starts_with(part)).collect();
            if let [one] = names.as_slice() {
                let text = format!("{verb} {one}");
                self.editor().set(&text);
            }
            return Ok(());
        }
        if !line.trim().is_empty() && matches!(self.intent(true).0, Do::Act(Act::Tell { after: true, .. })) {
            self.enter(true)?;
        }
        Ok(())
    }

    fn enter(&mut self, after: bool) -> Result<bool, String> {
        let (what, hint) = self.intent(after);
        // A number and Enter that arrive together were pasted or sent, not read and decided.
        if what.careful() && (self.term.burst || hint != self.hint || (!self.by_key_since() && now() - self.hint_moved < 700)) {
            self.note = Some("Look again before you decide. Enter once more if you mean it.".into());
            return Ok(false);
        }
        let line = self.line().trim().to_string();
        let done = |app: &mut Self| {
            if !line.is_empty() {
                app.history.push(line.clone());
                *app.editor() = Editor::default();
            }
        };
        match what {
            Do::Nothing | Do::PutBack(_) => {
                if !line.is_empty() {
                    self.note = Some(hint);
                }
            }
            Do::Go(t) => {
                done(self);
                self.follow(t);
            }
            Do::Show(p) => {
                done(self);
                self.go(p);
            }
            Do::Act(act) => {
                let open = match &act {
                    Act::Start { name, .. } => Some(name.clone()),
                    _ => None,
                };
                let answered_in = match &act {
                    Act::Tell { who, .. } if !matches!(self.place(), Place::Talk(_) | Place::Worker(_)) => Some(who.clone()),
                    _ => None,
                };
                let stale = match &act {
                    Act::Answer { id, .. } => !self.m.asks().iter().any(|a| a.ask.as_ref().is_some_and(|q| q.id == *id)),
                    _ => false,
                };
                let away = matches!(act, Act::PutAway { .. });
                let act_kind = matches!(act, Act::Answer { pick: Some(_), .. }).then_some(true);
                done(self);
                self.act(act)?;
                if matches!(act_kind, Some(true)) && !stale {
                    let left = self.m.asks().len();
                    self.note = (left == 0).then(|| "That was the last one. Nothing needs you now.".to_string());
                }
                if stale {
                    self.note = Some("Too late: the question was closed. Nothing was decided.".into());
                }
                if let Some(name) = open.filter(|n| self.m.get(n).is_some()) {
                    self.go(Place::Talk(name));
                } else if let Some(w) = answered_in {
                    self.go(if w.contains('/') { Place::Worker(w) } else { Place::Talk(w) });
                } else if away && !matches!(self.place(), Place::Desk) {
                    self.go(Place::Desk);
                }
            }
            Do::Unsend => {
                let last = self.place().who().and_then(|w| self.m.get(w)).and_then(|a| a.pending.last().cloned());
                done(self);
                if let Some((id, text, _)) = last {
                    self.act(Act::Untell { id })?;
                    self.editor().set(&text);
                }
            }
            Do::Copy(text) => {
                done(self);
                self.note = Some(copy(&clean(&text)));
            }
            Do::Leave => return Ok(true),
        }
        Ok(false)
    }

    fn by_key_since(&self) -> bool {
        self.hint_moved == 0
    }

    /// An `@file` being typed: where its name begins, and what there is of it.
    fn file_start(&self) -> Option<(usize, String)> {
        let e = self.drafts.get(&self.draft_key())?;
        let before = &e.text[..e.at];
        let at = before.rfind('@')?;
        let word = &before[at + 1..];
        let fresh = at == 0 || before[..at].ends_with(char::is_whitespace);
        (fresh && !word.contains(char::is_whitespace)).then(|| (at + 1, word.to_string()))
    }

    // ---- drawing ----

    fn palette(&self) -> Vec<Row> {
        let line = self.line();
        if let Some((_, start)) = self.file_start().filter(|f| !f.1.is_empty()) {
            let fits = crate::code::complete(&start);
            if fits.len() == 1 && fits[0] == start {
                return Vec::new();
            }
            let mut out: Vec<Row> = fits.iter().take(6).map(|f| vec![(S::Dim, format!("  {f}"))]).collect();
            if fits.len() > 6 {
                out.push(vec![(S::Dim, "  and more · Tab completes".into())]);
            }
            return out;
        }
        let Some(word) = line.strip_prefix('/').filter(|w| !w.contains(' ')) else { return Vec::new() };
        let fits: Vec<&crate::Verb> = VERBS.iter().filter(|v| v.name.starts_with(word)).collect();
        let most = (self.term.h / 3).clamp(3, 12);
        let mut out: Vec<Row> = fits
            .iter()
            .take(most)
            .map(|v| {
                let head = format!("  /{} {}", v.name, v.args);
                let pad = 20usize.saturating_sub(head.len());
                let room = self.term.w.saturating_sub(head.len() + pad + 1);
                vec![(S::Plain, head), (S::Dim, format!("{} {}", " ".repeat(pad), cut(v.does, room)))]
            })
            .collect();
        if fits.len() > most {
            out.push(vec![(S::Dim, format!("  and {} more · /help", fits.len() - most))]);
        }
        out
    }

    /// The commands that fit, the line, and what Enter will do. The cursor is relative to them.
    fn bottom(&self) -> (Vec<Row>, (usize, usize)) {
        let mut out = self.palette();
        let prompt = self.place().who().and_then(|w| self.m.get(w)).map_or(S::Bold, |a| S::YarnBold(a.yarn));
        let mut editor = self.drafts.get(&self.draft_key()).cloned().unwrap_or_default();
        if let Some(a) = self.place().who().and_then(|w| self.m.get(w)).filter(|a| editor.text.is_empty() && !a.draft.is_empty()) {
            editor.set(&a.draft);
        }
        let (rows, cur) = editor.rows(self.term.w, (self.term.h / 3).max(1), prompt, &self.invitation());
        let at = (out.len() + cur.0, cur.1);
        out.extend(rows);
        let hint = self.note.clone().unwrap_or_else(|| self.intent(false).1);
        let style = if self.note.is_some() { S::Bold } else { S::Dim };
        for r in wrap_row(&vec![(style, clean(&hint).replace('\n', " "))], self.term.w.saturating_sub(3).min(110)) {
            let mut row = vec![(S::Plain, "  ".to_string())];
            row.extend(r);
            out.push(row);
        }
        (out, at)
    }

    /// Start on the first thing that needs him; after that the selection is his.
    fn settle_selection(&mut self) {
        let Some(page) = self.page() else { return };
        let asking = self.m.asks().first().map(|a| a.who.split('/').next().unwrap_or("").to_string());
        let desk = matches!(self.place(), Place::Desk);
        let Some(s) = self.stack.last_mut() else { return };
        if s.sel.is_some() && page.iter().any(|l| l.to == s.sel) {
            return;
        }
        let first = page.iter().find(|l| desk && matches!((&l.to, &asking), (Some(Target::Talk(w)), Some(a)) if w == a));
        let last = page.iter().rev().find(|l| (desk || matches!(s.place, Place::Turns(_))) && l.to.is_some());
        s.sel = first.or(last).or_else(|| page.iter().find(|l| l.to.is_some())).and_then(|l| l.to.clone());
        self.show_selected(&page);
    }

    fn paint(&mut self) {
        self.settle_selection();
        let hint = self.intent(false).1;
        if hint != self.hint {
            self.hint = hint;
            self.hint_moved = if self.by_key { 0 } else { now() };
        }
        self.paints += 1;
        match self.place().clone() {
            Place::Talk(w) => self.paint_talk(&w),
            Place::Start => self.paint_start(),
            _ => self.paint_page(),
        }
    }

    fn paint_page(&mut self) {
        let Some(page) = self.page() else { return };
        let (bottom, cur) = self.bottom();
        let h = self.term.h.saturating_sub(bottom.len() + 1).max(1);
        let Some(s) = self.stack.last_mut() else { return };
        s.scroll = s.scroll.min(page.len().saturating_sub(h));
        s.seen_to = s.seen_to.max(s.scroll + h);
        let (scroll, sel) = (s.scroll, s.sel.clone());
        let mut rows: Vec<Row> = Vec::new();
        let pin = if scroll > 0 { self.pin(h) } else { 0 };
        for l in page[..pin].iter().chain(page.iter().skip(scroll + pin).take(h - pin)) {
            let mut row = l.row.clone();
            if l.to.is_some() && l.to == sel && !l.tail {
                row = selected(row, matches!(sel, Some(Target::Line(_))));
            }
            rows.push(row);
        }
        rows.resize(h, Row::new());
        let (above, below) = (scroll, page.len().saturating_sub(scroll + h));
        let mut more = Row::new();
        if above + below > 0 {
            let mut t = Vec::new();
            if above > 0 {
                t.push(format!("{above} lines above"));
            }
            if below > 0 {
                t.push(format!("{below} below"));
            }
            more.push((S::Dim, format!("  {}", t.join(" · "))));
        }
        rows.push(more);
        let at = (rows.len() + cur.0, cur.1);
        rows.extend(bottom);
        self.term.draw(&rows, at);
    }

    fn paint_start(&mut self) {
        let mut live = view::welcome(&self.m, self.term.w);
        live.push(Row::new());
        let (bottom, cur) = self.bottom();
        live.extend(bottom.iter().cloned());
        let over = live.len().saturating_sub(self.term.h.saturating_sub(1));
        live.drain(..over);
        let at = (live.len() - bottom.len() + cur.0, cur.1);
        self.term.print(&[], &live, at);
    }

    fn paint_talk(&mut self, who: &str) {
        let w = self.term.w;
        let mut lines: Vec<Row> = Vec::new();
        let Some(a) = self.m.get(who) else { return };
        let done = |e: &Entry| !matches!(e, Entry::Tool { end: None, .. });
        let mut from = self.printed.get(who).copied().unwrap_or(0);
        if self.last_talk.as_deref() != Some(who) {
            if self.last_talk.is_some() {
                lines.push(Row::new());
            }
            lines.extend(view::head(&self.m, a, w));
            from = a.turns().last().copied().unwrap_or(0);
            // An open question is worth more than what was said after it.
            if a.ask.is_some() {
                from = from.min(a.entries.iter().rposition(|(_, e)| matches!(e, Entry::Ask(_))).unwrap_or(from));
            }
            if from > 0 {
                lines.push(Row::new());
                let n = a.turns().len() - 1;
                lines.push(vec![(S::Dim, if n > 0 { format!("  {} before this · Ctrl-T", view::plural(n, "turn")) } else { "  some steps before this · /all".into() })]);
            }
            self.last_talk = Some(who.to_string());
            self.streamed = 0;
            self.unfinished.clear();
        }
        while from < a.entries.len() && done(&a.entries[from].1) {
            // Files read one after another dry as one line, once the last one is known.
            let n = view::span(a, from);
            if matches!(&a.entries[from].1, Entry::Tool { verb, end: Some((_, true)), .. } if verb == "read") && from + n == a.entries.len() && a.busy() && a.partial.is_none() {
                break;
            }
            let rows = view::entry_rows(a, from, w);
            let is_prose = matches!(a.entries[from].1, Entry::Prose(_));
            if (self.streamed > 0 || !self.unfinished.is_empty()) && !is_prose {
                lines.append(&mut self.unfinished);
                lines.push(vec![(S::Bad, "  … it broke off here. This text is not in the record.".into())]);
            }
            let skip = if is_prose { self.streamed.min(rows.len()) } else { 0 };
            lines.extend(rows.into_iter().skip(skip));
            self.streamed = 0;
            self.unfinished.clear();
            from += n;
        }
        self.printed.insert(who.to_string(), from);
        let mut live: Vec<Row> = Vec::new();
        if from < a.entries.len() && done(&a.entries[from].1) {
            live.extend(view::entry_rows(a, from, w));
        }
        if let Some(t) = &a.partial {
            // Whole lines go to the scrollback as they come; the line being written stays here.
            let pw = w.min(PROSE);
            let whole = crate::text::settled(t);
            if !whole.is_empty() {
                let mut rows = vec![Row::new()];
                rows.extend(prose_and_code(whole, S::Plain, 2, pw, w.min(CODE)));
                if rows.len() > self.streamed {
                    lines.extend(rows[self.streamed..].iter().cloned());
                    self.streamed = rows.len();
                }
            }
            let mut rows = vec![Row::new()];
            rows.extend(prose_and_code(t, S::Plain, 2, pw, w.min(CODE)));
            let rest: Vec<Row> = rows.into_iter().skip(self.streamed).collect();
            self.unfinished = rest.clone();
            let most = (self.term.h / 2).max(2);
            let skip = rest.len().saturating_sub(most);
            live.extend(rest.into_iter().skip(skip));
        }
        live.push(Row::new());
        live.extend(view::now_rows(&self.m, a, w));
        let (bottom, cur) = self.bottom();
        live.extend(bottom.iter().cloned());
        let over = live.len().saturating_sub(self.term.h.saturating_sub(1));
        live.drain(..over);
        let at = (live.len() - bottom.len() + cur.0, cur.1);
        self.term.print(&lines, &live, at);
    }
}

/// The selected row: a pointer in column 1, and its name reversed. Both, so that neither colour
/// nor attributes are needed to find it.
fn selected(mut row: Row, source: bool) -> Row {
    if source {
        // Here the text matters more than the pointer: only the number is reversed.
        row[0] = (S::Bold, "›".into());
        row[1].0 = S::Here;
        return row;
    }
    let mut out: Row = vec![(S::Bold, "›".into())];
    let mut named = false;
    for (i, (s, t)) in row.into_iter().enumerate() {
        let t = if i == 0 { t.strip_prefix(' ').unwrap_or(&t).to_string() } else { t };
        let word = t.trim();
        let name = !named && width(word) > 1 && matches!(s, S::Bold | S::Plain | S::Yarn(_) | S::YarnBold(_));
        if name {
            named = true;
            let at = t.find(word).unwrap_or(0);
            out.push((s, t[..at].to_string()));
            out.push((S::Here, word.to_string()));
            out.push((s, t[at + word.len()..].to_string()));
        } else {
            out.push((s, t));
        }
    }
    out
}

/// Words that say nothing about the matter.
pub const SKIP: &[&str] = &["the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "me", "my", "please", "can", "you", "is", "are", "it", "this", "that", "with", "what", "how", "why", "find", "out", "where", "when", "who", "which", "do", "does", "did", "we", "i", "us", "our", "be", "was", "were", "should", "would", "could", "there", "then", "them", "they", "have", "has", "if", "so", "at", "by", "from", "into", "about", "look", "does", "else", "just", "show", "tell", "write", "some", "these", "those", "what", "will", "been", "here"];

pub fn slug(text: &str, max: usize) -> String {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let good: Vec<&String> = words.iter().filter(|w| !SKIP.contains(&w.as_str())).collect();
    let pick = if good.is_empty() { words.iter().collect() } else { good };
    let mut out = String::new();
    for w in pick.into_iter().take(3) {
        if width(&out) + 1 + width(w) > max && !out.is_empty() {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out += &w.chars().take(max).collect::<String>();
    }
    if out.is_empty() { "untitled".into() } else { out }
}

/// The fenced parts of a text, without the fences.
fn code_of(text: &str) -> String {
    let mut code = false;
    let mut out = Vec::new();
    for l in text.lines() {
        if l.trim_start().starts_with("```") {
            code = !code;
        } else if code {
            out.push(l);
        }
    }
    out.join("\n")
}

fn copy(text: &str) -> String {
    use std::io::Write;
    let far = std::env::var_os("SSH_CONNECTION").is_some();
    if !far {
        for tool in ["pbcopy", "wl-copy"] {
            let child = std::process::Command::new(tool).stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn();
            if let Ok(mut c) = child {
                let ok = c.stdin.take().is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok());
                if ok && c.wait().is_ok_and(|s| s.success()) {
                    return "Copied.".into();
                }
            }
        }
    }
    // The terminal may or may not take this, and does not say.
    const B: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in text.as_bytes().chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { B[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    print!("\x1b]52;c;{out}\x07");
    "Sent to your terminal's clipboard. Not every terminal accepts that.".into()
}
