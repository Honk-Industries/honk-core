//! The pretend morning: seven assignments, one of them a swarm. All of it is invented.

use crate::engine::Pretend;
use crate::talk::{self, Step};
use skein_app::event::{Act, Ask, Back, Cost, Did, Ev, Event, Kind, Ms, Question};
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
                Act::Tell { who, text, after } if *who == self.who && (idle || !after) => {
                    Some((d.id.clone(), text.clone()))
                }
                _ => None,
            })
            .filter(|(id, _)| !self.out.iter().any(|e| matches!(&e.ev, Ev::Heard { id: x, .. } if x == id)))
            .collect();
        for (id, text) in &due {
            self.push(Ev::Heard { id: id.clone(), text: text.clone() });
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
        let hold = if matches!(cost, Cost::NotMetered) { 0 } else { 6_000_000 };
        let id = self.request(hold);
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
        let id = self.request(if self.paid { 6_000_000 } else { 0 });
        let ms = self.rand(900, 2600);
        self.wait(ms);
        self.put(Ev::Reply { id, cost, tin: Some(21_000), cached: Some(19_500), written: None, tout: Some(120) });
    }

    /// The folder is still being read for the first time. What follows is known after that.
    fn reading(&mut self) {
        self.put(Ev::Tool { id: format!("{}#folder", self.who), verb: "reading".into(), arg: "this folder".into() });
    }

    fn request(&mut self, hold: u64) -> String {
        let id = format!("{}#{}", self.who, self.out.len());
        self.put(Ev::Request { id: id.clone(), hold, owed: hold > 0 });
        id
    }

    fn say(&mut self, text: &str) {
        self.put(Ev::Text(text.to_string()));
    }

    /// The reply appears as it is written, then counts once it is complete.
    fn stream(&mut self, cost: Cost, text: &str) {
        let id = self.request(if cost == Cost::NotMetered { 0 } else { 6_000_000 });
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
                id,
                end: "stopped for your message".into(),
                ok: false,
                out: Vec::new(),
                cut: 0,
                ms,
            });
        }
        let out = if out.is_empty() { Vec::new() } else { out.lines().map(str::to_string).collect() };
        self.put(Ev::ToolEnd { id, end: end.into(), ok, out, cut, ms });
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
                    self.push(Ev::Heard { id: d.id.clone(), text: words.clone() });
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
        question: None,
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
        if let Act::Start { name, text } = &d.act {
            out.extend(fresh(w, name, text, d.at));
        }
        if let Act::Route { who, route } = &d.act {
            out.push(Event { at: d.at, who: who.clone(), ev: Ev::Route(route.clone()) });
        }
        if let Act::Tell { who, text, after } = &d.act {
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
            t.put(Ev::Heard { id: format!("said-{i}"), text: turn.words.clone() });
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
                    t.put(Ev::Heard { id: format!("steer-{i}"), text: words.clone() });
                }
                Step::Stop(words) => {
                    t.n += 1;
                    let id = format!("exec-limit#{}", t.n);
                    t.put(Ev::Tool { id: id.clone(), verb: "ran".into(), arg: "rg -n 'limit' src tests bench".into() });
                    type_out(&mut t, words);
                    t.wait(400);
                    t.put(Ev::ToolEnd {
                        id,
                        end: "stopped for your message".into(),
                        ok: false,
                        out: Vec::new(),
                        cut: 0,
                        ms: 1400,
                    });
                    t.put(Ev::Heard { id: format!("stop-{i}"), text: words.clone() });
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
    t.put(Ev::Check { cmd: "python3 scripts/check.py".into(), ok: true });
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
    t.put(Ev::Judged {
        what: "Used the kernel log and iostat instead of asking you for root.".into(),
        why: "They show the same latency. Root on another machine is outside this assignment.".into(),
        back: "nothing to undo, nothing was changed".into(),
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
    t.put(Ev::Judged {
        what: "Left out four commits that only change evidence files.".into(),
        why: "They change nothing a reader could notice.".into(),
        back: "they are listed at the end of notes/0.2.md, commented out".into(),
    });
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

/// Name, assignment, position in its question, source, what it says, doubt.
type Job = (&'static str, &'static str, usize, &'static str, &'static str, &'static str);

const HOUSE: [(&str, [&str; 3], [Job; 8]); 4] = [
    ("What does the installation cost here, after rebates?", ["$12,000 to 16,000", "$16,000 to 22,000", "more than $22,000"], [
        ("quotes-north", "Collect published quotes from installers north of the city", 1, "three installer price lists", "Four of five published quotes for a house this size lie between $17,500 and $21,000 before rebates.", ""),
        ("quotes-south", "Collect published quotes from installers south of the city", 1, "two installer price lists", "Quotes start at $16,800. None includes electrical work.", "Only two installers publish prices."),
        ("state-rebate", "Find the state rebate and its conditions", 0, "state energy office, 2026 rules", "The state pays up to $4,000 for a cold-climate model, after the work is done.", ""),
        ("utility-rebate", "Find the utility's rebate and its conditions", 0, "the utility's rebate page", "The utility pays $1,500, but only through its listed installers.", "The page does not say whether it can be combined with the state rebate."),
        ("tax-credit", "Check which federal tax credit still applies", 1, "IRS notice, December 2026", "I found no federal credit that applies to work finished in 2027.", ""),
        ("panel-upgrade", "Find out whether the electrical panel must be replaced", 1, "town electrical code", "A 100 amp panel is usually too small once a heat pump and an oven share it. A new one costs $2,500 to $4,000.", "I don't know the size of your panel."),
        ("duct-work", "Find the cost of adapting old ducts", 1, "contractor survey 2025", "Sealing and resizing ducts of this age costs $1,900 to $4,500.", ""),
        ("contract-traps", "Find what quotes commonly leave out", 2, "consumer agency complaints", "Removal of the old boiler and the oil tank is often missing from quotes and adds up to $3,000.", ""),
    ]),
    ("Would it get us through the coldest week without backup heat?", ["yes", "only a cold-climate model", "no"], [
        ("coldest-week", "Find the coldest week of the last ten years here", 1, "airport weather station", "The coldest week had a mean of 11 F and a low of -4 F.", ""),
        ("spec-sheets", "Compare rated output at 5 F across common models", 1, "manufacturers' cold-climate paper", "Cold-climate models keep 75 to 100 percent of their output at 5 F.", "The figures are the makers' own."),
        ("field-trials", "Find independent field measurements in cold climates", 1, "national lab field study 2025", "In 23 measured homes, cold-climate units held 68 F down to -2 F.", ""),
        ("installer-claims", "Check what installers promise about cold weather", 1, "manufacturers' cold-climate paper", "Three installers say no backup is needed, all with the same chart.", ""),
        ("trade-press", "See what the trade press concluded", 1, "manufacturers' cold-climate paper", "Two articles recommend cold-climate models and quote the makers.", ""),
        ("owners-forum", "Read reports from owners in this county", 2, "county owners' forum", "Five of nineteen owners used electric backup during the coldest nights.", "People with trouble write more often."),
        ("defrost-losses", "Estimate losses from defrosting", 1, "manufacturers' cold-climate paper", "Defrosting costs 3 to 7 percent in humid cold.", ""),
        ("house-heat-loss", "Estimate the heat loss of the house from its age and size", 1, "gas bills 2024 to 2026, in your folder", "The house needs about 38,000 BTU per hour at 5 F.", "An estimate from bills, not a measurement."),
    ]),
    ("What would it cost to run, next to the gas boiler?", ["cheaper than gas", "about the same", "more than gas"], [
        ("gas-rates", "Find the current gas price with all fees", 1, "gas utility tariff", "Gas costs $1.52 per therm with all fees.", ""),
        ("power-rates", "Find the current electricity price with all fees", 2, "power utility tariff", "Electricity costs 24.1 cents per kWh. At that price gas is cheaper below 30 F.", ""),
        ("rate-plans", "Look for a heat pump rate plan", 0, "power utility tariff", "There is a winter heating rate of 15.8 cents per kWh. With it a heat pump is cheaper.", "You have to apply for it."),
        ("seasonal-cop", "Find the measured seasonal efficiency", 0, "national lab field study 2025", "Measured seasonal efficiency was 2.6, not the 3.4 on the label.", ""),
        ("maintenance", "Compare yearly maintenance costs", 1, "consumer agency survey", "Yearly maintenance costs about the same for both.", ""),
        ("neighbours", "Find published bills from nearby owners", 0, "county owners' forum", "Seven owners report winter bills 10 to 25 percent lower.", "They report it themselves; their houses differ."),
        ("boiler-age", "Estimate what the old boiler wastes", 0, "gas bills 2024 to 2026, in your folder", "The bills fit a boiler running at about 76 percent.", ""),
        ("price-history", "See how both prices have moved", 1, "federal energy statistics", "Over ten years electricity rose 4.1 percent a year and gas 3.8.", ""),
    ]),
    ("Where may it stand, and how loud is it?", ["beside the house", "only behind the house", "not without a permit"], [
        ("noise-spec", "Find rated noise for common outdoor units", 0, "manufacturers' data sheets", "Units of this size are rated at 54 to 58 dB at full load.", ""),
        ("noise-tests", "Find independent noise measurements", 1, "independent lab test 2025", "Measured noise was 3 to 6 dB above the rating while defrosting.", ""),
        ("town-code", "Read the town's rules on outdoor equipment", 1, "town code, chapter 17", "Equipment must stand ten feet from the side boundary. Your side yard is eight feet wide.", ""),
        ("setbacks", "Check the zoning setbacks for this lot", 1, "town code, chapter 17", "The side setback is ten feet, the rear one fifteen.", ""),
        ("permits", "Find out which permits are needed", 2, "town building office", "An electrical and a mechanical permit are needed: $185 together, about two weeks.", ""),
        ("night-limit", "Find the noise limit at night", 1, "town code, chapter 9", "The limit at the boundary is 50 dB after ten in the evening.", ""),
        ("vibration", "See whether wall mounting causes trouble indoors", 0, "installer training manual", "Rubber mounts on a ground stand avoid nearly all vibration indoors.", ""),
        ("complaints", "Look for complaints to the town about units", 1, "town meeting minutes", "Three complaints since 2023, all about units in side yards.", ""),
    ]),
];

/// What makes one worker's day different.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Fine,
    Fails,
    GoesSilent,
    Asks,
    LosesReply,
}

struct Work<'a> {
    name: String,
    fate: Fate,
    back: Back,
    start: Ms,
    lead: &'a str,
}

/// Plays one worker. Returns its events, when its slot is free again, and when it is settled.
fn worker(w: &Pretend, j: &Work) -> (Vec<Event>, Ms, Ms) {
    let mut t = Tape::new(w, &format!("{}/{}", j.lead, j.name), j.start);
    let steps = t.rand(3, 9);
    let mut free = None;
    for i in 0..steps {
        let cost = match (j.fate, i) {
            (Fate::LosesReply, 2) => Cost::Unknown,
            _ => Cost::Settled(t.rand(700_000, 3_900_000)),
        };
        let tout = t.rand(60, 400);
        t.think(cost, 2_400 + i * 3_800, if i == 0 { 0 } else { 2_200 + (i - 1) * 3_800 }, tout);
        if i == 2 && j.fate == Fate::Fails {
            t.tool(
                "fetched",
                &format!("{} (page 1)", j.back.sources[0]),
                3_000,
                ("refused, 403", false),
                "This page is only for members.",
                0,
            );
            t.put(Ev::Failed {
                why: "The only source it was given needs a membership. It did not sign up and found no other copy."
                    .into(),
                way: "Try again, tell it where else to look, or leave it: the question has seven other workers.".into(),
            });
            t.over = true;
        }
        if i == 2 && j.fate == Fate::GoesSilent {
            t.put(Ev::Tool { id: format!("{}#hang", t.who), verb: "fetched".into(), arg: j.back.sources[0].clone() });
            t.end_if_stopped(Ms::MAX);
            let at = if t.over { t.t } else { Ms::MAX };
            return (t.converse(), at, at);
        }
        if i == 2 && j.fate == Fate::Asks {
            free = Some(t.t);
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
                    ("No", "The worker reports the question as open."),
                ]),
                waits: "Only this worker waits. The others and the lead go on.".into(),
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
                    let at = if t.over { t.t } else { Ms::MAX };
                    return (t.converse(), free.unwrap_or(at), at);
                }
            }
        }
        let src = j.back.sources[(i as usize) % j.back.sources.len()].clone();
        let (wait, cut) = (t.rand(4, 38) * S, if i % 3 == 2 { t.rand(2, 60) * 1000 } else { 0 });
        t.tool("fetched", &src, wait, ("ok", true), "", cut);
        let gap = t.rand(1, 14) * S;
        t.wait(gap);
    }
    if !t.over {
        t.put(Ev::Handed(j.back.clone()));
        t.put(Ev::Done);
    }
    let end = t.t;
    (t.converse(), free.unwrap_or(end), end)
}

struct Swarm<'a> {
    name: &'a str,
    title: &'a str,
    start: Ms,
    questions: Vec<Question>,
    jobs: Vec<(String, String, usize, Fate, Back)>,
    synthesis: String,
}

fn swarm(w: &Pretend, s: Swarm) -> Vec<Event> {
    let mut lead = Tape::new(w, s.name, s.start);
    lead.put(open(s.title, "research", PAID, "public web pages · your folder ~/house, read only"));
    lead.put(Ev::Limits { warn: 1_000_000_000, stop: 5_000_000_000 });
    lead.put(Ev::Turn);
    lead.think(Cost::Settled(4_100_000), 1_800, 0, 1_350);
    lead.put(Ev::Plan(s.questions));
    lead.say(&format!("I split this into questions and gave them to {} workers. Each hands back an answer, its sources and its doubts. I compare them before I answer.", s.jobs.len()));
    // The provider lets this many requests run at once. The rest wait their turn.
    let at_once = (s.jobs.len() * 5 / 8).max(4);
    let mut slots: Vec<Ms> = (0..at_once as Ms).map(|i| lead.t + 400 * i).collect();
    let (mut out, mut last, mut silent, mut asked) = (Vec::new(), lead.t, None, None);
    for (name, title, question, fate, back) in s.jobs {
        slots.sort();
        let start = slots[0];
        let who = format!("{}/{}", s.name, name);
        let mut first = Tape::new(w, &who, lead.t);
        if lead.over {
            break;
        }
        first.put(Ev::Open {
            title: title.clone(),
            role: "reader".into(),
            route: PAID.into(),
            reach: "public web pages".into(),
            question: Some(question),
            timed: true,
        });
        if start > lead.t + 10 * S {
            first.put(Ev::Waiting(format!("the provider allows {at_once} requests at once")));
        }
        first.t = start.min(Ms::MAX / 2);
        first.put(Ev::Turn);
        out.append(&mut first.out);
        if first.over {
            continue;
        }
        let (ev, free, end) = worker(w, &Work { name, fate, back, start, lead: s.name });
        slots[0] = free;
        match fate {
            Fate::GoesSilent if end == Ms::MAX => silent = ev.last().map(|e| (who, e.at)),
            Fate::Asks if end == Ms::MAX => asked = Some((who, None)),
            Fate::Asks => asked = Some((who, Some(end))),
            _ => last = last.max(end),
        }
        out.extend(ev);
    }
    lead.wait(last.saturating_sub(lead.t));
    if let Some((who, at)) = &silent {
        lead.wait((at + 5 * M).saturating_sub(lead.t));
        lead.put(Ev::Judged {
            what: format!("Went on without {}.", who.rsplit('/').next().unwrap_or(who)),
            why: "It has been silent for five minutes, and its question has answers from others.".into(),
            back: "it is still open; stop it, or try it again".into(),
        });
    }
    lead.think(Cost::Settled(9_700_000), 41_000, 1_700, 700);
    lead.stream(Cost::Settled(7_200_000), &s.synthesis);
    lead.put(Ev::Done);
    if let Some((who, Some(end))) = asked {
        if end > lead.t && !lead.over {
            lead.t = end;
            lead.turn = end;
            lead.put(Ev::Turn);
            lead.say(&format!(
                "Late result from {}: both rebates can be combined. The cost above drops by $1,500.",
                who.rsplit('/').next().unwrap_or("")
            ));
            lead.put(Ev::Done);
        }
    }
    out.extend(lead.converse());
    out
}

fn heat_pumps(w: &Pretend) -> Vec<Event> {
    let mut jobs = Vec::new();
    // One worker of each question at a time, so that all questions progress.
    for i in 0..w.workers {
        let (q, k) = (i % 4, i / 4);
        jobs.push(match HOUSE[q].2.get(k) {
            Some((name, title, pos, source, says, doubt)) => {
                let fate = match *name {
                    "contract-traps" => Fate::Fails,
                    "trade-press" => Fate::GoesSilent,
                    "utility-rebate" => Fate::Asks,
                    "vibration" => Fate::LosesReply,
                    _ => Fate::Fine,
                };
                let back = Back {
                    answer: says.to_string(),
                    position: Some(*pos),
                    sources: vec![source.to_string()],
                    doubt: (!doubt.is_empty()).then(|| doubt.to_string()),
                };
                (name.to_string(), title.to_string(), q, fate, back)
            }
            None => spare(i, q),
        });
    }
    let questions = HOUSE
        .iter()
        .map(|(q, p, _)| Question { text: q.to_string(), positions: p.iter().map(|s| s.to_string()).collect() })
        .collect();
    swarm(w, Swarm {
        name: "heat-pumps",
        title: "What would a heat pump really cost us in this house, and would it cope with January? Use plenty of workers and check the claims against each other.",
        start: w.t0 + HEAD_START - 4 * M,
        questions,
        jobs,
        synthesis: "**Expect to pay $16,000 to $19,000 after the state rebate, and buy a cold-climate model.**\n\n\
            1. **Installation.** Quotes are $17,000 to $21,000, less $4,000 from the state. Add up to $4,000 if your panel is 100 amps. Look at the label inside its door; no worker could know.\n\
            2. **The coldest week.** A cold-climate model should manage. This is weaker than it looks: most of the workers who say so rely on one paper by the manufacturers. The best independent evidence is a field study of 23 homes, and five of nineteen local owners did use backup heat.\n\
            3. **Running costs.** Cheaper than gas only on the winter heating rate, which you must apply for. On the normal rate, gas wins below 30 F.\n\
            4. **Place.** Behind the house. Your side yard is eight feet wide and the town wants ten.\n\n\
            Still open: whether the utility's $1,500 can be added to the state's money.".into(),
    })
}

fn spare(i: usize, q: usize) -> (String, String, usize, Fate, Back) {
    let back = Back {
        answer: "It agrees with the others and adds nothing new.".into(),
        position: Some((i / 4) % 5 / 2),
        sources: vec![format!("web page {}", i % 23 + 1)],
        doubt: None,
    };
    let fate = match i % 47 {
        11 => Fate::Fails,
        29 => Fate::LosesReply,
        _ => Fate::Fine,
    };
    (format!("source-{}", i + 1), format!("Read and judge source {}", i + 1), q, fate, back)
}

/// Something the owner started himself. "Look into this with 60 workers" makes a swarm.
fn fresh(w: &Pretend, name: &str, text: &str, at: Ms) -> Vec<Event> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let many = words.windows(2).find_map(|p| {
        let n: usize = p[0].parse().ok()?;
        (p[1].starts_with("worker") || p[1].starts_with("agent")).then_some(n.clamp(1, 400))
    });
    if let Some(n) = many {
        let q = |t: &str| Question { text: t.into(), positions: vec!["yes".into(), "partly".into(), "no".into()] };
        return swarm(w, Swarm {
            name,
            title: text,
            start: at,
            questions: vec![q("Is the claim supported?"), q("Does it hold outside the first study?"), q("Is there a simpler explanation?"), q("Would it change what we do?")],
            jobs: (0..n).map(|i| spare(i, i % 4)).collect(),
            synthesis: "This synthesis is scripted: there is no model behind the prototype. The workers, their states and the sums you saw were simulated too.".into(),
        });
    }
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
