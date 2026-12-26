//! Reading public pages, for a helper that was sent to the web.
//!
//! Reading is not sending. An address is a message to whoever gets it, so no model ever writes one: it
//! picks a number, and only the thread's record can turn that into an address. An address gets there
//! from the owner's own words or from a page that was read. Whoever reads the web holds nothing of the
//! owner's beside its task, and whose words that is made of is checked before it goes (`words`).
//!
//! A page is asked for once, without a cookie, a sign-in or a name. What it says is a stranger's word.
//! Turning it into text is `page`'s work, from the bytes on the shelf: another reader can take its place
//! and gets nothing more to decide.
//!
//! What stays: which of the numbers a model picks tells a site a little. That is narrow, not closed.

use crate::durability::{sha256_hex, ExclusiveLock};
use crate::exec::PrivateFolder;
use crate::http_client::ToolCall;
use crate::interrupt;
use crate::journal::{now_ms, Record, Speaker, Thread, ToolResult};
use crate::page;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder};
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the model calls to open a page.
pub const NAME: &str = "open";
/// Of one page, in bytes. The rest is not read, and the model is told.
const LARGEST: u64 = 4 << 20;
const PATIENCE: Duration = Duration::from_secs(20);
const HOPS: usize = 4;
/// For one page with all it takes: the wait for others, each step of the way, and reading it.
const WHOLE: Duration = Duration::from_secs(45);
/// Requests to one site at a time, from all helpers of a thread.
const AT_ONCE: u32 = 2;
/// A site can ask to be left alone, for no longer than this.
const LONGEST_WAIT: u64 = 3600;
/// Of an address, in bytes.
const LONGEST: usize = 2000;
/// So many seconds nobody tries again what has failed, nor a site that kept two waiting in vain.
const FAILED_FOR: u64 = 30;
/// Links of one page that get a number.
const MOST_LINKS: usize = 1000;
/// Of the owner's addresses, the latest.
const MOST_OFFERED: usize = 50;
/// Of what a page shows at once, in bytes. The whole of it is in its file.
const SHOWN: usize = 4000;

// ---- addresses ----

/// A public address, spelled in one way. Only this file makes one, and never from a model's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address(String);

impl Address {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let bad = |why: &str| Err(format!("not opened: {why}"));
        if raw.len() > LONGEST || raw.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
            return bad("an address that is too long, or with a blank, a backslash or a control character");
        }
        let after = |scheme: &str| raw.get(..scheme.len()).filter(|s| s.eq_ignore_ascii_case(scheme)).map(str::len);
        let Some(at) = after("https://").or_else(|| after("http://")) else {
            return bad("only https addresses are");
        };
        let rest = &raw[at..];
        let (site, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        if site.contains('@') {
            return bad("an address with a name before its site");
        }
        let site = site.strip_suffix(if at == 8 { ":443" } else { ":80" }).unwrap_or(site).to_ascii_lowercase();
        let site = site.strip_suffix('.').unwrap_or(&site);
        check_site(site).map_err(|e| format!("not opened: {e}"))?;
        let path = path.split('#').next().unwrap_or("");
        let (path, query) = path.split_at(path.find('?').unwrap_or(path.len()));
        let mut out = format!("https://{site}{}", without_dots(path));
        for b in query.bytes() {
            encode(&mut out, b);
        }
        Ok(Self(out))
    }

    /// Where a link on this page leads. `None`: nowhere that could be opened, or to this very page.
    fn join(&self, link: &str) -> Option<Self> {
        let link = link.trim();
        let whole = link.split(['/', '?', '#']).next().is_some_and(|s| s.contains(':'));
        let (site, path) = self.0.split_at(8 + self.site().len());
        let path = path.split('?').next().unwrap_or("/");
        let to = match link.as_bytes().first()? {
            b'#' => return None,
            _ if whole => link.to_string(),
            b'/' if link.starts_with("//") => format!("https:{link}"),
            b'/' => format!("{site}{link}"),
            b'?' => format!("{site}{path}{link}"),
            _ => format!("{site}{}{link}", &path[..=path.rfind('/')?]),
        };
        Self::parse(&to.replace(' ', "%20")).ok()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn site(&self) -> &str {
        self.0[8..].split(['/', '?']).next().unwrap_or("")
    }

    /// Whose it is: with and without `www.` is the same.
    fn whose(&self) -> &str {
        self.site().strip_prefix("www.").unwrap_or(self.site())
    }
}

/// A name in the public system of names, in plain letters. A number says nothing about whose it is, and
/// letters of other alphabets can look like these.
fn check_site(site: &str) -> Result<(), String> {
    const OWN: [&str; 9] = ["local", "localhost", "localdomain", "internal", "intranet", "lan", "home", "corp", "arpa"];
    let plain = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    };
    let labels: Vec<&str> = site.split('.').collect();
    let last = labels.last().copied().unwrap_or("");
    if site.contains(':') {
        return Err("another port than the usual one".into());
    }
    if site.len() > 253 || !labels.iter().all(|l| plain(l)) || labels.iter().any(|l| l.starts_with("xn--")) {
        return Err("a site whose name is not in plain letters".into());
    }
    if labels.len() < 2 || last.len() < 2 || !last.bytes().all(|b| b.is_ascii_lowercase()) || OWN.contains(&last) {
        return Err("a number or a name of this network, not of a public site".into());
    }
    Ok(())
}

fn encode(out: &mut String, b: u8) {
    if b.is_ascii_graphic() && !b"\"<>^`{|}".contains(&b) {
        out.push(b as char);
    } else {
        out.push_str(&format!("%{b:02X}"));
    }
}

fn without_dots(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let all: Vec<&str> = path.split('/').skip(1).collect();
    for (i, part) in all.iter().enumerate() {
        let last = i + 1 == all.len();
        // Whoever asks for it takes the other spelling for the same.
        match part.to_ascii_lowercase().replace("%2e", ".").as_str() {
            dots @ ("." | "..") => {
                if dots == ".." {
                    parts.pop();
                }
                if last {
                    parts.push("");
                }
            }
            _ => parts.push(part),
        }
    }
    let mut out = String::from("/");
    parts.join("/").bytes().for_each(|b| encode(&mut out, b));
    out
}

/// The addresses that stand in a text. One within another belongs to that: an archive names what it keeps.
pub fn written(text: &str) -> Vec<Address> {
    let mut out: Vec<Address> = Vec::new();
    let mut seen = HashSet::new();
    let mut end = 0;
    for (at, _) in text.match_indices("http") {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let is_one = rest.starts_with("https://") || rest.starts_with("http://");
        if !is_one || before.is_some_and(char::is_alphanumeric) || at < end && matches!(before, Some('/' | '=')) {
            continue;
        }
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`|\\⟦⟧“”„‘’«»".contains(c);
        let long = (0..=rest.len().min(LONGEST + 1)).rev().find(|i| rest.is_char_boundary(*i)).unwrap_or(0);
        let mut address = rest[..long].split(ends).next().unwrap_or("");
        address = address.split(",http").next().unwrap_or(address);
        end = at + address.len();
        // A bracket at its end is of the sentence, unless it was opened in it.
        let count = |c: char| address.matches(c).count() as i64;
        let mut open = [count('(') - count(')'), count('[') - count(']'), count('{') - count('}')];
        while let Some(last) = address.chars().next_back() {
            match ")]}".find(last) {
                Some(kind) if open[kind] < 0 => open[kind] += 1,
                None if ".,;:!?*_…".contains(last) => {}
                _ => break,
            }
            address = &address[..address.len() - last.len_utf8()];
        }
        if let Ok(new) = Address::parse(address) {
            if seen.insert(new.0.clone()) {
                out.push(new);
            }
        }
    }
    out
}

// ---- their numbers ----

/// What a thread may open, in the order of its numbers. The first is 1.
pub(crate) fn known(t: &Thread) -> Vec<&str> {
    t.records.iter().flat_map(new_in).map(String::as_str).collect()
}

/// The addresses that get their numbers with a record.
pub(crate) fn new_in(r: &Record) -> &[String] {
    match r {
        Record::Say { offers, .. } => offers,
        Record::Page { links, .. } | Record::Search { links, .. } => links,
        _ => &[],
    }
}

/// The address a call to `open` is about.
pub fn meant<'a>(arguments: &str, known: &[&'a str]) -> Option<&'a str> {
    let v: Value = serde_json::from_str(arguments).ok()?;
    let n = usize::try_from(v["number"].as_u64()?).ok()?;
    known.get(n.checked_sub(1)?).copied()
}

/// What the owner's words let a web helper open, if he has said it in this thread or its lead has.
/// Only what is new gets a number.
pub(crate) fn offers(t: &Thread, by: Option<Speaker>, text: &str, of_lead: &[String]) -> Vec<String> {
    if !t.terms().is_some_and(|t| t.web) {
        return Vec::new();
    }
    let own = by.is_none_or(|b| b == Speaker::Owner);
    let own = if own { written(text) } else { Vec::new() }.into_iter();
    let all = own.chain(of_lead.iter().filter_map(|a| Address::parse(a).ok()));
    let known = known(t);
    all.map(|a| a.0).filter(|a| !known.contains(&a.as_str())).collect()
}

/// The addresses that the owner wrote in this thread. Not what came through a pipe.
pub(crate) fn of_owner(t: &Thread) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in &t.records {
        if let Record::Say { text, by: None | Some(Speaker::Owner), .. } = r {
            let new = written(text).into_iter().map(|a| a.0);
            new.for_each(|a| {
                out.retain(|o| *o != a);
                out.push(a);
            });
        }
    }
    out.split_off(out.len().saturating_sub(MOST_OFFERED))
}

/// How a helper is told what it can open first. `before`: how many numbers there were.
pub(crate) fn told(offers: &[String], before: usize) -> String {
    let [a, b] = page::MARKS;
    let all = offers.iter().enumerate().map(|(i, o)| format!("\n{a}{}{b} {o}", before + i + 1)).collect::<String>();
    format!("[from Skein: the user wrote these addresses, and you can open them]{all}")
}

/// The links of a page, each with the number it has or gets.
pub struct Links {
    page: Address,
    base: Address,
    numbers: HashMap<String, usize>,
    known: Vec<String>,
    new: Vec<String>,
}

impl Links {
    pub fn new(page: Address, known: Vec<String>) -> Self {
        let numbers = known.iter().enumerate().map(|(i, k)| (k.clone(), i + 1)).collect();
        Self { base: page.clone(), page, numbers, known, new: Vec::new() }
    }

    pub(crate) fn based_on(&mut self, link: &str) {
        self.base = self.page.join(link).unwrap_or(self.base.clone());
    }

    pub(crate) fn number(&mut self, link: &str) -> Option<usize> {
        let to = self.base.join(link).filter(|a| *a != self.page)?.0;
        if let Some(n) = self.numbers.get(&to) {
            return Some(*n);
        }
        if self.new.len() >= MOST_LINKS {
            return None;
        }
        self.new.push(to.clone());
        let n = self.known.len() + self.new.len();
        self.numbers.insert(to, n);
        Some(n)
    }

    fn of(&self, n: usize) -> &str {
        self.known.iter().chain(&self.new).nth(n - 1).map_or("", String::as_str)
    }
}

// ---- asking for a page ----

/// Whether anybody can be reached by this number, and not only somebody in this network.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation())
                && !matches!((a, b, c), (0 | 224.., ..) | (100, 64..=127, _) | (198, 18 | 19, _))
                && !matches!((a, b, c), (192, 0, 0) | (192, 88, 99))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // How a network without old numbers reaches them.
                return is_public(Ipv4Addr::from(((s[6] as u32) << 16) | s[7] as u32).into());
            }
            // Of those given out, all but the ones that hold another number or are for examples.
            s[0] & 0xe000 == 0x2000
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
                && s[0] != 0x2002
                && !(s[0] == 0x3fff && s[1] < 0x1000)
                && ip != Ipv6Addr::UNSPECIFIED
        }
    }
}

/// The numbers of a site, looked up once. One that is not public spoils all: it would be a way in.
fn look_up(site: &str) -> Result<Vec<SocketAddr>, String> {
    let all = match pretend().map(|p| p.numbers(site)) {
        Some(all) => all,
        None => (site, 443).to_socket_addrs().map_err(|e| format!("{site} was not found: {e}"))?.collect(),
    };
    match all.iter().find(|a| !is_public(a.ip())) {
        _ if all.is_empty() => Err(format!("{site} was not found")),
        Some(a) => Err(format!("not opened: {site} leads to {}, which is no public address", a.ip())),
        None => Ok(all),
    }
}

/// The web of the tests: a program on this machine. It is not in a Skein that was built to be used.
struct Pretend {
    at: SocketAddr,
    names: Value,
}

#[cfg(debug_assertions)]
fn pretend() -> Option<Pretend> {
    let v: Value = serde_json::from_str(&std::env::var("SKEIN_PRETEND_WEB").ok()?).ok()?;
    Some(Pretend { at: v["at"].as_str()?.parse().ok()?, names: v["names"].clone() })
}

#[cfg(not(debug_assertions))]
fn pretend() -> Option<Pretend> {
    None
}

impl Pretend {
    /// For some names another number each time it is asked.
    fn numbers(&self, site: &str) -> Vec<SocketAddr> {
        static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let own = json!(["93.184.215.14"]);
        let all = self.names.get(site).unwrap_or(&own).as_array().cloned().unwrap_or_default();
        let all = all.get(n % all.len().max(1)).and_then(Value::as_array).cloned().unwrap_or(all);
        all.iter().filter_map(|ip| Some(SocketAddr::new(ip.as_str()?.parse().ok()?, 443))).collect()
    }
}

/// What a site answered: a page, or where else it is.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Got {
    /// The addresses it went through, the last one being that of the page.
    way: Vec<String>,
    at: u64,
    kind: String,
    /// The day the site gives it.
    dated: Option<String>,
    /// On another site, where nothing was asked.
    elsewhere: Option<String>,
    cut: bool,
    #[serde(skip)]
    body: Vec<u8>,
}

struct Reply {
    status: u16,
    to: Option<String>,
    wait: Option<u64>,
    kind: String,
    dated: Option<String>,
    body: Vec<u8>,
}

/// One request. The number that was checked is the one that is called: nobody asks for it again.
fn ask(address: &Address, left: Duration) -> Result<Reply, String> {
    let site = address.site();
    let numbers = look_up(site)?;
    let (url, to) = match pretend() {
        Some(p) => (address.0.replacen("https", "http", 1), vec![p.at]),
        None => (address.0.clone(), numbers.clone()),
    };
    let agent = ureq::AgentBuilder::new()
        .resolver(move |_: &str| Ok(to.clone()))
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(PATIENCE.min(left))
        .build();
    let mut request = agent
        .get(&url)
        .set("User-Agent", "Mozilla/5.0 (compatible; skein)")
        .set("Accept", "text/markdown, text/html;q=0.9, text/plain;q=0.8, */*;q=0.1");
    if pretend().is_some() {
        request = request.set("X-Number", &numbers[0].ip().to_string());
    }
    let reply = match request.call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        // Its own words can hold the address, which is known.
        Err(ureq::Error::Transport(t)) => return Err(format!("{site} did not answer: {}", t.kind())),
    };
    let head = |name: &str| reply.header(name).map(|v| v.chars().filter(|c| !c.is_control()).take(2000).collect());
    if head("Content-Encoding").is_some_and(|e: String| !e.is_empty() && !e.eq_ignore_ascii_case("identity")) {
        return Err(format!("{site} sent the page packed, which it was not asked for"));
    }
    let mut out = Reply {
        status: reply.status(),
        to: head("Location"),
        wait: head("Retry-After").and_then(|w: String| w.trim().parse().ok()),
        kind: head("Content-Type").unwrap_or_default().to_ascii_lowercase(),
        dated: head("Last-Modified"),
        body: Vec::new(),
    };
    if (200..300).contains(&out.status) {
        let read = reply.into_reader().take(LARGEST + 1).read_to_end(&mut out.body);
        read.map_err(|e| format!("{site} broke off: {e}"))?;
    }
    Ok(out)
}

/// The status of a reply, how long it asks to be left alone, and its body.
type Answer = (u16, Option<u64>, Vec<u8>);

/// One request to a service of his, with a key in one header. Also whether it was sent, if there is no answer.
pub(crate) fn post(
    url: &str,
    (name, key): (&str, &str),
    body: &Value,
    left: Duration,
    largest: usize,
) -> Result<Answer, (bool, String)> {
    let address = Address::parse(url).map_err(|e| (false, e))?;
    let site = address.site();
    let numbers = look_up(site).map_err(|e| (false, e))?;
    let (url, to) = match pretend() {
        Some(p) => (address.0.replacen("https", "http", 1), vec![p.at]),
        None => (address.0.clone(), numbers),
    };
    let agent = ureq::AgentBuilder::new()
        .resolver(move |_: &str| Ok(to.clone()))
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(left)
        .build();
    let request = agent.post(&url).set("Content-Type", "application/json").set("User-Agent", "skein").set(name, key);
    let reply = match request.send_bytes(body.to_string().as_bytes()) {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => {
            let sent = !matches!(t.kind(), ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed);
            return Err((sent, format!("{site} did not answer: {}", t.kind())));
        }
    };
    let (status, wait) = (reply.status(), reply.header("Retry-After").and_then(|w| w.trim().parse().ok()));
    let mut raw = Vec::new();
    let read = reply.into_reader().take(largest as u64 + 1).read_to_end(&mut raw);
    read.map_err(|e| (true, format!("{site} broke off: {}", e.kind())))?;
    if raw.len() > largest {
        return Err((true, format!("{site} sent more than {largest} bytes")));
    }
    Ok((status, wait, raw))
}

// ---- the shelf ----

/// Where the helpers of one thread share what they fetched, so that none asks for what another has. It
/// lies in the folder of their lead, lasts for one turn of it and is nobody else's. There is no process
/// that looks after it: locks of the system keep them apart, and end with whoever held them.
pub struct Shelf {
    dir: PathBuf,
    here: Option<ExclusiveLock>,
}

impl Shelf {
    /// `thread`: the folder of the lead.
    pub fn open(thread: &Path) -> Result<Self, String> {
        let dir = thread.join("web");
        let bad = |e: io::Error| format!("the folder for pages: {e}");
        for _ in 0..100 {
            // If nobody is here, what lies here is from one that was killed.
            sweep(&dir).map_err(bad)?;
            DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(bad)?;
            let here = ExclusiveLock::try_folder(&dir, false).or_else(gone).map_err(bad)?;
            // Somebody may be clearing it away just now, or has since.
            if let Some(here) = here.filter(|h| h.is(&dir)) {
                return Ok(Self { dir, here: Some(here) });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("the folder for pages is not free".into())
    }

    /// Wait for a turn. Nobody listens any more to one who gets it too late, so that one asks for nothing.
    pub(crate) fn lock(&self, name: &str, until: Instant) -> Result<ExclusiveLock, String> {
        let file = self.dir.join(format!("{name}.lock"));
        let held = ExclusiveLock::acquire(&file).map_err(|e| format!("wait for a page: {e}"))?;
        if Instant::now() >= until {
            Err("its time was up".into())
        } else {
            Ok(held)
        }
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Whole or not at all, for all who share it.
    pub(crate) fn keep(&self, name: &str, what: &[u8]) -> io::Result<()> {
        let new = self.file(&format!("{name}.new"));
        fs::write(&new, what)?;
        fs::rename(new, self.file(name))
    }

    /// Keep in mind a folder outside of this one, so that it goes even if whoever made it is killed.
    pub(crate) fn minds(&self, folder: &PrivateFolder) -> Result<(), String> {
        let name = folder.0.file_name().ok_or("a folder without a name")?;
        symlink(&folder.0, self.dir.join(name)).map_err(|e| format!("the folder for pages: {e}"))
    }

    /// A page, from here (`true`) or from its site. Whoever wants the same one at the same time waits for it.
    fn get(&self, address: &Address, until: Instant) -> Result<(Got, bool), String> {
        let name = &sha256_hex(address.0.as_bytes())[..32];
        let _turn = self.lock(name, until)?;
        let file = self.dir.join(name);
        if let Some(got) = read(&file) {
            return Ok((got, true));
        }
        let not = self.dir.join(format!("{name}-not"));
        if let Some(why) = said_until(&not) {
            return Err(why.0);
        }
        let got = self.fetch(address, until);
        match &got {
            // Without either the next one asks again, and nothing else is lost.
            Ok(got) => drop(write(&file, got)),
            // Whoever waited for it need not find out for itself, unless it was only that time was up here.
            Err(why) if Instant::now() < until && said_until(&self.until(address)).is_none() => {
                say_until(&not, now_ms() / 1000 + FAILED_FOR, why)
            }
            Err(_) => {}
        }
        got.map(|got| (got, false))
    }

    fn fetch(&self, address: &Address, until: Instant) -> Result<Got, String> {
        let mut at = address.clone();
        let mut way = Vec::new();
        while way.len() <= HOPS {
            // Another one may have come here by a different way.
            let here = self.dir.join(&sha256_hex(at.0.as_bytes())[..32]);
            if let Some(got) = read(&here).filter(|_| !way.is_empty()) {
                way.extend(got.way);
                return Ok(Got { way, ..got });
            }
            way.push(at.0.clone());
            let r = self.ask(&at, until)?;
            let to = r.to.as_deref().filter(|_| matches!(r.status, 301 | 302 | 303 | 307 | 308));
            let to = to.map(|to| at.join(to).ok_or("it leads to nothing that can be opened")).transpose()?;
            let elsewhere = to.as_ref().filter(|t| t.whose() != address.whose()).map(|t| t.0.clone());
            match to {
                Some(to) if elsewhere.is_none() => {
                    at = to;
                    continue;
                }
                None if !(200..300).contains(&r.status) => return Err(format!("HTTP {}", r.status)),
                _ => {}
            }
            let cut = r.body.len() as u64 > LARGEST;
            let mut got = Got { way, at: now_ms(), kind: r.kind, dated: r.dated, elsewhere, cut, body: r.body };
            got.body.truncate(LARGEST as usize);
            if got.way.len() > 1 {
                let _ = write(&here, &Got { way: got.way.last().cloned().into_iter().collect(), ..got.clone() });
            }
            return Ok(got);
        }
        Err("it leads from one address to the next without end".into())
    }

    /// Where it stands until when the site of this address is left alone.
    fn until(&self, address: &Address) -> PathBuf {
        self.dir.join(format!("{}-until", &sha256_hex(address.whose().as_bytes())[..32]))
    }

    /// One of the places a site has, whichever is free first or else soon.
    fn place(&self, site: &str, until: Instant) -> Result<ExclusiveLock, String> {
        let own = std::process::id() % AT_ONCE;
        for n in (0..AT_ONCE).map(|n| (own + n) % AT_ONCE) {
            let free = ExclusiveLock::try_acquire(&self.dir.join(format!("{site}-{n}.lock")));
            if let Some(place) = free.map_err(|e| format!("wait for a page: {e}"))? {
                return Ok(place);
            }
        }
        self.lock(&format!("{site}-{own}"), until)
    }

    /// Not too many at once for one site, and none while it wants to be left alone or answers nobody.
    fn ask(&self, address: &Address, by: Instant) -> Result<Reply, String> {
        let site = &sha256_hex(address.whose().as_bytes())[..32];
        let _place = self.place(site, by)?;
        let (until, silent) = (self.until(address), self.dir.join(format!("{site}-silent")));
        let now = now_ms() / 1000;
        if let Some((why, till)) = said_until(&until) {
            return Err(format!("{why} for {}; go on with other pages", crate::engine::counted(till - now, "second")));
        }
        let leave = |why: String, seconds: u64| {
            say_until(&until, now_ms() / 1000 + seconds, &why);
            format!("{why} for {}; go on with other pages", crate::engine::counted(seconds, "second"))
        };
        let began = Instant::now();
        let reply = match ask(address, by.saturating_duration_since(began)) {
            Ok(reply) => reply,
            Err(e) if began.elapsed() < PATIENCE => return Err(e),
            Err(e) if silent.exists() => {
                let _ = fs::remove_file(&silent);
                leave(format!("{} did not answer twice in a row, and is left alone", address.site()), FAILED_FOR);
                return Err(e);
            }
            Err(e) => {
                let _ = fs::write(&silent, "");
                return Err(e);
            }
        };
        let _ = fs::remove_file(&silent);
        if matches!(reply.status, 429 | 503) {
            let wait = reply.wait.unwrap_or(FAILED_FOR).clamp(1, LONGEST_WAIT);
            return Err(leave(format!("{} asks to be left alone", address.site()), wait));
        }
        Ok(reply)
    }
}

/// What holds until then, for all who share these pages.
pub(crate) fn say_until(file: &Path, until: u64, what: &str) {
    let _ = fs::write(file, format!("{until} {what}"));
}

pub(crate) fn said_until(file: &Path) -> Option<(String, u64)> {
    let said = fs::read_to_string(file).ok()?;
    let (until, what) = said.split_once(' ')?;
    let until: u64 = until.parse().ok()?;
    (until > now_ms() / 1000).then(|| (what.to_string(), until))
}

impl Drop for Shelf {
    /// The last one to leave clears it away.
    fn drop(&mut self) {
        self.here = None;
        let _ = sweep(&self.dir);
    }
}

fn gone<T>(e: io::Error) -> io::Result<Option<T>> {
    if e.kind() == io::ErrorKind::NotFound {
        return Ok(None);
    }
    Err(e)
}

/// Delete a shelf that nobody uses, and the folders it keeps in mind.
fn sweep(dir: &Path) -> io::Result<()> {
    let Some(_alone) = ExclusiveLock::try_folder(dir, true).or_else(gone)?.filter(|h| h.is(dir)) else {
        return Ok(());
    };
    let temp = fs::canonicalize(std::env::temp_dir())?;
    for e in fs::read_dir(dir)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("skein-")) {
        // Its name says where it is, not only where the link leads.
        let folder = temp.join(e.file_name());
        if fs::read_link(e.path()).is_ok_and(|to| to == folder) && folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            drop(PrivateFolder(folder));
        }
    }
    fs::remove_dir_all(dir)
}

fn write(file: &Path, got: &Got) -> io::Result<()> {
    let new = file.with_extension("new");
    fs::write(&new, [serde_json::to_vec(&(got.body.len(), got))?.as_slice(), b"\n", &got.body].concat())?;
    fs::rename(new, file)
}

fn read(file: &Path) -> Option<Got> {
    let raw = fs::read(file).ok()?;
    let ends = raw.iter().position(|b| *b == b'\n')?;
    let (long, got): (usize, Got) = serde_json::from_slice(&raw[..ends]).ok()?;
    let body = raw[ends + 1..].to_vec();
    // A page that lost its end would pass for a whole one.
    (body.len() == long).then_some(Got { body, ..got })
}

// ---- opening one ----

pub fn tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": "Open a public page by its number: that of an address the user wrote, or of a link ⟦n⟧ on \
                a page you opened. There is no way to open any other address. It is kept as N.txt in your folder, \
                with all its text and at its end where each link leads, and you are shown its headings and the parts \
                that fit your task, each line with its number. Pages that are made by scripts come back nearly \
                empty, and nothing can be sent, filled in or signed in to.",
            "parameters": {
                "type": "object",
                "additionalProperties": false,
                "required": ["number"],
                "properties": {
                    "number": {"type": "integer", "minimum": 1},
                    "look_for": {"type": "string", "description": "Other words that the page may use for what you \
                        look for, a few of them: parts of it are found by their words, not by what they mean. They \
                        only choose what you are shown, and are sent to nobody."}
                }
            }
        }
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    number: usize,
    #[serde(default)]
    look_for: Option<String>,
}

pub fn is_call(arguments: &str) -> bool {
    serde_json::from_str::<Args>(arguments).is_ok()
}

/// Open a page. Also what goes on record before the result: what was read, and the numbers it brings.
pub(crate) fn open(
    t: &Thread,
    shelf: &Arc<Shelf>,
    call: &ToolCall,
    id: &str,
    left: Duration,
) -> (ToolResult, Option<Record>) {
    let said = |ran: bool, error: Option<String>, mut content: Value| {
        if let Some(e) = &error {
            content["error"] = json!(e);
        }
        ToolResult { ran, error, content: content.to_string(), used: None }
    };
    let args: Args = match serde_json::from_str(&call.function.arguments) {
        Ok(args) => args,
        Err(e) => return (said(false, Some(format!("invalid_tool_arguments: {e}")), json!({})), None),
    };
    let known = known(t);
    let Some(Ok(address)) = args.number.checked_sub(1).and_then(|n| known.get(n)).map(|a| Address::parse(a)) else {
        let error = format!("there is no number {}: they go from 1 to {}", args.number, known.len());
        return (said(false, Some(error), json!({})), None);
    };
    let (shelf, to, time) = (Arc::clone(shelf), address.clone(), WHOLE.min(left));
    let until = Instant::now() + time;
    let (got, shared) = match interrupt::beside(move || shelf.get(&to, until), time) {
        Ok(Ok(got)) => got,
        Err(e) if left > WHOLE && e.starts_with("timed_out") => {
            let error = format!("{} is slow, and others wait for it too; go on with other pages", address.site());
            return (said(true, Some(error), json!({"address": address.0})), None);
        }
        Ok(Err(e)) | Err(e) => return (said(true, Some(e), json!({"address": address.0})), None),
    };
    let [a, b] = page::MARKS;
    let number = args.number;
    let page = Address(got.way.last().cloned().unwrap_or(address.0));
    let known: Vec<String> = known.iter().map(|k| k.to_string()).collect();
    let record = |text: page::Text, links: Vec<String>, got: &Got| Record::Page {
        id: id.to_string(),
        number: number as u64,
        way: got.way.clone(),
        read_at: got.at,
        shared,
        sha256: sha256_hex(&got.body),
        bytes: got.body.len() as u64,
        hidden: text.hidden,
        dated: got.dated.clone(),
        title: text.title,
        text: text.text,
        links,
    };
    if let Some(to) = &got.elsewhere {
        let mut links = Links::new(page, known);
        let Some(n) = links.number(to) else {
            return (said(true, Some("it leads to another site, which cannot be opened".into()), json!({})), None);
        };
        let content = json!({"output": format!("Nothing was read: this leads to another site, {a}{n}{b} {to}\nOpen \
            that number if you want it.")});
        return (said(true, None, content), Some(record(page::Text::default(), links.new, &got)));
    }
    let wanted = task(t).to_string() + " " + args.look_for.as_deref().unwrap_or("");
    let from = page.clone();
    // Whatever a page is made of, he can stop this, and time goes on.
    let work = move || read_it(&got, from, known, &wanted).map(|r| (r, got));
    let ((mut text, links, output, headings), got) = match interrupt::beside(work, left) {
        Ok(Ok(read)) => read,
        Ok(Err(e)) | Err(e) => return (said(true, Some(e), json!({"address": page.0})), None),
    };
    let mut content = json!({
        "file": format!("{number}.txt"),
        "address": page.0,
        "read": utc(got.at),
        "output": output,
    });
    let mut more = |key: &str, v: Option<String>| v.into_iter().for_each(|v| content[key] = json!(v));
    more("title", text.title.clone());
    more("site_dates_it", got.dated.clone());
    more("headings", Some(headings).filter(|o| !o.is_empty()));
    more("missing", got.cut.then(|| format!("all after the first {LARGEST} bytes: it is a larger page")));
    let mut doubt = Vec::new();
    if text.text.len() < 400 && got.body.len() > 8 * text.text.len() + 1000 {
        doubt.push("there is hardly any text in it: perhaps scripts make this page, and none was run".to_string());
    }
    // GitHub sends only some names of a large folder as a list, and all of them as data.
    if text.for_scripts > 20_000.max(text.text.len() + text.rest.len()) {
        doubt.push(format!(
            "it also holds {} kB of data that only its scripts would show: a long list or discussion may be missing parts",
            text.for_scripts / 1000
        ));
    }
    let lost = text.text.matches(char::REPLACEMENT_CHARACTER).count();
    if lost > 0 {
        doubt.push(format!(
            "{lost} characters of it cannot be read, as it is written in a way that Skein does not know"
        ));
    }
    more("doubt", Some(doubt.join("; ")).filter(|d| !d.is_empty()));
    content["lines"] = json!(text.text.lines().count());
    // Where each leads stands in its file, once, and so does what is around its main part.
    let mut labels = std::mem::take(&mut text.labels);
    labels.sort();
    labels.dedup_by_key(|l| l.0);
    let rest = std::mem::take(&mut text.rest);
    if !rest.is_empty() {
        content["around_it"] = json!("menus and other text outside of its main part are at the end of its file");
        text.text.push_str("\n\nOutside of the main part of the page:\n");
        text.text.push_str(&rest);
    }
    if !labels.is_empty() {
        content["links"] = json!(format!("{} in it, listed at the end of its file", labels.len()));
        text.text.push_str("\n\nWhere the links lead:\n");
        let line = |(n, label): &(usize, String)| {
            let label: String = label.chars().take(200).collect();
            format!("{a}{n}{b} {} {label}", links.of(*n)).trim_end().to_string()
        };
        text.text.push_str(&labels.iter().map(line).collect::<Vec<_>>().join("\n"));
    }
    (said(true, None, content), Some(record(text, links.new, &got)))
}

/// The page as text, its links, and what of it is shown: the parts that are wanted, and its headings.
type AsRead = (page::Text, Links, String, String);

fn read_it(got: &Got, from: Address, known: Vec<String>, wanted: &str) -> Result<AsRead, String> {
    let mut links = Links::new(from, known);
    let text = as_text(got, &mut links)?;
    let (shown, headings) = (page::passages(&text.text, wanted, SHOWN), page::outline(&text.text));
    Ok((text, links, shown, headings))
}

/// What this helper was last asked.
fn task(t: &Thread) -> &str {
    let last = t.records.iter().rev().find_map(|r| match r {
        Record::Say { text, .. } => Some(text.as_str()),
        _ => None,
    });
    last.unwrap_or("")
}

/// What browsers take 0x80 to 0x9f for, whichever of the western alphabets a page names. Left out, a dash
/// would be missing between two numbers.
const WINDOWS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’',
    '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Whoever reads a page gets bytes that are here and what they are said to be, and no network.
fn as_text(got: &Got, links: &mut Links) -> Result<page::Text, String> {
    let kind = got.kind.split(';').next().unwrap_or("").trim();
    let begins = String::from_utf8_lossy(&got.body[..got.body.len().min(2048)]).to_ascii_lowercase();
    let is_html = match kind {
        "" => begins.contains("<html") || begins.contains("<!doctype html"),
        _ => kind == "text/html" || kind == "application/xhtml+xml",
    };
    let names = ["json", "xml", "yaml", "toml", "javascript", "x-sh", "sql", "x-ndjson"];
    let of_text = kind.is_empty()
        || kind.starts_with("text/")
        || kind
            .strip_prefix("application/")
            .is_some_and(|k| names.iter().any(|n| k == *n || k.ends_with(&format!("+{n}"))));
    if !of_text && !is_html || got.body.contains(&0) && !is_html {
        return Err(match of_text {
            true => "it holds bytes that are not text".to_string(),
            false => format!("it is no page of text but {}", if kind.is_empty() { "something else" } else { kind }),
        });
    }
    let said = |s: &str| s.split("charset=").nth(1).map(|c| c.trim_start_matches(['"', '\'']).to_string());
    let charset = said(&got.kind).or_else(|| said(&begins).filter(|_| is_html)).unwrap_or_default();
    let western = ["iso-8859-1", "windows-1252", "latin1", "iso-8859-15"].iter().any(|w| charset.starts_with(w));
    let words = match std::str::from_utf8(&got.body) {
        Err(_) if western => {
            let one = |b: &u8| match b {
                0x80..=0x9f => WINDOWS[usize::from(b - 0x80)],
                0xa4 if charset.starts_with("iso-8859-15") => '€',
                b => *b as char,
            };
            got.body.iter().map(one).collect()
        }
        _ => String::from_utf8_lossy(&got.body),
    };
    Ok(if is_html { page::html(&words, links) } else { page::other(&words, links) })
}

pub(crate) fn utc(unix_ms: u64) -> String {
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&((unix_ms / 1000) as _), &mut t) };
    format!("{}-{:02}-{:02} {:02}:{:02} UTC", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min)
}

// ---- its pages, for commands and for whoever sent it ----

/// Put a page where the commands of its helper find it.
pub(crate) fn lay(folder: &Path, page: &Record) -> Result<(), String> {
    match page {
        Record::Page { number, text, .. } if !text.is_empty() => {
            fs::write(folder.join(format!("{number}.txt")), format!("{text}\n"))
                .map_err(|e| format!("keep a page: {e}"))
        }
        Record::Search { number, text, .. } => fs::write(folder.join(format!("s{number}.txt")), format!("{text}\n"))
            .map_err(|e| format!("keep what a search brought: {e}")),
        _ => Ok(()),
    }
}

/// A page as it was read, or what a search brought, by the name its helper knows it by (`7.txt`, `s2.txt`): what
/// it is, and its text, the lines as they were counted then.
pub fn shown<'a>(file: &str, records: &'a [Record]) -> Option<([String; 2], &'a str)> {
    records.iter().rev().find_map(|r| match r {
        Record::Page { number, way, read_at, text, title, .. }
            if !text.is_empty() && file == format!("{number}.txt") =>
        {
            let title = title.as_deref().map_or(String::new(), |t| format!("{t} · "));
            Some(([way.last()?.clone(), format!("{title}as it was {}", utc(*read_at))], text.as_str()))
        }
        Record::Search { number, by, queries, asked_at, text, .. } if file == format!("s{number}.txt") => Some((
            [queries.join(" · "), format!("what {by} showed of pages, none of them opened, {}", utc(*asked_at))],
            text.as_str(),
        )),
        _ => None,
    })
}

/// What an answer names as `7.txt` or `7.txt:120`, for whoever has no such files: which page that is, when
/// it was read, and what of it is not so.
pub fn sources(answer: &str, records: &[Record]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, _) in answer.match_indices(".txt") {
        let before = &answer[..at];
        let digits = before.len() - before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let Ok(number) = before[before.len() - digits..].parse::<u64>() else { continue };
        // What a search showed is not the page. Whoever reads the answer has to know which it was.
        let ahead = &before[..before.len() - digits];
        let searched = ahead.ends_with('s') && !ahead[..ahead.len() - 1].ends_with(char::is_alphanumeric);
        if searched {
            let by = records.iter().find_map(|r| match r {
                Record::Search { number: n, by, asked_at, .. } if *n == number => {
                    Some(format!("what {by} showed of pages, asked {}; no page that was opened", utc(*asked_at)))
                }
                _ => None,
            });
            let said = by.map_or(format!("s{number}.txt: it made no such search"), |b| format!("s{number}.txt is {b}"));
            if !out.contains(&said) {
                out.push(said);
            }
            continue;
        }
        let page = records.iter().rev().find_map(|r| match r {
            Record::Page { number: n, way, read_at, text, .. } if *n == number && !text.is_empty() => {
                Some((way, read_at, text))
            }
            _ => None,
        });
        let line = answer[at + 4..].strip_prefix(':').unwrap_or("");
        let line = line[..line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len()].parse::<usize>();
        let said = match (page, line) {
            (None, _) => format!("{number}.txt: it opened no such page"),
            (Some((_, _, text)), Ok(line)) if line == 0 || line > text.lines().count() => {
                format!("{number}.txt:{line}: that page has no such line")
            }
            (Some((way, at, _)), _) => {
                format!("{number}.txt is {}, read {}", way.last().map_or("", String::as_str), utc(*at))
            }
        };
        if !out.contains(&said) {
            out.push(said);
        }
    }
    out
}
