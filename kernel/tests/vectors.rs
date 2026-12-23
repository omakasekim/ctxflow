//! The native half of a check that every build of the kernel gives the same results. The answers in
//! `vectors.jsonl` are compared here with the native build and in `hosts/js/test` with the shipped
//! `kernel.wasm`. After an intended change, write them again with `UPDATE_VECTORS=1 cargo test`.
use ctxflow_kernel::dispatch;
use ctxflow_kernel::json::{obj, parse, st, V};
use std::path::Path;

struct Recorder(Vec<(V, V)>);

impl Recorder {
    fn call(&mut self, op: &str, mut args: Vec<(&str, V)>) -> V {
        args.insert(0, ("op", st(op)));
        let input = obj(args);
        let output = parse(&dispatch(&input.dump())).expect("JSON");
        self.0.push((input, output.clone()));
        output
    }
}

fn texts() -> Vec<String> {
    let code: String = (0..30).map(|i| format!("    let v{i} = {i};\r\n")).collect();
    let log: String = (0..80).map(|i| format!("2026-11-08 10:00:{:02} INFO tick {i}\n", i % 60)).collect();
    vec![
        String::new(),
        "plain  \n\n\n한글 😀 e\u{301}\t".into(),
        format!("see\n```rs\nfn demo() {{\n{code}}}\n```\nand\n```rs\nfn demo() {{\n{code}}}\n```\n[#0123456789ab code 3 lines]"),
        format!("run\n{log}ERROR: disk full at /var/x.rs\r\nValueError: boom\nnext [same as #0123456789ab]\n{}", "\n".repeat(200)),
        "hidden \u{202E}x\u{200B} \x1b]52;c;AA==\x07 \u{E0041} end".into(),
        "API_KEY=alpha12345678 mail a@b.io card 4111 1111 1111 1111 https://u:p4ssw0rd@h/x [REDACTED_1]".into(), // repo-guard: allow fake test secrets
        "Fix refresh_token() in src/auth/session.ts at v1.82.6, commit a1b2c3d\nTypeError: x is not a function\ncost 579k and $2.31".into(),
    ]
}

fn record() -> Vec<(V, V)> {
    let mut r = Recorder(Vec::new());
    for t in texts() {
        r.call("estimate", vec![("text", st(&t))]);
        r.call("sanitize", vec![("text", st(&t))]);
        r.call("error_sig", vec![("text", st(&t))]);
        r.call("preflight", vec![("question", st(&t)), ("seats", V::Num(3.0))]);
        let c = r.call("compress", vec![("text", st(&t)), ("code_max", V::Num(8.0)), ("log_max", V::Num(5.0))]);
        let archive = V::Obj(c.get("stubs").arr().iter().map(|s| (s.get("id").s().to_string(), s.get("body").clone())).collect());
        r.call("expand", vec![("text", c.get("text").clone()), ("archive", archive), ("max_depth", V::Num(1.0))]);
        let m = r.call("redact", vec![("text", st(&t))]);
        r.call("unredact", vec![("text", m.get("text").clone()), ("map", m.get("map").clone())]);
        let a = r.call("anchors", vec![("text", st(&t))]);
        r.call("verify_summary", vec![("text", st("fixed session.ts for 1.82.6")), ("anchors", a.get("anchors").clone())]);
        r.call("brief", vec![("cap", V::Num(120.0)), ("sections", V::Arr(vec![obj(vec![("name", st("QUESTION")), ("text", st(&t))]), obj(vec![("name", st("GOAL")), ("text", st("ship"))])]))]);
    }
    // Numbers at the edges, where 32-bit and 64-bit integers could differ.
    for n in [-1.0, 0.0, 0.5, 4_294_967_296.0, 1e18, 1e300] {
        r.call("compress", vec![("text", st("```\na long enough line\nanother long enough line\na third long enough line\n```")), ("code_max", V::Num(n)), ("log_max", V::Num(n))]);
        r.call("brief", vec![("cap", V::Num(n)), ("sections", V::Arr(vec![obj(vec![("name", st("Q")), ("text", st(&"word ".repeat(50)))])]))]);
        r.call("gate", vec![("trigger", st("manual")), ("state", obj(vec![("calls", V::Num(n)), ("tokens", V::Num(n))])), ("limits", obj(vec![("max_calls", V::Num(n))]))]);
        r.call("preflight", vec![("question", st("q")), ("seats", V::Num(n))]);
    }
    council(&mut r);
    r.0
}

/// A full run with uneven scores and weights, so averages and shares are not round numbers.
fn council(r: &mut Recorder) {
    let seats = V::Arr((0..5).map(|i| obj(vec![("model", st(&format!("m{i}"))), ("title", st(&format!("S{i}")))])).collect());
    let limits = obj(vec![("max_tokens", V::Num(1e6)), ("weights", obj(vec![("evidence", V::Num(0.7)), ("risk", V::Num(1.9)), ("feasibility", V::Num(1.1))]))]);
    let mut s = r.call("council_step", vec![("start", obj(vec![("question", st("어떤 DB를 쓸까?")), ("seats", seats), ("chair", obj(vec![("model", st("z"))])), ("limits", limits)]))]);
    for stage in 0..3 {
        let results: Vec<V> = s.get("calls").arr().iter().enumerate().map(|(i, c)| reply(stage, i, c)).collect();
        s = r.call("council_step", vec![("state", s.get("state").clone()), ("results", V::Arr(results))]);
        if s.get("done").b() {
            return;
        }
    }
    panic!("the council did not finish");
}

fn reply(stage: usize, i: usize, call: &V) -> V {
    let text = match stage {
        0 => format!(r#"{{"stance":"choice {i}","answer":"Use {i} | ok.","confidence":{},"reasons":["r{i}"],"risks":[],"would_change":"x"}}"#, 61 + i * 7),
        1 => {
            let score = |k: usize, m: usize| (k * m + i) % 5 + 1;
            let parts: Vec<String> =
                ["A", "B", "C", "D"].iter().enumerate().map(|(k, l)| format!(r#""{l}":{{"evidence":{},"risk":{},"feasibility":{}}}"#, score(k, 3), score(k, 2), score(k, 7))).collect();
            format!(r#"{{"scores":{{{}}},"fatal":{{"B":"weak"}}}}"#, parts.join(","))
        }
        _ => "**Decision:** 1".to_string(),
    };
    obj(vec![("id", call.get("id").clone()), ("text", st(&text)), ("in", V::Num(100.5)), ("out", V::Num(33.0))])
}

/// One line of the file. Characters outside ASCII are escaped, so hidden ones can be seen in a review.
fn line(input: V, output: V) -> String {
    let mut fields = vec![("in", input), ("out", output)];
    if obj(fields.clone()).dump().contains("p4ssw0rd") {
        fields.insert(0, ("note", st("repo-guard: allow fake test secrets")));
    }
    let mut out = String::new();
    for c in obj(fields).dump().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            c.encode_utf16(&mut [0; 2]).iter().for_each(|unit| out.push_str(&format!("\\u{unit:04x}")));
        }
    }
    out + "\n"
}

#[test]
fn native_results_match_the_recorded_ones() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors.jsonl");
    let now: String = record().into_iter().map(|(input, output)| line(input, output)).collect();
    if std::env::var_os("UPDATE_VECTORS").is_some() {
        std::fs::write(&path, &now).unwrap();
    }
    let saved = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    assert_eq!(saved.lines().count(), now.lines().count());
    for (i, (a, b)) in saved.lines().zip(now.lines()).enumerate() {
        assert!(a == b, "line {}:\nsaved {a}\n  now {b}", i + 1);
    }
}
