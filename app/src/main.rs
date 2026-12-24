//! `skein-app`: what `skein` without a word opens, and what prints its pages as text.

use skein_app::app::App;
use skein_app::event::{now, World};
use skein_app::model::{Agent, Model};
use skein_app::shell::{columns, page};
use skein_app::skein::Skein;
use skein_app::view::{self, Page};
use skein_app::{code, goose, text, VERBS};
use std::io::IsTerminal;

fn main() {
    // A reader that stops reading, like head, is no error.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("skein: {}", text::clean(&e));
            std::process::exit(2);
        }
    }
}

fn run(args: &[String]) -> Result<i32, String> {
    let word = args.first().map_or("", String::as_str);
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let most = match word {
        "" | "desk" | "goose" | "help" => 0,
        "find" => usize::MAX,
        "copy" => 2,
        _ => 1,
    };
    if rest.len() > most {
        return Err(format!("{word}: too much was given. See: skein help"));
    }
    let w = columns();
    if word == "goose" {
        let here = goose::is_away();
        goose::keep(here)?;
        println!("{}", if here { "Gossamer is back." } else { "Gossamer stays away until you call her." });
        return Ok(0);
    }
    let mut world = Skein::open()?;
    if word == "help" {
        let verbs: Vec<_> = VERBS.iter().filter(|v| world.knows(v.name) && v.name != "leave").collect();
        page(view::help(&verbs, world.knows("later"), w));
        return Ok(0);
    }
    let person = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let model = |w: &Skein| Model::build(w, &w.events(), now());
    let m = model(&world);
    match word {
        "" => return App::new(Box::new(world), None)?.run().map(|()| 0),
        "desk" => {
            page(view::desk(&m, w, 0, false));
            return Ok(0);
        }
        "find" => {
            let words = rest.join(" ");
            if words.trim().is_empty() {
                return Err("find needs some words".into());
            }
            for (name, why) in world.read_all() {
                eprintln!("skein: {name} could not be searched: {why}");
            }
            page(view::found(&model(&world), &words, w));
            return Ok(0);
        }
        _ => {}
    }
    let who = m.find(rest.first().copied().unwrap_or(""))?.who.clone();
    if word == "open" && person {
        return App::new(Box::new(world), Some(who))?.run().map(|()| 0);
    }
    world.need(&who, false)?;
    code::stand_in(world.fact(&who).and_then(|f| f.folder.as_deref()));
    let m = model(&world);
    let a: &Agent = m.get(&who).ok_or("it is gone")?;
    let p: Page = match word {
        "open" | "all" => view::all(&m, a, w),
        "turns" => view::turns(a, m.now, w, None),
        "cost" => view::cost_page(&m, a, w),
        "refs" => {
            let (p, sound) = view::refs_page(a, m.now, w);
            page(p);
            return Ok(i32::from(!sound));
        }
        "copy" => {
            println!("{}", text::clean(&view::copied(a, rest.get(1).copied().unwrap_or(""))?.0));
            return Ok(0);
        }
        other => return Err(format!("there is no command {other:?}. See: skein help")),
    };
    page(p);
    Ok(0)
}
