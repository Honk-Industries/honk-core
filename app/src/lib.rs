//! Skein's application: the desk, threads and what they rest on. It knows only what a `World`
//! tells it. `skein.rs` is the real one; the checks bring a pretend one.

pub mod app;
pub mod cited;
pub mod code;
/// The same file as in Skein, so that both say it in the same words.
#[path = "../../src/context.rs"]
pub mod context;
pub mod dogs;
pub mod edit;
pub mod event;
pub mod goose;
pub mod model;
/// The same file as in Skein, so that both give a thread the same name.
#[path = "../../src/name.rs"]
pub mod name;
pub mod picture;
pub mod real;
pub mod shell;
pub mod skein;
pub mod term;
pub mod text;
pub mod view;

/// The words after a slash. Those the shell has too mean the same there.
pub struct Verb {
    pub name: &'static str,
    pub args: &'static str,
    pub does: &'static str,
}

const fn v(name: &'static str, args: &'static str, does: &'static str) -> Verb {
    Verb { name, args, does }
}

pub const VERBS: &[Verb] = &[
    v("ask", "WORDS", "begin a thread"),
    v("show", "[NAME]", "open a thread. The one that is open: all of it, from the start"),
    v("list", "", "every thread and how it stands"),
    v("search", "TEXT", "find a text in all threads and in file names"),
    v("stop", "[NAME]", "stop the work"),
    v("retry", "[NAME]", "finish what failed or was stopped"),
    v("helpers", "[NAME]", "the helpers of a thread: what each one does, says and costs"),
    v("with", "MODEL,MODEL WORDS", "ask these models first, each by itself. The thread answers with what they found"),
    v("later", "WORDS", "say something that is read only when the work is done"),
    v("unsend", "", "take back the last thing that was not read yet"),
    v("model", "[NAME]", "choose the model, its provider and who pays, for this thread or for a new one"),
    v("role", "[NAME]", "choose what a new thread may do, or a copy of this one"),
    v("effort", "[LEVEL]", "pin how hard the model thinks, for this thread or for a new one"),
    v(
        "cost",
        "[NAME]",
        "what all threads have used, by day, model and who was asked. With a name, that thread, with its exact tokens",
    ),
    v("diff", "[NAME]", "the last change in a thread, which /undo takes back"),
    v("undo", "[NAME]", "take back the last change: its files are as before"),
    v("shorten", "[NAME]", "make room: send no more pictures and what commands printed. You still see it"),
    v("refs", "[NAME]", "what its answers rest on: the lines they name, and the pages that were read"),
    v("copy", "[code | N]", "copy the last answer, its code, or an output"),
    v("name", "WORDS", "give the thread another name"),
    v("fork", "[NAME]", "go on in a copy, and leave the thread as it is"),
    v("put-away", "[NAME]", "take finished work off the list"),
    v("rm", "NAME", "delete a thread for good. What it cost still counts"),
    v("goose", "", "send Gossamer away, or call her back"),
    v("help", "", "keys and commands"),
    v("quit", "", "leave; work goes on"),
];
