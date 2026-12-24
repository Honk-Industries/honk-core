//! The same pages as plain text, for pipes, scripts and screen readers.

use crate::text::{self, Look, Row};
use crate::view;
use std::io::IsTerminal;

/// Never narrower than anything here can be drawn.
pub fn columns() -> usize {
    width_given().max(24)
}

fn width_given() -> usize {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 {
            return ws.ws_col as usize;
        }
    }
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(80)
}

pub fn show(rows: impl IntoIterator<Item = Row>) {
    let look = Look::detect(std::io::stdout().is_terminal());
    let mut out = String::new();
    let w = columns();
    for r in rows.into_iter().flat_map(|r| text::within(r, w)) {
        out += look.paint(&r).trim_end();
        out.push('\n');
    }
    print!("{out}");
}

pub fn page(p: view::Page) {
    show(p.into_iter().map(|l| l.row));
}
