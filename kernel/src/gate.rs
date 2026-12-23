//! Decides whether the expensive model is allowed to read anything. Routine turns stay silent.
use crate::compress::{compress_for_reading, content_id, estimate, quote_headings};
use crate::json::{obj, st, V};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// A limit from the host. Anything but a finite number from 0 up means the default, never "no limit".
fn limit(v: &V, default: f64) -> f64 {
    let n = v.n(default);
    if n.is_finite() && n >= 0.0 {
        n
    } else {
        default
    }
}

/// A counter from saved state. One that is there but cannot be a count reads as used up.
fn counter(v: &V) -> f64 {
    match v {
        V::Null => 0.0,
        V::Num(n) if n.is_finite() && *n >= 0.0 => *n,
        _ => f64::MAX,
    }
}

pub fn gate(i: &V) -> V {
    let trigger = i.get("trigger").s();
    let mut state = match i.get("state") {
        V::Obj(_) => i.get("state").clone(),
        _ => V::Obj(Vec::new()),
    };
    let l = i.get("limits");
    let max_calls = limit(l.get("max_calls"), 3.0);
    let max_tokens = limit(l.get("max_tokens"), 6000.0);
    let repeat = limit(l.get("error_repeat"), 2.0);
    let calls = counter(state.get("calls"));
    let spent = counter(state.get("tokens"));
    let sig = i.get("error_sig").s().to_string();
    let mut errors = match state.get("errors") {
        V::Obj(_) => state.get("errors").clone(),
        _ => V::Obj(Vec::new()),
    };
    let mut consult = false;
    let reason: String;
    if trigger == "error" {
        let n = errors.get(&sig).n(0.0) + 1.0;
        errors.set(&sig, V::Num(n));
    }
    if calls >= max_calls && trigger != "routine" {
        reason = if calls == f64::MAX { "blocked: the saved call count cannot be read; run `ctxflow new`".to_string() } else { format!("blocked: {calls} of {max_calls} advisor calls used") };
    } else if spent >= max_tokens && trigger != "routine" {
        reason = if spent == f64::MAX { "blocked: the saved token count cannot be read; run `ctxflow new`".to_string() } else { format!("blocked: advisor token budget used ({spent}/{max_tokens})") };
    } else {
        match trigger {
            "plan" if !state.get("planned").b() => {
                consult = true;
                state.set("planned", V::Bool(true));
                reason = "before the plan".to_string();
            }
            "plan" => reason = "silent: plan already reviewed".to_string(),
            "error" => {
                let n = errors.get(&sig).n(0.0);
                let key = format!("c:{sig}");
                if n >= repeat && !errors.get(&key).b() {
                    consult = true;
                    errors.set(&key, V::Bool(true));
                    reason = format!("same error seen {n} times");
                } else if n >= repeat {
                    reason = "silent: advice for this error already given".to_string();
                } else {
                    reason = format!("silent: error seen {n} time(s)");
                }
            }
            "done" if i.get("has_changes").b() => {
                consult = true;
                reason = "before done".to_string();
            }
            "done" => reason = "silent: nothing changed since the last review".to_string(),
            "manual" => {
                consult = true;
                reason = "requested".to_string();
            }
            _ => reason = "silent: routine turn".to_string(),
        }
    }
    state.set("errors", errors);
    if consult {
        state.set("calls", V::Num(calls + 1.0));
    }
    obj(vec![("consult", V::Bool(consult)), ("reason", st(&reason)), ("state", state)])
}

/// Shortens a block to `cap` estimated tokens and says what is missing and under which id.
fn cut_to(block: &str, id: &str, cap: usize) -> String {
    let note = format!("\n[cut here; the whole text is [#{id} text {} lines]]", block.lines().count());
    let room = cap.saturating_sub(estimate(&note) + 1);
    let mut end = block.len();
    while end > 0 && estimate(&block[..end]) > room {
        // An estimate grows by at most one token per character, so this never cuts too much.
        let over = estimate(&block[..end]) - room;
        for _ in 0..over {
            end = block[..end].char_indices().next_back().map_or(0, |(i, _)| i);
        }
    }
    format!("{}{note}", &block[..end])
}

/// Sections arrive in priority order. The first always stays, cut to the cap if it is longer; later
/// ones go when the cap is hit.
pub fn brief(i: &V) -> V {
    let cap = limit(i.get("cap"), 1500.0).min(1_000_000.0) as usize;
    let mut parts: Vec<String> = Vec::new();
    let mut stubs: Vec<V> = Vec::new();
    let mut dropped: Vec<V> = Vec::new();
    let mut used = 0;
    for s in i.get("sections").arr() {
        let body = s.get("text").s();
        if body.trim().is_empty() {
            continue;
        }
        let c = compress_for_reading(body, 8, 4);
        // The blank line between sections counts too.
        let mut block = format!("=== {} ===\n{}\n\n", s.get("name").s(), quote_headings(c.text.trim()));
        let mut t = estimate(&block);
        if used + t > cap {
            if !parts.is_empty() {
                dropped.push(st(s.get("name").s()));
                continue;
            }
            let id = content_id(body);
            block = cut_to(&block, &id, cap);
            t = estimate(&block);
            stubs.push(obj(vec![("id", st(&id)), ("kind", st("text")), ("body", st(body))]));
        }
        used += t;
        parts.push(block.trim_end().to_string());
        stubs.extend(c.stubs);
    }
    obj(vec![("brief", st(&parts.join("\n\n"))), ("tokens", V::Num(used as f64)), ("dropped", V::Arr(dropped)), ("stubs", V::Arr(stubs))])
}
