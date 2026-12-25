//! Gossamer. A skein is yarn, and it is also geese in flight; her name is a fine thread and the
//! goose summer it comes from.
//!
//! Her rules: what she does always follows from something true. She moves when something arrives,
//! idles when nothing does, and sleeps when you are away, and then the process sleeps too. She may
//! bring a question, but she never stands beside one: nothing here may sway a decision.

use crate::event::Ms;
use crate::text::{yarn_pair, Row, S};

pub type Art = &'static [&'static str];

const STAND: Art = &[
    ".....bbb...",
    ".....bebkk.",
    ".....bbb...",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    "....f.f....",
];
const BLINK: Art = &[
    ".....bbb...",
    ".....bbbkk.",
    ".....bbb...",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    "....f.f....",
];
const LOOK_BACK: Art = &[
    ".....bbb...",
    "...kkbeb...",
    ".....bbb...",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    "....f.f....",
];
const STEP_1: Art = &[
    "...........",
    ".....bbb...",
    ".....bebkk.",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    "...f...f...",
];
const STEP_2: Art = &[
    ".....bbb...",
    ".....bebkk.",
    ".....bbb...",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    ".....f.....",
];
const HONK: Art = &[
    ".....bbb.k.",
    ".....bebk..",
    ".....bbb.k.",
    "......bb...",
    "......ss...",
    "d.bbbbss...",
    ".bbddbl....",
    "...f.f.....",
];
const LETTER: Art = &[
    ".....bbb...",
    ".....bebkww",
    ".....bbb.ww",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bbll....",
    "....f.f....",
];
pub const SLEEP: Art = &[
    "...........",
    "...........",
    "...........",
    "...bbb.....",
    "..bbbbsbb..",
    ".dbkkbbbbd.",
    "..bbddbbb..",
    "...bbbbb...",
];
const CAP: Art = &[
    ".....wss...",
    ".....sss...",
    ".....bebkk.",
    ".....bbb...",
    "......ss...",
    ".d.bbbss...",
    "..bbddbl...",
    "...bfbf....",
];
const MINI_1: Art = &["...bbk.", "....s..", "dbbbb..", "..f.f.."];
const MINI_2: Art = &[".......", "...bbk.", "dbbbs..", ".f...f."];
const MINI_3: Art = &["...bbk.", "....s..", "dbbbb..", "...f..."];
const MINI_LOOK: Art = &["..kbb..", "....s..", "dbbbb..", "..f.f.."];
const MINI_WIND: Art = &["...bbkS", "....sS.", "dbbbb..", "..f.f.."];
const MINI_SIT: Art = &[".......", "...bbk.", "dbbbs..", "bbbbb.."];
const MINI_FLAP: Art = &["d..bbk.", "dd..s..", ".dbbb..", "..f.f.."];
const MINI_HONK: Art = &["...bb.k", "....sk.", "dbbbb..", "..f.f.."];

/// What colour a letter in a drawing stands for. Nothing is black: the terminal may be.
pub fn shade(b: u8, yarn: u8) -> u8 {
    let (y, dark) = yarn_pair(yarn);
    match b {
        b'b' => 246,
        b'd' => 243,
        b'l' => 251,
        b'k' | b'f' => 172,
        b'e' => 235,
        b'w' => 255,
        b's' => y,
        b'S' => dark,
        // Two black dogs: the coat, its sheen, brown eyes, brindle light and dark, two collars.
        b'n' => 239,
        b'm' => 243,
        b'o' => 130,
        b'x' => 137,
        b'X' => 94,
        b'y' => 95,
        b'Y' => 237,
        b't' => 241,
        b'p' => 211,
        // The inside of an ear, and the light in Wayne's collar.
        b'i' => 138,
        b'V' => 153,
        b'B' => 234,
        // Collars with a pattern: red and orange for Frank, blue and turquoise for Wayne.
        b'r' => 160,
        b'R' => 202,
        b'u' => 33,
        b'U' => 44,
        _ => 0,
    }
}

/// Pixels become half-height blocks, two to a character.
fn draw(art: Art, yarn: u8) -> Vec<Row> {
    let color = |b: u8| shade(b, yarn);
    art.chunks(2)
        .map(|two| {
            let (top, bottom) = (two[0].as_bytes(), two.get(1).map_or(&[][..], |l| l.as_bytes()));
            (0..top.len())
                .map(|i| (S::Pixel(color(top[i]), bottom.get(i).map_or(0, |b| color(*b))), " ".to_string()))
                .collect()
        })
        .collect()
}

pub const WIDE: usize = 11;

/// Moves one drawing of her to the right by some columns; what sticks out on the left is cut.
fn shifted(rows: Vec<Row>, by: isize) -> Vec<Row> {
    rows.into_iter()
        .map(|r| {
            if by >= 0 {
                [vec![(S::Plain, " ".repeat(by as usize))], r].concat()
            } else {
                r.into_iter().skip(by.unsigned_abs()).collect()
            }
        })
        .collect()
}

/// A drawing, and when the next one is due. `None`: nothing moves until something happens.
pub struct Look {
    pub rows: Vec<Row>,
    pub next: Option<Ms>,
}

pub fn is_awake(now: Ms, key: Ms, wait: Ms) -> bool {
    now.saturating_sub(key) < wait
}

/// Late in December she wears her cap.
fn capped(now: Ms) -> bool {
    let (month, day) = crate::view::month_day(now);
    (month == 12 && day >= 20) || (month == 1 && day <= 2)
}

const AWAKE: Ms = 25_000;
/// After this long without a key at the door, company comes.
pub const COMPANY: Ms = 70_000;
const WALK_IN: Ms = 960;

/// At the door. `opened` and `key` say when Skein was opened and when a key was last pressed.
pub fn greeting(now: Ms, opened: Ms, key: Ms, honk: Ms, letter: bool, yarn: u8) -> Look {
    let t = now.saturating_sub(opened);
    if t < WALK_IN {
        let step = t / 120;
        let art = if step.is_multiple_of(2) { STEP_1 } else { STEP_2 };
        return Look { rows: shifted(draw(art, yarn), step as isize - 8), next: Some(opened + (step + 1) * 120) };
    }
    if now < honk {
        return Look { rows: draw(HONK, yarn), next: Some(honk) };
    }
    let quiet = now.saturating_sub(key.max(opened));
    if quiet >= AWAKE {
        let company = key.max(opened) + COMPANY;
        return Look { rows: draw(SLEEP, yarn), next: (now < company).then_some(company) };
    }
    let rest = if letter {
        LETTER
    } else if capped(now) {
        CAP
    } else {
        STAND
    };
    // Irregular, as with anything alive: when, how long, what.
    const LIFE: [(Ms, Ms, Art); 7] = [
        (1_900, 130, BLINK),
        (4_300, 900, LOOK_BACK),
        (5_330, 120, BLINK),
        (9_100, 140, BLINK),
        (12_400, 1_300, LOOK_BACK),
        (16_800, 130, BLINK),
        (22_000, 1_800, BLINK),
    ];
    let since = key.max(opened);
    for (at, long, art) in LIFE {
        if quiet < at {
            return Look { rows: draw(rest, yarn), next: Some(since + at) };
        }
        if quiet < at + long && !(letter && std::ptr::eq(art, LOOK_BACK)) {
            return Look { rows: draw(art, yarn), next: Some(since + at + long) };
        }
    }
    Look { rows: draw(rest, yarn), next: Some(since + AWAKE) }
}

/// On the way out, once and still.
pub fn farewell(quiet: bool, yarn: u8) -> Vec<Row> {
    let rows = draw(if quiet { SLEEP } else { LETTER }, yarn);
    // Asleep she is low; no need for the air above her.
    rows.into_iter().skip(usize::from(quiet)).collect()
}

/// On an empty desk.
pub fn asleep(yarn: u8) -> Vec<Row> {
    draw(SLEEP, yarn)
}

/// Two rows beside the line that says what is happening. `last`: the last event of the work;
/// `pulse` counts them; `flows`: words are arriving right now.
pub fn at_work(now: Ms, last: Ms, pulse: u32, flows: bool, honk: Ms, yarn: u8) -> Look {
    if now < honk {
        return Look { rows: draw(MINI_HONK, yarn), next: Some(honk) };
    }
    if flows && now < last + 1_500 {
        // One step for each arrival. Her legs tell how fast it comes.
        let art = [MINI_1, MINI_2, MINI_3, MINI_2][pulse as usize % 4];
        return Look { rows: draw(art, yarn), next: Some(last + 1_500) };
    }
    let quiet = now.saturating_sub(last);
    let (art, beat) = match quiet {
        0..=9_999 => ([MINI_1, MINI_WIND, MINI_WIND, MINI_1][(quiet / 380) as usize % 4], 380),
        10_000..=29_999 => ([MINI_1, MINI_LOOK, MINI_1, MINI_1][(quiet / 1_200) as usize % 4], 1_200),
        // She sits down. Nothing to see until something comes.
        _ => return Look { rows: draw(MINI_SIT, yarn), next: None },
    };
    Look { rows: draw(art, yarn), next: Some(last + (quiet / beat + 1) * beat) }
}

/// The end of something long: she spreads her wings, once.
pub fn flourish(now: Ms, until: Ms, yarn: u8) -> Look {
    let left = until.saturating_sub(now);
    let art = if (left / 180).is_multiple_of(2) { MINI_1 } else { MINI_FLAP };
    Look { rows: draw(art, yarn), next: Some(now + left % 180 + 1) }
}

pub const SIT_AFTER: Ms = 10_000;

/// A skein of geese: one bird for each helper that is at work, in formation. They land when they
/// are done. Wings move when something arrives.
pub fn flock(birds: usize, pulse: u32, yarn: u8, w: usize) -> Vec<Row> {
    const H: usize = 5;
    let fit = (w / 6).max(1) * H;
    let shown = birds.min(fit);
    let deep = shown.div_ceil(H);
    let width = deep * 6 + 6;
    let mut grid = vec![vec![' '; width]; H];
    for i in 0..shown {
        let (v, place) = (i / H, i % H);
        // The tip first, then alternately above and below it.
        let off = place.div_ceil(2);
        let row = if place % 2 == 1 { H / 2 - off } else { H / 2 + off };
        let x = (deep - 1 - v) * 6 + (H / 2 - off) * 2;
        grid[row][x] = if (i as u32 * 7 + pulse / 2) % 5 < 2 { '^' } else { 'v' };
    }
    grid.retain(|r| r.iter().any(|c| *c != ' '));
    grid.into_iter().map(|r| vec![(S::Yarn(yarn), r.into_iter().collect::<String>().trim_end().to_string())]).collect()
}

/// The mark that she was sent away, in the folder where Skein keeps its state. Nothing else there
/// is hers, and nobody who tidies up elsewhere brings her back.
fn mark() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".local/state/skein/goose-away"))
}

/// A mark that cannot be read may be there, so she stays away.
pub fn is_away() -> bool {
    mark().is_some_and(|f| f.try_exists().unwrap_or(true))
}

pub fn keep(here: bool) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let f = mark().ok_or("HOME is not set")?;
    let done = if here {
        std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        let dir = f.parent().unwrap_or(&f);
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).and_then(|()| std::fs::write(&f, ""))
    };
    done.map_err(|e| format!("{}: {e}", f.display()))
}
