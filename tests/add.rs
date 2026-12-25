//! `skein add` and `skein refresh` against a list on this machine, in the form of OpenRouter's.

use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

struct Home {
    dir: PathBuf,
    /// What the list says now, and the requests it has had, head and all.
    list: Arc<Mutex<Value>>,
    asked: Arc<Mutex<Vec<String>>>,
}

fn served(tag: &str, who: &str, input: &str) -> Value {
    json!({"tag": tag, "provider_name": who, "context_length": 1_048_576, "max_prompt_tokens": null,
        "pricing": {"prompt": input, "completion": "0.00000375", "input_cache_read": "0.0000000375", "discount": 0},
        "supported_parameters": ["tools", "reasoning"]})
}

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("skein-add-{}-{name}", std::process::id()));
        fs::create_dir_all(dir.join("work")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let list = json!({"about": {"reasoning": {"supported_efforts": ["high", "low"]}},
            "endpoints": [served("acme/flex", "Acme", "0.00000075"), served("acme", "Acme", "0.0000015")]});
        let home = Self { dir, list: Arc::new(Mutex::new(list)), asked: Arc::default() };
        let (list, asked) = (Arc::clone(&home.list), Arc::clone(&home.asked));
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut s = stream.unwrap();
                let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8(head).unwrap();
                let list = list.lock().unwrap();
                let (code, body) = match head.split(' ').nth(1).unwrap() {
                    "/v1/model/acme/swift-2.5" => (200, json!({"data": list["about"]})),
                    "/v1/models/acme/swift-2.5/endpoints" => (200, json!({"data": {"endpoints": list["endpoints"]}})),
                    _ => (404, json!({"error": {"code": 404}})),
                };
                asked.lock().unwrap().push(head);
                let body = body.to_string();
                let _ =
                    write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        // Where his key goes is where the list is.
        let key = home.dir.join(".config/skein/openrouter.key");
        home.write(
            "routes/his.json",
            &json!({"base_url": url, "model": "acme/old", "billing": "metered",
            "provider_only": ["acme", "other"], "credential_file": key})
            .to_string(),
        );
        home.write(
            "roles/look.json",
            "{\n  \"view\": {\"read\": [\".\"]},\n  \"routes\": [\"his\"], \"system_prompt\": \"Mine.\"\n}\n",
        );
        home.write("openrouter.key", "sk-planted-key");
        home
    }
    fn write(&self, file: &str, text: &str) {
        let f = self.dir.join(".config/skein").join(file);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, text).unwrap();
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(".config/skein").join(file)).unwrap()
    }
    fn route(&self, name: &str) -> Value {
        serde_json::from_str(&self.read(&format!("routes/{name}.json"))).unwrap()
    }
    fn routes(&self) -> usize {
        fs::read_dir(self.dir.join(".config/skein/routes")).unwrap().count()
    }
    fn skein(&self, args: &[&str]) -> (i32, String) {
        let mut c = Command::new(env!("CARGO_BIN_EXE_skein"));
        let o = c.args(args).env("HOME", &self.dir).env("PATH", "/usr/bin:/bin").current_dir(self.dir.join("work"));
        let o = o.output().unwrap();
        let said = [o.stdout, o.stderr].concat();
        (o.status.code().unwrap(), String::from_utf8(said).unwrap())
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_model_is_added_with_who_answers_and_no_role_gets_it_unasked() {
    let home = Home::new("add");
    let role = home.read("roles/look.json");
    // Without a provider he sees who there is, and nothing is chosen for him.
    let (code, said) = home.skein(&["add", "acme/swift-2.5"]);
    assert!(code == 0 && said.contains("acme/flex  $0.75 in, $0.0375 cached, $3.75 out"), "{said}");
    assert!(said.ends_with("who may answer, such as its maker: skein add acme/swift-2.5@acme\n"), "{said}");
    assert!(said.contains("Prices are per million tokens. It takes 1048k tokens"), "{said}");
    assert!(said.contains("efforts: low, high") && said.contains("Nothing was added") && home.routes() == 1, "{said}");
    for (wrong, why) in [
        ("acme/swift-2.5@nobody", "does not serve"),
        ("acme/swift-2.5@acme:max", "takes the efforts low, high, not \"max\""),
        ("acme/none@acme", "has no model"),
        ("acme/../x@acme", "is not the name of a model"),
        ("swift", "is neither a route nor a model of a plan"),
    ] {
        let (code, said) = home.skein(&["add", wrong]);
        assert!(code == 2 && said.contains(why) && home.routes() == 1, "{wrong}: {said}");
    }

    let (code, said) = home.skein(&["add", "acme/swift-2.5@acme/flex:high"]);
    assert!(code == 0 && said.contains("No role may use it yet"), "{said}");
    let r = home.route("swift-2-5");
    assert_eq!((&r["provider_only"], &r["expected_response_provider"]), (&json!(["acme/flex"]), &json!("Acme")));
    assert_eq!((&r["reasoning_effort"], &r["efforts"]), (&json!("high"), &json!(["low", "high"])));
    assert_eq!((&r["price"]["input_usd"], &r["context_tokens"]), (&json!("0.75"), &json!(1_048_576)));
    assert_eq!(r["request"]["provider"]["data_collection"], "deny");
    assert_eq!(home.read("roles/look.json"), role);
    assert!(home.skein(&["ask", "-m", "swift-2-5", "hi"]).1.contains("swift-2-5"), "and is refused there");

    // Only with -r, and only at the end of the list. The rest of the file is his.
    let (code, said) = home.skein(&["add", "-r", "look", "swift-2-5"]);
    assert!(code == 0 && said.contains("look may use it"), "{said}");
    let now = home.read("roles/look.json");
    assert!(
        now.starts_with("{\n  \"view\": {\"read\": [\".\"]},\n")
            && now.ends_with(", \"system_prompt\": \"Mine.\"\n}\n")
    );
    assert_eq!(serde_json::from_str::<Value>(&now).unwrap()["routes"], json!(["his", "swift-2-5"]));
    home.skein(&["add", "-r", "look", "acme/swift-2.5@acme/flex:high"]);
    assert_eq!((home.read("roles/look.json"), home.routes()), (now, 2), "a second time changes nothing");

    // Another way to the same model is another route, and never takes the place of one.
    let (code, said) = home.skein(&["add", "acme/swift-2.5@acme"]);
    assert!(code == 2 && said.contains("acme/flex") && said.contains("-n"), "{said}");
    assert_eq!(home.skein(&["add", "-n", "swift-now", "acme/swift-2.5@acme"]).0, 0);
    assert_eq!((home.route("swift-2-5"), &home.route("swift-now")["provider_only"]), (r, &json!(["acme"])));
    // The first route of a role is broken: nobody else is asked, but he is told where to look.
    home.write("routes/his.json", "{}");
    let (code, said) = home.skein(&["ask", "hi"]);
    assert!(code == 2 && said.contains("routes/his.json") && said.ends_with("; try: skein model\n"), "{said}");
    assert!(!home.skein(&["ask", "-m", "his", "hi"]).1.contains("try: skein model"));
    // The list is public, and is asked without his key.
    let asked = home.asked.lock().unwrap();
    assert!(!asked.is_empty() && asked.iter().all(|a| a.starts_with("GET ") && !a.contains("planted")), "{asked:?}");
}

#[test]
fn looking_up_again_changes_what_is_known_and_never_what_was_chosen() {
    let home = Home::new("refresh");
    assert_eq!(home.skein(&["add", "-n", "x", "acme/swift-2.5@acme/flex:high"]).0, 0);
    // With settings and a layout of his own.
    let his = home.read("routes/x.json").replace("\"stream\": true", "\"prompt_cache\":true,   \"stream\": true");
    home.write("routes/x.json", &his);
    let (code, said) = home.skein(&["refresh", "x"]);
    assert!(code == 0 && said == "x: costs the same\n" && home.read("routes/x.json") == his, "{said}");

    let mut dearer = served("acme/flex", "Acme", "0.000002");
    dearer["max_prompt_tokens"] = json!(500_000);
    let other = served("acme", "Acme", "0.000001");
    home.list.lock().unwrap()["endpoints"] = json!([dearer, other]);
    let (code, said) = home.skein(&["refresh", "x"]);
    assert!(code == 0 && said.contains("$2.00 in") && said.contains("instead of $0.75 in"), "{said}");
    assert!(said.contains("takes 500000 tokens instead of 1048576"), "{said}");
    let now = home.read("routes/x.json");
    assert_eq!(now, his.replace("\"0.75\"", "\"2.00\"").replace("1048576", "500000"), "and not a letter more");

    // What four amounts do not say is said beside them. Digits without end do not break the file.
    {
        let mut list = home.list.lock().unwrap();
        let price = &mut list["endpoints"][0]["pricing"];
        price["input_cache_write"] = json!("0.0000000416666666666667");
        price["request"] = json!("0.005");
        price["overrides"] = json!([{"min_prompt_tokens": 272_000, "prompt": "0.000004", "completion": "0.000015"},
            {"utc_start": 1500, "utc_end": 100, "prompt": "0.000001"}]);
    }
    let (code, said) = home.skein(&["refresh", "x"]);
    let also = "$0.005 for each request; above 272000 tokens: $4.00 in, $15.00 out; from 15:00 to 01:00 UTC: $1.00 in";
    assert!(code == 0 && said.contains("$0.041667 in for the cache") && said.contains(also), "{said}");
    assert_eq!(home.route("x")["price"]["also"], also);
    home.write("roles/look.json", &json!({"routes": ["x"]}).to_string());
    assert!(home.skein(&["model"]).1.contains(also));
    // The list names every hour of the week. What costs the same as always is not worth a word.
    {
        let work = json!(["monday", "tuesday", "wednesday", "thursday", "friday"]);
        let at =
            |from: u64, to: u64, usd: &str| json!({"utc_start": from, "utc_end": to, "utc_days": work, "prompt": usd});
        let (same, twice) = ("0.000002", "0.000004");
        let mut list = home.list.lock().unwrap();
        let price = &mut list["endpoints"][0]["pricing"];
        price["request"] = json!("0");
        price["overrides"] = json!([{"utc_days": ["saturday", "sunday"], "prompt": same}, at(0, 100, same),
            at(100, 400, twice), at(400, 600, same), at(600, 1000, twice), at(1000, 0, same)]);
    }
    let (_, said) = home.skein(&["refresh", "x"]);
    let also = "from 01:00 to 04:00 and 06:00 to 10:00 UTC, Monday to Friday: $4.00 in";
    assert!(said.contains(also), "{said}");
    assert_eq!(home.route("x")["price"]["also"], also);
    // Its tier has a price of its own, which the list does not name.
    let mine = home.read("routes/x.json");
    home.write("routes/x.json", &mine.replacen('{', "{\"service_tier\": \"priority\",", 1));
    let (code, said) = home.skein(&["refresh", "x"]);
    assert!(code == 1 && said.contains("tier priority costs; nothing was changed"), "{said}");
    let (code, said) = home.skein(&["add", "-r", "look", "acme/swift-2.5@acme/flex:high"]);
    assert!(code == 0 && said.contains("-m swift-2-5") && !said.contains("tier"), "that is another route: {said}");
    fs::remove_file(home.dir.join(".config/skein/routes/swift-2-5.json")).unwrap();
    home.write("routes/x.json", &mine);
    home.write("routes/torn.json", "\u{feff}{\"base_url\": \"https://openrouter.ai/api/v1/\"}");
    assert!(home.skein(&["refresh"]).1.contains("torn: "), "one that cannot be read is named");
    fs::remove_file(home.dir.join(".config/skein/routes/torn.json")).unwrap();
    let now = mine;

    // What he chose is gone: it is said, and nothing takes its place.
    home.list.lock().unwrap()["about"]["reasoning"]["supported_efforts"] = json!(["low"]);
    let (code, said) = home.skein(&["refresh", "x"]);
    assert!(code == 1 && said.contains("no longer takes the effort high; nothing was changed"), "{said}");
    home.list.lock().unwrap()["endpoints"] = json!([served("acme", "Acme", "0.000001")]);
    let (code, said) = home.skein(&["refresh"]);
    assert!(code == 1 && said.contains("x: acme/flex no longer serves acme/swift-2.5; nothing was changed"), "{said}");
    assert!(said.contains("his: it names more than one provider"), "{said}");
    assert_eq!(home.read("routes/x.json"), now);
    assert_eq!(home.skein(&["refresh", "none"]).0, 2);
}

#[test]
fn another_model_of_a_plan_goes_the_way_of_the_one_he_has() {
    let home = Home::new("plan");
    let his = json!({"base_url": "https://api.openai.com/v1", "model": "gpt-6-luna", "billing": "subscription",
        "stream": true, "credential_file": "/his/other.json", "credits_blocked_on": "2026-12-24", "reasoning_effort": "low"});
    home.write("routes/small.json", &his.to_string());
    let (code, said) = home.skein(&["add", "sol:high"]);
    assert!(code == 0 && said.contains("gpt-6.2-sol · on your ChatGPT plan · effort high"), "{said}");
    let sol = home.route("sol");
    for same in ["base_url", "billing", "credential_file", "credits_blocked_on", "stream"] {
        assert_eq!(sol[same], his[same], "{same}");
    }
    assert_eq!((&sol["reasoning_effort"], &sol["context_tokens"]), (&json!("high"), &json!(500_000)));
    // The one he has is found by its model, whatever he calls it.
    let (code, said) = home.skein(&["add", "-r", "look", "luna"]);
    assert!(code == 0 && said.contains("-m small") && home.routes() == 3, "{said}");
    assert!(home.skein(&["config"]).1.contains("also on your ChatGPT plan: astra, terra; try: skein add astra"));
    assert!(home.asked.lock().unwrap().is_empty(), "nobody is asked");
    // A new sign-in gets routes of its own, and none goes by the yes for another account.
    for name in ["sol", "small"] {
        fs::remove_file(home.dir.join(format!(".config/skein/routes/{name}.json"))).unwrap();
    }
    home.write("routes/other.json", &his.to_string());
    home.write("chatgpt.json", "{}");
    home.skein(&["config"]);
    let sol = home.route("sol");
    assert!(sol["credential_file"].as_str().unwrap().ends_with("/.config/skein/chatgpt.json"), "{sol}");
    assert!(sol["credits_blocked_on"].as_str().unwrap().contains("the day you saw"), "{sol}");
}
