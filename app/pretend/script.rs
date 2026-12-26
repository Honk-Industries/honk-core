//! The pretend morning: seven assignments, one of them with helpers. All of it is invented.

use crate::engine::Pretend;
use crate::talk::{self, Step};
use skein_app::event::{Act, Ask, Cost, Did, Ev, Event, Kind, Ms, Sent};
use skein_app::view;

const S: Ms = 1000;
const M: Ms = 60 * S;
pub const HEAD_START: Ms = 180 * M;

/// One agent's tape. Straight-line code writes on it; the owner's acts bend it from the moment
/// they happen, never before.
struct Tape<'a> {
    w: &'a Pretend,
    who: String,
    t: Ms,
    /// The current piece of work began here. Only a later stop can end it.
    turn: Ms,
    /// What the owner has said up to here was delivered.
    heard: Ms,
    over: bool,
    /// The step under way was cut short to read what the owner said.
    cut: bool,
    /// Answers are paid for one by one.
    paid: bool,
    rng: u64,
    n: usize,
    out: Vec<Event>,
}

/// An act aimed at an agent also reaches the agents below it.
fn reaches(target: &str, who: &str) -> bool {
    who == target || who.strip_prefix(target).is_some_and(|r| r.starts_with('/'))
}

impl<'a> Tape<'a> {
    fn new(w: &'a Pretend, who: &str, t: Ms) -> Self {
        let rng = who.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) | 1;
        Self {
            w,
            who: who.to_string(),
            t,
            turn: t,
            heard: t,
            over: false,
            cut: false,
            paid: false,
            rng,
            n: 0,
            out: Vec::new(),
        }
    }

    fn rand(&mut self, lo: u64, hi: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        lo + self.rng % (hi - lo + 1)
    }

    fn stop_at(&self) -> Option<Ms> {
        let hit = |d: &&Did| d.at > self.turn && matches!(&d.act, Act::Stop { who } if reaches(who, &self.who));
        self.w.did.iter().find(hit).map(|d| d.at)
    }

    fn end_if_stopped(&mut self, until: Ms) {
        if let Some(at) = self.stop_at().filter(|&at| at <= until && !self.over) {
            self.t = at;
            self.push(Ev::Stopped("you stopped it".into()));
            self.over = true;
        }
    }

    fn push(&mut self, ev: Ev) {
        self.out.push(Event { at: self.t, who: self.who.clone(), ev });
    }

    fn put(&mut self, ev: Ev) {
        self.end_if_stopped(self.t);
        if !self.over {
            self.push(ev);
        }
    }

    fn wait(&mut self, ms: Ms) {
        if !self.over {
            self.end_if_stopped(self.t + ms);
        }
        if !self.over {
            let hurry = |d: &&Did| {
                d.at > self.t && d.at <= self.t + ms && matches!(&d.act, Act::Hurry { who } if *who == self.who)
            };
            match self.w.did.iter().find(hurry).map(|d| d.at) {
                Some(at) => {
                    self.t = at;
                    self.cut = true;
                }
                None => self.t += ms,
            }
        }
    }

    /// Words from the owner that are due now. `idle` also delivers what waited for the end.
    fn listen(&mut self, idle: bool) -> Vec<String> {
        if self.over && !idle {
            return Vec::new();
        }
        let gone = |id: &str| self.w.did.iter().any(|d| matches!(&d.act, Act::Untell { id: x } if x == id));
        let due: Vec<(String, String)> = self
            .w
            .did
            .iter()
            .filter(|d| d.at <= self.t && !gone(&d.id))
            .filter_map(|d| match &d.act {
                Act::Tell { who, text, after, .. } if *who == self.who && (idle || !after) => {
                    Some((d.id.clone(), text.clone()))
                }
                _ => None,
            })
            .filter(|(id, _)| !self.out.iter().any(|e| matches!(&e.ev, Ev::Heard { id: x, .. } if x == id)))
            .collect();
        for (id, text) in &due {
            self.push(Ev::Heard { id: id.clone(), text: text.clone(), lead: false });
        }
        if !due.is_empty() {
            self.heard = self.t;
        }
        due.into_iter().map(|d| d.1).collect()
    }

    fn think(&mut self, cost: Cost, tin: u64, cached: u64, tout: u64) {
        if !self.listen(false).is_empty() {
            self.say("Understood. I take that into account from this step on.");
        }
        let id = self.request(!matches!(cost, Cost::NotMetered));
        let ms = self.rand(1500, 4200);
        self.wait(ms);
        self.put(Ev::Reply { id, cost, tin: Some(tin), cached: Some(cached), written: None, tout: Some(tout) });
    }

    fn cost(&mut self) -> Cost {
        if self.paid {
            Cost::Settled(self.rand(400_000, 2_800_000))
        } else {
            Cost::NotMetered
        }
    }

    /// One request that leads to a step.
    fn step_cost(&mut self) {
        let cost = self.cost();
        let id = self.request(self.paid);
        let ms = self.rand(900, 2600);
        self.wait(ms);
        self.put(Ev::Reply { id, cost, tin: Some(21_000), cached: Some(19_500), written: None, tout: Some(120) });
    }

    /// The folder is still being read for the first time. What follows is known after that.
    fn reading(&mut self) {
        self.put(Ev::Tool { id: format!("{}#folder", self.who), verb: "reading".into(), arg: "this folder".into() });
    }

    fn request(&mut self, owed: bool) -> String {
        let id = format!("{}#{}", self.who, self.out.len());
        self.put(Ev::Request { id: id.clone(), owed });
        id
    }

    fn say(&mut self, text: &str) {
        self.put(Ev::Text(text.to_string()));
    }

    /// The reply appears as it is written, then counts once it is complete.
    fn stream(&mut self, cost: Cost, text: &str) {
        let id = self.request(cost != Cost::NotMetered);
        self.cut = false;
        self.wait(1100);
        let words: Vec<&str> = text.split_inclusive(' ').collect();
        let mut sofar = String::new();
        for chunk in words.chunks(4) {
            sofar += &chunk.concat();
            if self.cut {
                // Cut off: what it cost is not known, unless nothing is charged for it.
                let cost = if cost == Cost::NotMetered { cost } else { Cost::Unknown };
                self.put(Ev::Reply { id, cost, tin: Some(0), cached: Some(0), written: None, tout: Some(0) });
                return;
            }
            self.put(Ev::Partial(sofar.clone()));
            self.wait(70);
        }
        self.put(Ev::Reply {
            id,
            cost,
            tin: Some(18_400),
            cached: Some(17_900),
            written: None,
            tout: Some(words.len() as u64 * 4 / 3),
        });
        self.put(Ev::Text(text.to_string()));
    }

    fn look(&mut self, found: &talk::Found) {
        if !found.command.is_empty() {
            self.tool("ran", &found.command, 900, (&found.result, true), &found.output, 0);
        }
        for (place, text) in &found.reads {
            let result = if found.command.is_empty() {
                found.result.clone()
            } else {
                view::plural(text.lines().count(), "line")
            };
            self.tool("read", place, if found.command.is_empty() { 300 } else { 40 }, (&result, true), text, 0);
        }
    }

    /// `end`: how it ended, and whether that is good.
    fn tool(&mut self, verb: &str, arg: &str, ms: Ms, (end, ok): (&str, bool), out: &str, cut: u64) {
        self.n += 1;
        let id = format!("{}#{}", self.who, self.n);
        self.put(Ev::Tool { id: id.clone(), verb: verb.into(), arg: arg.into() });
        self.cut = false;
        let began = self.t;
        self.wait(ms);
        if self.cut {
            let ms = self.t - began;
            return self.put(Ev::ToolEnd {
                used: None,
                id,
                end: "stopped for your message".into(),
                ok: false,
                out: Vec::new(),
                cut: 0,
                ms,
            });
        }
        let out = if out.is_empty() { Vec::new() } else { out.lines().map(str::to_string).collect() };
        self.put(Ev::ToolEnd { id, end: end.into(), ok, out, cut, ms, used: None });
    }

    /// `None` while the owner has not chosen. Words are delivered and leave the question open,
    /// except where words are all that is needed.
    fn ask(&mut self, ask: Ask) -> Option<usize> {
        self.put(Ev::Ask(ask.clone()));
        if self.over {
            return None;
        }
        let (w, asked) = (self.w, self.t);
        for d in w.did.iter().filter(|d| d.at >= asked) {
            let Act::Answer { id, pick, words } = &d.act else { continue };
            if *id != ask.id {
                continue;
            }
            self.wait(d.at - self.t);
            if self.over {
                return None;
            }
            match pick.filter(|p| *p < ask.choices.len()) {
                Some(p) => {
                    let (name, effect) = &ask.choices[p];
                    let granted = (ask.kind == Kind::Reach && p == 0).then(|| effect.clone());
                    self.put(Ev::Answered { id: ask.id.clone(), text: name.clone(), granted });
                    return Some(p);
                }
                None => {
                    self.push(Ev::Heard { id: d.id.clone(), text: words.clone(), lead: false });
                    if ask.kind != Kind::Choice {
                        self.wait(900);
                        self.say("Noted, and I will keep it in mind. It does not decide the question: that takes one of the numbers.");
                    } else {
                        self.put(Ev::Answered { id: ask.id.clone(), text: "in your own words".into(), granted: None });
                        return Some(usize::MAX);
                    }
                }
            }
        }
        // Still open. A stop is the only thing that can come next.
        self.end_if_stopped(Ms::MAX);
        if self.over {
            let why = "its assignment was stopped".to_string();
            self.push(Ev::Withdrawn { id: ask.id, why });
        }
        None
    }

    fn next_word(&self) -> Option<Ms> {
        let told = self.w.did.iter().filter(|d| match &d.act {
            Act::Tell { who, .. } => {
                let gone = self.w.did.iter().any(|x| matches!(&x.act, Act::Untell { id } if *id == d.id));
                let heard = self.out.iter().any(|e| matches!(&e.ev, Ev::Heard { id, .. } if *id == d.id));
                *who == self.who && !gone && !heard
            }
            Act::Again { who } => reaches(who, &self.who) && d.at > self.t,
            _ => false,
        });
        told.map(|d| d.at.max(self.t)).min()
    }

    /// Anything said to an agent that has finished starts another turn.
    fn converse(mut self) -> Vec<Event> {
        while let Some(at) = self.next_word() {
            self.t = at.max(self.t) + 150;
            self.turn = self.t;
            self.over = false;
            self.push(Ev::Turn);
            let words = self.listen(true).join(" ");
            let who = self.who.clone();
            let mine = |d: &&Did| d.at <= self.t && matches!(&d.act, Act::Route { who: w, .. } if *w == who);
            if let Some(Act::Route { route, .. }) = self.w.did.iter().rev().find(mine).map(|d| &d.act) {
                self.paid = route.contains("paid");
            }
            if words.is_empty() {
                self.say("Going on from where it ended. Nothing that ran before is repeated.");
                self.put(Ev::Done);
                continue;
            }
            let Some(found) = talk::look(&words) else {
                self.reading();
                return self.out;
            };
            self.step_cost();
            self.look(&found);
            if !self.listen(false).is_empty() {
                self.say("I have read that too.");
            }
            let cost = self.cost();
            self.stream(cost, &found.answer);
            self.put(Ev::Done);
        }
        self.out
    }
}

/// What the long conversation says it has read: the repository as it was when this was written, which
/// `tests/check.py` takes out of Git. So its references do not go stale with every change.
fn as_written(place: &str) -> String {
    let (path, lines) = place.split_once(':').unwrap_or((place, ""));
    let folder = std::env::var_os("SKEIN_PRETEND_FILES").map(std::path::PathBuf::from).unwrap_or_default();
    let Ok(text) = std::fs::read_to_string(folder.join(path)) else { return String::new() };
    match lines.split_once('-').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))) {
        Some((a, b)) => text.lines().take(b).skip(a - 1).collect::<Vec<_>>().join("\n"),
        None => text.to_string(),
    }
}

fn open(title: &str, role: &str, route: &str, reach: &str) -> Ev {
    Ev::Open {
        title: title.into(),
        role: role.into(),
        route: route.into(),
        reach: reach.into(),
        lead: false,
        timed: true,
    }
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

pub fn play(w: &Pretend) -> Vec<Event> {
    let mut out = Vec::new();
    out.extend(mock_flake(w));
    out.extend(exec_limit(w, w.t0 + 5 * M, false));
    out.extend(nas_scrub(w));
    out.extend(photo_copy(w));
    out.extend(index_notes(w));
    out.extend(release_notes(w));
    out.extend(heat_pumps(w));
    for d in &w.did {
        if let Act::Start { name, text, .. } = &d.act {
            out.extend(fresh(w, name, text, d.at));
        }
        if let Act::Route { who, route } = &d.act {
            out.push(Event { at: d.at, who: who.clone(), ev: Ev::Route(route.clone()) });
        }
        if let Act::Tell { who, text, after, .. } = &d.act {
            let ev = Ev::Queued { id: d.id.clone(), text: text.clone(), after: *after };
            out.push(Event { at: d.at, who: who.clone(), ev });
        }
    }
    out
}

const PLAN: &str = "gpt-6-luna, your ChatGPT plan";
const PAID: &str = "deepseek-v4.1-flash, paid per request";
/// The routes a role allows. Nothing outside this list can be chosen.
pub const ROUTES: [&str; 3] = [PAID, PLAN, "gpt-6.3-astra, your ChatGPT plan"];

/// Three hours about one defect. `play` closes the pauses and shows the owner typing.
pub fn exec_limit(w: &Pretend, begin: Ms, play: bool) -> Vec<Event> {
    let mut t = Tape::new(w, "exec-limit", begin);
    t.paid = true;
    let type_out = |t: &mut Tape, words: &str| {
        if play {
            let all: Vec<char> = words.chars().collect();
            for i in 1..=all.len() {
                t.put(Ev::Draft(all[..i].iter().collect()));
                t.wait(26);
            }
            t.wait(500);
            t.put(Ev::Draft(String::new()));
        }
    };
    for (i, turn) in talk::afternoon().iter().enumerate() {
        if play {
            t.wait(if i == 0 { 600 } else { 2600 });
        } else {
            t.t = t.t.max(begin + turn.minute * M);
        }
        if i == 0 {
            t.put(open(&turn.words, "look", PAID, "~/Code/skein, read only · no network"));
            t.put(Ev::Turn);
        } else {
            type_out(&mut t, &turn.words);
            t.turn = t.t;
            t.put(Ev::Turn);
            t.put(Ev::Heard { id: format!("said-{i}"), text: turn.words.clone(), lead: false });
        }
        let mut held = false;
        for step in &turn.steps {
            match step {
                Step::Read(path, result) => {
                    if !held {
                        t.step_cost();
                    }
                    held = true;
                    t.tool("read", path, 40, (result, true), &as_written(path), 0);
                }
                Step::Ran(cmd, result, ms, out) => {
                    t.step_cost();
                    held = false;
                    t.tool("ran", cmd, *ms, (result, true), out, 0);
                }
                Step::Steer(words) => {
                    t.step_cost();
                    type_out(&mut t, words);
                    t.put(Ev::Heard { id: format!("steer-{i}"), text: words.clone(), lead: false });
                }
                Step::Stop(words) => {
                    t.n += 1;
                    let id = format!("exec-limit#{}", t.n);
                    t.put(Ev::Tool { id: id.clone(), verb: "ran".into(), arg: "rg -n 'limit' src tests bench".into() });
                    type_out(&mut t, words);
                    t.wait(400);
                    t.put(Ev::ToolEnd {
                        used: None,
                        id,
                        end: "stopped for your message".into(),
                        ok: false,
                        out: Vec::new(),
                        cut: 0,
                        ms: 1400,
                    });
                    t.put(Ev::Heard { id: format!("stop-{i}"), text: words.clone(), lead: false });
                    held = false;
                }
                Step::Route(route) => {
                    t.paid = route.contains("paid");
                    t.put(Ev::Route(route.clone()));
                }
                Step::Say(text) => {
                    let cost = t.cost();
                    t.stream(cost, text);
                }
            }
        }
        t.put(Ev::Done);
    }
    if play {
        return t.out;
    }
    t.converse()
}

fn mock_flake(w: &Pretend) -> Vec<Event> {
    let mut t = Tape::new(w, "mock-flake", w.t0 + 4 * M);
    t.put(open(
        "The Phase 1 mock server fails about one run in thirteen. Find out why and fix it.",
        "dev",
        PLAN,
        "~/Code/skein, can write there · no network",
    ));
    t.put(Ev::Turn);
    t.think(Cost::NotMetered, 3_100, 0, 88);
    t.tool("ran", "cargo test --test b3_b5_invariants", 48_200, ("exit 101", false), "running 22 tests\ntest test_b3_concurrent_cap ... FAILED\n\nfailures:\n    mock server: read: Resource temporarily unavailable (os error 35)\n\ntest result: FAILED. 21 passed; 1 failed", 0);
    t.think(Cost::NotMetered, 5_900, 3_000, 140);
    t.tool("read", "tests/b3_b5_invariants.rs", 20, ("ok, 2,628 lines", true), "", 61_300);
    t.say("Accepted sockets **inherit** the listener's non-blocking mode on macOS, so a read that arrives before the request fails with error 35. The Phase 2A copy of this mock already sets it back; this one never did.");
    t.tool("edited", "tests/b3_b5_invariants.rs", 15, ("+1 \u{2212}0", true), "@@ fn serve(listener: TcpListener)\n     let (mut s, _) = listener.accept()?;\n+    s.set_nonblocking(false)?;\n     let mut buf = [0u8; 4096];", 0);
    t.think(Cost::NotMetered, 7_300, 5_800, 61);
    t.tool(
        "ran",
        "for i in $(seq 120); do cargo test --test b3_b5_invariants; done",
        14 * M,
        ("exit 0", true),
        "120 of 120 runs passed",
        214_000,
    );
    t.stream(Cost::NotMetered, "Fixed, one line. Accepted sockets kept the listener's non-blocking mode, so an early read failed.\n\n- Before: 9 of 120 runs failed.\n- After: 0 of 120.\n\nThe same line already existed in the Phase 2A copy of the mock. Two copies of one test server is the real fault; I left that alone because you did not ask for it.");
    t.wait(2 * S);
    t.put(Ev::Done);
    t.converse()
}

fn nas_scrub(w: &Pretend) -> Vec<Event> {
    let mut t = Tape::new(w, "nas-scrub", w.t0 + 9 * M);
    t.put(open(
        "Why is the scrub on the NAS so slow this month? Only look, change nothing.",
        "host",
        PLAN,
        "lando2 over ssh, read only",
    ));
    t.put(Ev::Turn);
    t.think(Cost::NotMetered, 2_200, 0, 54);
    t.tool("ran", "zpool status -v zroot", 900, ("exit 0", true), "  scan: scrub in progress since Sun Dec 20 03:00:01 2026\n        1.92T scanned at 31.4M/s, 1.71T issued at 28.0M/s, 3.60T total\nerrors: No known data errors", 0);
    t.think(Cost::NotMetered, 2_900, 2_100, 92);
    t.put(Ev::Refused {
        what: "ssh lando2 sudo smartctl -a /dev/ada1".into(),
        why: "Outside the view: the assignment may only look, and only without root.".into(),
    });
    t.tool(
        "ran",
        "iostat -x -w 10 -c 30",
        5 * M,
        ("exit 0", true),
        "ada0  r/s 212  ms/r 4.1\nada1  r/s 209  ms/r 61.7\nada2  r/s 215  ms/r 4.0",
        9_100,
    );
    t.stream(Cost::NotMetered, "One disk is slow. `ada1` takes about 62 ms per read; its two neighbours take 4. A scrub waits for the slowest disk, which explains 28 MB/s.\n\nI have **not** shown that the disk is failing. The kernel log has no errors for it, and I could not read its SMART data without root. To settle it, run this there yourself:\n\n```\nsudo smartctl -a /dev/ada1\n```");
    t.put(Ev::Done);
    t.converse()
}

fn photo_copy(w: &Pretend) -> Vec<Event> {
    let mut t = Tape::new(w, "photo-copy", w.t0 + 40 * M);
    t.put(open(
        "Copy this year's photos to the NAS and tell me what was already there.",
        "host",
        PLAN,
        "~/Pictures, read only · lando2:/tank/photos, can write",
    ));
    t.put(Ev::Turn);
    t.think(Cost::NotMetered, 1_900, 0, 71);
    t.tool(
        "ran",
        "rsync -an --itemize-changes ~/Pictures/2026/ lando2:/tank/photos/2026/",
        21_000,
        ("exit 0", true),
        "1,204 files to copy, 8,911 already there",
        0,
    );
    let id = "photo-copy#push".to_string();
    t.put(Ev::Tool {
        id: id.clone(),
        verb: "ran".into(),
        arg: "rsync -a ~/Pictures/2026/ lando2:/tank/photos/2026/".into(),
    });
    t.wait(11 * M);
    t.put(Ev::ToolEnd {
        used: None,
        id,
        end: "outcome unknown".into(),
        ok: false,
        out: vec!["no receipt: the connection was lost when this Mac went to sleep".into()],
        cut: 0,
        ms: 11 * M,
    });
    let picked = t.ask(Ask {
        id: "photo-copy/receipt".into(),
        kind: Kind::Unknown,
        title: "I lost the connection. Did the photo copy finish?".into(),
        facts: pairs(&[
            ("What ran", "rsync -a ~/Pictures/2026/ lando2:/tank/photos/2026/"),
            ("What is known", "It started and ran for 11 minutes. Then this Mac went to sleep and the connection was lost. No receipt came back, so some, all or none of the last files may have arrived."),
            ("If it is run again", "rsync compares first and copies only what is missing, so a second run should be harmless. Skein still does not repeat it by itself."),
        ]),
        choices: pairs(&[
            ("Run it again", "Starts the same command once more. The first run stays recorded as unknown."),
            ("It finished", "Records your word for it, marked as yours and not as a receipt."),
            ("It did not finish", "Records your word for it. Nothing is run."),
        ]),
        waits: "Other outside actions of photo-copy wait. All other assignments go on.".into(),
    });
    match picked {
        Some(0) => {
            t.tool(
                "ran",
                "rsync -a ~/Pictures/2026/ lando2:/tank/photos/2026/",
                9_000,
                ("exit 0", true),
                "61 files copied, 10,054 already there",
                0,
            );
            t.stream(Cost::NotMetered, "All of this year's photos are on the NAS: 10,115 files. 8,911 were already there this morning. The interrupted run had copied 1,143, and the second run brought the last 61.");
            t.put(Ev::Done);
        }
        Some(p) if p < 3 => {
            t.stream(Cost::NotMetered, "Recorded as your word. I ran nothing else, so I cannot say how many files arrived. 8,911 of 10,115 were there before the copy began.");
            t.put(Ev::Done);
        }
        _ => {}
    }
    t.converse()
}

fn index_notes(w: &Pretend) -> Vec<Event> {
    let mut t = Tape::new(w, "index-notes", w.t0 + 60 * M);
    t.put(open(
        "Make an index of the reverse engineering notes, one line per file.",
        "look",
        PLAN,
        "~/wiki, read only · no network",
    ));
    t.put(Ev::Turn);
    t.think(Cost::NotMetered, 2_000, 0, 60);
    t.tool("ran", "fd -e md . raw", 130, ("exit 0", true), "212 files", 0);
    for i in 0..9 {
        t.tool("read", &format!("raw/notes-{:03}.md and 11 more", i * 12 + 1), 300, ("ok", true), "", 0);
        t.think(Cost::NotMetered, 9_000 + i * 6_000, 8_000 + i * 6_000, 410);
        t.wait(65 * S);
    }
    t.put(Ev::Failed {
        why: "Your plan reached its limit. The index of 108 of 212 files is kept.".into(),
        way: "Go on later with /retry, or choose another model with /model.".into(),
    });
    t.over = true;
    t.converse()
}

fn release_notes(w: &Pretend) -> Vec<Event> {
    let mut t = Tape::new(w, "release-notes", w.t0 + 95 * M);
    t.put(open(
        "Write the notes for 0.2 from the commits since 0.1, then publish the release.",
        "dev",
        PLAN,
        "~/Code/skein, can write there · no network",
    ));
    t.put(Ev::Turn);
    t.think(Cost::NotMetered, 2_700, 0, 45);
    t.tool("ran", "git log --oneline v0.1..HEAD", 60, ("exit 0", true), "41 commits", 0);
    t.think(Cost::NotMetered, 6_100, 2_600, 940);
    t.tool(
        "edited",
        "notes/0.2.md",
        12,
        ("+38 \u{2212}0", true),
        "+# Skein 0.2\n+\n+Skein can now answer questions about a folder ...\n+(38 lines)",
        0,
    );
    t.wait(21 * M);
    let picked = t.ask(Ask {
        id: "release-notes/publish".into(),
        kind: Kind::Reach,
        title: "May I publish release 0.2 on GitHub?".into(),
        facts: pairs(&[
            ("It can now", "read and write ~/Code/skein. It has no network."),
            ("It wants", "network access to api.github.com and uploads.github.com, signed in as you."),
            ("To do", "push the tag v0.2 and create one public release with the text of notes/0.2.md and two files."),
            ("Cannot be undone", "People who watch the repository get a message at once. The release can be deleted later; the message cannot."),
        ]),
        choices: pairs(&[
            ("Yes, for this release", "Reaches those two addresses until release-notes ends. Withdrawn then, or when you stop it."),
            ("No", "The notes stay in notes/0.2.md and nothing is published."),
        ]),
        waits: "Only the publishing waits. The notes are written.".into(),
    });
    match picked {
        Some(0) => {
            t.tool("ran", "git push origin v0.2", 1_900, ("exit 0", true), " * [new tag]  v0.2 -> v0.2", 0);
            t.tool(
                "ran",
                "gh release create v0.2 --notes-file notes/0.2.md dist/*",
                4_200,
                ("exit 0", true),
                "https://github.com/honk-industries/skein/releases/tag/v0.2",
                0,
            );
            t.stream(
                Cost::NotMetered,
                "Release 0.2 is published, with two files. The network access ended with this step.",
            );
            t.put(Ev::Done);
        }
        Some(_) => {
            t.stream(Cost::NotMetered, "Not published. The notes are in `notes/0.2.md`.");
            t.put(Ev::Done);
        }
        None => {}
    }
    t.converse()
}

/// What makes one helper's day different.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Fine,
    Fails,
    Asks,
    LosesReply,
}

/// Name, task, where it looks, what it answers.
const HOUSE: [(&str, &str, &str, &str, Fate); 7] = [
    (
        "quotes",
        "Collect published quotes for this house size from installers in the county, with what they leave out.",
        "installers' price lists",
        "Four of five published quotes lie between $17,500 and $21,000 before rebates. None includes electrical work.",
        Fate::Fine,
    ),
    (
        "state-rebate",
        "Find the state rebate and its conditions.",
        "state energy office, 2026 rules",
        "The state pays up to $4,000 for a cold-climate model, after the work is done.",
        Fate::Fine,
    ),
    (
        "utility-rebate",
        "Find the utility's rebate, and whether it can be combined with the state's.",
        "the utility's rebate page",
        "The utility pays $1,500, but only through its listed installers.",
        Fate::Asks,
    ),
    (
        "contract-traps",
        "Find what quotes commonly leave out, from complaints to the consumer agency.",
        "consumer agency complaints",
        "",
        Fate::Fails,
    ),
    (
        "cold-weather",
        "Find independent field measurements at 5 F and below. Not the makers' own figures.",
        "national lab field study 2025",
        "In 23 measured homes, cold-climate units held 68 F down to -2 F.",
        Fate::LosesReply,
    ),
    (
        "running-cost",
        "Compare a winter's running cost with the gas boiler at today's tariffs.",
        "power and gas tariffs",
        "At 24.1 cents per kWh gas is cheaper below 30 F. On the winter heating rate of 15.8 cents the heat pump is.",
        Fate::Fine,
    ),
    (
        "town-code",
        "Read the town's rules on where outdoor units may stand and how loud they may be.",
        "town code, chapters 9 and 17",
        "Ten feet from the side boundary, and 50 dB there after ten in the evening.",
        Fate::Fine,
    ),
];

/// Plays one helper. Returns its events, how it ended and when, if it did.
fn helper(w: &Pretend, lead: &Tape, i: usize) -> (Vec<Event>, Sent, Option<Ms>) {
    let (name, task, source, says, fate) = HOUSE[i];
    let mut t = Tape::new(w, &format!("{}/{name}", lead.who), lead.t + 300 * i as Ms);
    // Two of them on the plan, for judgment.
    let paid = i % 3 != 2;
    let route = if paid { PAID } else { PLAN };
    t.put(Ev::Open {
        title: task.into(),
        role: "role research".into(),
        route: route.into(),
        reach: "public web pages".into(),
        lead: true,
        timed: true,
    });
    t.put(Ev::Turn);
    let mut open = false;
    for i in 0..t.rand(8, 12) {
        let cost = match (paid, fate, i) {
            (false, ..) => Cost::NotMetered,
            (_, Fate::LosesReply, 2) => Cost::Unknown,
            _ => Cost::Settled(t.rand(700_000, 3_900_000)),
        };
        let tout = t.rand(60, 400);
        t.think(cost, 2_400 + i * 3_800, if i == 0 { 0 } else { 2_200 + (i - 1) * 3_800 }, tout);
        if i == 2 && fate == Fate::Fails {
            t.tool("fetched", source, 3_000, ("refused, 403", false), "This page is only for members.", 0);
            t.put(Ev::Failed {
                why: "The only source it was given needs a membership. It found no other copy.".into(),
                way: String::new(),
            });
            t.over = true;
            break;
        }
        if i == 2 && fate == Fate::Asks {
            let picked = t.ask(Ask {
                id: format!("{}/postcode", t.who),
                kind: Kind::Reach,
                title: "May I give your street address to the utility's rebate checker?".into(),
                facts: pairs(&[
                    ("It can now", "read public web pages. It may not send anything about you."),
                    ("It wants", "to send your street address to rebates.utility.example, once."),
                    ("To learn", "whether the $1,500 rebate can be combined with the state's $4,000. The public page does not say."),
                    ("Cannot be undone", "The utility will have the address, and may keep it or write to you."),
                ]),
                choices: pairs(&[
                    ("Yes, this once", "Sends the street address to that one page, one time."),
                    ("No", "The helper reports the question as open."),
                ]),
                waits: "This helper waits, and its lead waits for it. The others go on.".into(),
            });
            match picked {
                Some(0) => t.tool(
                    "sent",
                    "street address to rebates.utility.example",
                    2_100,
                    ("ok", true),
                    "Can be combined: yes",
                    0,
                ),
                Some(_) => {}
                None => {
                    open = !t.over;
                    break;
                }
            }
        }
        let (wait, cut) = (t.rand(4, 38) * S, if i % 3 == 2 { t.rand(2, 60) * 1000 } else { 0 });
        t.tool("fetched", source, wait, ("ok", true), "", cut);
        let gap = t.rand(1, 14) * S;
        t.wait(gap);
    }
    if !t.over && !open {
        t.say(says);
        t.put(Ev::Done);
    }
    let state = match t.out.last().map(|e| &e.ev) {
        Some(Ev::Done) => "finished",
        Some(Ev::Failed { .. }) => "failed",
        _ => "stopped",
    };
    let settled = t.out.iter().filter_map(|e| match e.ev {
        Ev::Reply { cost: Cost::Settled(n), .. } => Some(n * 1000),
        _ => None,
    });
    let sent = Sent {
        sources: Vec::new(),
        wrong: Vec::new(),
        name: name.into(),
        task: task.into(),
        state: state.into(),
        why: (state != "finished")
            .then(|| if fate == Fate::Fails { "its source needs a membership" } else { "the user stopped it" }.into()),
        model: route.split(',').next().unwrap_or("").into(),
        requests: t.out.iter().filter(|e| matches!(e.ev, Ev::Request { .. })).count() as u64,
        cost: if paid { view::money(settled.sum()) } else { "on a plan".into() },
    };
    let end = (!open).then_some(t.t);
    (t.converse(), sent, end)
}

/// One call that sends seven helpers, and what is made of their answers. The lead waits for all.
fn heat_pumps(w: &Pretend) -> Vec<Event> {
    let mut lead = Tape::new(w, "heat-pumps", w.t0 + HEAD_START - 4 * M);
    lead.put(open("What would a heat pump really cost us in this house, and would it cope with January? Check the claims against each other.", "research", PAID, "public web pages · your folder ~/house, read only"));
    lead.put(Ev::Turn);
    lead.think(Cost::Settled(4_100_000), 1_800, 0, 1_350);
    lead.say("Seven parts of this can be looked up apart from each other, so I send a helper for each and compare what they bring.");
    let (id, began) = ("heat-pumps#helpers".to_string(), lead.t);
    let mut all: Vec<Sent> =
        HOUSE.iter().map(|h| Sent { name: h.0.into(), task: h.1.into(), ..Sent::default() }).collect();
    lead.put(Ev::Tool { id: id.clone(), verb: "sent".into(), arg: view::plural(all.len(), "helper") });
    lead.put(Ev::Sent { id: id.clone(), all: all.clone() });
    let (mut out, mut last) = (Vec::new(), Some(lead.t));
    for (i, one) in all.iter_mut().enumerate() {
        let (ev, sent, end) = helper(w, &lead, i);
        out.extend(ev);
        *one = sent;
        last = last.zip(end).map(|(a, b)| a.max(b));
    }
    let Some(last) = last else {
        // One of them waits for him, and so does everything after it.
        lead.end_if_stopped(Ms::MAX);
        out.extend(lead.converse());
        return out;
    };
    lead.wait(last.saturating_sub(lead.t));
    let good = all.iter().filter(|s| s.state == "finished").count();
    let text =
        HOUSE.iter().zip(&all).flat_map(|(h, s)| [format!("{}, {}", s.name, s.state), h.3.to_string(), String::new()]);
    let ms = lead.t - began;
    let end = match all.len() - good {
        0 => format!("{good} finished"),
        n => format!("{good} finished, {n} failed"),
    };
    lead.put(Ev::ToolEnd { id: id.clone(), end, ok: good == all.len(), out: text.collect(), cut: 0, ms, used: None });
    lead.put(Ev::Sent { id, all });
    lead.think(Cost::Settled(9_700_000), 41_000, 1_700, 700);
    lead.stream(Cost::Settled(7_200_000), "**Expect to pay $16,000 to $19,000 after the state rebate, and buy a cold-climate model.**\n\n\
        1. **Installation.** Quotes are $17,500 to $21,000, less $4,000 from the state. None includes electrical work.\n\
        2. **The coldest week.** A cold-climate model should manage: a field study of 23 homes held 68 F down to -2 F.\n\
        3. **Running costs.** Cheaper than gas only on the winter heating rate, which you must apply for.\n\
        4. **Place.** Ten feet from the side boundary, and quiet after ten in the evening.\n\n\
        Not settled: what contracts commonly leave out. That helper could not read its source.");
    lead.put(Ev::Done);
    out.extend(lead.converse());
    out
}

/// Something the owner started himself.
fn fresh(w: &Pretend, name: &str, text: &str, at: Ms) -> Vec<Event> {
    let mut t = Tape::new(w, name, at);
    t.put(open(text, "look", PLAN, "this folder, read only · no network"));
    t.put(Ev::Turn);
    let Some(found) = talk::look(text) else {
        t.reading();
        return t.out;
    };
    t.step_cost();
    t.look(&found);
    t.think(Cost::NotMetered, 2_300, 1_500, 77);
    t.stream(Cost::NotMetered, &found.answer);
    t.put(Ev::Done);
    t.converse()
}
