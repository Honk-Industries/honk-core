//! `skein add` and `skein refresh`: a route is one pinned way to one model, in a file of its own.
//!
//! What is looked up is OpenRouter's public list. No key goes there, nothing is asked of a model,
//! and a role may use a new route only if he says so.

use crate::ask::{home, Fail};
use crate::desk::when;
use crate::setup::{names, plan_route, private_folder, read_route, write_new};
use crate::voice::{one_line, say};
use crate::Given;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use skein::claude_code;
use skein::config::{day, Billing, PriceConfig, RouteConfig, SkeinConfig, EFFORTS};
use skein::http_client::look_up;
use skein::role::{check_name, plain, short};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The models of the plans: a short name, the full one, and what fits into it.
pub const ON_PLANS: [(&str, &str, u64); 8] = [
    ("sonnet", "claude-sonnet-5-6", 1_000_000),
    ("opus", "claude-opus-5-6", 1_000_000),
    ("haiku", "claude-haiku-5-5", 1_000_000),
    ("fable", "claude-fable-5-2", 1_000_000),
    ("sol", "gpt-6.2-sol", 500_000),
    ("astra", "gpt-6.3-astra", 272_000),
    ("terra", "gpt-6.1-terra", 500_000),
    ("luna", "gpt-6-luna", 272_000),
];
const OPENROUTER: &str = "https://openrouter.ai/api/v1";

/// The text of a settings file with one value replaced or put in, and not a letter changed besides.
pub fn with_value(text: &str, name: &str, new: &Value) -> Option<String> {
    let all: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
    let words = serde_json::to_string_pretty(new).ok()?.replace('\n', "\n  ");
    let changed = match all.get(name) {
        Some(old) => {
            let at = old.get().as_ptr() as usize - text.as_ptr() as usize;
            format!("{}{words}{}", &text[..at], &text[at + old.get().len()..])
        }
        None => text.replacen('{', &format!("{{\n  \"{name}\": {words},"), 1),
    };
    let mut wanted: Value = serde_json::from_str(text).ok()?;
    wanted[name] = new.clone();
    (serde_json::from_str::<Value>(&changed).ok()? == wanted).then_some(changed)
}

/// Dollars for a million tokens, from dollars for one. To a millionth, because some are a third of
/// something and go on for ever. It is only shown.
fn per_million(one: &Value) -> Option<String> {
    let (whole, part) = one.as_str()?.split_once('.').unwrap_or((one.as_str()?, ""));
    if whole.is_empty() || !whole.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{part:0<13}");
    let millionths =
        format!("{whole}{}", &digits[..12]).parse::<u64>().ok()? + u64::from(digits.as_bytes()[12] >= b'5');
    let part = format!("{:06}", millionths % 1_000_000);
    Some(format!("{}.{:0<2}", millionths / 1_000_000, part.trim_end_matches('0')))
}

pub fn today() -> String {
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64);
    when(now)[..10].to_string()
}

/// Who serves a model there, and what is known about it.
struct Listed {
    all: Vec<Value>,
    efforts: Vec<String>,
}

impl Listed {
    fn find(base: &str, model: &str) -> Result<Self, String> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._:/".contains(&b);
        if !model.bytes().all(plain) || model.split('/').count() != 2 || model.split('/').any(|p| p.starts_with('.')) {
            return Err(format!("{model:?} is not the name of a model there, as in google/gemini-helium"));
        }
        let get = |what: String| {
            look_up(&format!("{base}/{what}"))?.ok_or_else(|| format!("OpenRouter has no model {model:?}"))
        };
        let about = get(format!("model/{model}"))?;
        let who = get(format!("models/{model}/endpoints"))?;
        let all = who["data"]["endpoints"].as_array().filter(|a| !a.is_empty());
        let takes = |e: &str| {
            about["data"]["reasoning"]["supported_efforts"].as_array().is_some_and(|a| a.iter().any(|v| v == e))
        };
        Ok(Self {
            all: all.ok_or_else(|| format!("nobody serves {model} at OpenRouter now"))?.clone(),
            efforts: EFFORTS.iter().filter(|e| takes(e)).map(|e| e.to_string()).collect(),
        })
    }

    fn by(&self, tag: &str) -> Option<&Value> {
        self.all.iter().find(|e| e["tag"] == tag)
    }
}

/// Days of the week as one says them.
fn days(named: &Value) -> Option<String> {
    let named: Vec<String> = named.as_array()?.iter().filter_map(Value::as_str).map(capital).collect();
    let week = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    Some(match &named[..] {
        [] => return None,
        [first, .., last] if named.len() > 2 && week.windows(named.len()).any(|w| w == named) => {
            format!("{first} to {last}")
        }
        _ => named.join(" and "),
    })
}

fn capital(word: &str) -> String {
    word.chars().take(1).flat_map(char::to_uppercase).chain(word.chars().skip(1)).collect()
}

fn price(served: &Value) -> Result<PriceConfig, String> {
    let all = &served["pricing"];
    let missing = || format!("its price cannot be read: {all}");
    let mut price = PriceConfig {
        input_usd: per_million(&all["prompt"]).ok_or_else(missing)?,
        cached_input_usd: per_million(&all["input_cache_read"]),
        cache_write_usd: per_million(&all["input_cache_write"]),
        output_usd: per_million(&all["completion"]).ok_or_else(missing)?,
        also: None,
        checked_on: today(),
    };
    let mut also = Vec::new();
    let plain =
        |f: &&str| f.bytes().all(|b| b.is_ascii_digit() || b == b'.') && f.bytes().any(|b| (b'1'..=b'9').contains(&b));
    if let Some(fee) = all["request"].as_str().filter(plain) {
        also.push(format!("${fee} for each request"));
    }
    // The list names every hour of the week. Only what differs is told, and the same price once.
    let mut others: Vec<(String, String, Vec<String>)> = Vec::new();
    for other in all["overrides"].as_array().into_iter().flatten() {
        let parts: Vec<(&str, String, &str)> = [
            ("prompt", "in"),
            ("input_cache_write", "in for the cache"),
            ("input_cache_read", "cached"),
            ("completion", "out"),
        ]
        .into_iter()
        .filter_map(|(name, what)| Some((name, per_million(&other[name])?, what)))
        .collect();
        if !parts.is_empty() && parts.iter().all(|(name, usd, _)| per_million(&all[*name]).as_ref() == Some(usd)) {
            continue;
        }
        let costs = parts.iter().map(|(_, usd, what)| format!("${usd} {what}")).collect::<Vec<_>>().join(", ");
        let costs = if costs.is_empty() { "another price".to_string() } else { costs };
        let hour = |v: &Value| v.as_u64().map(|n| format!("{:02}:{:02}", n / 100, n % 100));
        let hours = hour(&other["utc_start"]).zip(hour(&other["utc_end"])).map(|(a, b)| format!("{a} to {b}"));
        let when = [other["min_prompt_tokens"].as_u64().map(|n| format!("above {n} tokens")), days(&other["utc_days"])];
        let when = when.into_iter().flatten().collect::<Vec<_>>().join(", ");
        match others.iter_mut().find(|(w, c, h)| (w, c) == (&when, &costs) && !h.is_empty() && hours.is_some()) {
            Some((.., h)) => h.extend(hours),
            None => others.push((when, costs, hours.into_iter().collect())),
        }
    }
    for (when, costs, hours) in others {
        let hours = (!hours.is_empty()).then(|| format!("from {} UTC", hours.join(" and ")));
        let when = hours.into_iter().chain(Some(when).filter(|w| !w.is_empty())).collect::<Vec<_>>().join(", ");
        also.push(format!("{}: {costs}", if when.is_empty() { "at times" } else { &when }));
    }
    price.also = (!also.is_empty()).then(|| also.join("; "));
    Ok(price)
}

/// How much of a conversation he takes.
fn takes(served: &Value) -> Option<u64> {
    let (all, sent) = (served["context_length"].as_u64(), served["max_prompt_tokens"].as_u64());
    all.into_iter().chain(sent).filter(|n| *n > 0).min()
}

fn load(text: &str) -> Result<RouteConfig, String> {
    serde_json::from_str(text).map_err(|e| plain(&e))
}

/// What a new route over OpenRouter asks for beside the rest.
fn asked_for() -> Value {
    json!({"provider": {"data_collection": "deny"}})
}

/// The route of his that is what would be written now: model, who serves it at which address and
/// tier, what is asked for beside that and, if he named one, the effort.
fn same(routes: &Path, base: &str, model: &str, tag: Option<&str>, effort: Option<&str>) -> Option<String> {
    names(routes).into_iter().find(|name| {
        let r = read_route(routes, name);
        let only = tag.map_or(Value::Null, |t| json!([t]));
        r["model"] == model
            && r["provider_only"] == only
            && match tag {
                None => r["billing"] == "subscription",
                Some(_) => r["base_url"] == base && r["service_tier"].is_null() && r["request"] == asked_for(),
            }
            && effort.is_none_or(|e| r["reasoning_effort"] == e)
    })
}

/// Where OpenRouter is asked, and the file of the key for it: as in a route he has.
fn account(config: &Path) -> (String, Value) {
    let (routes, key) = (config.join("routes"), json!(config.join("openrouter.key")));
    let his = names(&routes)
        .iter()
        .map(|r| read_route(&routes, r))
        .find(|r| r["billing"] == "metered" && (r["credential_file"] == key || r["base_url"] == OPENROUTER));
    his.map_or((OPENROUTER.to_string(), key), |r| {
        (r["base_url"].as_str().unwrap_or(OPENROUTER).to_string(), r["credential_file"].clone())
    })
}

/// A file of his is written in place: it may be a link, and its permissions are his too.
pub fn change(file: &Path, before: &str, after: Option<String>, by_hand: &str) -> Result<(), Fail> {
    let after = after.ok_or_else(|| format!("{by_hand} yourself: {}", short(file)))?;
    let bad = |e: std::io::Error| Fail::from(format!("{}: {e}", short(file)));
    if fs::read_to_string(file).map_err(bad)? != before {
        return Err(format!("{} was changed just now, so nothing was written; try again", short(file)).into());
    }
    fs::write(file, after).map_err(bad)
}

/// Let a role use a route. It comes last, so what the role takes by itself stays the same.
fn allow(config: &Path, role: &str, route: &str) -> Result<(), Fail> {
    check_name("role", role)?;
    let file = config.join(format!("roles/{role}.json"));
    let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", short(&file)))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", short(&file)))?;
    let mut routes = value["routes"].as_array().cloned().unwrap_or_default();
    if !routes.iter().any(|r| r == route) {
        routes.push(json!(route));
        let line =
            serde_json::from_str(&format!("[{}]", routes.iter().map(Value::to_string).collect::<Vec<_>>().join(", ")));
        let new: Value = line.map_err(|e| e.to_string())?;
        change(&file, &text, with_value(&text, "routes", &new), &format!("add {route:?} to \"routes\""))?;
    }
    say(&format!("{role} may use it: skein ask -r {role} -m {route}\n")).map_err(Fail::from)
}

pub fn add(g: &Given) -> Result<i32, Fail> {
    let config = home()?.join(".config/skein");
    let routes = config.join("routes");
    private_folder(&routes)?;
    let (name, role) = (g.value("-n"), g.value("-r"));
    if let Some(name) = name {
        check_name("route", name)?;
    }
    if let Some(role) = role {
        check_name("role", role)?;
        if !config.join(format!("roles/{role}.json")).is_file() {
            return Err(Fail::from(format!("there is no role {role:?}")).hint("skein role"));
        }
    }
    let wanted = g.operands[0].as_str();
    let (rest, effort) = match wanted.rsplit_once(':') {
        Some((rest, e)) if EFFORTS.contains(&e) => (rest, Some(e)),
        _ => (wanted, None),
    };
    let (model, tag) = rest.split_once('@').map_or((rest, None), |(m, t)| (m, Some(t)));
    let lacks = |efforts: &[String], e: &str| match efforts.join(", ") {
        all if all.is_empty() => Fail::from(format!("{model} takes no effort, so not {e:?} either")),
        all => Fail::from(format!("{model} takes the efforts {all}, not {e:?}")),
    };

    let is_route = tag.is_none() && effort.is_none() && check_name("route", model).is_ok();
    let made = if is_route && name.is_none() && routes.join(format!("{model}.json")).is_file() {
        // One he has, by its name.
        model.to_string()
    } else if !model.contains('/') {
        let Some((short_name, model, context)) = ON_PLANS.iter().find(|m| m.0 == model || m.1 == model) else {
            let all: Vec<&str> = ON_PLANS.iter().map(|m| m.0).collect();
            return Err(format!(
                "{model:?} is neither a route nor a model of a plan, which are {}; one at OpenRouter is named as in \
                 google/gemini-helium",
                all.join(", ")
            )
            .into());
        };
        if tag.is_some() {
            return Err("a plan has one provider, and it cannot be chosen".into());
        }
        let known = claude_code::EFFORTS.map(String::from);
        if let Some(e) = effort.filter(|e| !known.iter().any(|k| k == e)) {
            return Err(lacks(&known, e));
        }
        match same(&routes, "", model, None, effort).filter(|_| name.is_none()) {
            Some(his) => his,
            None => {
                let mut route = plan_route(&config, model, *context, true)?;
                if let Some(e) = effort {
                    route["reasoning_effort"] = json!(e);
                }
                create(&config, name.unwrap_or(short_name), &route)?
            }
        }
    } else {
        let (base, key) = account(&config);
        if let Some(his) = tag.and_then(|t| same(&routes, &base, model, Some(t), effort)).filter(|_| name.is_none()) {
            his
        } else {
            let listed = Listed::find(&base, model)?;
            let Some(tag) = tag else { return providers(model, &listed) };
            let served = listed.by(tag).ok_or_else(|| {
                Fail::from(format!("{tag:?} does not serve {model}")).hint(format!("skein add {model}"))
            })?;
            if let Some(e) = effort.filter(|e| !listed.efforts.iter().any(|k| k == e)) {
                return Err(lacks(&listed.efforts, e));
            }
            let mut route = json!({"base_url": base, "model": model, "billing": "metered", "stream": true,
                "provider_only": [tag], "expected_response_provider": served["provider_name"],
                "credential_file": key, "timeout_seconds": 600, "price": price(served)?,
                "request": asked_for()});
            if let Some(tokens) = takes(served) {
                route["context_tokens"] = json!(tokens);
            }
            if !listed.efforts.is_empty() {
                route["efforts"] = json!(listed.efforts);
            }
            if let Some(e) = effort {
                route["reasoning_effort"] = json!(e);
            }
            // Only these are asked for it. The others do it by themselves, or not at all.
            if model.starts_with("anthropic/") {
                route["prompt_cache"] = json!(true);
            }
            SkeinConfig::parse_strict_json(&json!({"route": route}).to_string())?;
            let last = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
            let mut usual: String = last.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            usual.truncate(40);
            let made = create(&config, name.unwrap_or(&usual), &route)?;
            if !served["supported_parameters"].as_array().is_some_and(|a| a.iter().any(|p| p == "tools")) {
                say("It takes no commands, so only a role that sees no files can use it.\n")?;
            }
            made
        }
    };
    say(&format!("{made}: {}\n", one_line(&about(&routes, &made))))?;
    match role {
        Some(role) => allow(&config, role, &made)?,
        None => {
            let may = |r: &String| {
                let text = fs::read_to_string(config.join(format!("roles/{r}.json"))).unwrap_or_default();
                let role: Value = serde_json::from_str(&text).unwrap_or_default();
                role["routes"].as_array().is_some_and(|a| a.iter().any(|x| x == &made))
            };
            let roles: Vec<String> = names(&config.join("roles")).into_iter().filter(may).collect();
            say(&match roles.join(", ") {
                all if all.is_empty() => {
                    format!("No role may use it yet. For the role look: skein add -r look {made}\n")
                }
                all => format!("It can be used by: {all}\n"),
            })?;
        }
    }
    Ok(0)
}

/// Never replaces a route: whatever is there is his.
fn create(config: &Path, name: &str, route: &Value) -> Result<String, Fail> {
    let file = format!("routes/{name}.json");
    check_name("route", name)?;
    if config.join(&file).exists() {
        let his = about(&config.join("routes"), name);
        return Err(format!("the route {name} is there already: {}; name this one with -n", one_line(&his)).into());
    }
    write_new(config, &file, route)?;
    Ok(name.to_string())
}

/// What it reaches, who is paid, and what for.
fn about(routes: &Path, name: &str) -> String {
    let r = read_route(routes, name);
    let word = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let who = match (&r["provider_only"][0], r["billing"].as_str()) {
        (Value::String(tag), _) => format!("{tag} at OpenRouter, paid per request"),
        (_, Some("subscription")) => {
            format!("on your {} plan", if r["claude_code"].is_string() { "Claude" } else { "ChatGPT" })
        }
        _ => word(&r["base_url"]),
    };
    let effort = r["reasoning_effort"].as_str().map(|e| format!(" · effort {e}")).unwrap_or_default();
    let price = serde_json::from_value::<PriceConfig>(r["price"].clone());
    let price = price.map(|p| format!(" · {}", p.amounts())).unwrap_or_default();
    let tier = r["service_tier"].as_str().map(|t| format!(" · tier {t}")).unwrap_or_default();
    format!("{} · {who}{tier}{effort}{price}", word(&r["model"]))
}

/// Everyone who serves it, for him to choose from. Nothing is written.
fn providers(model: &str, listed: &Listed) -> Result<i32, Fail> {
    let tag = |e: &Value| one_line(e["tag"].as_str().unwrap_or("?")).to_string();
    let wide = listed.all.iter().map(|e| tag(e).len()).max().unwrap_or(0);
    // What is the same for nearly all of them is said once.
    let most = listed.all.iter().filter_map(takes).max();
    for e in &listed.all {
        let price = price(e).map_or_else(|e| e, |p| p.amounts().replacen(" per million tokens", "", 1));
        let less = takes(e).filter(|n| Some(*n) != most);
        let less = less.map(|n| format!(" · takes {}k tokens", n / 1000)).unwrap_or_default();
        say(&format!("{:wide$}  {}{less}\n", tag(e), one_line(&price)))?;
    }
    let most = most.map(|n| format!(" It takes {}k tokens, where nothing else is said.", n / 1000)).unwrap_or_default();
    say(&format!("Prices are per million tokens.{most}\n"))?;
    if !listed.efforts.is_empty() {
        say(&format!("efforts: {}\n", listed.efforts.join(", ")))?;
    }
    // The cheapest comes first there, and is a poor example: few know who that is.
    let maker = model.split('/').next().filter(|m| listed.by(m).is_some());
    let (who, such) = maker.map_or((tag(&listed.all[0]), ""), |m| (m.to_string(), ", such as its maker"));
    say(&format!("Nothing was added. Name who may answer{such}: skein add {model}@{who}\n"))?;
    Ok(0)
}

/// Look up again what the routes over OpenRouter cost and take. Only that is written: what he chose
/// stays, also where it is no longer offered.
pub fn refresh(g: &Given) -> Result<i32, Fail> {
    let config = home()?.join(".config/skein");
    let (routes, (base, _)) = (config.join("routes"), account(&config));
    // One that cannot be read is named and not passed over.
    let through = |n: &String| {
        let text = fs::read_to_string(routes.join(format!("{n}.json"))).unwrap_or_default();
        load(&text).map_or(text.contains("openrouter.ai"), |r| {
            r.billing == Billing::Metered && (r.is_openrouter() || r.base_url == base)
        })
    };
    let all = match g.operands.first() {
        Some(one) => {
            check_name("route", one)?;
            let file = routes.join(format!("{one}.json"));
            if !file.is_file() {
                return Err(Fail::from(format!("there is no route {one:?}")).hint("skein config"));
            }
            load(&fs::read_to_string(&file).unwrap_or_default()).map_err(|e| format!("{}: {e}", short(&file)))?;
            if !through(one) {
                return Err(format!("{one} does not go through OpenRouter, so there is nothing to look up").into());
            }
            vec![one.clone()]
        }
        None => names(&routes).into_iter().filter(through).collect(),
    };
    if all.is_empty() {
        say("No route goes through OpenRouter, so there is nothing to look up.\n")?;
    }
    let mut code = 0;
    for name in all {
        let line = again(&routes, &name).unwrap_or_else(|e| {
            code = 1;
            format!("{}; nothing was changed", e.error)
        });
        say(&format!("{name}: {}\n", one_line(&line)))?;
    }
    Ok(code)
}

fn again(routes: &Path, name: &str) -> Result<String, Fail> {
    let file = routes.join(format!("{name}.json"));
    let text = fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let old = load(&text)?;
    let [tag] = &old.provider_only[..] else {
        return Err("it names more than one provider, and each has its own price".into());
    };
    if let Some(tier) = old.service_tier.as_ref().filter(|t| *t != "default") {
        return Err(format!("the list does not say what its tier {tier} costs").into());
    }
    let listed = Listed::find(old.base_url.trim_end_matches('/'), &old.model)?;
    let served = listed.by(tag).ok_or_else(|| format!("{tag} no longer serves {}", old.model))?;
    if let Some(e) = old.reasoning_effort.as_ref().filter(|e| !listed.efforts.contains(e)) {
        return Err(format!("{} no longer takes the effort {e}", old.model).into());
    }
    let (new, tokens) = (price(served)?, takes(served));
    let mut said = Vec::new();
    match &old.price {
        Some(p) if p.costs_the_same(&new) => {}
        Some(p) => said.push(format!("{} instead of {}", new.amounts(), p.amounts())),
        None => said.push(new.amounts()),
    }
    let mut after = with_value(&text, "price", &json!(new));
    if let Some(n) = tokens.filter(|n| old.context_tokens != Some(*n)) {
        let before = old.context_tokens.map_or(String::new(), |b| format!(" instead of {b}"));
        said.push(format!("takes {n} tokens{before}"));
        after = after.and_then(|t| with_value(&t, "context_tokens", &json!(n)));
    }
    let checked = old.price.as_ref().is_some_and(|p| day(&p.checked_on).is_some() && p.checked_on == new.checked_on);
    if !(said.is_empty() && checked) {
        let now: Value = serde_json::from_str(after.as_deref().unwrap_or(&text)).map_err(|e| e.to_string())?;
        SkeinConfig::parse_strict_json(&json!({"route": now}).to_string())?;
        change(&file, &text, after, "write the price")?;
    }
    Ok(if said.is_empty() { "costs the same".to_string() } else { said.join(" · ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_is_moved_by_its_digits_and_exact_to_a_millionth() {
        for (one, million) in [
            ("0.0000015", "1.50"),
            ("0.000000013", "0.013"),
            ("0.0000000375", "0.0375"),
            ("0.00001", "10.00"),
            ("0", "0.00"),
            ("1", "1000000.00"),
            ("0.0000000416666666666667", "0.041667"),
            ("0.0000001499999999999999999", "0.15"),
        ] {
            assert_eq!(per_million(&json!(one)).as_deref(), Some(million), "{one}");
        }
        for bad in [json!("-1"), json!("1e-7"), json!(""), json!("."), json!(0.1), json!("99999999999999"), Value::Null]
        {
            assert_eq!(per_million(&bad), None, "{bad}");
        }
    }

    #[test]
    fn one_value_is_changed_and_the_rest_stays_as_he_wrote_it() {
        let his = "{ \"model\":\"m\",\n\t\"price\" : {\"a\": \"price\"} , \"routes\":[\"x\"]\n}\n\n";
        let new = with_value(his, "price", &json!("p")).unwrap();
        assert_eq!(new, his.replace("{\"a\": \"price\"}", "\"p\""));
        assert!(with_value(his, "context_tokens", &json!(5))
            .unwrap()
            .starts_with("{\n  \"context_tokens\": 5, \"model\""));
        assert_eq!((with_value("{}", "a", &json!(1)), with_value("[", "a", &json!(1))), (None, None));
    }
}
