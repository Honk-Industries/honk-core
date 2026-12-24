//! Frank and Wayne. Littermates, black, with brindle legs. Frank: a thin red collar, a long narrow
//! nose, a tongue that comes out at the side, and ears that never agree. Wayne: a broad teal
//! collar, a broad head, a white chest. Drawn from photographs. When nobody has been here for a
//! while they wander in, play, and fall asleep beside Gossamer, and look up when you come back.
//! They have no purpose. They are good dogs.

use crate::event::Ms;
use crate::goose::{shade, Art, Look, SLEEP};
use crate::text::{Row, S};

/// How long the scene takes. After it nothing moves, and Skein sleeps as deeply as they do.
pub const SETTLED: Ms = 19_600;
/// Columns they need.
pub const ROOM: usize = 56;
const TICK: Ms = 90;
const WAYNES_PLACE: isize = 14;
const FRANKS_PLACE: isize = 34;

const FRANK_TROT_1: Art = &[
    ".....mmm.........n",
    "...nnnmmm........n",
    "..nonnnm.m.......n",
    "nnnnnnnn........nn",
    "Bnnnnr.........nn.",
    "...p.rnttttttnnn..",
    ".....nnnnnnnnnn...",
    ".....nxn...nnxn...",
    "....xX.x....X.xX..",
    "...w...w...w...w..",
];
const FRANK_TROT_2: Art = &[
    ".....mmm..........",
    "...nnnmm..........",
    "..nonnnmmm.......n",
    "nnnnnnnn.mm.....nn",
    "Bnnnnr.........nn.",
    "...p.rnttttttnnn..",
    ".....nnnnnnnnnn...",
    ".....nxn...nxnn...",
    ".....xX.....Xx....",
    ".....ww.....ww....",
];
const FRANK_BOWS: Art = &[
    "................n.",
    "...............nn.",
    "..........nnnnnn..",
    ".........tnnnnn...",
    "....mmm.ttnnnnn...",
    "..nnnmmmtnnnnnn...",
    ".nonnnmmnnn..xn...",
    "nnnnnnnrnn...Xx...",
    ".pp.nnnnn....x....",
    "..p.xXxX.....X....",
];
const FRANK_ASLEEP_BACK: Art = &[
    "..................",
    "..................",
    "..................",
    "..................",
    "......x.X...x.X...",
    "......X.x...X.x...",
    "......n.n...n.n.nn",
    "nn.nnnrnnnnnnnn..n",
    "nnnnnrnnnnnnnnnnnn",
    ".nmmnnrnnnnnnnnnn.",
];
const WAYNE_WALK_1: Art = &[
    "...nnnn...........",
    "..nnnnmmm........n",
    ".nnnnnmmmm......nn",
    "nnonnnmmmm......n.",
    "nnnnnn.mmm.....nn.",
    ".nnnnUuU......nn..",
    "..wwwuUtttttttn...",
    "..wwwwnnnnnnnnn...",
    "...wwnnnnnnnnnn...",
    "....XY.X...XX.Y...",
];
const WAYNE_WALK_2: Art = &[
    "...nnnn..........n",
    "..nnnnmmm.......nn",
    ".nnnnnmmmm......n.",
    "nnonnnmmmm.....nn.",
    "nnnnnn.mmm....nn..",
    ".nnnnUuU......n...",
    "..wwwuUtttttttn...",
    "..wwwwnnnnnnnnn...",
    "...wwnnnnnnnnnn...",
    ".....XY.....YX....",
];
const WAYNE_ASLEEP: Art = &[
    "..................",
    "..................",
    "..................",
    "..................",
    "..................",
    "...nnnn...........",
    "..nnnnmmuUtttt....",
    ".nnnnnmmUunnnnnn..",
    "BnnnnnnmuUnnnnnnn.",
    ".xXxXwwwwnnxXxnnnn",
];
const WAYNE_SNIFFS: Art = &[
    "...............nn.",
    "................n.",
    "...............nn.",
    ".....ttttttttnnn..",
    "...mUunnnnnnnnn...",
    ".nnmmUwnnnnnnnn...",
    "nnnmmmwwnnnnnnn...",
    "nonnmmwXn...Xnn...",
    "nnnn.m.XY...YX....",
    ".nn....YX...XY....",
];
const FRANK_UP: Art = &[
    "nn........nn",
    "nnn......nnn",
    "nin......nin",
    "ninn....nnin",
    ".nnnnnnnnnn.",
    "...onnnno...",
    "...nnnnnn...",
    "....nBBn....",
    "...rrrrrr...",
    "..xXnwwnXx..",
];
const FRANK_GRINS: Art = &[
    "............",
    ".mm.nnnn.mm.",
    "mmmnnnnnnmmm",
    "mm.onnnno.mm",
    "...nnnnnn...",
    "...nnBBnn...",
    "...nwwwwn...",
    "...rrpprr...",
    "..nnnppnnn..",
    "..xX.pp.Xx..",
];

const FRANK_TILT: Art = &[
    "nn......nn..",
    "nnn....nnn..",
    "nin....nin..",
    ".ninnnnnin..",
    "..nnnnnnnn..",
    "...nnnnno...",
    "...onnnnn...",
    "....nBBn....",
    "...rrrrrr...",
    "..xXnwwnXx..",
];
const WAYNE_DOWN: Art = &[
    "..nnnnnnnn..",
    ".nnnnnnnnnn.",
    "mnnnnnnnnnnm",
    "mmnnonnonnmm",
    "mmnnnnnnnnmm",
    "m.nnnBBnnn.m",
    "...nnnnnn...",
    "..UuVUuVUu..",
    "..uUuUuUuU..",
    "..xXwwwwXx..",
];
const WAYNE_TILT: Art = &[
    "........nn..",
    ".nnnnnnnnnn.",
    "nnnnnnnnninn",
    "mnnnnnnnonn.",
    "mmnnonnnnnn.",
    "mm.nnnBBnn..",
    "m...nnnnn...",
    "..UuVUuVUu..",
    "..uUuUuUuU..",
    "..xXwwwwXx..",
];
const FRANK_SITS: Art = &[
    "..nn.nn...........",
    "..nn.nn...........",
    "..nnnnn...........",
    ".nonnnnn..........",
    "nnnnnnnn..........",
    "Bnnnn.r...........",
    "..p.nrntt.....nn..",
    "..pp.wnnnnn.....n.",
    "....nxnnnnnnn...n.",
    "....wX.wXnnnnnnnn.",
];
const FRANK_YAWNS: Art = &[
    "....mm............",
    "...nnmm...........",
    "Bnnnnnmm..........",
    ".ppnnn.m..........",
    ".pp.nn............",
    "nnnnnnr...........",
    "....rnttn.........",
    "....wwnnnnn...nn..",
    "....wn.nnnnn...n..",
    "...xX.xXnnnnnnnn..",
];
const FRANK_SPRAWLS: Art = &[
    "..................",
    "..................",
    "..................",
    "..................",
    "..................",
    "..................",
    "......nttttttn....",
    ".mmm.rnnnnnnnnnn..",
    "nnnnnrwnnnnnnnnnnn",
    "Bnonn.xXxXxw.xXxXw",
];
const WAYNE_YAWNS: Art = &[
    ".....mm...........",
    "....nnmm..........",
    "..nnnnmm..........",
    "Bnnnnnmm..........",
    ".ppnnnnuUtttt.....",
    ".pppnnnUunnnnnn...",
    ".ppnnn.uUnnnnnnn..",
    "nnnnn.wwwnnnnnnnn.",
    ".....wwwwnnnnnnnnn",
    ".xXxXxwwnnnxXxnnnn",
];
const TOGETHER: Art = &[
    "..............................",
    ".....nnnn....nnn..............",
    "....nttttnuUnnnnn.............",
    "...nttnnnwUunmmnnn............",
    "...nnnnnnwuUnmmnnnn..ttt......",
    "..nxnnnnnw.mmnnnmmnrnntttnnn..",
    ".nxXnnn..mmnnnnmiinrnnnttnnnn.",
    ".xXn...nnnnnnnnnnwwrnnnnnnnnn.",
    "XxX..Bnnnnnnnxnxnnwnnnnxnnnnnn",
    ".xX......xXxXx.wwnn.nnxXxXxnnn",
];

struct Stage {
    w: usize,
    dots: Vec<u8>,
}

impl Stage {
    const H: usize = 10;

    fn put(&mut self, art: Art, x: isize, turned: bool) {
        for (r, line) in art.iter().enumerate() {
            let y = Self::H - art.len() + r;
            for (c, b) in line.bytes().enumerate().filter(|(_, b)| *b != b'.') {
                let c = if turned { line.len() - 1 - c } else { c };
                if let Some(at) =
                    x.checked_add_unsigned(c).and_then(|x| usize::try_from(x).ok()).filter(|x| *x < self.w)
                {
                    self.dots[y * self.w + at] = b;
                }
            }
        }
    }

    fn rows(&self, yarn: u8) -> Vec<Row> {
        let dot = |x: usize, y: usize| shade(self.dots[y * self.w + x], yarn);
        (0..Self::H / 2)
            .map(|r| {
                let end =
                    (0..self.w).rev().find(|&x| dot(x, 2 * r) != 0 || dot(x, 2 * r + 1) != 0).map_or(0, |x| x + 1);
                (0..end).map(|x| (S::Pixel(dot(x, 2 * r), dot(x, 2 * r + 1)), " ".to_string())).collect()
            })
            .collect()
    }
}

/// From one place to another in a given time.
fn walk(t: Ms, from: isize, to: isize, takes: Ms) -> isize {
    from + (to - from) * t.min(takes) as isize / takes.max(1) as isize
}

/// `t`: since they came. `awake`: since somebody came back, if somebody did. `day` picks one of
/// three endings: they curl up together; the same, once Frank has bothered Wayne; or Frank, having
/// bothered Wayne, sleeps on his back.
pub fn scene(t: Ms, awake: Option<Ms>, w: usize, yarn: u8, day: u64) -> Look {
    let w = w.min(100);
    let mut stage = Stage { w, dots: vec![b'.'; w * Stage::H] };
    stage.put(SLEEP, 0, false);
    if let Some(since) = awake.filter(|_| t >= SETTLED) {
        // Frank is beside himself, both ears up, then all tongue. Wayne takes a moment, then raises
        // one ear. After that they just look at you.
        let frank = match since {
            0..=2_399 if (since / 240) % 2 == 1 => FRANK_TILT,
            2_400..=3_599 => FRANK_TILT,
            0..=2_399 => FRANK_UP,
            _ => FRANK_GRINS,
        };
        stage.put(if since < 700 { WAYNE_DOWN } else { WAYNE_TILT }, WAYNES_PLACE + 2, false);
        stage.put(frank, FRANKS_PLACE - 4, false);
        let next = match since {
            0..=2_399 => Some(240 - since % 240),
            2_400..=3_599 => Some(3_600 - since),
            _ => None,
        };
        return Look { rows: stage.rows(yarn), next };
    }
    let legs = |every: Ms| (t / every).is_multiple_of(2);
    let (door, far) = (w as isize, w as isize - 19);
    let (wp, fp) = (WAYNES_PLACE, FRANKS_PLACE);
    let bothers = !day.is_multiple_of(3);
    if t >= SETTLED && day % 3 != 2 {
        stage.put(TOGETHER, wp, false);
        return Look { rows: stage.rows(yarn), next: None };
    }
    // Wayne takes his time, says hello to the goose, and is easily talked into playing.
    let amble = if legs(260) { WAYNE_WALK_1 } else { WAYNE_WALK_2 };
    let (wayne, x, turned) = match t {
        0..=1_199 => (amble, door, false),
        1_200..=6_599 => (amble, walk(t - 1_200, door, wp - 1, 5_400), false),
        6_600..=8_199 => (WAYNE_SNIFFS, if legs(400) { wp - 2 } else { wp - 1 }, false),
        8_200..=11_699 => (amble, wp, true),
        11_700..=13_099 => (amble, walk(t - 11_700, wp, far - 20, 1_400), true),
        13_100..=14_799 => (amble, walk(t - 13_100, far - 20, wp, 1_700), false),
        16_800..=18_599 if bothers => (if legs(700) { WAYNE_DOWN } else { WAYNE_TILT }, wp + 2, false),
        14_800..=15_999 => (WAYNE_YAWNS, wp, false),
        _ => (WAYNE_ASLEEP, wp, false),
    };
    stage.put(wayne, x, turned);
    // Frank does not take his time.
    let trot = if legs(140) { FRANK_TROT_1 } else { FRANK_TROT_2 };
    let (frank, x, turned) = match t {
        0..=1_799 => (trot, walk(t, door, fp - 3, 1_800), false),
        1_800..=3_199 => (FRANK_SITS, fp - 3, false),
        3_200..=4_899 => (trot, walk(t - 3_200, fp - 3, far, 1_700), true),
        4_900..=6_599 => (trot, walk(t - 4_900, far, fp + 1, 1_700), false),
        // Wayne sees to the goose. Frank is exhausted, for as long as that takes.
        6_600..=8_199 => (FRANK_SPRAWLS, fp + 1, false),
        // Play?
        8_200..=11_199 => (if legs(520) { FRANK_BOWS } else { FRANK_SITS }, fp, false),
        11_200..=12_899 => (trot, walk(t - 11_200, fp, far, 1_700), true),
        12_900..=14_599 => (trot, walk(t - 12_900, far, fp, 1_700), false),
        // Round and round, as one must before lying down.
        14_600..=16_799 => (trot, fp, (t / 300) % 2 == 1),
        // Is Wayne asleep? He should be asked.
        16_800..=18_599 if bothers => (if legs(420) { FRANK_BOWS } else { FRANK_SITS }, fp - 2, false),
        16_800..=17_999 => (trot, fp, (t / 300) % 2 == 1),
        18_000..=18_599 => (FRANK_YAWNS, fp, false),
        18_600..=SETTLED => (FRANK_YAWNS, fp, false),
        _ => (if day % 6 == 2 { FRANK_SPRAWLS } else { FRANK_ASLEEP_BACK }, fp, false),
    };
    stage.put(frank, x, turned);
    Look { rows: stage.rows(yarn), next: (t < SETTLED).then_some(TICK) }
}
