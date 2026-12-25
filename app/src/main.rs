//! `skein-app`: what `skein` without a word opens, and what prints a thread as text for it.

use skein_app::app::App;
use skein_app::event::now;
use skein_app::model::{Entry, Model};
use skein_app::shell::{columns, page, show};
use skein_app::skein::Skein;
use skein_app::text::{settled, S};
use skein_app::{code, text, view};

fn main() {
    // A reader that stops reading, like head, is no error.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        [] => Skein::open().and_then(|world| App::new(Box::new(world), None)?.run()).map(|()| 0),
        ["show", name] => thread(name, false),
        ["follow", name] => thread(name, true),
        _ => Err("this program is started by `skein`".into()),
    };
    std::process::exit(done.unwrap_or_else(|e| {
        eprintln!("skein: {}", text::clean(&e));
        2
    }));
}

/// A whole thread, what it cost, and which of the lines it names are not there any more. With `on`,
/// what follows is printed as it comes, until the work on it ends.
fn thread(name: &str, on: bool) -> Result<i32, String> {
    use skein_app::event::World;
    let (mut world, name) = Skein::one(name, on)?;
    code::stand_in(world.fact(&name).and_then(|f| f.folder.as_deref()));
    let w = columns();
    // Entries printed, and rows of the reply that is being written.
    let (mut told, mut written, mut first, mut end) = (0, 0, true, (!on).then_some(0));
    loop {
        let sent = end.is_some() && world.with_helpers(&name)?;
        let m = Model::build(&world, &world.events(), now());
        let a = m.get(&name).ok_or("it is gone")?;
        if std::mem::take(&mut first) {
            show(view::head(&m, a, &a.first_route, w));
        }
        while told < a.entries.len() {
            let entry = &a.entries[told].1;
            if end.is_none() && matches!(entry, Entry::Tool { end: None, .. }) {
                break;
            }
            let rows = view::entry_rows(a, told, w);
            let skip = if matches!(entry, Entry::Prose(_)) { std::mem::take(&mut written).min(rows.len()) } else { 0 };
            if std::mem::take(&mut written) > 0 {
                show([vec![(S::Bad, "  … it broke off here. This text is not in the record.".into())]]);
            }
            show(rows.into_iter().skip(skip));
            told += view::span(a, told);
        }
        if let Some(code) = end {
            if !a.pending.is_empty() {
                show([vec![], vec![(S::Bold, "You said this, and nobody has read it yet:".into())]]);
                show(a.pending.iter().map(|(_, text, _)| vec![(S::Plain, format!("  {}", text::one_line(text)))]));
            }
            let with = if sent { ", with its helpers" } else { "" };
            let (stale, sound) = view::refs_page(a, m.now, w, false);
            show([vec![], vec![(S::Dim, format!("Cost: {}{with}", view::cost(&m.total(&name))))]]);
            if !sound {
                show([vec![], vec![(S::Bold, "Sources worth checking again:".into())]]);
                page(stale);
            }
            return Ok(code);
        }
        if let Some(t) = a.partial.as_deref().map(settled).filter(|t| !t.is_empty()) {
            // Whole lines as they come.
            let rows = view::written(t, w);
            if rows.len() > written {
                let new = rows.len();
                show(rows.into_iter().skip(written));
                written = new;
            }
        }
        end = world.wait_for_more()?;
    }
}
