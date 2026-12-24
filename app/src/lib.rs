//! Skein's application: the desk, conversations and what they rest on. It knows only what a `World`
//! tells it. `skein.rs` is the real one; the checks bring a pretend one.

pub mod app;
pub mod cited;
pub mod code;
pub mod dogs;
pub mod event;
pub mod goose;
pub mod model;
/// The same file as in Skein, so that both give a thread the same name.
#[path = "../../src/name.rs"]
pub mod name;
pub mod real;
pub mod shell;
pub mod skein;
pub mod term;
pub mod text;
pub mod view;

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
    v("desk", "", "every assignment and how it stands"),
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
    v("refs", "[NAME]", "whether the lines its answers name still say the same"),
    v("find", "WORDS", "search all conversations, also those put away"),
    v("copy", "[code | N]", "copy the last answer, its code, or an output"),
    v("name", "WORDS", "give the assignment another name"),
    v("put-away", "[NAME]", "take finished work off the desk"),
    v("goose", "", "send Gossamer away, or call her back"),
    v("help", "", "keys and commands"),
    v("leave", "", "leave; work goes on. The one word the shell has no use for"),
];
