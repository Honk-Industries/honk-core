//! The interface: where the keyboard is, what Enter will do, and nothing about the work itself.

use crate::cited::Stands;
use crate::code;
use crate::dogs;
use crate::edit;
use crate::event::{now, Act, Choice, Event, Ms, World};
use crate::goose;
use crate::model::{words_settle, Agent, Entry, Model, State};
use crate::name::slug;
use crate::picture;
use crate::skein::UNPINNED;
use crate::term::{Key, Term, Wake};
use crate::text::{clean, clusters, cut, row_width, spread, width, wrap_row, Row, S};
use crate::view::{self, measure, Page, Target};
use crate::{Verb, VERBS};
use std::collections::{HashMap, HashSet};

/// Stands between what Enter does and the pictures that go along.
const ALONG: &str = " · with ";

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Desk,
    /// A conversation that has not begun: the greeting and an empty line.
    Start,
    Code(String, String),
    /// Lines of a file as the model was shown them, and the entry that names them.
    Saw(String, String, usize, usize, usize),
    /// A page as a helper read it: its name there, and the lines that are cited.
    Page(String, String, usize, usize),
    Turns(String),
    /// The turns in which one line of a file came up.
    Lines(String, String, usize),
    Turn(String, usize),
    Talk(String),
    Helpers(String),
    /// An open question on its own, from its beginning.
    Question(String),
    All(String),
    Detail(String, usize),
    Cost(String),
    /// All threads, by day and model.
    Costs,
    /// What its last work changed.
    Diff(String),
    Refs(String),
    /// All that a role can do. For a copy of that thread, or for a new one.
    Role(Option<String>, String),
    Help,
}

impl Place {
    /// Who typed words go to here. Nobody: they start something new.
    fn who(&self) -> Option<&str> {
        match self {
            Self::Talk(w)
            | Self::Helpers(w)
            | Self::Question(w)
            | Self::All(w)
            | Self::Detail(w, _)
            | Self::Cost(w)
            | Self::Diff(w)
            | Self::Refs(w)
            | Self::Role(Some(w), _)
            | Self::Code(w, _)
            | Self::Saw(w, ..)
            | Self::Page(w, ..)
            | Self::Turns(w)
            | Self::Lines(w, ..)
            | Self::Turn(w, _) => Some(w),
            _ => None,
        }
    }

    /// The thread has another name now.
    fn rename(&mut self, old: &str, new: &str) {
        match self {
            Self::Talk(w)
            | Self::Helpers(w)
            | Self::Question(w)
            | Self::All(w)
            | Self::Detail(w, _)
            | Self::Cost(w)
            | Self::Diff(w)
            | Self::Refs(w)
            | Self::Role(Some(w), _)
            | Self::Code(w, _)
            | Self::Saw(w, ..)
            | Self::Page(w, ..)
            | Self::Turns(w)
            | Self::Lines(w, ..)
            | Self::Turn(w, _) => {
                if let Some(rest) = w.strip_prefix(old).filter(|r| r.is_empty() || r.starts_with('/')) {
                    *w = format!("{new}{rest}");
                }
            }
            _ => {}
        }
    }
}

/// A window with more rows than this is very tall. Then a short page has its line after this many.
const TALL: usize = 60;
const NEAR: usize = 40;

struct Screen {
    place: Place,
    sel: Option<Target>,
    scroll: usize,
    /// The other end of the marked lines, in a file.
    mark: Option<usize>,
    /// The reference that led to this file: its lines, and the entry that names them.
    cited: Option<(usize, usize, usize)>,
    /// Where the reference put him: the line, and the other end of what it marked.
    stood: Option<(usize, Option<usize>)>,
    /// The words that led to this turn, in small letters.
    words: Option<String>,
    /// The page of the web that is shown there.
    leaf: view::Read,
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

    /// Where the word before the cursor begins, and where the one after it ends. A path is several.
    fn word_left(&self) -> usize {
        let t = self.text[..self.at].trim_end_matches(|c: char| !c.is_alphanumeric());
        t.trim_end_matches(char::is_alphanumeric).len()
    }

    fn word_right(&self) -> usize {
        let t = self.text[self.at..].trim_start_matches(|c: char| !c.is_alphanumeric());
        self.text.len() - t.trim_start_matches(char::is_alphanumeric).len()
    }

    /// Back to the last space, for Ctrl-W.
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
    /// Show the question again and keep what is typed.
    Look(String),
    Honk,
    Dogs,
    Goose,
    PutBack(String),
}

impl Do {
    /// Must have been on screen, unchanged, before Enter counts.
    fn careful(&self) -> bool {
        matches!(
            self,
            Do::Act(
                Act::Answer { pick: Some(_), .. }
                    | Act::Stop { .. }
                    | Act::Undo { .. }
                    | Act::Shorten { .. }
                    | Act::PutAway { .. }
                    | Act::Remove { .. }
                    | Act::Fork { .. }
                    | Act::Route { .. }
                    | Act::Role { .. }
                    | Act::Effort { .. }
            )
        )
    }
}

pub struct App {
    world: Box<dyn World>,
    events: Vec<Event>,
    m: Model,
    term: Term,
    stack: Vec<Screen>,
    /// Folders of which the list shows every thread.
    unfolded: Vec<String>,
    drafts: HashMap<String, Editor>,
    /// What of them is kept for the next time, and whether a command stands over it just now.
    kept: HashMap<String, (String, bool)>,
    /// What `/cost` showed last.
    costs: String,
    /// The role that is shown: what it can do, and what the model is told.
    role: (Vec<(String, String)>, String),
    /// What `/diff` showed last, and how often something had been undone in that thread by then.
    diff: (String, usize),
    /// The page that is about to be open: what it is, its text, and the lines that are marked.
    leaf: view::Read,
    /// The pages of the web that an open list of sources has looked at.
    pages: view::Pages,
    /// For which thread that was, and how much of it there was then.
    looked_up: (String, usize),
    history: Vec<String>,
    /// What was cut last, and how the line stood after it. What is cut next to it joins it.
    cut: (String, Editor),
    /// Entries of each conversation that are in the scrollback, and rows of the reply under way.
    printed: HashMap<String, usize>,
    /// How much of the text, as rows are others at another width.
    streamed: usize,
    unfinished: Vec<Row>,
    last_talk: Option<String>,
    asks: HashSet<String>,
    /// How far each question has been on the screen, by its whole text. All of it, before it can be
    /// decided.
    read: HashMap<String, usize>,
    note: Option<String>,
    /// Whether what stands on the line was written there by Ctrl-C.
    offered: bool,
    /// Which of the places found is chosen.
    /// Which one of a list he has marked himself. `at` says what is marked before that.
    pick: Option<usize>,
    /// The place found that he has chosen, wherever it stands in the list by now.
    picked: Option<Target>,
    /// The question that stands on the screen in a conversation, whole, and the rows printed from
    /// its first one on. Nothing, once any row of it has left the screen.
    stands: Option<(String, usize)>,
    hint: String,
    hint_moved: Ms,
    by_key: bool,
    bell: bool,
    title: String,
    /// How much of the page is out of sight.
    more: String,
    goose: Goose,
}

/// What Gossamer goes by. She draws no frame that nobody asked for: `next` is her only timer.
struct Goose {
    here: bool,
    opened: Ms,
    key: Ms,
    honk: Ms,
    flourish: Ms,
    next: Option<Ms>,
    /// When the dogs came, and when somebody came back to them.
    dogs: Option<(Ms, Option<Ms>)>,
    /// The conversation being worked on, to notice when something long ends.
    busy: Option<String>,
}

impl App {
    pub fn new(world: Box<dyn World>, start: Option<String>) -> Result<Self, String> {
        let term = Term::open(world.log().as_deref())?;
        code::begin();
        let events = world.events();
        let m = Model::build(&*world, &events, now());
        let asks = m.asks().iter().filter_map(|a| a.ask.as_ref().map(|q| q.id.clone())).collect();
        let mut app = Self {
            world,
            events,
            m,
            term,
            stack: Vec::new(),
            unfolded: Vec::new(),
            drafts: HashMap::new(),
            kept: HashMap::new(),
            costs: String::new(),
            role: Default::default(),
            diff: Default::default(),
            leaf: Default::default(),
            pages: Default::default(),
            looked_up: Default::default(),
            history: Vec::new(),
            cut: Default::default(),
            printed: HashMap::new(),
            streamed: 0,
            unfinished: Vec::new(),
            last_talk: None,
            asks,
            read: HashMap::new(),
            note: None,
            offered: false,
            pick: None,
            picked: None,
            stands: None,
            hint: String::new(),
            hint_moved: 0,
            by_key: true,
            bell: std::env::var("SKEIN_BELL").as_deref() != Ok("0"),
            title: String::new(),
            more: String::new(),
            goose: Goose {
                here: std::env::var("SKEIN_GOOSE").as_deref() != Ok("0") && !goose::is_away(),
                opened: now(),
                key: now(),
                honk: 0,
                flourish: 0,
                next: None,
                dogs: None,
                busy: None,
            },
        };
        app.go(Place::Desk);
        app.go(match start {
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
            let next = self.events.iter().map(|e| e.at).find(|&at| at > self.m.now && self.m.looked.is_none());
            let next = [next, self.m.silent_at].into_iter().flatten().filter(|&t| t < Ms::MAX / 4).min();
            // Things that happen close together are drawn together.
            // A conversation follows closely; an overview does not have to.
            let gap = if matches!(self.place(), Place::Talk(_)) { 50 } else { 250 };
            let frame = self.goose.next.map(|t| t.saturating_sub(now()).max(30));
            let ms = [next.map(|t| t.saturating_sub(now()).max(gap)), frame].into_iter().flatten().min();
            match self.term.wait(ms) {
                Wake::Key(k) => {
                    self.by_key = true;
                    self.goose.key = now();
                    if let Some((_, awake)) = &mut self.goose.dogs {
                        awake.get_or_insert(now());
                    }
                    // One letter is enough to mean `/model`, `/effort` or `/with`.
                    let chooses = |line: &str| ["/m", "/e", "/w"].iter().any(|w| line.starts_with(w));
                    let choosing = chooses(self.line());
                    let naming = self.line().starts_with("/ro");
                    let leaves = self.key(k)?;
                    self.keep_drafts();
                    if leaves {
                        break;
                    }
                    if self.line().starts_with("/search ") {
                        self.world.need_all();
                    }
                    if !naming && self.line().starts_with("/ro") {
                        self.note = self.need_roles().err();
                    }
                    if !choosing && chooses(self.line()) {
                        let who = self.model_of().map_or(String::new(), |a| a.who.clone());
                        self.note = self.world.need_routes(&who).err();
                    }
                }
                Wake::Resize => {
                    let was = self.spot();
                    self.term.resized();
                    self.back_to(was);
                    // Everything stands elsewhere now.
                    self.stands = None;
                    self.read.clear();
                }
                Wake::World => {
                    self.by_key = false;
                    match self.world.wake() {
                        Ok(false) => {
                            self.events = self.world.events();
                            self.refresh();
                        }
                        Ok(true) => self.changed(),
                        Err(e) => {
                            self.note = Some(e);
                            self.changed();
                        }
                    }
                    // An answer that has just come can name others.
                    if let Place::Refs(w) = self.place().clone() {
                        let n = self.m.get(&w).map_or(0, |a| a.entries.len());
                        if self.looked_up != (w.clone(), n) {
                            let _ = self.look_up(&w);
                        }
                    }
                }
                Wake::Time => {}
                Wake::End => break,
            }
            if next.is_some_and(|n| n <= now()) {
                // What a key has just changed did not change by itself.
                if self.by_key {
                    self.settle_hint();
                }
                self.by_key = false;
                self.refresh();
            }
        }
        self.refresh();
        let mut out = view::goodbye(&self.m);
        if self.goose.here && self.term.h >= 16 && self.term.w >= 50 {
            let yarn = view::last_talk(&self.m).map_or(0, |a| a.yarn);
            let goose = goose::farewell(self.m.asks().is_empty(), yarn);
            // The words stand at her feet.
            let mut words = vec![Row::new(); goose.len().saturating_sub(out.len())];
            words.append(&mut out);
            out = beside(goose, words);
        }
        let look = self.term.look;
        self.term.title("");
        self.term.close();
        for r in out {
            println!("{}", look.paint(&r));
        }
        Ok(())
    }

    fn refresh(&mut self) {
        self.m = Model::build(&*self.world, &self.events, now());
        // Something long has ended while he watched.
        let here = match self.stack.last().map(|s| &s.place) {
            Some(Place::Talk(w)) => self.m.get(w),
            _ => None,
        };
        let ended = here.filter(|a| self.goose.busy.as_deref() == Some(&a.who) && !a.busy());
        if ended.is_some_and(|a| matches!(a.entries.last(), Some((_, Entry::End { ms, .. })) if *ms >= 60_000)) {
            self.goose.flourish = now() + 1_440;
        }
        self.goose.busy = here.filter(|a| a.busy()).map(|a| a.who.clone());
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
        // What a tab shows while he is in another.
        let title = if n > 0 {
            format!("skein: {n} need{} you", if n == 1 { "s" } else { "" })
        } else if let Some((name, how)) = self.world.ended().last() {
            format!("skein: {name} {how}")
        } else if let Some((name, how)) = here.and_then(|a| Some((&a.name, &self.world.fact(&a.who)?.state))) {
            format!("skein: {name} {}", if how == "working" { "at work" } else { how })
        } else {
            "skein".into()
        };
        if title != self.title {
            self.term.title(&title);
            self.title = title;
        }
    }

    /// `None`, with a note, if it was not done. Then nothing he typed may be lost.
    fn act(&mut self, act: Act) -> Option<Act> {
        self.goose.dogs = None;
        let done = match self.world.refuses(&act) {
            Some(why) => Err(why),
            None => self.world.act(act),
        };
        let renamed = match &done {
            Ok(did) => {
                if let Act::Name { who, name } = &did.act {
                    Some((who.clone(), name.clone()))
                } else {
                    None
                }
            }
            Err(_) => None,
        };
        if let Ok(Act::Remove { who }) = done.as_ref().map(|did| &did.act) {
            self.stack.retain(|s| s.place.who().is_none_or(|w| w != who));
            self.drafts.remove(who);
            self.kept.remove(who);
            self.printed.remove(who);
            self.last_talk = self.last_talk.take().filter(|w| w != who);
            if self.stack.is_empty() {
                self.go(Place::Desk);
            }
        }
        let printed = renamed.as_ref().and_then(|(old, _)| self.printed.get(old).copied());
        self.changed();
        if let Some((old, new)) = renamed.filter(|(old, _)| self.m.get(old).is_none()) {
            self.renamed(&old, &new, printed);
        }
        match done {
            Ok(did) => Some(did.act),
            Err(e) => {
                self.note = Some(e);
                None
            }
        }
    }

    /// Where a name is what a thread goes by, everything he had of it stays with it.
    fn renamed(&mut self, old: &str, new: &str, printed: Option<usize>) {
        for s in &mut self.stack {
            s.place.rename(old, new);
            if s.sel == Some(Target::Talk(old.to_string())) {
                s.sel = Some(Target::Talk(new.to_string()));
            }
        }
        // Those of its helpers are kept under their own names, and are read again when one is opened.
        let theirs = format!("{old}/");
        self.drafts.retain(|w, _| !w.starts_with(&theirs));
        self.kept.retain(|w, _| !w.starts_with(&theirs));
        if let Some(d) = self.drafts.remove(old) {
            self.drafts.insert(new.to_string(), d);
        }
        if let Some(k) = self.kept.remove(old) {
            self.kept.insert(new.to_string(), k);
        }
        self.printed.remove(old);
        if let Some(n) = printed {
            self.printed.insert(new.to_string(), n);
        }
        if self.last_talk.as_deref() == Some(old) {
            self.last_talk = Some(new.to_string());
        }
    }

    /// After every key, so that nothing he typed depends on how this program ends. A command is not
    /// a draft. The words it stood over are there again after it.
    fn keep_drafts(&mut self) {
        for (who, e) in &mut self.drafts {
            let (kept, covered) = self.kept.entry(who.clone()).or_default();
            if picture::is_command(&e.text) {
                *covered = true;
            } else if std::mem::take(covered) && e.text.is_empty() {
                e.set(kept);
            } else if e.text != *kept {
                match self.world.keep_draft(who, &e.text) {
                    Ok(()) => kept.clone_from(&e.text),
                    Err(why) => self.note = Some(why),
                }
            }
        }
    }

    // ---- places ----

    fn place(&self) -> &Place {
        self.stack.last().map_or(&Place::Desk, |s| &s.place)
    }

    /// Ask again how everything stands, where nothing says so by itself.
    fn look(&mut self, who: Option<&str>) {
        let got = match who {
            Some(w) => self.world.need(w, true),
            None => self.world.look(),
        };
        if let Err(e) = got {
            self.note = Some(e);
        }
        self.changed();
    }

    /// What was printed stays printed, as far as it is still the same.
    fn changed(&mut self) {
        let before: HashMap<String, Vec<String>> = self
            .printed
            .iter()
            .filter_map(|(w, &n)| {
                Some((w.clone(), self.m.get(w)?.entries.iter().take(n).map(|e| format!("{:?}", e.1)).collect()))
            })
            .collect();
        self.events = self.world.events();
        self.refresh();
        for (w, old) in before {
            let same = self.m.get(&w).map_or(0, |a| {
                a.entries.iter().zip(&old).take_while(|(new, old)| format!("{:?}", new.1) == **old).count()
            });
            self.printed.insert(w, same);
        }
    }

    /// The pages that the answers of a thread name, as far as they are not here yet. If one cannot be had, nothing is
    /// said about it.
    fn look_up(&mut self, who: &str) -> Result<(), String> {
        let Some(a) = self.m.get(who) else { return Ok(()) };
        let (named, n) = (view::rests_on(a), a.entries.len());
        self.looked_up = (who.to_string(), n);
        // Of more than these it says that it did not look.
        for (who, file) in named.into_iter().take(60) {
            let key = (who, file);
            // A page does not change. One that is not there may come.
            if self.pages.get(&key).is_some_and(Option::is_some) {
                continue;
            }
            self.pages.remove(&key);
            let text = match self.world.page(&key.0, &key.1) {
                Ok((_, text)) => Some(view::Bare::of(&text)),
                Err(e) if e.contains("has read nothing it calls") => None,
                Err(e) => return Err(e),
            };
            self.pages.insert(key, text);
        }
        Ok(())
    }

    /// `false`, with a note, if it cannot be shown.
    fn has(&mut self, place: &Place) -> bool {
        if self.world.looked().is_none() {
            return true;
        }
        if matches!(place, Place::Desk | Place::Start) {
            self.world.leave();
        }
        match place {
            Place::Costs => match self.world.costs() {
                Ok(text) => self.costs = text,
                Err(e) => {
                    self.note = Some(e);
                    return false;
                }
            },
            Place::Diff(who) => match self.world.need(who, false).and_then(|_| self.world.diff(who)) {
                Ok(text) => {
                    self.changed();
                    self.diff = (text, self.m.get(who).map_or(0, view::undone));
                }
                Err(e) => {
                    self.note = Some(e);
                    return false;
                }
            },
            // It does not change, so where it is open it stays as it is.
            Place::Page(..) if self.stack.iter().any(|s| s.place == *place) => {}
            Place::Page(who, file, line, end) => match self.world.page(who, file) {
                Ok((what, text)) => {
                    let turn = if let Place::Turn(_, t) = self.place() { Some(*t) } else { None };
                    let near = self.place().who().and_then(|w| self.m.get(w));
                    let near = near.map(|a| (a, view::names_page(a, turn, who, file).unwrap_or_default()));
                    self.leaf = view::Read::of(&what, &text, (*line, *end), near);
                }
                Err(e) => {
                    self.note = Some(e);
                    return false;
                }
            },
            Place::Role(who, name) => match self.world.role_page(name, self.folder_of(who.as_deref()).as_deref()) {
                Ok(page) => self.role = page,
                Err(e) => {
                    self.note = Some(e);
                    return false;
                }
            },
            // Asked a moment ago is good enough.
            Place::Desk if self.world.looked().is_some_and(|t| now() < t + 1000) => {}
            Place::Desk => self.look(None),
            Place::Refs(w) => {
                self.look(Some(w));
                if let Err(e) = self.look_up(w) {
                    self.note = Some(e);
                    return false;
                }
            }
            Place::Talk(w) | Place::Helpers(w) | Place::All(w) | Place::Turns(w) | Place::Cost(w) => self.look(Some(w)),
            // These are about something on the page he comes from, so they keep to what it showed.
            _ => {
                if let Some(w) = place.who() {
                    if let Err(e) = self.world.need(w, false) {
                        self.note = Some(e);
                        return false;
                    }
                    self.changed();
                }
            }
        }
        place.who().is_none_or(|w| self.m.get(w).is_some())
    }

    fn folder_of(&self, who: Option<&str>) -> Option<String> {
        self.m.get(who?)?.folder.clone()
    }

    fn need_roles(&mut self) -> Result<(), String> {
        let folder = self.folder_of(self.place().who());
        self.world.need_roles(folder.as_deref())
    }

    /// The role that he is looking at or about to choose. One that he names and that is not there yet
    /// can be written.
    fn role_named(&self) -> Option<String> {
        if let (Place::Role(_, name), true) = (self.place(), self.line().is_empty()) {
            return Some(name.clone());
        }
        let part = self.line().strip_prefix("/role").filter(|p| p.is_empty() || p.starts_with(' '))?;
        let all = self.roles(part);
        let marked = all.get(self.at(part, &all)).map(|r| r.name.clone());
        marked.or(Some(part.trim().to_string()).filter(|p| !p.is_empty()))
    }

    /// Paths mean files in the folder of the conversation he is in.
    fn stand(&self) {
        let folder = self.place().who().and_then(|w| self.m.get(w)).and_then(|a| a.folder.as_deref());
        code::stand_in(folder);
        code::begin();
    }

    fn go(&mut self, place: Place) {
        self.goose.dogs = None;
        if matches!(place, Place::Refs(_)) {
            // A name can be another thread's by now.
            self.pages.clear();
        }
        if !self.has(&place) {
            return;
        }
        let who = place.who().unwrap_or("").to_string();
        if !self.drafts.contains_key(&who) {
            let text = self.world.draft(&who);
            let mut e = Editor::default();
            e.set(&text);
            self.drafts.insert(who.clone(), e);
            self.kept.insert(who, (text, false));
        }
        // Coming back to somewhere already open returns there, scroll position and all.
        if let Some(i) = self.stack.iter().position(|s| s.place == place) {
            self.stack.truncate(i + 1);
        } else {
            // From a helper there is a way back to whoever sent it.
            if matches!(&place, Place::Start) || matches!(&place, Place::Talk(w) if !w.contains('/')) {
                self.stack.truncate(1);
            }
            self.stack.push(Screen {
                place: place.clone(),
                sel: None,
                scroll: 0,
                mark: None,
                cited: None,
                stood: None,
                words: None,
                leaf: std::mem::take(&mut self.leaf),
            });
        }
        self.stand();
        // In the middle of the screen, where the eye is.
        if let (Place::Page(..), h) = (&place, self.body_height()) {
            let w = self.term.w;
            if let Some(s) = self.stack.last_mut() {
                let at = view::read_page(&s.leaf, w).1;
                s.scroll = at.saturating_sub(h / 3);
            }
        }
        if let (Place::Code(..), Some(page)) = (&place, self.page()) {
            let h = self.body_height();
            // Below the rows that stay, or they would cover it.
            let above = self.pin(h).max(h / 3);
            if let Some(s) = self.stack.last_mut() {
                let at = page.iter().position(|l| l.to.is_some() && l.to == s.sel).unwrap_or(0);
                s.scroll = at.saturating_sub(above);
            }
        }
        if let Place::Talk(w) = &place {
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
            let left = self.stack.pop().and_then(|s| s.place.who().map(str::to_string));
            let here = self.place().clone();
            // The window can be another one since.
            self.show_selected();
            // Another thread is the open one again.
            if here == Place::Desk || (here.who().is_some() && here.who() != left.as_deref()) {
                self.has(&here);
                self.stand();
            }
        }
    }

    fn follow(&mut self, t: Target) {
        match t {
            Target::Talk(w) => self.go(Place::Talk(w)),
            Target::Folder(f) => match self.unfolded.iter().position(|x| *x == f) {
                Some(i) => drop(self.unfolded.remove(i)),
                None => self.unfolded.push(f),
            },
            Target::Detail(i) => {
                if let Some(w) = self.place().who().map(str::to_string) {
                    self.go(Place::Detail(w, i));
                }
            }
            Target::Link(_, t) => self.follow(*t),
            Target::At(w, i, words) => {
                self.go(Place::Turn(w, i));
                self.stand_at(words);
            }
            Target::Turn(i) => {
                if let Some(w) = self.place().who().map(str::to_string) {
                    // Reading on from one turn to the next leaves no trail to walk back.
                    if matches!(self.place(), Place::Turn(..)) {
                        self.stack.pop();
                    }
                    self.go(Place::Turn(w, i));
                }
            }
            Target::Code(path, line, end, by) => {
                // A file opened from nowhere is looked at with the last conversation about it.
                let last = || view::last_talk_here(&self.m);
                let Some(w) = self.place().who().map(str::to_string).or_else(|| last().map(|a| a.who.clone())) else {
                    self.note = Some("No thread is about this folder yet.".into());
                    return;
                };
                let cited = by.map(|by| (line, end, by));
                let known = cited.and_then(|c| self.cite(&w, &path, c));
                match (&known, known.as_ref().and_then(|c| c.now())) {
                    // Marked only if all of it was shown.
                    (Some(c), Some((from, to))) => {
                        let mark = (to > from && c.seen.len() == end - line + 1).then_some(to);
                        self.open_file(w, path, from, mark, cited);
                    }
                    (Some(c), None)
                        if matches!(c.stands, Stands::Changed | Stands::Absent | Stands::Closed)
                            || code::read(&path).is_none() =>
                    {
                        self.go(Place::Saw(w, path, line, end, by.unwrap_or(0)))
                    }
                    // Only the number is known.
                    (Some(_), None) => self.open_file(w, path, line, None, cited),
                    (None, _) => self.open_file(w, path, line, (end > line).then_some(end), None),
                }
            }
            Target::Page(w, file, line, end) => self.go(Place::Page(w, file, line, end)),
            Target::Line(_) => {}
        }
    }

    /// To where the words stand that he looked for. The choice goes to what is named near them.
    fn stand_at(&mut self, words: String) {
        if !matches!(self.place(), Place::Turn(..)) {
            return;
        }
        let Some(page) = self.page() else { return };
        let text = |l: &view::Line| l.row.iter().map(|x| x.1.as_str()).collect::<String>().to_lowercase();
        let rows: Vec<String> = page.iter().map(text).collect();
        let at = rows.iter().position(|r| r.contains(&words)).or_else(|| {
            // They may go on in the next row.
            rows.windows(2).position(|r| format!("{} {}", r[0].trim_end(), r[1].trim_start()).contains(&words))
        });
        let Some(at) = at else { return };
        let h = self.body_height();
        let near = Self::heads(&page).into_iter().find(|(i, _)| (at..at + h / 2).contains(i)).map(|x| x.1.clone());
        self.settle_selection();
        if let Some(s) = self.stack.last_mut() {
            s.scroll = at.saturating_sub(h / 3);
            s.sel = near.or(s.sel.take());
            s.words = Some(words);
        }
    }

    fn open_file(
        &mut self,
        who: String,
        path: String,
        line: usize,
        mark: Option<usize>,
        cited: Option<(usize, usize, usize)>,
    ) {
        let place = Place::Code(who, path);
        self.stack.retain(|s| s.place != place);
        self.stack.push(Screen {
            place: place.clone(),
            sel: Some(Target::Line(line)),
            scroll: 0,
            mark,
            cited,
            stood: Some((line, mark)),
            words: None,
            leaf: Default::default(),
        });
        self.go(place);
    }

    /// The file was edited while it is open: what he is at moves with its text, if he is still
    /// where the reference led. The remark above it says so.
    fn keep_up(&mut self) {
        let Some((to, end)) = self.cited().and_then(|c| c.now()) else { return };
        let Some(s) = self.stack.last_mut() else { return };
        let Some((from, mark)) = s.stood.filter(|s| s.0 != to) else { return };
        let new = mark.map(|_| end);
        s.stood = Some((to, new));
        // What he has marked himself is his.
        if s.sel == Some(Target::Line(from)) && s.mark == mark {
            s.sel = Some(Target::Line(to));
            s.mark = new;
            s.scroll = (s.scroll + to).saturating_sub(from);
        }
    }

    fn cite(&self, who: &str, path: &str, (line, end, by): (usize, usize, usize)) -> Option<view::Cite> {
        Some(view::cite(self.m.get(who)?, path, line, end, by))
    }

    /// What is known of the reference that led to the file on the screen, as the file is now.
    fn cited(&self) -> Option<view::Cite> {
        let s = self.stack.last()?;
        let Place::Code(who, path) = &s.place else { return None };
        self.cite(who, path, s.cited?)
    }

    fn page(&self) -> Option<Page> {
        let w = self.term.w;
        let agent = |who: &str| self.m.get(who);
        Some(match self.place() {
            Place::Talk(_) | Place::Start => return None,
            // It went away while it was open.
            Place::Code(a, path)
                if self.stack.last().is_some_and(|s| s.cited.is_some()) && code::read(path).is_none() =>
            {
                let (line, end, by) = self.stack.last()?.cited?;
                view::saw(agent(a)?, path, line, end, by, self.m.now, w)
            }
            Place::Code(a, path) => view::source(
                agent(a)?,
                path,
                self.marked().filter(|m| m.0 != m.1),
                self.cited().as_ref(),
                self.m.now,
                w,
            ),
            Place::Saw(a, path, line, end, by) => view::saw(agent(a)?, path, *line, *end, *by, self.m.now, w),
            Place::Turns(a) => view::turns(agent(a)?, self.m.now, w, None),
            Place::Lines(a, path, n) => view::turns(agent(a)?, self.m.now, w, Some((path, *n))),
            Place::Turn(a, i) => view::one_turn(agent(a)?, *i, w),
            Place::Desk => view::desk(
                &self.m,
                w,
                self.term.h,
                self.goose.here,
                &self.unfolded,
                self.stack.last().and_then(|s| s.sel.as_ref()),
            ),
            Place::Helpers(a) => view::helpers(&self.m, agent(a)?, w, self.term.h),
            Place::Question(a) => view::question(agent(a)?, w),
            Place::All(a) => view::all(&self.m, agent(a)?, w),
            Place::Detail(a, i) => view::detail_page(agent(a)?, *i, w),
            Place::Cost(a) => view::cost_page(&self.m, agent(a)?, w),
            Place::Costs => view::costs(&self.costs, w),
            Place::Role(_, name) => view::role(name, &self.role, w),
            Place::Page(..) => view::read_page(&self.stack.last()?.leaf, w).0,
            Place::Diff(a) => view::diff(agent(a)?, &self.diff.0, view::undone(agent(a)?) > self.diff.1, w),
            Place::Refs(a) => view::refs_in_app(agent(a)?, self.m.now, w, Some(&self.pages)),
            Place::Help => view::help(&self.verbs(), &self.useful(), self.world.knows("hurry"), w),
        })
    }

    // ---- the line ----

    /// The lines of the file he is at, or has marked.
    fn marked(&self) -> Option<(usize, usize)> {
        let s = self.stack.last()?;
        let at = match (&s.sel, &s.place) {
            // At a name in a line he is at that line too.
            (Some(Target::Line(at) | Target::Link(at, _)), Place::Code(..)) => *at,
            _ => return None,
        };
        let other = s.mark.unwrap_or(at);
        Some((at.min(other), at.max(other)))
    }

    /// What typed words are about, if he is looking at source.
    fn about(&self) -> Option<String> {
        let Place::Code(_, path) = self.place() else { return None };
        let (from, to) = self.marked()?;
        Some(if from == to { format!("{path}:{from}") } else { format!("{path}:{from}-{to}") })
    }

    /// The keys and commands that matter where he asked for help, by the names the help gives them.
    fn useful(&self) -> Vec<&'static str> {
        let Some(from) = self.stack.iter().rev().nth(1).map(|s| &s.place) else { return Vec::new() };
        match from {
            Place::Start => vec!["Enter", "← →", "Ctrl-F", "list", "model", "role", "effort"],
            Place::Desk => vec!["Enter", "← →", "↑ ↓", "Ctrl-F", "Ctrl-L", "put-away"],
            Place::Talk(w) | Place::Question(w) => {
                let Some(a) = self.m.get(w) else { return Vec::new() };
                if a.busy() || a.ask.is_some() {
                    return vec!["Enter", "Tab", "← →", "Ctrl-O", "Ctrl-C", "stop", "later", "unsend"];
                }
                let mut out =
                    vec!["Enter", "← →", "Ctrl-T", "Ctrl-O", "show", "model", "effort", "refs", "copy", "name", "fork"];
                out.push(if a.state == State::Finished { "put-away" } else { "retry" });
                out
            }
            Place::Code(..) => vec!["Enter", "Tab", "│ ┊", "← →", "↑ ↓", "Ctrl-F", "Ctrl-G"],
            Place::Turns(_) | Place::Lines(..) | Place::Helpers(_) => vec!["Enter", "← →", "↑ ↓", "Ctrl-F"],
            Place::Role(..) => vec!["Enter", "Ctrl-G", "← →", "↑ ↓", "role"],
            _ => vec!["← →", "↑ ↓", "Space", "Ctrl-F"],
        }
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

    fn verbs(&self) -> Vec<&'static Verb> {
        VERBS.iter().filter(|v| self.world.knows(v.name)).collect()
    }

    /// What Enter does now, or Tab with `after`, and the words for it.
    fn intent(&self, after: bool) -> (Do, String) {
        let (what, words) = self.wish(after);
        match &what {
            Do::Act(act) => match self.world.refuses(act) {
                Some(why) => (Do::Nothing, why),
                None => {
                    let new = self.disclosed(act).map_or(String::new(), |what| format!(". {what}"));
                    let along = match act {
                        Act::Start { text, .. } | Act::Tell { text, .. } => picture::named(text),
                        _ => Vec::new(),
                    };
                    let names: Vec<String> = along.iter().map(|p| picture::name(p)).collect();
                    let with = if names.is_empty() { String::new() } else { format!("{ALONG}{}", names.join(", ")) };
                    (what, words + &with + &new)
                }
            },
            _ => (what, words),
        }
    }

    /// What he has to know before this: who would be sent a thread for the first time, and that it
    /// costs something else than before.
    fn disclosed(&self, act: &Act) -> Option<String> {
        let (Act::Tell { who, .. } | Act::Again { who }) = act else { return None };
        let a = self.m.get(who)?;
        let price = a.new_price.as_ref().map(|p| format!("{}{}.", p[..1].to_uppercase(), &p[1..]));
        let all: Vec<String> = a.new_provider.as_deref().map(unseen).into_iter().chain(price).collect();
        Some(all.join(" ")).filter(|s| !s.is_empty())
    }

    /// The same, whether or not this world can do it.
    fn wish(&self, after: bool) -> (Do, String) {
        let line = self.line().trim();
        let who = self.place().who();
        let agent = who.and_then(|w| self.m.get(w));
        if let Some(rest) = line.strip_prefix('/').filter(|_| picture::is_command(line)) {
            return self.command(rest, agent);
        }
        if let (Place::Role(_, name), true) = (self.place(), line.is_empty()) {
            // The one that is shown, or none: not another whose name begins like it.
            if !self.world.roles().iter().any(|r| r.name == *name) {
                return (Do::Nothing, self.legend(&format!("There is no role {name} any more")));
            }
            let (what, words) = self.command(&format!("role {name}"), agent);
            return (what, self.legend(&words));
        }
        if line.is_empty() {
            // Said, and not read yet: Enter once more does not wait for the step to end.
            if let (Some(a), Place::Talk(_)) = (agent, self.place()) {
                if a.busy() && a.pending.iter().any(|p| !p.2) && self.world.knows("hurry") {
                    return (
                        Do::Act(Act::Hurry { who: a.who.clone() }),
                        "Enter again: stop this step and read it now".into(),
                    );
                }
            }
            let sel = self.stack.last().and_then(|s| s.sel.clone()).filter(|t| !matches!(t, Target::Line(_)));
            return match (sel, agent) {
                (Some(t), _) => {
                    let what = match &t {
                        Target::Talk(w) => format!("Enter opens {}", self.m.get(w).map_or(w.as_str(), |a| &a.name)),
                        Target::Folder(f) if self.unfolded.contains(f) => "Enter folds them".into(),
                        Target::Folder(_) => "Enter shows them all".into(),
                        Target::Code(path, line, end, by) => view::opens(agent, path, *line, *end, *by),
                        Target::Link(_, t) => match &**t {
                            Target::Code(path, line, end, by) => view::opens(agent, path, *line, *end, *by),
                            Target::Talk(w) => format!("Enter opens {w}"),
                            Target::Page(_, file, line, _) => view::opens_page(file, *line),
                            _ => "Enter opens the whole output".into(),
                        },
                        Target::Page(_, file, line, _) => view::opens_page(file, *line),
                        Target::Detail(_) => "Enter opens the output".into(),
                        Target::At(..) => "Enter opens it".into(),
                        Target::Turn(_) => "Enter opens it".into(),
                        Target::Line(_) => "Enter opens it".into(),
                    };
                    (Do::Go(t), self.legend(&what))
                }
                (None, _) => match view::last_talk_here(&self.m).filter(|_| *self.place() == Place::Start) {
                    Some(a) => {
                        (Do::Go(Target::Talk(a.who.clone())), self.legend(&format!("Enter goes on with {}", a.name)))
                    }
                    None => (Do::Nothing, self.legend("")),
                },
            };
        }
        if line == "?" {
            return (Do::Show(Place::Help), "Enter shows the keys and commands".into());
        }
        // What he types to a shell or a pager is not meant for a model, which would be paid for it.
        match line {
            "help" => return (Do::Nothing, "Not sent. /help shows the keys and commands.".into()),
            "quit" | "exit" => return (Do::Nothing, "Not sent. /quit leaves, and work goes on.".into()),
            _ if line.len() > 1 && line.starts_with('-') && !line.contains(char::is_whitespace) => {
                return (Do::Nothing, "Not sent, as it looks like an option. /help shows the commands.".into())
            }
            _ => {}
        }
        let a = match (agent, who) {
            (Some(a), _) => a,
            // What was meant for one thread never begins another, which would be paid for.
            (None, Some(gone)) => {
                return (Do::Nothing, format!("Not sent: {gone} is not there any more. /list shows the others."))
            }
            (None, None) => return self.start(line),
        };
        if let Some(q) = &a.ask {
            if line.bytes().all(|b| b.is_ascii_digit()) {
                let n: usize = line.parse().unwrap_or(0);
                let Some((name, effect)) = n.checked_sub(1).and_then(|i| q.choices.get(i)) else {
                    return (Do::Nothing, format!("There is no {line} to choose here."));
                };
                // Only where the question itself is on the screen, never from a page about something else.
                if !matches!(self.place(), Place::Talk(_) | Place::Question(_)) {
                    return (Do::Nothing, format!("{} has a question. Open it first, then decide.", a.short()));
                }
                if !self.in_sight(a) {
                    return (
                        Do::Look(a.who.clone()),
                        "Enter brings the whole question back first, so that you decide with it in sight".into(),
                    );
                }
                if self.unread() {
                    return (Do::Nothing, "The question goes on below. Read it to the end first: Page Down.".into());
                }
                let act = Act::Answer { id: q.id.clone(), pick: Some(n - 1), words: String::new() };
                return (Do::Act(act), format!("Enter answers {n}, {name}: {effect}"));
            }
            let act = Act::Answer { id: q.id.clone(), pick: None, words: line.into() };
            let hint = if words_settle(q) {
                format!("Enter gives this answer to {}", a.short())
            } else {
                format!("Enter says this to {}. It decides nothing; a number does.", a.short())
            };
            return (Do::Act(act), hint);
        }
        // Looking at a line of source, what he types is about that line.
        let about = self.about();
        let said = about.as_ref().map_or(line.to_string(), |r| format!("{r} {line}"));
        let tell = |after| Do::Act(Act::Tell { who: a.who.clone(), text: said.clone(), after, with: Vec::new() });
        if let Some(r) = about {
            return (tell(after && a.busy()), format!("Enter asks this about {r}"));
        }
        if a.busy() {
            let hint = if after {
                format!("{} gets this when it is done", a.short())
            } else {
                let tab = if self.file_start(false).is_some() { "Tab completes" } else { "Tab: when it is done" };
                format!("Enter: {} gets this before its next step · {tab}", a.short())
            };
            (tell(after), hint)
        } else if self.file_start(false).is_some() {
            (tell(false), format!("Enter sends this to {} · Tab completes", a.short()))
        } else {
            (tell(false), format!("Enter sends this to {}, which goes on from there", a.short()))
        }
    }

    fn start(&self, words: &str) -> (Do, String) {
        let name = self.new_name(words);
        let about = self.world.folder().map_or(String::new(), |f| format!(" in {f}"));
        let hint = match self.file_start(false) {
            Some(_) => "Enter starts this as a new thread · Tab completes".into(),
            None => format!("Enter starts this as a new thread{about}: {name}"),
        };
        (Do::Act(Act::Start { name, text: words.into(), with: Vec::new() }), hint)
    }

    /// What Enter does, who needs him, and the keys worth knowing right here. Where they do not
    /// all fit in one row, the keys go, the least needed first.
    fn legend(&self, first: &str) -> String {
        const STAYS: u8 = 0;
        const HELP: u8 = 1;
        const BACK: u8 = 2;
        const INTO: u8 = 3;
        const MORE: u8 = 4;
        let mut t: Vec<(u8, String)> = Vec::new();
        if !first.is_empty() {
            t.push((STAYS, first.to_string()));
        }
        if self.stack.len() > 1 {
            t.push((BACK, if self.stack.len() == 2 { "← list".into() } else { "← back".to_string() }));
        }
        match self.place() {
            Place::Talk(w) if self.m.helpers(w).iter().any(|h| h.busy() || h.ask.is_some()) => {
                t.push((INTO, "→ helpers".into()));
                t.push((MORE, "Ctrl-C stop".into()));
            }
            Place::Talk(w) if self.m.is_busy(w) => t.push((INTO, "Ctrl-C stop".into())),
            Place::Talk(w) => {
                if let Some(a) = self.m.get(w).filter(|a| !a.busy()) {
                    if a.here && matches!(a.state, State::Failed | State::Stopped) {
                        // Where it was too long, the same again would fail again.
                        let too_long = a.go_on.as_deref().is_some_and(|way| way.starts_with("skein shorten "));
                        let way = if too_long { "/shorten, then /retry goes on" } else { "/retry goes on" };
                        t.insert(0, (STAYS, way.into()));
                    }
                    // What was printed is only text. This is the way to where it opens.
                    if view::leads(a) {
                        t.push((INTO, "→ choose what to open".into()));
                    }
                    if a.turns().len() > 4 {
                        t.push((MORE, "Ctrl-T turns".into()));
                    }
                }
            }
            Place::Saw(_, path, ..) if code::read(path).is_some() => t.push((INTO, "→ the file as it is now".into())),
            Place::Code(w, path) => {
                let at_line = matches!(self.stack.last().and_then(|s| s.sel.as_ref()), Some(Target::Line(_)));
                if let (Some(a), Some((n, _))) = (self.m.get(w), self.marked().filter(|_| at_line)) {
                    if !view::about_line(a, path, n).is_empty() {
                        t.push((INTO, "→ where this came up".into()));
                    }
                }
                let marks = self.stack.last().is_some_and(|s| s.mark.is_some());
                t.push((MORE, if marks { "Tab unmarks".into() } else { "Tab marks from here".into() }));
                t.push((MORE, "Ctrl-G your editor".into()));
            }
            Place::Role(..) => t.push((INTO, "Ctrl-G write it".into())),
            _ if self.stack.last().is_some_and(|s| s.sel.is_some()) => t.push((MORE, "↑↓ choose".into())),
            _ => {}
        }
        if !matches!(self.place(), Place::Desk) {
            let asks = self.asks_from_here();
            if let Some(next) = asks.first() {
                let name = next.rsplit('/').next().unwrap_or(next);
                let more = if asks.len() > 1 { format!(", {} more", asks.len() - 1) } else { String::new() };
                t.push((STAYS, format!("Ctrl-N {name} needs you{more}")));
            }
        }
        if let Some((name, how)) = self.world.ended().last().filter(|_| self.m.asks().is_empty()) {
            let more = self.world.ended().len() - 1;
            let more = if more > 0 { format!(", {more} more") } else { String::new() };
            t.push((STAYS, format!("Ctrl-N {name} {how}{more}")));
        }
        t.push((HELP, "? help".into()));
        let room = self.room().saturating_sub(self.as_of().map_or(0, |t| width(&t) + 2));
        loop {
            let line = t.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join("   ");
            let last = t.iter().map(|x| x.0).max().unwrap_or(STAYS);
            if last == STAYS || width(&line) <= room {
                return line;
            }
            t.retain(|x| x.0 != last);
        }
    }

    /// Where nothing changes by itself, it says how old it is.
    fn as_of(&self) -> Option<String> {
        let looked = self.place().who().and_then(|w| self.m.get(w)).map_or(self.m.looked, |a| a.looked);
        looked.map(|at| format!("last checked {}", view::clock(at, self.m.now)))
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
                Some(_) => "Choose a number, or just say something".into(),
                None => format!("Say something to {}", a.short()),
            },
        }
    }

    /// Open questions other than the one he is at: first those of this assignment, then onward in
    /// the order of the desk, round and round.
    fn asks_from_here(&self) -> Vec<String> {
        let here = self.place().who().unwrap_or("");
        let top = here.split('/').next().unwrap_or("");
        let all: Vec<&Agent> = self.m.asks();
        let at = self.m.agents.iter().position(|a| a.who == top).unwrap_or(0);
        let place =
            |a: &Agent| self.m.agents.iter().position(|x| Some(x.who.as_str()) == a.who.split('/').next()).unwrap_or(0);
        let n = self.m.agents.len().max(1);
        let mut asks: Vec<&&Agent> = all.iter().filter(|a| a.who != here).collect();
        asks.sort_by_key(|a| if top.is_empty() { place(a) } else { (place(a) + n - at) % n });
        asks.into_iter().map(|a| a.who.clone()).collect()
    }

    fn next_ask(&mut self) {
        match self.asks_from_here().first() {
            Some(w) => self.go(Place::Talk(w.clone())),
            None => {
                if let Some((w, _)) = self.world.ended().last().cloned().filter(|_| self.m.asks().is_empty()) {
                    return self.go(Place::Talk(w));
                }
                self.note = Some(if self.m.asks().is_empty() {
                    "Nothing needs you, and nothing ended that you left.".into()
                } else {
                    "This is the only one.".into()
                })
            }
        }
    }

    /// In a conversation: whether all of the open question still stands on the screen above.
    fn in_sight(&self, a: &Agent) -> bool {
        !matches!(self.place(), Place::Talk(_)) || self.stands.as_ref().is_some_and(|s| Some(&s.0) == whole(a).as_ref())
    }

    /// Follows the question on its way up: `lines` more were printed, `live` rows stand below. What
    /// was pushed off the screen does not come back when the rows below become fewer.
    fn rises(&mut self, lines: usize, live: usize) {
        let h = self.term.h;
        self.stands = self.stands.take().map(|(q, n)| (q, n + lines)).filter(|(_, n)| n + live <= h);
    }

    /// A question longer than the screen has not been scrolled through yet.
    fn unread(&self) -> bool {
        let Place::Question(w) = self.place() else { return false };
        let Some(q) = self.m.get(w).and_then(|a| a.ask.as_ref()) else { return false };
        let end = 2 + view::ask_rows(q, measure(self.term.w)).len();
        self.read.get(&format!("{q:?}")).is_none_or(|&seen| seen < end)
    }

    /// The one command that a mistyped word is closest to, if it is close: a slip in three letters.
    fn meant(&self, word: &str) -> Option<&'static str> {
        // Something long was pasted, and is no command.
        if word.len() > 20 {
            return None;
        }
        // What other programs of this kind call it.
        const ELSEWHERE: &[(&str, &str)] = &[
            ("agents", "helpers"),
            ("clear", "ask"),
            ("compact", "shorten"),
            ("context", "cost"),
            ("delete", "rm"),
            ("ls", "list"),
            ("new", "ask"),
            ("permissions", "role"),
            ("provider", "model"),
            ("rename", "name"),
            ("resume", "list"),
            ("rewind", "undo"),
            ("sessions", "list"),
            ("sources", "refs"),
            ("status", "list"),
            ("think", "effort"),
            ("threads", "list"),
            ("tokens", "cost"),
            ("usage", "cost"),
        ];
        if let Some((_, name)) = ELSEWHERE.iter().find(|x| x.0 == word) {
            return self.verbs().iter().find(|v| v.name == *name).map(|v| v.name);
        }
        let near = |v: &Verb| crate::text::slips(word, v.name);
        let verbs = self.verbs();
        let least = verbs.iter().map(|v| near(v)).min().filter(|&n| n <= word.chars().count() / 3)?;
        let mut fits = verbs.iter().filter(|v| near(v) == least);
        fits.next().filter(|_| fits.next().is_none()).map(|v| v.name)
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
        if word == "honk" {
            return (Do::Honk, "Enter honks".into());
        }
        if ["dogs", "frank", "wayne"].contains(&word) {
            return (Do::Dogs, "Enter calls Frank and Wayne".into());
        }
        let fits: Vec<&Verb> = self.verbs().into_iter().filter(|v| v.name.starts_with(word)).collect();
        if fits.is_empty() && VERBS.iter().any(|v| v.name.starts_with(word)) {
            return no("That word comes later.");
        }
        let verb = match (fits.iter().find(|v| v.name == word), fits.as_slice()) {
            (Some(v), _) => v.name,
            (None, [one]) => one.name,
            // Only named. What runs is what he types.
            (None, []) => {
                return no(&match self.meant(word) {
                    Some(v) => format!("There is no such command. Did you mean /{v}? Tab takes it."),
                    None => "There is no such command. /help lists them.".into(),
                })
            }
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
                Some(Target::Talk(w)) => self.m.get(w),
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
            "ask" if args.is_empty() => no("Say what: /ask ..."),
            "ask" => self.start(args),
            "show" => {
                let a = which!();
                if here.is_some_and(|h| h.who == a.who) {
                    return (
                        Do::Show(Place::All(a.who.clone())),
                        format!("Enter shows all of {}, from the start", a.name),
                    );
                }
                (Do::Go(Target::Talk(a.who.clone())), format!("Enter opens {}", a.name))
            }
            "helpers" => {
                let a = which!();
                let top = a.who.split('/').next().unwrap_or("").to_string();
                if self.m.helpers(&top).is_empty() {
                    return (Do::Nothing, format!("{top} has sent no helpers."));
                }
                (
                    Do::Show(Place::Helpers(top)),
                    format!("Enter shows them: {}", view::plural(self.m.helpers(&a.who).len().max(1), "helper")),
                )
            }
            "with" => {
                let (names, words) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
                if words.is_empty() {
                    return no("Tab takes the marked one, a comma adds another, and then comes your question.");
                }
                let with: Vec<String> = names.split(',').filter(|n| !n.is_empty()).map(str::to_string).collect();
                let all = self.routes("");
                if let Some(n) = with.iter().find(|n| !all.is_empty() && !all.iter().any(|r| r.name == **n)) {
                    return no(&format!("This role allows no model by the name {n}."));
                }
                if let Some((n, why)) =
                    all.iter().filter(|r| with.contains(&r.name)).find_map(|r| Some((&r.name, r.trouble.as_ref()?)))
                {
                    return no(&format!("{n} cannot be used: {why}"));
                }
                let first = with.join(" and ");
                let text = words.trim().to_string();
                match here {
                    Some(a) => (
                        Do::Act(Act::Tell { who: a.who.clone(), text, after: false, with }),
                        format!("Enter asks {first} first, and then {} with what they found", a.short()),
                    ),
                    None => {
                        let name = self.new_name(&text);
                        let hint = format!("Enter starts {name}, which asks {first} first");
                        (Do::Act(Act::Start { name, text, with }), hint)
                    }
                }
            }
            "later" => match here {
                _ if args.is_empty() => no("Say what: /later ..."),
                Some(a) => (
                    Do::Act(Act::Tell { who: a.who.clone(), text: args.into(), after: true, with: Vec::new() }),
                    match a.busy() {
                        true => format!("Enter: {} gets this when it is done", a.short()),
                        false => format!("Enter sends this to {} now, as it is done", a.short()),
                    },
                ),
                None => no("Open the thread it is meant for first."),
            },
            "unsend" => match here.and_then(|a| a.pending.last()) {
                Some((_, t, _)) => (Do::Unsend, format!("Enter takes back: {}", cut(&crate::text::one_line(t), 60))),
                None => no("Nothing is waiting to be read."),
            },
            "stop" => {
                let a = which!();
                if !self.m.is_busy(&a.who) && self.m.asks_of(&a.who).is_empty() {
                    let how = match a.state.word() {
                        how @ ("finished" | "failed" | "stopped") => format!("it {how}"),
                        how => how.to_string(),
                    };
                    return (Do::Nothing, format!("{} is not at work: {how}.", a.name));
                }
                let n = self.m.helpers(&a.who).iter().filter(|w| w.busy() || w.ask.is_some()).count();
                let with = if n > 0 { format!(" and {}", view::plural(n, "helper")) } else { String::new() };
                let sent = self.m.total(&a.who).owed;
                let open = if sent > 0 {
                    format!(
                        " {} may still be paid for.",
                        if sent == 1 {
                            "1 request already sent".into()
                        } else {
                            format!("{sent} requests already sent")
                        }
                    )
                } else {
                    String::new()
                };
                (
                    Do::Act(Act::Stop { who: a.who.clone() }),
                    format!("Enter, or Ctrl-C again, stops {}{with}. What is done is kept.{open}", a.name),
                )
            }
            "retry" => {
                let a = which!();
                if a.busy() || a.ask.is_some() {
                    return (Do::Nothing, format!("{} is still running.", a.name));
                }
                if !a.pending.is_empty() {
                    return (
                        Do::Act(Act::Again { who: a.who.clone() }),
                        format!("Enter lets {} go on, and read what you said", a.name),
                    );
                }
                if a.here && a.state == State::Finished {
                    return (Do::Nothing, format!("{} is finished. Say something to go on.", a.name));
                }
                let twice =
                    if a.resend { ". It sends the last request once more, which may already count" } else { "" };
                (
                    Do::Act(Act::Again { who: a.who.clone() }),
                    format!("Enter lets {} go on from where it ended{twice}", a.name),
                )
            }
            "model" => {
                let (who, name) = self.model_of().map_or(("", "A new thread"), |a| (&a.who, &a.name));
                match self.routes(args).get(self.at(args, &self.routes(args))) {
                    Some(r) if r.current => (Do::Nothing, format!("{name} already goes by this one · ↑ ↓ choose")),
                    Some(Choice { name: r, trouble: Some(why), .. }) => {
                        (Do::Nothing, format!("{r} cannot be used: {why}"))
                    }
                    // He names the provider, sees what it will be sent and who pays, and says yes.
                    Some(r) => {
                        let new = r.new_provider.as_deref().map_or(String::new(), |p| format!(" {}", unseen(p)));
                        let what = if who.is_empty() {
                            "Enter begins the next thread with"
                        } else {
                            "Enter lets this thread go on with"
                        };
                        (
                            Do::Act(Act::Route { who: who.into(), route: r.name.clone() }),
                            format!("{what} {}.{new}", r.name),
                        )
                    }
                    None if who.is_empty() && self.world.routes("").is_empty() => {
                        no(&format!("There is no model yet: {}", self.way_out("")))
                    }
                    None => no("This role allows no model by that name."),
                }
            }
            "role" => {
                let all = if self.at_role() { " · → all it can do" } else { "" };
                match self.roles(args).get(self.at(args, &self.roles(args))) {
                    // Settings of an older version have none, and nothing else would tell him.
                    Some(r) if r.current && !self.can_change() && !matches!(self.place(), Place::Role(..)) => {
                        (Do::Nothing, "No role may change files yet: skein config in the shell adds one".into())
                    }
                    Some(r) if r.current => {
                        let what = self.model_of().map_or("The next new thread", |a| &a.name);
                        (Do::Nothing, format!("{what} is in role {} already{all}", r.name))
                    }
                    Some(Choice { name: r, trouble: Some(why), .. }) => {
                        (Do::Nothing, format!("{r} cannot be used: {why}"))
                    }
                    Some(r) => match self.model_of() {
                        Some(a) if a.busy() => (Do::Nothing, format!("{} is still at work.", a.name)),
                        // What was said and read under one role stays under it. A copy goes on under the other.
                        Some(a) => (
                            Do::Act(Act::Fork { who: a.who.clone(), name: String::new(), role: Some(r.name.clone()) }),
                            format!(
                                "Enter goes on in a copy of {} in role {}. {0} stays as it is{all}",
                                a.name, r.name
                            ),
                        ),
                        None => {
                            let hint = format!("Enter begins the next new thread in role {}{all}", r.name);
                            (Do::Act(Act::Role { role: r.name.clone() }), hint)
                        }
                    },
                    None if self.world.roles().is_empty() => {
                        no("There are no roles yet: skein config in the shell writes them.")
                    }
                    None if !self.can_change() && "edit".starts_with(args.trim()) => {
                        no("There is no role edit yet: skein config in the shell adds it.")
                    }
                    None => no(&format!("There is no role {} yet. Ctrl-G writes one, like look.", args.trim())),
                }
            }
            "effort" => {
                let who = self.model_of().map_or("", |a| &a.who).to_string();
                let Some(route) = self.routes("").into_iter().find(|r| r.goes_by) else {
                    return no(&format!("There is no model yet: {}", self.way_out("")));
                };
                if matches!(route.levels.as_slice(), [(_, _, true)]) {
                    let name = route.name;
                    return (Do::Nothing, format!("Route {name} does not say which efforts its model takes."));
                }
                match self.levels(args).get(self.at_level(args)) {
                    Some(l) if l.2 => (Do::Nothing, format!("{} is what counts now · ↑ ↓ choose", l.0)),
                    Some((level, note, _)) => {
                        let what = if who.is_empty() { "the next thread" } else { "this thread" };
                        let hint = if level == UNPINNED {
                            format!("Enter takes the pin off: {what} goes by its route, effort {note}")
                        } else {
                            format!("Enter pins {what} to effort {level}, also with another model, until you change it")
                        };
                        (Do::Act(Act::Effort { who, level: level.clone() }), hint)
                    }
                    None => {
                        let all: Vec<&str> = route.levels.iter().map(|l| l.0.as_str()).collect();
                        (Do::Nothing, format!("{} takes effort {}.", route.name, all[1..].join(", ")))
                    }
                }
            }
            "cost" if args.is_empty() && self.world.looked().is_some() => {
                (Do::Show(Place::Costs), "Enter shows what all threads have used, by day and model".into())
            }
            "cost" => {
                let a = which!();
                (Do::Show(Place::Cost(a.who.clone())), format!("Enter shows what {} has used", a.name))
            }
            "search" if args.is_empty() => no("Say what to look for: /search ..."),
            "search" => {
                let found = self.found(args);
                let more = if self.world.is_reading() {
                    " · still reading the threads"
                } else if self.world.unread() > 0 {
                    " · not every thread could be read"
                } else if !code::ready() {
                    " · still reading the file names"
                } else if !code::named() {
                    " · not every file name is known"
                } else {
                    ""
                };
                match self.chosen(&found).and_then(|i| found.get(i)) {
                    Some((row, t)) => {
                        let name = row.get(1).map_or("", |x| x.1.trim());
                        (
                            Do::Go(t.clone()),
                            format!(
                                "Enter opens {name}{}{more}",
                                if found.len() > 1 {
                                    format!(" · ↑ ↓ choose from {}", found.len())
                                } else {
                                    String::new()
                                }
                            ),
                        )
                    }
                    None if !code::ready() => no("Still reading the file names in this folder."),
                    None if !found.is_empty() => no("What you had marked is gone. ↑ ↓ mark another."),
                    None => (Do::Nothing, format!("Nothing like that in any thread or file name{more}.")),
                }
            }
            "diff" => {
                let a = which!();
                (Do::Show(Place::Diff(a.who.clone())), format!("Enter shows the last change in {}", a.name))
            }
            "undo" => {
                let a = which!();
                if self.m.is_busy(&a.who) {
                    return (Do::Nothing, format!("{} is at work. Stop it first.", a.name));
                }
                (
                    Do::Act(Act::Undo { who: a.who.clone() }),
                    format!("Enter takes back the last change in {}. /diff shows it first", a.name),
                )
            }
            "shorten" => {
                let a = which!();
                if self.m.is_busy(&a.who) {
                    return (Do::Nothing, format!("{} is at work. Stop it first.", a.name));
                }
                (
                    Do::Act(Act::Shorten { who: a.who.clone() }),
                    format!(
                        "Enter sends {} on without pictures and what its commands printed. You still see it",
                        a.name
                    ),
                )
            }
            "name" => match here {
                Some(a) if a.is_helper() => no("A helper keeps the name that whoever sent it knows it by."),
                _ if args.is_empty() => no("Say the new name: /name ..."),
                Some(a) => {
                    let name = slug(args, 40);
                    if self.m.agents.iter().any(|x| x.name == name || x.who == name) {
                        return (Do::Nothing, format!("{name} is taken."));
                    }
                    (
                        Do::Act(Act::Name { who: a.who.clone(), name: name.clone() }),
                        format!("Enter renames {} to {name}", a.name),
                    )
                }
                None => no("Open the thread first."),
            },
            "fork" => {
                let a = which!();
                if a.busy() {
                    return (Do::Nothing, format!("{} is still at work.", a.name));
                }
                (
                    Do::Act(Act::Fork { who: a.who.clone(), name: String::new(), role: None }),
                    format!("Enter goes on in a copy of {}. It stays as it is", a.name),
                )
            }
            "put-away" => {
                let a = which!();
                if a.is_helper() {
                    return (Do::Nothing, "A helper is not on the list. It goes with the thread that sent it.".into());
                }
                if self.m.is_busy(&a.who) || !self.m.asks_of(&a.who).is_empty() {
                    return (Do::Nothing, format!("{} is not over yet.", a.name));
                }
                if a.away {
                    return (Do::PutBack(a.who.clone()), format!("{} is already put away.", a.name));
                }
                (
                    Do::Act(Act::PutAway { who: a.who.clone() }),
                    format!("Enter takes {} off the list. /search still finds it.", a.name),
                )
            }
            "rm" => {
                // Its name, written out, is the second thought.
                let Some(a) = self.m.agents.iter().find(|a| a.name == args) else {
                    let which = here.map_or("NAME".into(), |a| a.name.clone());
                    return (Do::Nothing, format!("Write the whole name to delete it for good: /rm {which}"));
                };
                if self.m.is_busy(&a.who) {
                    return (Do::Nothing, format!("{} is not over yet.", a.name));
                }
                (Do::Act(Act::Remove { who: a.who.clone() }), format!("Enter deletes {} for good.", a.name))
            }
            "copy" => {
                let Some(a) = here else { return no("Open a thread first.") };
                match view::copied(a, args) {
                    Ok((what, hint)) => (Do::Copy(what), format!("Enter copies {hint}")),
                    Err(e) => (Do::Nothing, e),
                }
            }
            "help" => (Do::Show(Place::Help), "Enter shows the keys and commands".into()),
            "list" => (Do::Show(Place::Desk), "Enter goes to the list".into()),
            "refs" => {
                let a = which!();
                (
                    Do::Show(Place::Refs(a.who.clone())),
                    format!("Enter shows whether the lines {} names still say the same", a.name),
                )
            }
            "goose" => (
                Do::Goose,
                if self.goose.here {
                    "Enter sends Gossamer away until you call her".into()
                } else {
                    "Enter calls Gossamer back".into()
                },
            ),
            "quit" => (Do::Leave, "Enter leaves. Work goes on.".into()),
            _ => no("That one is for the shell."),
        }
    }

    /// The owner's own first words. A generated title would be a request nobody asked for.
    fn new_name(&self, text: &str) -> String {
        let words = picture::without(text);
        let base = slug(if words.trim().is_empty() { "picture" } else { &words }, 24);
        let taken = |n: &str| self.m.agents.iter().any(|a| a.name == n || a.who == n);
        if !taken(&base) {
            return base;
        }
        (2..).map(|i| format!("{base}-{i}")).find(|n| !taken(n)).unwrap_or(base)
    }

    // ---- keys ----

    fn key(&mut self, k: Key) -> Result<bool, String> {
        self.keep_up();
        let had_note = self.note.take().is_some();
        let of_role = matches!(k, Key::Right | Key::Ctrl('g')) && self.line().starts_with("/role");
        if !matches!(k, Key::Up | Key::Down | Key::Enter) && !of_role {
            self.pick = None;
            self.picked = None;
        }
        // What Ctrl-C wrote is not his. Whoever goes on typing has thought of something else.
        if std::mem::take(&mut self.offered) && matches!(&k, Key::Text(t) | Key::Paste(t) if !t.starts_with(' ')) {
            *self.editor() = Editor::default();
        }
        let empty = self.line().is_empty();
        match k {
            // As in every pager.
            Key::Text(t) if t == " " && empty && !matches!(self.place(), Place::Talk(_) | Place::Start) => {
                self.scroll(self.term.h as isize * 2 / 3)
            }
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
                (Place::Talk(w), _) if self.m.helpers(&w).iter().any(|h| h.busy() || h.ask.is_some()) => {
                    self.go(Place::Helpers(w))
                }
                (Place::Talk(w), _) => {
                    if let Some(i) = self.m.get(&w).and_then(|a| a.turns().last().copied()) {
                        self.go(Place::Turn(w, i));
                    }
                }
                (Place::Saw(w, path, line, end, by), _) => {
                    if code::read(&path).is_some() {
                        self.open_file(w, path, line, None, Some((line, end, by)));
                    }
                }
                (Place::Code(w, path), Some(Target::Line(n))) => {
                    if self.m.get(&w).is_some_and(|a| !view::about_line(a, &path, n).is_empty()) {
                        self.go(Place::Lines(w, path, n));
                    } else {
                        self.note = Some(format!("Line {n} has not come up yet. Ask about it."));
                    }
                }
                (Place::Start, _) => {
                    if let Some(w) = view::last_talk_here(&self.m).map(|a| a.who.clone()) {
                        self.go(Place::Talk(w));
                    }
                }
                (_, None | Some(Target::Line(_))) => {}
                (_, Some(t)) => self.follow(t),
            },
            Key::Ctrl('n') => self.next_ask(),
            Key::Ctrl('f') => self.editor().set("/search "),
            Key::Ctrl('t') => match self.place().who().map(|w| w.split('/').next().unwrap_or(w).to_string()) {
                Some(w) => self.go(Place::Turns(w)),
                None => self.note = Some("Open a thread first.".into()),
            },
            Key::Ctrl('o') => {
                let who = self.place().who().map(str::to_string);
                let last = who.and_then(|w| self.m.get(&w)).and_then(|a| {
                    (0..a.entries.len())
                        .rev()
                        .find(|&i| view::detail_no(a, i).is_some())
                        .map(|i| Place::Detail(a.who.clone(), i))
                });
                match last {
                    Some(p) => self.go(p),
                    None => self.note = Some("No command has run here yet.".into()),
                }
            }
            Key::Left => self.editor().at = self.editor().prev(),
            // There is nothing further in the line, but more about the role that is marked.
            Key::Right if self.at_role() => {
                if let Some(name) = self.role_named() {
                    self.show_role(self.place().who().map(str::to_string), name);
                }
            }
            Key::Right => self.editor().at = self.editor().next(),
            Key::Home if empty => self.scroll(isize::MIN / 2),
            Key::End if empty => self.scroll(isize::MAX / 2),
            Key::Home | Key::Ctrl('a') => self.editor().at = self.editor().line_start(),
            Key::End | Key::Ctrl('e') => self.editor().at = self.editor().line_end(),
            Key::WordLeft => self.editor().at = self.editor().word_left(),
            Key::WordRight => self.editor().at = self.editor().word_right(),
            Key::Ctrl('u') => self.cut(Editor::line_start),
            Key::Ctrl('k') => self.cut(Editor::line_end),
            Key::Ctrl('w') => self.cut(Editor::word_back),
            Key::CutWordLeft => self.cut(Editor::word_left),
            Key::CutWordRight => self.cut(Editor::word_right),
            Key::Ctrl('y') => {
                let text = self.cut.0.clone();
                self.editor().insert(&text);
            }
            Key::Ctrl('l') => {
                if self.world.looked().is_some() {
                    let who = self.place().who().map(str::to_string);
                    self.look(who.as_deref());
                }
                self.term.resized();
            }
            Key::Ctrl('z') => {
                self.term.suspend();
                self.stands = None;
            }
            Key::Ctrl('g') => self.elsewhere(),
            Key::Ctrl('c') => {
                // Whoever presses it twice is in a hurry, and means it.
                if self.line().trim() == "/stop" && matches!(self.intent(false).0, Do::Act(Act::Stop { .. })) {
                    return self.enter(false);
                }
                if !empty {
                    let old = std::mem::take(self.editor()).text;
                    if !picture::is_command(&old) {
                        self.history.push(old);
                        self.note = Some("Cleared. Up brings it back.".into());
                    }
                } else {
                    let who = self.place().who().map(str::to_string);
                    match who.filter(|w| self.m.is_busy(w) || !self.m.asks_of(w).is_empty()) {
                        Some(_) => {
                            self.editor().set("/stop");
                            self.offered = true;
                        }
                        None => self.note = Some("Nothing to stop here. Ctrl-D leaves.".into()),
                    }
                }
            }
            Key::Ctrl('d') if empty => return Ok(true),
            Key::Ctrl('d') => {
                let e = self.editor();
                e.delete(e.at, e.next());
            }
            Key::Esc if picture::is_command(self.line()) => *self.editor() = Editor::default(),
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
        if let Some(all) = self.choosing(self.line()) {
            let part = choice(self.line());
            self.pick = Some(self.at(part, &all).saturating_add_signed(by).min(all.len().saturating_sub(1)));
            return;
        }
        if let Some(part) = self.line().strip_prefix("/effort") {
            let last = self.levels(part).len().saturating_sub(1);
            self.pick = Some(self.at_level(part).saturating_add_signed(by).min(last));
            return;
        }
        if let Some(q) = self.line().strip_prefix("/search ") {
            let found = self.found(q);
            let to = self.chosen(&found).map_or(0, |i| i.saturating_add_signed(by).min(found.len().saturating_sub(1)));
            self.picked = found.into_iter().nth(to).map(|x| x.1);
            return;
        }
        if self.line().contains('\n') {
            let e = self.editor();
            let start = e.line_start();
            let col = width(&e.text[start..e.at]);
            let to = if by < 0 {
                start.checked_sub(1).map(|end| (e.text[..end].rfind('\n').map_or(0, |i| i + 1), end))
            } else {
                let end = e.line_end();
                (end < e.text.len())
                    .then(|| (end + 1, e.text[end + 1..].find('\n').map_or(e.text.len(), |i| end + 1 + i)))
            };
            if let Some((from, end)) = to {
                let mut w = 0;
                e.at = from
                    + clusters(&e.text[from..end])
                        .take_while(|c| {
                            w += c.1;
                            w <= col
                        })
                        .map(|c| c.0.len())
                        .sum::<usize>();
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

    /// Everything on a page that can be chosen, in reading order.
    fn heads(page: &Page) -> Vec<(usize, &Target)> {
        let mut out = Vec::new();
        for (i, l) in page.iter().enumerate() {
            out.extend(l.to.iter().filter(|_| !l.tail).map(|t| (i, t)));
            out.extend(l.links.iter().map(|(_, t)| (i, t)));
        }
        out
    }

    /// To the next place that leads somewhere or, where there is none near, one line on.
    fn select(&mut self, by: isize) {
        let Some(page) = self.page() else { return };
        let heads = Self::heads(&page);
        let h = self.height_of(&page);
        let reading = matches!(self.place(), Place::Turn(..) | Place::Detail(..));
        let Some(s) = self.stack.last_mut() else { return };
        let at = heads.iter().position(|(_, t)| Some(*t) == s.sel.as_ref());
        let to = match at {
            Some(i) => i.checked_add_signed(by).filter(|&i| i < heads.len()),
            None => (!heads.is_empty()).then_some(0),
        };
        // In a text the eye moves on by lines, and the choice only once it is in sight.
        let near = to.filter(|&i| !reading || (heads[i].0 + 1 >= s.scroll && heads[i].0 < s.scroll + h));
        match near {
            Some(i) => {
                s.sel = Some(heads[i].1.clone());
                if i == 0 && !reading {
                    s.scroll = 0;
                }
                self.show_selected();
            }
            None if reading || heads.is_empty() => self.scroll(by),
            None => {}
        }
    }

    fn scroll(&mut self, by: isize) {
        let Some(page) = self.page() else { return };
        let h = self.height_of(&page);
        let heads = Self::heads(&page);
        let Some(s) = self.stack.last_mut() else { return };
        s.scroll = s.scroll.saturating_add_signed(by).min(page.len().saturating_sub(h));
        // The selection stays on the screen.
        let at = heads.iter().find(|(_, t)| Some(*t) == s.sel.as_ref()).map(|x| x.0);
        let fits = |i: usize| i >= s.scroll && i < s.scroll + h;
        if at.is_some_and(|i| !fits(i)) || by.unsigned_abs() > page.len() {
            let mut on = heads.iter().filter(|(i, _)| fits(*i));
            if let Some((_, t)) = if by < 0 { on.next() } else { on.next_back() } {
                s.sel = Some((*t).clone());
            }
        }
    }

    /// Rows at the top that stay when the rest scrolls, and cover what would be there.
    fn pin(&self, h: usize) -> usize {
        match self.place() {
            Place::Desk => view::pinned(&self.m, self.term.w, self.term.h).min(h / 2),
            Place::Code(..) if h > 8 => {
                2 + self.cited().map_or(0, |c| view::cite_rows(&c, self.m.now, self.term.w).len()).min(h / 2)
            }
            Place::Turns(_) if h > 8 => 2,
            _ => 0,
        }
    }

    fn show_selected(&mut self) {
        // Being chosen can make it longer.
        let Some(page) = self.page() else { return };
        let h = self.height_of(&page).saturating_sub(1).max(1);
        let pin = self.pin(h);
        let Some(s) = self.stack.last_mut() else { return };
        let Some(from) = Self::heads(&page).iter().find(|(_, t)| Some(*t) == s.sel.as_ref()).map(|x| x.0) else {
            return;
        };
        let to = from + page[from..].iter().take_while(|l| l.to.is_some() && l.to == s.sel).count().max(1);
        // In the list, the folder it stands under comes along.
        let heading = |l: &&view::Line| s.place == Place::Desk && l.to.is_none() && !l.row.is_empty();
        let from = from - page[..from].iter().rev().take_while(heading).count();
        if from < s.scroll + pin {
            s.scroll = from.saturating_sub(pin);
            if s.scroll <= 1 {
                s.scroll = 0;
            }
        } else if to > s.scroll + h {
            s.scroll = (to - h).min(from.saturating_sub(pin));
        }
    }

    /// What he is looking at: the selected place or, if that is out of sight, how much text is above.
    /// With it, how far down the screen it stands.
    fn spot(&self) -> Option<(Result<Target, usize>, usize)> {
        let (page, s) = (self.page()?, self.stack.last()?);
        let h = self.height_of(&page);
        let top = s.scroll + if s.scroll > 0 { self.pin(h) } else { 0 };
        let seen = top..s.scroll + h;
        let chosen = Self::heads(&page).into_iter().find(|(i, t)| Some(*t) == s.sel.as_ref() && seen.contains(i));
        Some(match chosen {
            Some((i, t)) => (Ok(t.clone()), i - s.scroll),
            None => (Err(page[..top.min(page.len())].iter().map(letters).sum()), top - s.scroll),
        })
    }

    fn back_to(&mut self, was: Option<(Result<Target, usize>, usize)>) {
        let (Some((what, down)), Some(page)) = (was, self.page()) else { return };
        let row = match &what {
            Ok(t) => Self::heads(&page).into_iter().find(|(_, x)| *x == t).map(|x| x.0),
            Err(0) => Some(0),
            Err(n) => {
                let mut left = *n;
                page.iter().position(|l| {
                    let past = left < letters(l).max(1);
                    left = left.saturating_sub(letters(l));
                    past
                })
            }
        };
        let down = down.min(self.height_of(&page).saturating_sub(1));
        if let (Some(row), Some(s)) = (row, self.stack.last_mut()) {
            s.scroll = row.saturating_sub(down);
        }
        if what.is_ok() {
            self.show_selected();
        }
    }

    fn body_height(&self) -> usize {
        self.term.h.saturating_sub(self.bottom().0.len()).max(1)
    }

    /// The rows that this page is shown in. In a very tall window the line would be far from what it speaks of. What is
    /// offered above the line covers the page and moves nothing.
    fn height_of(&self, page: &Page) -> usize {
        let h = self.body_height();
        if self.term.h <= TALL {
            return h;
        }
        let offered = self.palette().len();
        let near = (h + offered).min(NEAR.max(page.len() + 1)).saturating_sub(offered);
        near.max(h.min(NEAR / 2))
    }

    /// Ctrl-G: the open file at its line, or what is being written, in his own editor.
    fn elsewhere(&mut self) {
        if let Some(name) = self.role_named() {
            let who = self.place().who().map(str::to_string);
            let folder = self.folder_of(who.as_deref());
            let done = self.term.lend(|| self.world.write_role(&name, folder.as_deref()));
            self.stands = None;
            let looked = self.need_roles();
            if done.is_ok() {
                self.show_role(who, name);
            }
            self.note = done.or(looked).err().or(self.note.take());
            return;
        }
        let file = match self.place() {
            Place::Code(_, path) if self.line().is_empty() => crate::code::resolve(path),
            _ => None,
        };
        let (line, text) = (self.marked().map_or(1, |m| m.0), self.line().to_string());
        let done = self.term.lend(|| match &file {
            Some(file) => edit::open(file, line).map(|()| None),
            None => edit::write(&text).map(Some),
        });
        self.stands = None;
        match done {
            Ok(Some(text)) => self.editor().set(&text),
            Ok(None) => {}
            Err(e) => self.note = Some(e),
        }
    }

    fn show_role(&mut self, who: Option<String>, name: String) {
        self.editor().set("");
        // What was marked in the list there says nothing about the page.
        self.pick = None;
        let place = Place::Role(who, name);
        if *self.place() == place {
            self.has(&place);
        } else {
            self.go(place);
        }
    }

    fn tab(&mut self) -> Result<(), String> {
        let line = self.line().to_string();
        if line.is_empty() && matches!(self.place(), Place::Code(..)) {
            if let Some(s) = self.stack.last_mut() {
                s.mark = match (&s.sel, s.mark) {
                    (Some(Target::Line(n) | Target::Link(n, _)), None) => Some(*n),
                    _ => None,
                };
            }
            return Ok(());
        }
        // While something works, Tab is also how one speaks after it, so only a path is completed then.
        let waits = matches!(self.intent(true).0, Do::Act(Act::Tell { after: true, .. }));
        if let Some((at, start, fits)) = self.file_start(!waits) {
            if let Some(first) = fits.first() {
                let same = (0..first.len())
                    .take_while(|&i| {
                        first.is_char_boundary(i + 1) && fits.iter().all(|f| f.get(..i + 1) == first.get(..i + 1))
                    })
                    .count();
                let whole = fits.len() == 1;
                if whole || same > start.len() {
                    let e = self.editor();
                    // In the middle of a sentence the space is there already.
                    let space = whole && !e.text[e.at..].starts_with(char::is_whitespace);
                    let text = format!("{}{}", &first[..same], if space { " " } else { "" });
                    let to = e.at;
                    e.delete(at, to);
                    e.insert(&text);
                }
            }
            return Ok(());
        }
        // The word it offers instead of one that is none.
        if let Some(rest) = line.strip_prefix('/').filter(|_| picture::is_command(&line)) {
            let end = rest.find(' ').unwrap_or(rest.len());
            let (word, after) = rest.split_at(end);
            let is_none = !word.is_empty() && !VERBS.iter().any(|v| v.name.starts_with(word));
            if let Some(v) =
                self.meant(word).filter(|_| is_none && !matches!(word, "dogs" | "frank" | "wayne" | "honk"))
            {
                let text = format!("/{v}{}", if after.is_empty() { " " } else { after });
                self.editor().set(&text);
                return Ok(());
            }
        }
        if let Some(word) = line.strip_prefix('/').filter(|l| !l.contains(' ') && picture::is_command(&line)) {
            let fits: Vec<&str> = self.verbs().iter().map(|v| v.name).filter(|n| n.starts_with(word)).collect();
            if let Some(first) = fits.first() {
                let same = (0..first.len())
                    .take_while(|&i| fits.iter().all(|f| f.as_bytes().get(i) == first.as_bytes().get(i)))
                    .count();
                let text = format!("/{}{}", &first[..same], if fits.len() == 1 { " " } else { "" });
                self.editor().set(&text);
            }
            return Ok(());
        }
        if let Some((before, part)) = naming(&line) {
            let all = self.routes(part);
            if let Some(r) = all.get(self.at(part, &all)) {
                let text = format!("{before}{}", r.name);
                self.editor().set(&text);
                self.pick = None;
            }
            return Ok(());
        }
        if let Some((verb, part)) = line.split_once(' ').filter(|_| picture::is_command(&line)) {
            let names: Vec<String> =
                self.m.agents.iter().map(|a| a.name.clone()).filter(|n| n.starts_with(part)).collect();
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
        let (mut what, mut hint) = self.intent(after);
        // It may have begun elsewhere since the list was read.
        if matches!(what, Do::Nothing) && hint.starts_with(crate::model::NOBODY) && self.world.looked().is_some() {
            let who = self.place().who().map(str::to_string);
            self.look(None);
            if who.is_some() {
                self.look(who.as_deref());
            }
            (what, hint) = self.intent(after);
            if matches!(what, Do::Act(_)) {
                return Ok(false);
            }
        }
        let discloses = matches!(&what, Do::Act(act) if self.disclosed(act).is_some());
        // A number and Enter that arrive together were pasted or sent, not read and decided.
        if (what.careful() || discloses)
            && (self.term.burst || hint != self.hint || (!self.by_key_since() && now() - self.hint_moved < 700))
        {
            self.note = Some("Not decided yet. Look at the choice, then press Enter again.".into());
            return Ok(false);
        }
        // One that has gone since, or has only just been named.
        let along = |hint: &str| hint.split_once(ALONG).map(|(_, names)| names.to_string());
        if matches!(what, Do::Act(_)) && along(&hint) != along(&self.hint) {
            self.note = Some("Not sent yet. Look at which pictures go along, then press Enter again.".into());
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
                let answered_in = match &act {
                    Act::Tell { who, .. } if !matches!(self.place(), Place::Talk(_)) => Some(who.clone()),
                    _ => None,
                };
                let stale = match &act {
                    Act::Answer { id, .. } => {
                        !self.m.asks().iter().any(|a| a.ask.as_ref().is_some_and(|q| q.id == *id))
                    }
                    _ => false,
                };
                let away = matches!(act, Act::PutAway { .. } | Act::Remove { .. });
                let chose = matches!(act, Act::Role { .. }) && matches!(self.place(), Place::Role(..));
                let act_kind = matches!(act, Act::Answer { pick: Some(_), .. }).then_some(true);
                let Some(did) = self.act(act) else { return Ok(false) };
                done(self);
                let open = if let Act::Start { name, .. } | Act::Fork { name, .. } = did { Some(name) } else { None };
                if matches!(act_kind, Some(true)) && !stale {
                    let left = self.m.asks().len();
                    self.note = (left == 0).then(|| "That was the last one. Nothing needs you now.".to_string());
                }
                if stale {
                    self.note = Some("That question closed before your answer arrived. It changed nothing.".into());
                }
                if let Some(name) = open.filter(|n| self.m.get(n).is_some()) {
                    self.go(Place::Talk(name));
                } else if let Some(w) = answered_in {
                    self.go(Place::Talk(w));
                } else if chose {
                    self.back();
                } else if away && !matches!(self.place(), Place::Desk) {
                    self.go(Place::Desk);
                }
            }
            Do::Unsend => {
                let last = self.place().who().and_then(|w| self.m.get(w)).and_then(|a| a.pending.last().cloned());
                if let Some((id, text, _)) = last {
                    if self.act(Act::Untell { id }).is_some() {
                        done(self);
                        self.editor().set(&text);
                    }
                }
            }
            Do::Copy(text) => {
                done(self);
                self.note = Some(copy(&clean(&text)));
            }
            Do::Leave => return Ok(true),
            Do::Honk => {
                done(self);
                self.goose.honk = now() + 700;
                if self.bell {
                    self.term.bell();
                }
            }
            Do::Look(w) => self.go(Place::Question(w)),
            Do::Dogs => {
                done(self);
                if !matches!(self.place(), Place::Start | Place::Talk(_)) {
                    self.go(Place::Start);
                }
                self.goose.dogs = Some((now(), None));
            }
            Do::Goose => {
                done(self);
                self.goose.here = !self.goose.here;
                // Without a mark that lasts, the promise in the hint would not be true.
                if let Err(e) = goose::keep(self.goose.here) {
                    let so = if self.goose.here { "back" } else { "away" };
                    self.note = Some(format!("Gossamer is {so}, but only until you leave: {e}"));
                }
            }
        }
        Ok(false)
    }

    fn by_key_since(&self) -> bool {
        self.hint_moved == 0
    }

    /// He is choosing a role, and the cursor stands behind what he typed.
    fn at_role(&self) -> bool {
        let part = self.line().strip_prefix("/role").filter(|p| p.is_empty() || p.starts_with(' '));
        let end = self.drafts.get(&self.draft_key()).is_some_and(|e| e.at == e.text.len());
        end && part.is_some_and(|p| !self.roles(p).is_empty())
    }

    /// Whose model `/model` is about.
    fn model_of(&self) -> Option<&Agent> {
        self.m.get(self.place().who()?)
    }

    /// The models or the roles that what he types could mean.
    fn choosing(&self, line: &str) -> Option<Vec<Choice>> {
        match line.strip_prefix("/model").or(naming(line).map(|n| n.1)) {
            Some(part) => Some(self.routes(part)),
            None => line.strip_prefix("/role").map(|part| self.roles(part)),
        }
    }

    /// Which one is marked: his choice, else what he typed whole, else what counts now. So neither
    /// a quick Enter nor a name that is part of another one takes what he did not mean.
    fn at(&self, part: &str, all: &[Choice]) -> usize {
        let part = part.trim();
        let now = |c: &Choice| part.is_empty() && (c.goes_by || c.current);
        self.pick.or_else(|| all.iter().position(|c| c.name == part || now(c))).unwrap_or(0)
    }

    fn at_level(&self, part: &str) -> usize {
        let part = part.trim();
        let all = self.levels(part);
        self.pick.or_else(|| all.iter().position(|l| l.0 == part || (part.is_empty() && l.2))).unwrap_or(0)
    }

    fn can_change(&self) -> bool {
        self.world.roles().iter().any(|r| r.about.contains("can change "))
    }

    fn roles(&self, part: &str) -> Vec<Choice> {
        let mut all = self.world.roles();
        all.retain(|r| r.name.starts_with(part.trim()));
        if let Some(own) = self.model_of().and_then(|a| self.world.role_of(&a.who)) {
            all.iter_mut().for_each(|r| r.current = r.name == own);
        }
        all
    }

    fn routes(&self, part: &str) -> Vec<Choice> {
        let a = self.model_of();
        let mut all = self.world.routes(a.map_or("", |a| &a.who));
        let part = part.trim().to_lowercase();
        all.retain(|r| r.name.contains(&part) || r.about.to_lowercase().contains(&part));
        for r in &mut all {
            r.current |= a.is_some_and(|a| a.route == r.name);
        }
        // In the order of the role, which is his. What cannot be used stands behind what can.
        all.sort_by_key(|r| r.trouble.is_some() && !r.current);
        all
    }

    /// The efforts he can choose from, what is to be said of each, and which one counts.
    fn levels(&self, part: &str) -> Vec<(String, String, bool)> {
        let mut all = self.routes("").into_iter().find(|r| r.goes_by).map_or(Vec::new(), |r| r.levels);
        all.retain(|l| l.0.starts_with(part.trim()));
        all
    }

    /// Only what was painted as marked. `paint` marks the first; if the marked one is gone, none is.
    fn chosen(&self, found: &[(Row, Target)]) -> Option<usize> {
        found.iter().position(|(_, t)| Some(t) == self.picked.as_ref())
    }

    fn found(&self, query: &str) -> Vec<(Row, Target)> {
        let file = match self.place() {
            Place::Code(_, path) => Some(path.as_str()),
            _ => None,
        };
        view::jump(&self.m, self.place().who(), file, query, view::breadth(self.term.w))
    }

    /// A file being typed: where its name begins, what there is of it, and the files it can be. It
    /// is an `@name`, or the beginning of a path as in a shell. `any`: also of one without a slash.
    fn file_start(&self, any: bool) -> Option<(usize, String, Vec<String>)> {
        let e = self.drafts.get(&self.draft_key())?;
        // Elsewhere there are other files.
        let who = self.place().who().and_then(|w| self.m.agents.iter().find(|a| a.name == w));
        if who.and_then(|a| a.folder.as_deref()).is_some_and(|f| !crate::code::starts_in(f)) {
            return None;
        }
        let before = &e.text[..e.at];
        let last = before.rfind(char::is_whitespace);
        let at = last.map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
        let bare = before[at..].trim_start_matches(['(', '"', '\'', '`']);
        let (word, fits) = match before[at..].strip_prefix('@') {
            Some(word) => (word, crate::code::complete(word)),
            None if picture::is_command(&e.text) || bare.is_empty() || !(any || bare.contains('/')) => return None,
            None => (bare, crate::code::begin_with(bare)),
        };
        // One that stands there whole leaves nothing to do but the space after it.
        let left = !fits.is_empty() && (any || fits != [word]);
        left.then(|| (e.at - word.len(), word.to_string(), fits))
    }

    // ---- drawing ----

    fn palette(&self) -> Vec<Row> {
        let line = self.line();
        if let Some((.., fits)) = self.file_start(false).filter(|f| !f.1.is_empty()) {
            let mut out: Vec<Row> = fits.iter().take(6).map(|f| vec![(S::Dim, format!("  {f}"))]).collect();
            if fits.len() > 6 {
                out.push(vec![(S::Dim, "  and more".into())]);
            }
            return out;
        }
        if let Some(choices) = self.choosing(line) {
            let pick = self.at(choice(line), &choices);
            let mut all: Vec<Vec<Row>> = Vec::new();
            let words = match line.starts_with("/role") {
                true if self.model_of().is_some() => "  · this thread",
                true => "  · chosen",
                false => "  · answers now",
            };
            for (i, r) in choices.into_iter().enumerate() {
                let now = match &r.changed {
                    _ if r.current => words.to_string(),
                    Some(what) => format!("  · has changed: {}", clean(what)),
                    None => String::new(),
                };
                let row = vec![(S::Plain, "  ".to_string()), (S::Plain, r.name.clone()), (S::Dim, now)];
                let mut rows = vec![if i == pick { selected(row, false) } else { row }];
                // Whole, however narrow it is: who is sent the thread and who pays decide.
                let about =
                    vec![(if r.trouble.is_some() { S::Bad } else { S::Dim }, clean(&r.about).replace('\n', " "))];
                for l in wrap_row(&about, view::breadth(self.term.w).saturating_sub(5))
                    .into_iter()
                    .filter(|_| !r.about.is_empty())
                {
                    rows.push([vec![(S::Plain, "    ".to_string())], l].concat());
                }
                all.push(rows);
            }
            // As many as there is room for, up to the chosen one.
            let most = (self.term.h / 2).max(3);
            let mut from = 0;
            while from < pick && all[from..=pick.min(all.len() - 1)].iter().map(Vec::len).sum::<usize>() > most {
                from += 1;
            }
            let (count, mut out) = (all.len(), Vec::new());
            let mut shown = from;
            for rows in all.into_iter().skip(from) {
                if !out.is_empty() && out.len() + rows.len() > most {
                    break;
                }
                out.extend(rows);
                shown += 1;
            }
            if from > 0 || shown < count {
                let more = if line.starts_with("/model") { ", or type a part of a name" } else { "" };
                out.push(vec![(S::Dim, format!("  {} more · ↑ ↓{more}", count - (shown - from)))]);
            }
            return out;
        }
        if let Some(part) = line.strip_prefix("/effort") {
            let pick = self.at_level(part);
            let row = |(i, (level, note, _)): (usize, (String, String, bool))| {
                let row = vec![(S::Plain, "  ".to_string()), (S::Plain, level), (S::Dim, format!("  {note}"))];
                if i == pick {
                    selected(row, false)
                } else {
                    row
                }
            };
            return self.levels(part).into_iter().enumerate().map(row).collect();
        }
        if let Some(query) = line.strip_prefix("/search ").filter(|q| !q.trim().is_empty()) {
            let found = self.found(query);
            let most = (self.term.h / 3).clamp(3, 9);
            let at = self.chosen(&found);
            let from = at.map_or(0, |i| (i + 1).saturating_sub(most));
            let mut out: Vec<Row> = found
                .iter()
                .enumerate()
                .skip(from)
                .take(most)
                .map(|(i, (r, _))| if Some(i) == at { selected(r.clone(), false) } else { r.clone() })
                .collect();
            if found.len() > from + most {
                out.push(vec![(S::Dim, format!("  {} more", found.len() - from - most))]);
            }
            return out;
        }
        let Some(word) = line.strip_prefix('/').filter(|w| !w.contains(' ')) else { return Vec::new() };
        let fits: Vec<&Verb> = self.verbs().into_iter().filter(|v| v.name.starts_with(word)).collect();
        let most = (self.term.h / 3).clamp(3, 12);
        // The one he means is described whole.
        if let [v] = fits[..] {
            let head = format!("  {:<20} ", format!("/{} {}", v.name, v.args));
            let rows = wrap_row(&vec![(S::Dim, v.does.to_string())], self.term.w.saturating_sub(head.len()).max(20));
            let blank = " ".repeat(head.len());
            let row =
                |(i, r): (usize, Row)| [vec![(S::Plain, if i == 0 { &head } else { &blank }.clone())], r].concat();
            return rows.into_iter().enumerate().map(row).collect();
        }
        let head = |v: &Verb| format!("  /{} {}", v.name, v.args);
        let widest = fits.iter().take(most).map(|v| head(v).len()).max().unwrap_or(0).clamp(20, 28);
        let mut out: Vec<Row> = fits
            .iter()
            .take(most)
            .map(|v| {
                let head = head(v);
                let pad = widest.saturating_sub(head.len());
                let room = self.term.w.saturating_sub(head.len() + pad + 1);
                vec![(S::Plain, head), (S::Dim, format!("{} {}", " ".repeat(pad), cut(v.does, room)))]
            })
            .collect();
        if fits.len() > most {
            out.push(vec![(S::Dim, format!("  and {} more · /help", fits.len() - most))]);
        }
        out
    }

    /// As wide as what stands above it.
    fn breadth(&self) -> usize {
        if self.talks() {
            measure(self.term.w)
        } else {
            view::breadth(self.term.w)
        }
    }

    /// How wide a row under the line may be.
    fn room(&self) -> usize {
        self.breadth().saturating_sub(2)
    }

    /// The commands that fit, the line, and what Enter will do. The cursor is relative to them.
    fn bottom(&self) -> (Vec<Row>, (usize, usize)) {
        let mut out = if self.winds() || (self.term.h >= 8 && !self.talks()) { vec![self.seam()] } else { Vec::new() };
        out.extend(self.palette());
        let prompt = self.place().who().and_then(|w| self.m.get(w)).map_or(S::Bold, |a| S::YarnBold(a.yarn));
        let mut editor = self.drafts.get(&self.draft_key()).cloned().unwrap_or_default();
        if let Some(a) =
            self.place().who().and_then(|w| self.m.get(w)).filter(|a| editor.text.is_empty() && !a.draft.is_empty())
        {
            editor.set(&a.draft);
        }
        let (rows, cur) = editor.rows(self.term.w, (self.term.h / 3).max(1), prompt, &self.invitation());
        let at = (out.len() + cur.0, cur.1);
        out.extend(rows);
        let hint = self.note.clone().unwrap_or_else(|| self.intent(false).1);
        let style = if self.note.is_some() { S::Bold } else { S::Dim };
        let mut hint = wrap_row(&vec![(style, clean(&hint).replace('\n', " "))], self.room());
        // Out of the way of what can be done.
        if let (Some(at), true, [only]) = (self.as_of(), self.line().is_empty(), hint.as_slice()) {
            if row_width(only) + width(&at) + 2 <= self.room() {
                hint = spread(only.clone(), vec![(S::Dim, at)], self.room());
            }
        }
        for r in hint {
            let mut row = vec![(S::Plain, "  ".to_string())];
            row.extend(r);
            out.push(row);
        }
        out.extend(self.standing().into_iter().map(|r| [vec![(S::Plain, "  ".to_string())], r].concat()));
        (out, at)
    }

    fn talks(&self) -> bool {
        matches!(self.place(), Place::Talk(_) | Place::Start)
    }

    /// Whether the seam shows how full the context is.
    fn winds(&self) -> bool {
        self.term.h >= 14 && self.talks()
    }

    /// How far he is on a page, or how full the context of the thread is.
    fn seam(&self) -> Row {
        let a = self.model_of().filter(|_| self.winds());
        view::seam(a, &self.more, if self.talks() { self.breadth() } else { self.term.w })
    }

    /// From the cursor to there, whichever comes first.
    fn cut(&mut self, to: fn(&Editor) -> usize) {
        let mut e = self.editor().clone();
        let (at, to) = (e.at, to(&e));
        let text = e.text[at.min(to)..at.max(to)].to_string();
        let joins = (&self.cut.1.text, self.cut.1.at) == (&e.text, at);
        let had = std::mem::take(&mut self.cut.0);
        self.cut.0 = match joins || text.is_empty() {
            true if to < at => text + &had,
            true => had + &text,
            false => text,
        };
        e.delete(at.min(to), at.max(to));
        self.cut.1 = e.clone();
        *self.editor() = e;
    }

    /// What helps, if nothing can be asked: only what does.
    fn way_out(&self, why: &str) -> String {
        if self.world.routes("").iter().any(|r| r.trouble.is_none()) {
            return "/model chooses another".into();
        }
        // `skein config` leaves a file alone that is there.
        if why.contains(".json: line ") {
            return "correct that file, then Enter here".into();
        }
        // What he goes by comes first. That another one lacks a sign-in is not what he waits for.
        let command = why.strip_prefix("sign in with: skein ").unwrap_or("config");
        format!("skein {command} in the shell, then Enter here")
    }

    /// Below everything: the model and the cost so far or, where a new thread would begin, its
    /// folder and the model it would begin with.
    fn standing(&self) -> Vec<Row> {
        let (w, rows) = (
            self.room(),
            match self.term.h {
                20.. => 4,
                14.. => 2,
                _ => 1,
            },
        );
        if self.term.h < 8 {
            return Vec::new();
        }
        let starts = matches!(self.intent(false).0, Do::Act(Act::Start { .. }));
        if let Some(a) = self.model_of().filter(|_| !starts) {
            return view::standing(&self.m, a, w, rows, self.winds());
        }
        // One that was deleted elsewhere.
        if self.place().who().is_some() && !starts {
            return Vec::new();
        }
        if let Some(why) = self.world.lacks() {
            return vec![vec![(S::Dim, cut(&format!("cannot ask yet: {}", self.way_out(&why)), w))]];
        }
        let new = self.world.routes("").into_iter().find(|r| r.goes_by);
        let begins = |r: Choice| {
            let folder = self.world.folder().map_or(String::new(), |f| format!(" in {f}"));
            let role = self.world.role().map_or(String::new(), |r| format!(" · role {r}"));
            // Who answers and who pays comes first, for a window that cuts the rest.
            wrap_row(&vec![(S::Dim, format!("{}{role} · a new thread{folder}", r.brief))], w)
        };
        let mut out = new.map_or(Vec::new(), begins);
        out.truncate(rows);
        out
    }

    /// Start on the first thing that needs him; after that the selection is his.
    fn settle_selection(&mut self) {
        let Some(page) = self.page() else { return };
        let asking = self.m.asks().first().map(|a| a.who.split('/').next().unwrap_or("").to_string());
        let desk = matches!(self.place(), Place::Desk);
        let h = self.height_of(&page);
        let Some(s) = self.stack.last_mut() else { return };
        let heads = Self::heads(&page);
        if s.sel.is_some() && heads.iter().any(|(_, t)| Some(*t) == s.sel.as_ref()) {
            return;
        }
        let first =
            page.iter().find(|l| desk && matches!((&l.to, &asking), (Some(Target::Talk(w)), Some(a)) if w == a));
        let last = page.iter().rev().find(|l| (desk || matches!(s.place, Place::Turns(_))) && l.to.is_some());
        s.sel = first.or(last).and_then(|l| l.to.clone());
        // In a text, the first line it names, then the first file, before outputs and neighbours.
        let code = |line: bool| {
            heads.iter().find(move |(_, t)| matches!(t, Target::Link(_, l) if matches!(**l, Target::Code(.., by) if by.is_some() || !line) || matches!(**l, Target::Page(..))))
        };
        let file = code(true).or_else(|| code(false));
        // An output is read from its start, not from the first name in it.
        if matches!(s.place, Place::Detail(..)) {
            s.sel = heads.iter().find(|(i, _)| (s.scroll..s.scroll + h).contains(i)).map(|x| x.1.clone());
            return;
        }
        s.sel = s.sel.take().or_else(|| file.or(heads.first()).map(|x| x.1.clone()));
        self.show_selected();
    }

    fn settle_hint(&mut self) {
        let hint = self.intent(false).1;
        if hint != self.hint {
            // Said on Enter, and no longer true.
            if self.note.as_ref() == Some(&self.hint) {
                self.note = None;
            }
            self.hint = hint;
            self.hint_moved = if self.by_key { 0 } else { now() };
        }
    }

    fn paint(&mut self) {
        self.stand();
        self.keep_up();
        self.settle_selection();
        // What is marked at first is as much a choice as what he marks himself.
        if let (None, Some(q)) = (&self.picked, self.line().strip_prefix("/search ").filter(|q| !q.trim().is_empty())) {
            self.picked = self.found(q).into_iter().next().map(|x| x.1);
        }
        self.settle_hint();
        self.goose.next = None;
        if self.term.w < 16 || self.term.h < 6 {
            return self.term.draw(&[vec![(S::Plain, "Skein needs more room.".into())]], (1, 0));
        }
        self.m.now = now();
        match self.place().clone() {
            Place::Talk(w) => self.paint_talk(&w),
            Place::Start => self.paint_start(),
            _ => self.paint_page(),
        }
        self.more.clear();
    }

    fn paint_page(&mut self) {
        let Some(page) = self.page() else { return };
        let h = self.height_of(&page);
        // What stays at the top covers what is out of sight, and is not that itself.
        let pin = self.pin(h).min(page.len());
        let Some(s) = self.stack.last_mut() else { return };
        s.scroll = s.scroll.min(page.len().saturating_sub(h));
        // In the list it is threads that are out of sight, elsewhere rows.
        let list = s.place == Place::Desk;
        let n = |rows: &[view::Line]| match list {
            true => rows.iter().filter(|l| !l.tail && matches!(l.to, Some(Target::Talk(_)))).count(),
            false => rows.len(),
        };
        let more = [
            (n(&page[pin..(s.scroll + pin).min(page.len())]), "above"),
            (n(&page[(s.scroll + h).min(page.len())..]), "below"),
        ];
        let more: Vec<String> = more.iter().filter(|m| m.0 > 0).map(|(n, side)| format!("{n} {side}")).collect();
        self.more = more.join(" · ");
        let (bottom, cur) = self.bottom();
        let Some(s) = self.stack.last_mut() else { return };
        let to = s.scroll + h;
        let (scroll, sel, words) = (s.scroll, s.sel.clone(), s.words.clone());
        if let Place::Question(w) = &s.place {
            if let Some(q) = self.m.get(w).and_then(|a| a.ask.as_ref()) {
                // Without a gap: what was skipped has not been read.
                let seen = self.read.entry(format!("{q:?}")).or_default();
                if scroll <= *seen {
                    *seen = to.max(*seen);
                }
            }
        }
        let mut rows: Vec<Row> = Vec::new();
        let pin = if scroll > 0 { self.pin(h) } else { 0 };
        let shown: Vec<&view::Line> = page[..pin].iter().chain(page.iter().skip(scroll + pin).take(h - pin)).collect();
        let hits = words.as_ref().map(|w| sought(&shown, w));
        for (n, l) in shown.into_iter().enumerate() {
            let mut row = l.row.clone();
            for (i, t) in &l.links {
                if Some(t) == sel.as_ref() {
                    row[*i].0 = S::Here;
                }
            }
            if let Some(hits) = &hits {
                row = found(row, &hits[n]);
            }
            if l.to.is_some() && l.to == sel && !l.tail {
                row = selected(row, matches!(sel, Some(Target::Line(_))));
            }
            rows.push(row);
        }
        rows.resize(h, Row::new());
        let at = (rows.len() + cur.0, cur.1);
        rows.extend(bottom);
        self.term.draw(&rows, at);
    }

    /// Frank and Wayne, if they are here or if it is time for them. `wait`: how long nobody must
    /// have been here.
    fn company(&mut self, wait: Ms, yarn: u8) -> Option<Vec<Row>> {
        let (w, h, t) = (self.term.w, self.term.h, now());
        if !self.goose.here || w < dogs::ROOM || h < 20 {
            return None;
        }
        let quiet = !goose::is_awake(t, self.goose.key, wait);
        match &mut self.goose.dogs {
            None if quiet => self.goose.dogs = Some((t, None)),
            None => {
                self.goose.next = Some(self.goose.next.unwrap_or(Ms::MAX).min(self.goose.key + wait));
                return None;
            }
            // Left alone again, they lie down where they are.
            Some((_, awake)) if quiet => *awake = None,
            Some(_) => {}
        }
        let (since, awake) = self.goose.dogs?;
        let look = dogs::scene(t - since, awake.map(|a| t - a), w, yarn, since / 1000);
        let again = awake.is_some().then_some(self.goose.key + wait);
        self.goose.next = [look.next.map(|n| t + n), again].into_iter().flatten().min();
        Some(look.rows)
    }

    fn paint_start(&mut self) {
        let (w, h) = (self.term.w, self.term.h);
        let room = self.goose.here && w >= 60 && h >= 14;
        let yarn = view::last_talk(&self.m).map_or(0, |a| a.yarn);
        let company = self.company(goose::COMPANY, yarn);
        let room = room && company.is_none();
        let mut live = view::welcome(
            &self.m,
            self.world.lacks().as_deref(),
            self.world.role().as_deref(),
            self.world.changes(),
            if room { measure(w) - goose::WIDE - 3 } else { w },
        );
        if let Some(mut dogs) = company {
            dogs.push(Row::new());
            dogs.append(&mut live);
            live = dogs;
        }
        if room {
            let look = goose::greeting(
                now(),
                self.goose.opened,
                self.goose.key,
                self.goose.honk,
                !self.m.asks().is_empty(),
                yarn,
            );
            self.goose.next = [look.next, self.goose.next].into_iter().flatten().min();
            live = beside(look.rows, live);
        }
        live.push(Row::new());
        let (bottom, cur) = self.bottom();
        live.extend(bottom.iter().cloned());
        let over = live.len().saturating_sub(self.term.h.saturating_sub(1));
        live.drain(..over);
        let at = (live.len().saturating_sub(bottom.len()) + cur.0, cur.1);
        self.rises(0, live.len());
        self.term.print(&[], &live, at);
    }

    fn paint_talk(&mut self, who: &str) {
        let w = self.term.w;
        let mut lines: Vec<Row> = Vec::new();
        let mut asks = None;
        let Some(a) = self.m.get(who) else {
            // It was deleted elsewhere. What was printed of it stays, and so do his words.
            self.settle_hint();
            let (mut bottom, cur) = self.bottom();
            bottom.insert(0, Row::new());
            return self.term.print(&[], &bottom, (cur.0 + 1, cur.1));
        };
        let done = |e: &Entry| !matches!(e, Entry::Tool { end: None, .. });
        let mut from = self.printed.get(who).copied().unwrap_or(0);
        let opened = self.last_talk.as_deref() != Some(who);
        if opened {
            if self.last_talk.is_some() {
                lines.push(Row::new());
            }
            lines.extend(view::head(&self.m, a, a.route.split(" · ").next().unwrap_or(""), w));
            let turns = a.turns();
            from = turns.last().copied().unwrap_or(0);
            // As many of those before it as the window has room for.
            let room = self.term.h.saturating_sub(14);
            for &t in turns.iter().rev().skip(1) {
                if view::rows_between(a, t, a.entries.len(), w).len() > room {
                    break;
                }
                from = t;
            }
            // An open question is worth more than what was said after it.
            if a.ask.is_some() {
                from = from.min(a.entries.iter().rposition(|(_, e)| matches!(e, Entry::Ask(_))).unwrap_or(from));
            }
            if from > 0 {
                lines.push(Row::new());
                let n = turns.iter().filter(|t| **t < from).count();
                lines.push(vec![(
                    S::Dim,
                    if n > 0 {
                        format!("  {} before this · Ctrl-T", view::plural(n, "turn"))
                    } else {
                        "  some steps before this · /show".into()
                    },
                )]);
            }
            self.last_talk = Some(who.to_string());
            self.streamed = 0;
            self.unfinished.clear();
        }
        // Whoever comes back to an answer reads it as true. In a recorded thread nobody knows the folder.
        let gone = if opened && a.folder.is_some() && !a.busy() { view::gone(a, from) } else { Vec::new() };
        while from < a.entries.len() && done(&a.entries[from].1) {
            // Files read one after another dry as one line, once the last one is known.
            let n = view::span(a, from);
            if matches!(&a.entries[from].1, Entry::Tool { verb, end: Some((_, true)), .. } if verb == "read")
                && from + n == a.entries.len()
                && a.busy()
                && a.partial.is_none()
            {
                break;
            }
            let rows = view::entry_rows(a, from, w);
            let is_prose = matches!(a.entries[from].1, Entry::Prose(_));
            if (self.streamed > 0 || !self.unfinished.is_empty()) && !is_prose {
                lines.append(&mut self.unfinished);
                lines.push(vec![(S::Bad, "  … it broke off here. This text is not in the record.".into())]);
            }
            if matches!(&a.entries[from].1, Entry::Ask(q) if a.ask.as_ref().is_some_and(|o| o.id == q.id)) {
                asks = whole(a).map(|q| (q, lines.len()));
            }
            let skip = match &a.entries[from].1 {
                Entry::Prose(t) => had(t, self.streamed, w).min(rows.len()),
                _ => 0,
            };
            lines.extend(rows.into_iter().skip(skip));
            self.streamed = 0;
            self.unfinished.clear();
            from += n;
        }
        if !gone.is_empty() {
            let t = match &gone[..] {
                [one] => format!("This source has changed since it was cited: {one}. See /refs."),
                all => {
                    let more = if all.len() > 3 { format!(" and {} more", all.len() - 3) } else { String::new() };
                    let first = all[..all.len().min(3)].join(", ");
                    format!("These sources have changed since they were cited: {first}{more}. See /refs.")
                }
            };
            lines.push(Row::new());
            lines.extend(view::marked("!", S::Need, &t, measure(w)));
        }
        self.printed.insert(who.to_string(), from);
        let mut live: Vec<Row> = Vec::new();
        if from < a.entries.len() && done(&a.entries[from].1) {
            live.extend(view::entry_rows(a, from, w));
        }
        if let Some(t) = &a.partial {
            // Whole lines go to the scrollback as they come; the line being written stays here.
            let whole = crate::text::settled(t);
            if whole.len() > self.streamed {
                lines.extend(view::written(whole, w).into_iter().skip(had(t, self.streamed, w)));
                self.streamed = whole.len();
            }
            let rest: Vec<Row> = view::written(t, w).into_iter().skip(had(t, self.streamed, w)).collect();
            self.unfinished = rest.clone();
            let most = (self.term.h / 2).max(2);
            let skip = rest.len().saturating_sub(most);
            live.extend(rest.into_iter().skip(skip));
        }
        let t = now();
        let look = match a.state {
            _ if !self.goose.here || w < 40 => None,
            // Where nothing arrives by itself she has nothing to go by.
            State::Working if a.looked.is_none() => {
                Some(goose::at_work(t, a.last, a.pulse, a.partial.is_some(), self.goose.honk, a.yarn))
            }
            _ if t < self.goose.honk => Some(goose::at_work(t, t, 0, false, self.goose.honk, a.yarn)),
            _ if t < self.goose.flourish => Some(goose::flourish(t, self.goose.flourish, a.yarn)),
            _ => None,
        };
        live.push(Row::new());
        self.goose.next = look.as_ref().and_then(|l| l.next);
        // Here he may be reading, so they wait much longer. Never while something works or asks.
        let (idle, yarn, who) = (!a.busy() && a.ask.is_none() && look.is_none(), a.yarn, a.who.clone());
        if idle {
            if let Some(dogs) = self.company(600_000, yarn) {
                live.extend(dogs);
            }
        }
        let Some(a) = self.m.get(&who) else { return };
        live.extend(view::now_rows(&self.m, a, w, self.term.h / 3, look.map(|l| l.rows)));
        if self.winds() && (a.busy() || !a.pending.is_empty()) {
            live.push(Row::new());
        }
        // Counted as they will stand on the screen.
        let after = lines.split_off(asks.as_ref().map_or(0, |a| a.1));
        let within = |rows: Vec<Row>| rows.into_iter().flat_map(|r| crate::text::within(r, w)).collect::<Vec<Row>>();
        let (mut lines, after) = (within(lines), within(after));
        if let Some((q, _)) = asks {
            self.stands = Some((q, 0));
        }
        let printed = after.len();
        lines.extend(after);
        let above = live.len();
        self.rises(printed, above);
        self.settle_hint();
        let (mut bottom, mut cur) = self.bottom();
        self.rises(0, above + bottom.len());
        if self.hint != self.intent(false).1 {
            // These very rows push the question off, so they must say so.
            self.settle_hint();
            (bottom, cur) = self.bottom();
        }
        live.extend(bottom.iter().cloned());
        let over = live.len().saturating_sub(self.term.h.saturating_sub(1));
        live.drain(..over);
        let at = (live.len().saturating_sub(bottom.len()) + cur.0, cur.1);
        self.term.print(&lines, &live, at);
    }
}

/// What wrapping does not change.
fn letters(l: &view::Line) -> usize {
    l.row.iter().flat_map(|x| x.1.chars()).filter(|c| !c.is_whitespace()).count()
}

/// How many rows the first part of an answer takes at this width.
fn had(text: &str, part: usize, w: usize) -> usize {
    text.get(..part).filter(|t| !t.is_empty()).map_or(0, |t| view::written(t, w).len())
}

/// The model he is naming after `/with`, as far as it is typed, and all that stands before it.
fn naming(line: &str) -> Option<(&str, &str)> {
    let names = line.strip_prefix("/with ").filter(|n| !n.contains(char::is_whitespace))?;
    let part = names.rsplit(',').next().unwrap_or("");
    Some((&line[..line.len() - part.len()], part))
}

/// What of a line chooses from a list.
fn choice(line: &str) -> &str {
    naming(line).map_or_else(|| line.split_once(' ').map_or("", |l| l.1), |n| n.1)
}

fn unseen(provider: &str) -> String {
    format!("{provider} has not seen this thread and is sent all of it.")
}

/// The open question of an assignment with every word of it.
fn whole(a: &Agent) -> Option<String> {
    a.ask.as_ref().map(|q| format!("{} {q:?}", a.who))
}

/// She stands on the left, the words on the right.
fn beside(mut goose: Vec<Row>, words: Vec<Row>) -> Vec<Row> {
    goose.iter_mut().for_each(|row| row.truncate(goose::WIDE + 1));
    view::columns(goose, words, goose::WIDE + 3)
}

/// Where in each row the words stand that he looked for, also where they go on in the next row.
fn sought(rows: &[&view::Line], words: &str) -> Vec<Vec<std::ops::Range<usize>>> {
    let small = |l: &&view::Line| {
        let text: String = l.row.iter().map(|x| x.1.as_str()).collect();
        // A few letters change their length with their size. Then the places would not agree.
        Some(text.to_lowercase()).filter(|s| s.len() == text.len()).unwrap_or_default()
    };
    let texts: Vec<String> = rows.iter().map(small).collect();
    let mut hits: Vec<Vec<_>> =
        texts.iter().map(|t| t.match_indices(words).map(|(i, _)| i..i + words.len()).collect()).collect();
    for (n, pair) in texts.windows(2).enumerate() {
        let (above, below) = (pair[0].trim_end(), pair[1].trim_start());
        for (i, _) in words.match_indices(' ') {
            let (start, rest) = (&words[..i], &words[i + 1..]);
            if !start.is_empty() && !rest.is_empty() && above.ends_with(start) && below.starts_with(rest) {
                let at = pair[1].len() - below.len();
                hits[n].push(above.len() - start.len()..above.len());
                hits[n + 1].push(at..at + rest.len());
            }
        }
    }
    hits
}

/// The words he looked for, bold and underlined.
fn found(row: Row, hits: &[std::ops::Range<usize>]) -> Row {
    let (mut out, mut at) = (Row::new(), 0);
    for (s, t) in row {
        for c in t.chars() {
            let s = if hits.iter().any(|h| h.contains(&at)) { S::Found } else { s };
            at += c.len_utf8();
            match out.last_mut() {
                Some((ls, lt)) if *ls == s => lt.push(c),
                _ => out.push((s, c.into())),
            }
        }
    }
    out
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

fn copy(text: &str) -> String {
    use std::io::Write;
    let far = std::env::var_os("SSH_CONNECTION").is_some();
    if !far {
        for tool in ["pbcopy", "wl-copy"] {
            let child = std::process::Command::new(tool)
                .stdin(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();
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
