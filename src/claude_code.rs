//! Claude on the owner's plan, through the Claude Code he installed and signed in to.
//!
//! Claude Code only carries requests here. It gets the conversation from the journal, has no tool
//! but Skein's `exec`, which Skein runs, and is gone when the turn is over. Skein never sees the
//! sign-in. One process serves one turn: each step hands it the results that are on record by then.
//!
//! What Skein can't hold it to, and only says (`DESIGN.md`): the bytes it sends, that it adds lines
//! of its own, that it asks again in another form after a refusal, and what its next version does.

use crate::exec::{homes, plain_path, PrivateFolder};
use crate::follow::Live;
use crate::helpers;
use crate::http_client::{parse_tool_calls_value, ModelReply, ReplyStatus};
use crate::interrupt::{is_cancelled, sleep, wake};
use crate::journal::Turn;
use crate::money::BillingOutcome;
use crate::{search, web};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

pub const BASE_URL: &str = "https://api.anthropic.com";
/// What `--effort` knows.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// How Claude Code calls the tools that Skein gives it.
const OURS: &str = "mcp__skein__";
const SIGN_IN: &str = "sign in with: skein login claude";
/// The plans with an allowance, as Claude Code names them. Any other may be billed by use.
const PLANS: [&str; 3] = ["Claude Pro", "Claude Max", "Claude Team"];
const ENDED: &str = "Claude Code ended without a reply";

/// It starts nothing but Apple's Keychain tool, opens nothing in a home folder but its own files,
/// and writes nowhere else. What is allowed names `file-read-data` because the `deny` does: a rule
/// for all of `file-read*` would not take that back.
const PROFILE: &str = r#"(version 1)
(allow default)
(deny process-exec*)
(allow process-exec* (literal (param "PROGRAM")) (literal "/usr/bin/security"))
(deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath (param "HOME")))
(deny file-write*)
(allow file-read-data (literal (param "PROGRAM")) (literal (param "PREFERENCES")))
(allow file-read-data file-write* (prefix (param "OWN")) (subpath (param "KEYCHAINS")) (subpath (param "TMP")))
(allow file-write* (subpath "/dev"))"#;

/// One request for each step, nothing left out, nothing on its own initiative.
const SWITCHES: [&str; 19] = [
    "CLAUDE_CODE_MAX_RETRIES=0",
    "CLAUDE_CODE_DISABLE_NONSTREAMING_FALLBACK=1",
    "CLAUDE_CODE_NO_MODEL_FALLBACK=1",
    "CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK=1",
    "CLAUDE_CODE_DISABLE_REFUSAL_RETRY=1",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
    "DISABLE_UPDATES=1",
    "DISABLE_COMPACT=1",
    "CLAUDE_CODE_DISABLE_ATTACHMENTS=1",
    "CLAUDE_CODE_DISABLE_ENVIRONMENT_INFO=1",
    "CLAUDE_CODE_DISABLE_AUTO_MEMORY=1",
    "CLAUDE_CODE_DISABLE_ULTRATHINK=1",
    "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1",
    "CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS=0",
    // As long as the longest turn: a lead waits in one call for all its helpers.
    "MCP_TOOL_TIMEOUT=28800000",
    // And it hears nothing until they are done.
    "CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT=28800000",
    "CLAUDE_CODE_SDK_MCP_TOOL_IDLE_TIMEOUT=28800000",
    // Otherwise a long result is cut, and the whole of it kept in a file.
    "MAX_MCP_OUTPUT_TOKENS=1000000",
    "CLAUDE_CODE_MAX_MCP_DESCRIPTION_LENGTH=100000",
];

/// What does not depend on the conversation. `tools` are in the chat completions form.
pub fn params(model: &str, effort: Option<&str>, tools: &[Value]) -> Value {
    let mut p = json!({"model": model});
    if let Some(effort) = effort {
        p["effort"] = json!(effort);
    }
    let tool = |t: &Value| {
        let f = &t["function"];
        json!({"name": f["name"], "description": f["description"], "inputSchema": f["parameters"],
            "_meta": {"anthropic/maxResultSizeChars": 2_000_000, "anthropic/alwaysLoad": true}})
    };
    if !tools.is_empty() {
        p["tools"] = tools.iter().map(tool).collect();
    }
    p
}

/// The names of the tools it is given, as it calls them.
fn names(tools: &Value) -> Vec<String> {
    let all = tools.as_array().into_iter().flatten();
    all.filter_map(|t| Some(format!("{OURS}{}", t["name"].as_str()?))).collect()
}

/// How long the provider keeps the conversation. A helper is done soon.
fn keeps(request: &Value) -> &str {
    request["cache"].as_str().unwrap_or("1h")
}

/// Text that cannot close what it stands in. In JSON, `\/` still means `/`.
fn inside(text: &str) -> String {
    ["user", "assistant", "result"]
        .iter()
        .fold(text.to_string(), |t, tag| t.replace(&format!("</{tag}>"), &format!("<\\/{tag}>")))
}

/// The conversation as text, because Claude Code takes only messages of a user. What a turn adds
/// comes after everything before it, so the provider's cache holds.
pub fn content(turns: &[Turn], params: &Value) -> Value {
    let words = |t: String| json!({"type": "text", "text": t});
    let mut blocks = vec![words(
        "This is the conversation so far. <user> is the person you work for. <assistant> is what \
                           you, or another model before you, answered and ran, each command with its result. \
                           Answer the last <user>, and do not write these tags."
            .to_string(),
    )];
    let mut work = String::new();
    for turn in turns {
        match turn {
            Turn::User(text, pictures) => {
                if !work.is_empty() {
                    blocks.push(words(format!("<assistant>\n{}</assistant>", std::mem::take(&mut work))));
                }
                for p in *pictures {
                    blocks.push(words(inside(&p.label())));
                    let source = json!({"type": "base64", "media_type": p.kind, "data": p.data});
                    blocks.push(json!({"type": "image", "source": source}));
                }
                blocks.push(words(format!("<user>\n{}\n</user>", inside(text))));
            }
            Turn::Reply(r, _) => work += &format!("{}\n", inside(&r.text)),
            Turn::Answer(call, result) => {
                let f = &call.function;
                work += &format!("{} {}\n<result>{}</result>\n", f.name, inside(&f.arguments), inside(result));
            }
        }
    }
    if !work.is_empty() {
        blocks.push(words(format!("<assistant>\n{work}</assistant>")));
        blocks.push(words("The work was interrupted here. Go on with it.".to_string()));
    }
    if let Some(last) = blocks.last_mut() {
        last["cache_control"] = json!({"type": "ephemeral", "ttl": keeps(params)});
    }
    Value::Array(blocks)
}

/// This file is there from when extra usage is found on until the owner deletes it, which is how he
/// says that he has looked at his account. It shuts every route through Claude Code.
fn shut_by() -> Result<PathBuf, String> {
    Ok(homes(std::env::var_os("HOME").as_deref())?[1].join(".local/state/skein/claude-extra-usage"))
}

/// Whether extra usage was found on and he has not cleared it.
pub fn refuse_if_shut() -> Result<(), String> {
    let file = shut_by()?;
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(format!("extra usage was on for this Claude account; {}", how_to_open(&file))),
    }
}

fn how_to_open(file: &Path) -> String {
    format!("nothing goes to Claude until you turn it off on claude.ai and then run: rm '{}'", file.display())
}

/// Claude Code at work on one turn. Dropping it ends it.
pub struct Session {
    child: Child,
    input: Sender<String>,
    lines: Receiver<String>,
    /// Calls it waits for: the call's id, and what the answer has to name.
    waiting: HashMap<String, (Value, Value)>,
    /// It has said who pays. After that it says so only when something changes.
    told_who_pays: bool,
    /// Its temporary folder, deleted after it has ended.
    _tmp: PrivateFolder,
}

impl Drop for Session {
    fn drop(&mut self) {
        // It may be renewing the sign-in, so it gets a moment to put that away.
        let group = -(self.child.id() as libc::pid_t);
        unsafe { libc::kill(group, libc::SIGTERM) };
        let until = Instant::now() + Duration::from_secs(1);
        while !matches!(
            self.lines.recv_timeout(until.saturating_duration_since(Instant::now())),
            Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout)
        ) {}
        unsafe { libc::kill(group, libc::SIGKILL) };
        let _ = self.child.wait();
    }
}

impl Session {
    fn start(program: &str, request: &Value) -> Result<Self, String> {
        if !crate::exec::POSSIBLE {
            return Err("a route through Claude Code needs macOS for now".into());
        }
        let real = |p: &Path| plain_path(&p.canonicalize().unwrap_or(p.to_path_buf()));
        let home = &homes(std::env::var_os("HOME").as_deref())?[1];
        let program = real(program.as_ref())?;
        if !Path::new(&program).is_file() {
            return Err(format!("Claude Code is not at {program}, where route.claude_code says"));
        }
        let folder = PrivateFolder::new()?;
        let tmp = plain_path(&folder.0)?;
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.args(["-p", PROFILE]);
        for (name, value) in [
            ("PROGRAM", program.clone()),
            ("HOME", plain_path(home)?),
            ("OWN", real(&home.join(".claude"))?),
            ("KEYCHAINS", plain_path(&home.join("Library/Keychains"))?),
            ("PREFERENCES", plain_path(&home.join("Library/Preferences/com.apple.security.plist"))?),
            ("TMP", tmp.clone()),
        ] {
            c.arg("-D").arg(format!("{name}={value}"));
        }
        c.args([program.as_str(), "-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
        c.args(["--verbose", "--include-partial-messages", "--no-session-persistence", "--restricted"]);
        c.args(["--setting-sources", "", "--disable-slash-commands", "--strict-mcp-config", "--tools", ""]);
        let tools = names(&request["tools"]).join(",");
        let tools = if tools.is_empty() { format!("{OURS}exec") } else { tools };
        c.args(["--allowedTools", &tools, "--system-prompt", request["system"].as_str().unwrap_or("")]);
        c.args(["--model", request["model"].as_str().unwrap_or("")]);
        if let Some(effort) = request["effort"].as_str() {
            c.args(["--effort", effort]);
        }
        // No key in the environment can take the place of the plan.
        c.env_clear().env("HOME", home).env("TMPDIR", tmp).env("PATH", "/usr/bin:/bin").env("LANG", "en_US.UTF-8");
        c.envs(std::env::var_os("USER").map(|u| ("USER", u)));
        c.envs(SWITCHES.iter().filter_map(|s| s.split_once('=')));
        // As the mark in `content`: a longer one may not come after it. Left to itself it takes the
        // hour on a plan and five minutes elsewhere.
        c.env(if keeps(request) == "1h" { "ENABLE_PROMPT_CACHING_1H" } else { "FORCE_PROMPT_CACHING_5M" }, "1");
        c.current_dir("/var/empty").process_group(0);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().map_err(|e| format!("start Claude Code: {e}"))?;
        let (mut stdin, stdout) = (child.stdin.take().ok_or("no input")?, child.stdout.take().ok_or("no output")?);
        let (input, to_write) = channel::<String>();
        let (heard, lines) = channel();
        std::thread::spawn(move || to_write.iter().all(|l| writeln!(stdin, "{l}").is_ok()));
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = heard.send(line);
                wake();
            }
            drop(heard);
            wake();
        });
        Ok(Self { child, input, lines, waiting: HashMap::new(), told_who_pays: false, _tmp: folder })
    }

    fn send(&self, v: &Value) {
        // If it is gone, the next read says so.
        let _ = self.input.send(v.to_string());
    }

    fn respond(&self, request: &Value, response: Value) {
        self.send(&json!({"type": "control_response",
            "response": {"subtype": "success", "request_id": request, "response": response}}));
    }

    /// Give it the results it waits for, as far as there are any.
    fn give(&mut self, results: &[(String, String)]) {
        for (id, content) in results {
            if let Some((request, message)) = self.waiting.remove(id) {
                self.reply_to_call(&request, &message, json!({"content": [{"type": "text", "text": content}]}));
            }
        }
    }

    /// What it said already.
    fn queued(&self) -> Option<Value> {
        self.lines.try_recv().ok().map(|line| serde_json::from_str(&line).unwrap_or_default())
    }

    fn next(&self, deadline: Instant) -> Result<Value, String> {
        loop {
            match self.lines.try_recv() {
                Ok(line) => return Ok(serde_json::from_str(&line).unwrap_or_default()),
                Err(TryRecvError::Disconnected) => return Err(ENDED.to_string()),
                Err(TryRecvError::Empty) if is_cancelled() => {
                    return Err("you stopped it while the reply was on its way".to_string())
                }
                Err(TryRecvError::Empty) => match deadline.saturating_duration_since(Instant::now()) {
                    Duration::ZERO => return Err("Claude Code took longer than the route allows".to_string()),
                    left => sleep(left)?,
                },
            }
        }
    }

    /// Before it is told anything, it says whose account it would use. Only a plan will do.
    fn check_account(&self, tools: &Value, deadline: Instant) -> Result<(), String> {
        let servers = if tools.is_array() { json!(["skein"]) } else { json!([]) };
        self.send(&json!({"type": "control_request", "request_id": "skein",
            "request": {"subtype": "initialize", "sdkMcpServers": servers}}));
        let reply = loop {
            match self.next(deadline) {
                Ok(v) if v["type"] == "control_response" => break v,
                // It may ask about the tools already.
                Ok(v) => self.answer_about_tools(&v, tools),
                Err(e) if e == ENDED => {
                    return Err(
                        "Claude Code did not start; route.claude_code must be the program itself, not a script \
                                that starts it"
                            .to_string(),
                    )
                }
                Err(e) => return Err(e),
            }
        };
        let account = &reply["response"]["response"]["account"];
        let no_key = matches!(account["apiKeySource"].as_str(), None | Some("none"));
        let plan = account["subscriptionType"].as_str().unwrap_or("no plan");
        if !PLANS.contains(&plan) || account["apiProvider"] != "firstParty" || !no_key {
            let key = if no_key { "" } else { " and a key" };
            return Err(format!(
                "Claude Code reports {plan}{key}; Skein uses only {}, without a key; {SIGN_IN}",
                PLANS.join(", ")
            ));
        }
        Ok(())
    }

    /// Its questions about the tools, except the calls themselves.
    fn answer_about_tools(&self, v: &Value, tools: &Value) {
        let message = &v["request"]["message"];
        let result = match message["method"].as_str() {
            Some("initialize") => json!({"protocolVersion": message["params"]["protocolVersion"],
                "capabilities": {"tools": {}}, "serverInfo": {"name": "skein", "version": env!("CARGO_PKG_VERSION")}}),
            Some("tools/list") => json!({"tools": tools}),
            _ => json!({}),
        };
        if v["type"] == "control_request" {
            self.reply_to_call(&v["request_id"], &message["id"], result);
        }
    }

    fn reply_to_call(&self, request: &Value, id: &Value, result: Value) {
        self.respond(request, json!({"mcp_response": {"jsonrpc": "2.0", "id": id, "result": result}}));
    }
}

/// Make one step: hand over the conversation, or in a turn under way the results it waits for, and
/// take one reply. The session stays only while a clean reply waits for commands.
pub fn step(
    kept: &mut Option<Session>,
    program: &str,
    request: &[u8],
    results: &[(String, String)],
    timeout: Duration,
    live: &mut Live,
) -> ModelReply {
    let deadline = Instant::now() + timeout;
    let request: Value = serde_json::from_slice(request).unwrap_or_default();
    let tools = &request["tools"];
    if is_cancelled() {
        return ModelReply::not_sent("you stopped it before anything was sent".to_string());
    }
    if let Err(shut) = refuse_if_shut() {
        return ModelReply::not_sent(shut);
    }
    let mut session = match kept.take() {
        Some(session) => session,
        None => {
            let started = Session::start(program, &request)
                .and_then(|s| s.check_account(tools, deadline).map(|()| s))
                .map_err(ModelReply::not_sent);
            let session = match started {
                Ok(session) => session,
                Err(reply) => return reply,
            };
            session.send(&json!({"type": "user", "parent_tool_use_id": null,
                "message": {"role": "user", "content": request["content"]}}));
            session
        }
    };
    let mut reading = Reading::default();
    let mut read = reading.read(&mut session, tools, results, deadline, live);
    if read.is_ok() && !session.told_who_pays {
        reading.unknown_cost = Some("payer_not_reported");
        read = Err("Claude Code did not say who pays for this reply".to_string());
    }
    let waits = !reading.on_its_own;
    let reply = reading.finish(read);
    // What it would refuse by itself, Skein answers: the next step then starts from the journal.
    let runs = |args: &str| serde_json::from_str(args).is_ok_and(|v: Value| v["command"].is_string());
    let clean = reply.tool_calls.iter().all(|c| match c.function.name.as_str() {
        "exec" => runs(&c.function.arguments),
        helpers::NAME => helpers::read(&c.function.arguments).is_ok(),
        web::NAME => web::is_call(&c.function.arguments),
        search::NAME => search::is_call(&c.function.arguments),
        _ => false,
    });
    if reply.status == ReplyStatus::Completed && !reply.tool_calls.is_empty() && clean && waits {
        *kept = Some(session);
    }
    reply
}

/// One reply on its way in.
#[derive(Default)]
struct Reading {
    raw: String,
    model: Option<String>,
    id: Option<String>,
    text: String,
    /// By their place in the reply: id, name, arguments.
    calls: BTreeMap<u64, [String; 3]>,
    stop: Option<String>,
    usage: serde_json::Map<String, Value>,
    whole: bool,
    /// It refused a call and went on by itself, so it does not wait for Skein's result.
    on_its_own: bool,
    /// The provider's refusal, if it gave one.
    http: Option<u16>,
    /// Why the plan may not have paid for it.
    unknown_cost: Option<&'static str>,
}

impl Reading {
    fn read(
        &mut self,
        session: &mut Session,
        tools: &Value,
        results: &[(String, String)],
        deadline: Instant,
        live: &mut Live,
    ) -> Result<(), String> {
        loop {
            // All it has said counts before it is given what makes it go on.
            let v = match session.queued() {
                Some(v) => v,
                // Who pays is said just after the reply, and has to be known before a command runs.
                None if self.whole && !self.calls.is_empty() => {
                    let wait = Duration::from_millis(if session.told_who_pays { 500 } else { 5000 });
                    match session.next(deadline.min(Instant::now() + wait)) {
                        Ok(v) => v,
                        Err(_) => return Ok(()),
                    }
                }
                None => {
                    session.give(results);
                    session.next(deadline)?
                }
            };
            match v["type"].as_str().unwrap_or_default() {
                // Its next request, which nobody asked for. This reply is whole, and the process ends here.
                "stream_event" if self.whole && !self.calls.is_empty() => {
                    self.on_its_own = true;
                    return Ok(());
                }
                "stream_event" => {
                    let line = format!("data: {}\n", v["event"]);
                    live.hear(line.as_bytes());
                    self.raw += &line;
                    self.event(&v["event"], &names(tools))?;
                }
                "control_request" => {
                    let call = &v["request"]["message"];
                    if call["method"] != "tools/call" {
                        session.answer_about_tools(&v, tools);
                        continue;
                    }
                    let id = call["params"]["_meta"]["claudecode/toolUseId"].as_str().unwrap_or_default();
                    session.waiting.insert(id.to_string(), (v["request_id"].clone(), call["id"].clone()));
                }
                "system" if v["subtype"] == "init" => {
                    let mut has: Vec<&str> =
                        v["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let mut own = names(tools);
                    has.sort_unstable();
                    own.sort_unstable();
                    if !v["tools"].is_array() || has != own {
                        return Err(format!("Claude Code has other tools than Skein gave it: {}", v["tools"]));
                    }
                }
                // It is told not to. Then the model would no longer know all that the thread says it does.
                "system" if v["subtype"] == "compact_boundary" => {
                    return Err(
                        "Claude Code replaced the conversation with a summary, which Skein does not allow".into()
                    )
                }
                "rate_limit_event" => {
                    session.told_who_pays = true;
                    self.check_who_pays(&v["rate_limit_info"])?;
                    if self.whole && !self.calls.is_empty() {
                        return Ok(());
                    }
                }
                "result" if self.whole => return Ok(()),
                "result" => {
                    self.http = v["api_error_status"].as_u64().and_then(|n| u16::try_from(n).ok());
                    let why: String = v["result"].as_str().unwrap_or("no reason given").chars().take(400).collect();
                    let help =
                        if matches!(self.http, Some(401 | 403)) { format!("; {SIGN_IN}") } else { String::new() };
                    return Err(format!("Claude Code: {why}{help}"));
                }
                "" => return Err("Claude Code wrote something that is no message".to_string()),
                _ => {}
            }
        }
    }

    /// Extra usage is money. The owner said it is off, and here the provider says whether it is.
    fn check_who_pays(&mut self, info: &Value) -> Result<(), String> {
        let paid = info["isUsingOverage"] == true || info["overageInUse"] == true || info["rateLimitType"] == "overage";
        self.unknown_cost = paid.then_some("extra_usage");
        let on = matches!(info["overageStatus"].as_str(), Some("allowed" | "allowed_warning"));
        if paid || on {
            let file = shut_by()?;
            let kept = std::fs::write(&file, "Extra usage was on. Delete this file once it is off.\n");
            let kept = kept.map_or_else(|e| format!(" (this could not be written down: {e})"), |()| String::new());
            let paid = if paid { " and may have paid for this request" } else { "" };
            return Err(format!("extra usage is on for this Claude account{paid}; {}{kept}", how_to_open(&file)));
        }
        Ok(())
    }

    /// `tools`: those it was given.
    fn event(&mut self, e: &Value, tools: &[String]) -> Result<(), String> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let usage = if e["type"] == "message_start" { &e["message"]["usage"] } else { &e["usage"] };
        let counts = usage.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null());
        self.usage.extend(counts.map(|(k, v)| (k.clone(), v.clone())));
        let at = e["index"].as_u64().unwrap_or_default();
        match e["type"].as_str().unwrap_or_default() {
            "message_start" if self.model.is_some() => return Err("a second reply came for one request".to_string()),
            "message_start" => {
                self.model = Some(text(&e["message"]["model"]));
                self.id = Some(text(&e["message"]["id"]));
            }
            "content_block_start" => match e["content_block"]["type"].as_str().unwrap_or_default() {
                "text" if !self.text.is_empty() => self.text += "\n\n",
                "text" | "thinking" | "redacted_thinking" => {}
                "tool_use" => {
                    let name = text(&e["content_block"]["name"]);
                    self.on_its_own |= !tools.contains(&name);
                    let name = name.strip_prefix(OURS).map_or(name.clone(), str::to_string);
                    self.calls.insert(at, [text(&e["content_block"]["id"]), name, String::new()]);
                }
                other => return Err(format!("unsupported content {other:?}")),
            },
            "content_block_delta" => {
                self.text += e["delta"]["text"].as_str().unwrap_or_default();
                if let Some(call) = self.calls.get_mut(&at) {
                    call[2] += e["delta"]["partial_json"].as_str().unwrap_or_default();
                }
            }
            "message_delta" => self.stop = e["delta"]["stop_reason"].as_str().map(str::to_string),
            "message_stop" => match self.stop.as_deref() {
                Some("end_turn" | "tool_use" | "stop_sequence") => self.whole = true,
                other => return Err(format!("reply was cut short: {}", other.unwrap_or("no reason given"))),
            },
            _ => {}
        }
        Ok(())
    }

    fn finish(self, read: Result<(), String>) -> ModelReply {
        let calls: Vec<Value> = self
            .calls
            .values()
            .map(|[id, name, args]| {
                let args = if args.is_empty() { "{}" } else { args };
                json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}})
            })
            .collect();
        let empty = self.text.is_empty() && calls.is_empty();
        let calls = read.and_then(|()| parse_tool_calls_value(Some(&Value::Array(calls)))).and_then(|calls| {
            if empty {
                Err("the answer came back empty".to_string())
            } else {
                Ok(calls)
            }
        });
        let status = match (&calls, self.http) {
            (Ok(_), _) => ReplyStatus::Completed,
            (_, Some(_)) => ReplyStatus::Refused,
            _ if self.whole || self.stop.is_some() => ReplyStatus::Failed,
            _ if self.model.is_some() => ReplyStatus::Incomplete,
            _ => ReplyStatus::NoReply,
        };
        let billing = match self.unknown_cost {
            Some(why) => BillingOutcome::Unknown { reason: why.to_string(), reported_cost_picos: None },
            None => BillingOutcome::NotMetered,
        };
        let count = |key: &str| self.usage.get(key).and_then(Value::as_u64);
        let (cached, written) = (count("cache_read_input_tokens"), count("cache_creation_input_tokens"));
        let (tool_calls, error) = calls.map_or_else(|e| (Vec::new(), Some(e)), |calls| (calls, None));
        ModelReply {
            http_status: self.http,
            response_model: self.model,
            response_id: self.id,
            prompt_tokens: count("input_tokens").map(|n| n + cached.unwrap_or(0) + written.unwrap_or(0)),
            cached_tokens: cached,
            cache_write_tokens: written,
            completion_tokens: count("output_tokens"),
            reasoning_tokens: self.usage.get("output_tokens_details").and_then(|d| d["thinking_tokens"].as_u64()),
            text: self.text,
            tool_calls,
            raw: self.raw,
            error,
            ..ModelReply::without_reply(status, billing, String::new())
        }
    }
}
