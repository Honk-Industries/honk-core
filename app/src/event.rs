//! What happens to an assignment, as the interface is told it, and what the owner can do. Skein does
//! not send all of these events yet; the pretend world of the checks does.

use crate::context::Context;
use std::path::PathBuf;

pub type Ms = u64;

pub fn now() -> Ms {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as Ms)
}

/// How a step ended of which nothing was recorded, neither its end nor how long it took.
pub const UNKNOWN_END: &str = "outcome unknown";

/// What a reply cost, as recorded. In trillionths of a dollar, as Skein keeps it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cost {
    Settled(u64),
    NotMetered,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// More reach. Only a numbered choice can grant it.
    Reach,
    /// Something was sent and no receipt came back.
    Unknown,
    /// The owner's preference. Words are as good as a number.
    Choice,
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Label and full text. Never shortened anywhere.
    pub facts: Vec<(String, String)>,
    /// What the choice is called, and what it does.
    pub choices: Vec<(String, String)>,
    /// What waits for this, and what does not.
    pub waits: String,
}

/// A helper, as a step of its lead tells of it. Until it is done only its name, its task and perhaps
/// the model that was asked for are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sent {
    /// The pages its answer names: what it calls them, and the address, or none if it is what a search showed.
    pub sources: Vec<(String, String)>,
    /// What it names and never read.
    pub wrong: Vec<String>,
    pub name: String,
    pub task: String,
    /// In the words of Skein. Empty while it is under way.
    pub state: String,
    pub why: Option<String>,
    pub model: String,
    pub requests: u64,
    pub cost: String,
}

/// What a command used, if that is on record: processor time, and the most memory one process held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Used {
    pub cpu: Ms,
    pub peak: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum Ev {
    /// `lead`: these are the words of the model that sends it, and not his.
    /// `timed`: whether the times of what follows are when it happened.
    Open {
        title: String,
        role: String,
        route: String,
        reach: String,
        lead: bool,
        timed: bool,
    },
    /// Begins a piece of work: `Open`, or a later message from the owner.
    Turn,
    /// The owner's words arrived at Skein. `after` waits for the end of the work.
    Queued {
        id: String,
        text: String,
        after: bool,
    },
    /// The agent has been given them.
    Heard {
        id: String,
        text: String,
        lead: bool,
    },
    /// Not in the journal yet. May vanish.
    Partial(String),
    /// Only in a recording: what the owner is typing.
    Draft(String),
    /// The provider reports something else than was asked of it.
    Differs(String),
    /// He took back what a turn had changed. `of`: the commands that had changed it.
    Undone {
        what: String,
        of: Vec<String>,
    },
    /// From here on another model answers.
    Route(String),
    /// From here on it is about another folder, may do other things there, or sends less. `what` changed, and how
    /// it is `now`.
    Moved {
        what: &'static str,
        now: String,
        reach: String,
    },
    Text(String),
    Tool {
        id: String,
        verb: String,
        arg: String,
    },
    ToolEnd {
        id: String,
        end: String,
        ok: bool,
        out: Vec<String>,
        cut: u64,
        ms: Ms,
        used: Option<Used>,
    },
    /// Who was sent in that step or, once it is over, what came of each.
    Sent {
        id: String,
        all: Vec<Sent>,
    },
    Request {
        id: String,
        /// Whether money may be owed for it, however it ends.
        owed: bool,
    },
    /// `None`: nobody reported how much text it was.
    Reply {
        id: String,
        cost: Cost,
        tin: Option<u64>,
        cached: Option<u64>,
        written: Option<u64>,
        tout: Option<u64>,
    },
    /// A search was sent to a service, which says no price. What the settings say it is.
    Searched(u64),
    /// Sent, and nothing came back. Not repeated by Skein.
    Lost(String),
    Refused {
        what: String,
        why: String,
    },
    Ask(Ask),
    Answered {
        id: String,
        text: String,
        granted: Option<String>,
    },
    Withdrawn {
        id: String,
        why: String,
    },
    Failed {
        why: String,
        way: String,
    },
    Stopped(String),
    Done,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub at: Ms,
    /// `heat-pumps` or `heat-pumps/quotes`.
    pub who: String,
    pub ev: Ev,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// `with`: the models that work on it first, as helpers.
    Start {
        name: String,
        text: String,
        with: Vec<String>,
    },
    Tell {
        who: String,
        text: String,
        after: bool,
        with: Vec<String>,
    },
    Untell {
        id: String,
    },
    /// Do not finish the step: read what I said now.
    Hurry {
        who: String,
    },
    Route {
        who: String,
        route: String,
    },
    /// What the next new thread is: what it may read and is told.
    Role {
        role: String,
    },
    /// Pin the thread to an effort, or take the pin off with `default`.
    Effort {
        who: String,
        level: String,
    },
    Stop {
        who: String,
    },
    /// Send no more of what its commands printed.
    Shorten {
        who: String,
    },
    /// Bring back the files that its last work changed.
    Undo {
        who: String,
    },
    Again {
        who: String,
    },
    Answer {
        id: String,
        pick: Option<usize>,
        words: String,
    },
    /// Looked at. Quiets an alert, resolves nothing.
    Seen {
        who: String,
    },
    Name {
        who: String,
        name: String,
    },
    /// Go on in a copy, perhaps in another role. Its name is known once it is there.
    Fork {
        who: String,
        name: String,
        role: Option<String>,
    },
    PutAway {
        who: String,
    },
    Remove {
        who: String,
    },
}

#[derive(Clone, Debug)]
pub struct Did {
    pub at: Ms,
    /// Chosen by the client. The same id never takes effect twice.
    pub id: String,
    pub act: Act,
}

/// What Skein itself says about an assignment. Where there is none, its events say it all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub state: String,
    pub detail: String,
    /// The command that goes on with it as it stands.
    pub go_on: Option<String>,
    /// What he has to say first: which folder, or that an unknown cost is accepted.
    pub needs: Option<String>,
    pub changed: Ms,
    /// When Skein was asked.
    pub asked: Ms,
    /// What it is about, if that is on record.
    pub folder: Option<String>,
    /// It can go on from here, without the shell.
    pub here: bool,
    /// Going on without new words sends the last request once more.
    pub resend: bool,
    /// How many records it has. Whoever goes on from here has seen this many.
    pub records: u64,
    /// News of it comes by itself.
    pub live: bool,
    /// How often some of a reply has come.
    pub beats: u32,
    /// Taken off the list.
    pub away: bool,
    /// Who gets the next words, if he was not sent this thread before.
    pub new_provider: Option<String>,
    /// What to say if they cost something else than the last ones here.
    pub new_price: Option<String>,
    /// The name of its route and what is different, if he has to accept that first.
    pub new_route: Option<(String, String)>,
    /// The effort the provider says it used, where none was asked for.
    pub effort_used: Option<String>,
    /// What he said while it worked and nobody has read: its id, the words, and whether they wait
    /// for the end of the work.
    pub waiting: Vec<(String, String, bool)>,
    pub context: Context,
    /// How much its model takes in, if its route says so.
    pub limit: Option<u64>,
}

/// A model that can answer, with everything that belongs to the choice, as Skein says it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub name: String,
    /// The model, the provider, the effort, the tier, who pays and the price.
    pub about: String,
    /// The same in a few words, for where it stands all the time.
    pub brief: String,
    /// The thread goes by it, just as it is now.
    pub current: bool,
    /// The thread goes by this name, whatever has become of it.
    pub goes_by: bool,
    /// The efforts to choose from, what is to be said of each, and which one counts.
    pub levels: Vec<(String, String, bool)>,
    pub new_provider: Option<String>,
    /// The thread goes by this name, and its file says something else since: what.
    pub changed: Option<String>,
    /// Why it cannot be used.
    pub trouble: Option<String>,
    /// A role that belongs to the project he stands in.
    pub project: bool,
}

/// Where assignments come from and where what the owner does goes to.
pub trait World {
    /// Everything that is known to have happened, in the order of time.
    fn events(&self) -> Vec<Event>;
    fn act(&mut self, act: Act) -> Result<Did, String>;

    fn did(&self) -> &[Did] {
        &[]
    }
    fn fact(&self, _who: &str) -> Option<&Fact> {
        None
    }
    /// A file that grows when something new has happened.
    fn log(&self) -> Option<PathBuf> {
        None
    }
    /// It has grown, or something that was asked for has come. `true`: what was told before may
    /// have been replaced, and not only added to.
    fn wake(&mut self) -> Result<bool, String> {
        Ok(false)
    }
    /// Ask how everything stands now. For a world that does not say it by itself.
    fn look(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// When it was asked. `None`: it says by itself when something happens.
    fn looked(&self) -> Option<Ms> {
        None
    }
    /// All of one conversation is about to be shown. With `anew`, as it is now.
    fn need(&mut self, _who: &str, _anew: bool) -> Result<(), String> {
        Ok(())
    }
    /// No conversation is open any more.
    fn leave(&mut self) {}
    /// Work that he left while it went on and that has ended since, and how.
    fn ended(&self) -> &[(String, String)] {
        &[]
    }
    /// All of all conversations is about to be searched. Wakes the interface when it is there.
    fn need_all(&mut self) {}
    fn is_reading(&self) -> bool {
        false
    }
    /// How many conversations a search cannot look into.
    fn unread(&self) -> usize {
        0
    }
    /// Whether a new thread may change files.
    fn changes(&self) -> bool {
        false
    }
    /// A page as a helper read it: what it is, and its text.
    fn page(&self, _who: &str, _file: &str) -> Result<(String, String), String> {
        Err("There are no pages here.".into())
    }

    /// What `Act::Undo` would take back, as a patch.
    fn diff(&self, _who: &str) -> Result<String, String> {
        Err("There are no changes here.".into())
    }
    /// Why an act cannot be done here at all, and what can.
    fn refuses(&self, _act: &Act) -> Option<String> {
        None
    }
    /// Whether a word of `VERBS` does something here.
    fn knows(&self, _verb: &str) -> bool {
        true
    }
    /// The folder a new assignment will be about.
    fn folder(&self) -> Option<String> {
        None
    }
    /// The models he can choose from, for a thread or, without a name, for a new one.
    fn routes(&self, _who: &str) -> Vec<Choice> {
        Vec::new()
    }
    /// The roles a new thread can have. The one he chose goes by.
    fn roles(&self) -> Vec<Choice> {
        Vec::new()
    }
    /// The role of a thread, if this world has roles.
    fn role_of(&self, _who: &str) -> Option<String> {
        None
    }
    /// The one he chose for the next, if it is not the usual one.
    fn role(&self) -> Option<String> {
        None
    }
    /// `folder`: where the work would be, if that is not where he stands.
    fn need_roles(&mut self, _folder: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    /// Why no new thread could begin.
    fn lacks(&self) -> Option<String> {
        None
    }
    /// They are about to be shown.
    fn need_routes(&mut self, _who: &str) -> Result<(), String> {
        Ok(())
    }
    /// What all threads have used, as text.
    fn costs(&self) -> Result<String, String> {
        Err("That cannot be told here.".into())
    }
    /// Everything a role can do, as facts, and what the model is told in it.
    fn role_page(&self, _name: &str, _folder: Option<&str>) -> Result<(Vec<(String, String)>, String), String> {
        Err("That cannot be told here.".into())
    }
    /// Hand it to his editor, who has the terminal meanwhile. One that is not his yet is made from it.
    fn write_role(&self, _name: &str, _folder: Option<&str>) -> Result<(), String> {
        Err("That cannot be done here.".into())
    }
    /// What he had typed for a thread, or for a new one, and not sent.
    fn draft(&self, _who: &str) -> String {
        String::new()
    }
    fn keep_draft(&self, _who: &str, _text: &str) -> Result<(), String> {
        Ok(())
    }
}
