//! Loss-minimal compression. Runs on every turn and costs no tokens.
//! Anything removed from a prompt is returned as a stub with its original bytes, so the host can
//! store it by id and restore it exactly. Identifiers are pinned so an LLM summary cannot drop them.
use crate::json::{obj, st, V};
use alloc::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// An estimate, not a tokenizer: four characters per token, or one and a half for Korean, Japanese
/// and Chinese. Every token count the kernel reports is made with it.
pub fn estimate(t: &str) -> usize {
    if t.is_empty() {
        return 0;
    }
    let (mut cjk, mut other) = (0usize, 0usize);
    for c in t.chars() {
        let u = c as u32;
        if (0x1100..=0x11ff).contains(&u) || (0x3040..=0x30ff).contains(&u) || (0x3130..=0x318f).contains(&u) || (0x3400..=0x9fff).contains(&u) || (0xac00..=0xd7af).contains(&u) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    other / 4 + cjk * 2 / 3 + 1
}

/// Characters a reader cannot see but a model or terminal acts on: Trojan Source bidi controls,
/// Unicode tag characters and variation selectors used to smuggle hidden text, invisible fillers,
/// and terminal control codes. Newline, carriage return and tab stay.
pub fn is_hidden(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F..=0x9F
        | 0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
        | 0x200B | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F
        | 0x3164 | 0xFE00..=0xFE0D | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB
        | 0xE0000..=0xE007F | 0xE0100..=0xE01EF)
}

pub fn sanitize(t: &str) -> (String, usize) {
    let mut removed = 0;
    let out: String = t
        .chars()
        .filter(|c| {
            let hide = is_hidden(*c);
            removed += hide as usize;
            !hide
        })
        .collect();
    (out, removed)
}

/// SHA-256 (FIPS 180-4), written out because the kernel has no dependencies.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut block = |b: &[u8; 64]| {
        let mut w = [0u32; 64];
        for (x, c) in w.iter_mut().zip(b.as_chunks::<4>().0) {
            *x = u32::from_be_bytes(*c);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    };
    let (full, rest) = data.as_chunks::<64>();
    full.iter().for_each(&mut block);
    let mut tail = rest.to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    tail.as_chunks::<64>().0.iter().for_each(&mut block);
    let mut out = [0u8; 32];
    for (o, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *o = x.to_be_bytes();
    }
    out
}

/// The id of a stored original: the first 48 bits of its SHA-256. Short enough to be cheap in a
/// prompt. A host checks it when storing and when reading (`id_matches`), so a reference gives the
/// text it was made from or nothing.
pub fn content_id(t: &str) -> String {
    sha256(t.as_bytes())[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `body` is the original that `id` names. Archives written before 0.5 used `hash_id`.
pub fn id_matches(id: &str, body: &str) -> bool {
    id == content_id(body) || id == hash_id(body)
}

/// FNV-1a. For signatures and ordering only: anyone can compute two texts with the same value.
pub fn hash_id(t: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in t.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

fn digits(b: &[u8]) -> bool {
    !b.is_empty() && b.iter().all(u8::is_ascii_digit)
}

fn level_prefix(t: &str) -> bool {
    for l in ["DEBUG", "INFO", "WARNING", "WARN", "ERROR", "FATAL", "CRITICAL", "CRIT", "TRACE"] {
        if let Some(r) = t.strip_prefix(l) {
            if r.starts_with(':') || r.starts_with(' ') {
                return true;
            }
        }
        if let Some(r) = t.strip_prefix('[') {
            if r.strip_prefix(l).is_some_and(|x| x.starts_with(']')) {
                return true;
            }
        }
    }
    false
}

fn is_log(l: &str) -> bool {
    let t = l.trim_start();
    if t.is_empty() {
        return false;
    }
    let b = t.as_bytes();
    (t.starts_with("at ") && t.contains('('))
        || (t.starts_with("File \"") && t.contains(", line "))
        || t.starts_with("Traceback (most recent")
        || (t.starts_with("thread '") && t.contains("panicked at"))
        || t.starts_with("stack backtrace:")
        || (t.starts_with("goroutine ") && t.contains('['))
        || t.starts_with("--- FAIL:")
        || t.starts_with("Caused by:")
        || (b.len() >= 10 && digits(&b[..4]) && b[4] == b'-' && digits(&b[5..7]) && b[7] == b'-' && digits(&b[8..10]))
        || level_prefix(t)
        || (t.starts_with('#') && t.contains(" 0x"))
        || l.len() - t.len() >= 4
}

fn is_error(l: &str) -> bool {
    let low = l.to_ascii_lowercase();
    ["error", "exception", "panic", "failed", "fatal", "critical", "traceback"].iter().any(|k| low.contains(k))
}

/// Replaces volatile values, so the same failure in two runs has the same signature.
pub fn normalize(l: &str) -> String {
    let mut o = String::new();
    let mut last = ' ';
    for c in l.trim().chars() {
        let d = if c.is_ascii_digit() { '#' } else { c };
        if !(d == '#' && last == '#') {
            o.push(d);
        }
        last = d;
    }
    o
}

pub fn error_sig(t: &str) -> String {
    let line = t.lines().rev().find(|l| is_error(l)).unwrap_or_else(|| t.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(""));
    let mut n = String::new();
    for w in normalize(line).split_whitespace() {
        // Paths and hex addresses change between runs and machines.
        let w = if w.contains('/') || w.starts_with("0x") { "<ref>" } else { w };
        n.push_str(w);
        n.push(' ');
    }
    hash_id(&n)
}

fn defs(body: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in body {
        let t = l.trim_start();
        for k in ["pub async fn ", "pub fn ", "async fn ", "fn ", "async def ", "def ", "export function ", "function ", "class ", "struct ", "enum ", "func ", "interface ", "type "] {
            if let Some(r) = t.strip_prefix(k) {
                let id: String = r.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !id.is_empty() && !out.contains(&id) && out.len() < 8 {
                    out.push(id);
                }
                break;
            }
        }
    }
    out
}

pub struct Out {
    pub text: String,
    pub stubs: Vec<V>,
}

/// Originals taken out of one text, by id.
#[derive(Default)]
struct Stubs {
    list: Vec<V>,
    ids: BTreeMap<String, usize>,
}

impl Stubs {
    /// Stores an original and returns its id, or None if another original already has that id.
    /// The caller then leaves the text as it is.
    fn add(&mut self, body: &str, kind: &str) -> Option<String> {
        let id = content_id(body);
        if let Some(&at) = self.ids.get(&id) {
            return (self.list[at].get("body").s() == body).then_some(id);
        }
        self.ids.insert(id.clone(), self.list.len());
        self.list.push(obj(vec![("id", st(&id)), ("kind", st(kind)), ("body", st(body))]));
        Some(id)
    }
}

/// The language named on a fence, reduced to what cannot end or stretch a reference.
fn fence_lang(line: &str) -> String {
    let info = line.trim_start().trim_start_matches('`').trim_start();
    info.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '.' | '#')).take(24).collect()
}

/// Replaces long code, long logs, repeated blocks and long runs of blank lines with references.
/// Everything else stays as it is, line endings and trailing spaces included, so
/// `expand(compress(t), stubs, depth 1)` is `t` again for every `t`. Text that already looks like a
/// reference is marked as literal (`[~#id ...]`) and unmarked by `expand`.
pub fn compress(input: &str, code_max: usize, log_max: usize) -> Out {
    let c = compress_with(input, code_max, log_max, true);
    // The promise is checked, not assumed. Texts past the expansion limit stay uncompressed too.
    let archive = V::Obj(c.stubs.iter().map(|s| (s.get("id").s().to_string(), s.get("body").clone())).collect());
    let back = expand(&c.text, &archive, &[], 1);
    if back.truncated || back.text != input {
        return Out { text: escape_refs(input), stubs: Vec::new() };
    }
    c
}

/// Like `compress`, for text that is only read and never expanded: references already in it stay
/// as they are, so the reader sees one kind of reference.
pub fn compress_for_reading(input: &str, code_max: usize, log_max: usize) -> Out {
    compress_with(input, code_max, log_max, false)
}

fn compress_with(input: &str, code_max: usize, log_max: usize, literal: bool) -> Out {
    let lines: Vec<&str> = input.split('\n').collect();
    // Where each line starts, so a block is a slice of the input and never rebuilt.
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for l in &lines {
        starts.push(at);
        at += l.len() + 1;
    }
    let slice = |from: usize, last: usize| &input[starts[from]..starts[last] + lines[last].len()];
    let keep = |t: &str| if literal { escape_refs(t) } else { t.to_string() };
    let mut out: Vec<String> = Vec::new();
    let mut stubs = Stubs::default();
    // Indexed, so a hostile input with many blocks or log lines stays linear-logarithmic.
    let mut seen: BTreeMap<&str, bool> = BTreeMap::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim_start().starts_with("```") {
            let mut j = i + 1;
            while j < lines.len() && !lines[j].trim_start().starts_with("```") {
                j += 1;
            }
            let end = j.min(lines.len() - 1);
            let n = j - i - 1;
            let raw = slice(i, end);
            let mut short = None;
            match seen.get(raw) {
                Some(&stored) => {
                    let id = content_id(raw);
                    let marker = if stored { format!("[same as #{id}]") } else { format!("[same as #{id}, shown above]") };
                    if estimate(&marker) < estimate(raw) && stubs.add(raw, "code").is_some() {
                        short = Some(marker);
                    }
                }
                None => {
                    if n > code_max {
                        let lang = fence_lang(l);
                        let d = defs(&lines[i + 1..j]);
                        let kind = if lang.is_empty() { String::from("code") } else { format!("code:{lang}") };
                        let tail = if d.is_empty() { String::new() } else { format!("; defs: {}", d.join(", ")) };
                        let marker = format!("[#{} {kind} {n} lines{tail}]", content_id(raw));
                        if estimate(&marker) < estimate(raw) && stubs.add(raw, "code").is_some() {
                            short = Some(marker);
                        }
                    }
                    seen.insert(raw, short.is_some());
                }
            }
            out.push(short.unwrap_or_else(|| keep(raw)));
            i = end + 1;
            continue;
        }
        if is_log(l) {
            let mut j = i;
            while j < lines.len() && is_log(lines[j]) && !lines[j].trim_start().starts_with("```") {
                j += 1;
            }
            let raw = slice(i, j - 1);
            let short = if j - i > log_max { compress_log(&lines[i..j], raw, log_max, &keep, &mut stubs) } else { None };
            out.push(short.unwrap_or_else(|| keep(raw)));
            i = j;
            continue;
        }
        if l.trim().is_empty() {
            let mut j = i;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            let raw = slice(i, j - 1);
            let marker = format!("[#{} blank {} lines]", content_id(raw), j - i);
            let shorter = estimate(&marker) < estimate(raw) && stubs.add(raw, "blank").is_some();
            out.push(if shorter { marker } else { raw.to_string() });
            i = j;
            continue;
        }
        out.push(keep(l));
        i += 1;
    }
    Out { text: out.join("\n"), stubs: stubs.list }
}

/// A run of log lines as a reference, followed by one sample of each kind of line, or of the first,
/// the errors and the last if there are too many. None if that would not be shorter.
fn compress_log(run: &[&str], raw: &str, log_max: usize, keep: &dyn Fn(&str) -> String, stubs: &mut Stubs) -> Option<String> {
    // Collapse repeats first. Lines that differ only in numbers are the same event.
    let mut uniq: Vec<(&str, usize)> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for r in run {
        match index.entry(normalize(r)) {
            Entry::Occupied(e) => uniq[*e.get()].1 += 1,
            Entry::Vacant(e) => {
                e.insert(uniq.len());
                uniq.push((r, 1));
            }
        }
    }
    let last = uniq.len() - 1;
    let picked: Vec<usize> = if uniq.len() <= log_max {
        (0..uniq.len()).collect()
    } else {
        let mut k: Vec<usize> = vec![0];
        k.extend((1..uniq.len()).filter(|u| is_error(uniq[*u].0)).take(log_max.saturating_sub(2)));
        if !k.contains(&last) {
            k.push(last);
        }
        k
    };
    let mut text = format!("[#{} log {} lines, {} distinct]", content_id(raw), run.len(), uniq.len());
    for u in picked {
        let (line, count) = uniq[u];
        text.push('\n');
        text += &keep(line.trim_end_matches('\r'));
        if count > 1 {
            text += &format!(" (x{count})");
        }
    }
    (estimate(&text) < estimate(raw) && stubs.add(raw, "log").is_some()).then_some(text)
}

/// Text from a file, a log or a model placed inside a prompt. A line that looks like one of the
/// prompt's own headings (`=== NAME ===`) or speaker labels gets a backslash in front, so quoted
/// text cannot open a section or speak as the user.
pub fn quote_headings(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for line in t.split_inclusive('\n') {
        let s = line.trim();
        let heading = s.len() > 6 && s.starts_with("===") && s.ends_with("===") && s.bytes().any(|b| b != b'=');
        if heading || s.starts_with("[user]") || s.starts_with("[assistant") {
            let indent = line.len() - line.trim_start().len();
            o.push_str(&line[..indent]);
            o.push('\\');
            o.push_str(&line[indent..]);
        } else {
            o.push_str(line);
        }
    }
    o
}

const EXT: &[&str] =
    &[".py", ".rs", ".ts", ".js", ".mjs", ".tsx", ".go", ".c", ".h", ".cpp", ".java", ".kt", ".md", ".toml", ".json", ".yaml", ".yml", ".sh", ".html", ".css", ".sql", ".wasm", ".lock", ".txt"];
const SKIP: &[&str] = &["if", "for", "while", "switch", "return", "print", "function", "catch", "and", "or", "not", "e.g", "i.e"];

/// The facts a summary may not lose: paths, calls, versions, hashes, error names, stub ids, figures.
pub fn anchors(t: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut have: BTreeSet<String> = BTreeSet::new();
    let mut add = |s: &str, out: &mut Vec<String>| {
        if s.len() >= 2 && s.len() <= 140 && out.len() < max && have.insert(s.to_string()) {
            out.push(s.to_string());
        }
    };
    for line in t.lines() {
        let tl = line.trim();
        // `[#id ...]`, or `[~#id ...]` when compression marked it as literal text.
        if let Some(r) = tl.strip_prefix('[').map(|r| r.trim_start_matches('~')).filter(|r| r.starts_with('#')) {
            if let Some(id) = r.get(..13) {
                add(id, &mut out);
            }
        }
        if is_error(tl) && tl.len() <= 140 && !tl.starts_with('[') {
            add(tl, &mut out);
        }
    }
    for raw in t.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '`' | '"' | '\'' | '<' | '>' | '[' | ']' | '{' | '}')) {
        let w = raw.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?' | '*' | '='));
        if w.is_empty() {
            continue;
        }
        let bare = w.split('(').next().unwrap_or(w).trim_matches(')');
        let b = bare.as_bytes();
        let alpha = b.iter().any(u8::is_ascii_alphabetic);
        let digit = b.iter().any(u8::is_ascii_digit);
        let is_path = (bare.contains('/') && alpha && bare.len() > 3) || EXT.iter().any(|e| bare.len() > e.len() && bare.ends_with(e));
        let is_call = w.contains('(') && alpha && bare.len() >= 3 && !SKIP.contains(&bare) && bare.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == ':');
        let is_ident = alpha && bare.chars().all(|c| c.is_alphanumeric() || c == '_') && (bare.contains('_') || bare.ends_with("Error") || bare.ends_with("Exception"));
        let is_ver = digit && bare.contains('.') && bare.trim_start_matches('v').bytes().all(|c| c.is_ascii_digit() || c == b'.');
        let is_hex = b.len() >= 7 && alpha && digit && b.iter().all(u8::is_ascii_hexdigit);
        let is_fig =
            digit && b.len() >= 2 && (b.iter().all(|c| c.is_ascii_digit() || matches!(c, b'$' | b'%' | b'.')) || (digits(&b[..b.len() - 1]) && matches!(b[b.len() - 1], b'k' | b'K' | b'M' | b'%')));
        if is_path || is_call || is_ident || is_ver || is_hex || is_fig {
            add(bare, &mut out);
        }
    }
    out
}

/// Whether `pin` stands in `text` on its own: `3.1` is not in `13.1` or `3.1.4`.
fn mentions(text: &str, pin: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(pin).any(|(i, _)| {
        let mut before = text[..i].chars().rev();
        let mut after = text[i + pin.len()..].chars();
        let (b1, b2) = (before.next(), before.next());
        let (a1, a2) = (after.next(), after.next());
        // "v3.1" keeps 3.1: the v is a prefix of the version, not part of another word.
        let version = pin.starts_with(|c: char| c.is_ascii_digit()) && matches!(b1, Some('v' | 'V')) && !b2.is_some_and(word);
        let joined_left = pin.starts_with(word) && !version && (b1.is_some_and(word) || (b1 == Some('.') && b2.is_some_and(word)));
        let joined_right = pin.ends_with(word) && (a1.is_some_and(word) || (a1 == Some('.') && a2.is_some_and(word)));
        !joined_left && !joined_right
    })
}

pub fn verify_summary(summary: &str, pins: &[V]) -> (String, Vec<String>) {
    let missing: Vec<String> = pins.iter().map(|p| p.s()).filter(|p| !p.is_empty() && !mentions(summary, p)).map(String::from).collect();
    if missing.is_empty() {
        return (summary.to_string(), missing);
    }
    (format!("{}\n- kept refs: {}", summary.trim_end(), missing.join(" | ")), missing)
}

fn tokenlike(b: &[u8]) -> bool {
    b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'/' | b'+' | b'='))
}

/// Collects removed values. Placeholders that the text already contains are never used, so putting
/// the values back cannot change text that only looked like a placeholder.
struct Redactor<'a> {
    source: &'a str,
    map: Vec<V>,
    next: usize,
}

impl Redactor<'_> {
    fn put(&mut self, secret: &str, kind: Option<&str>) -> String {
        // A later rule may match around a value that an earlier one already replaced.
        let whole = if secret.contains("[REDACTED_") { unredact(secret, &self.map).0 } else { secret.to_string() };
        if let Some(m) = self.map.iter().find(|m| m.get("value").s() == whole) {
            return m.get("mark").s().to_string();
        }
        let mark = loop {
            self.next += 1;
            let mark = match kind {
                Some(k) => format!("[REDACTED_{}_{}]", k, self.next),
                None => format!("[REDACTED_{}]", self.next),
            };
            if !self.source.contains(&mark) {
                break mark;
            }
        };
        self.map.push(obj(vec![("mark", st(&mark)), ("value", st(&whole))]));
        mark
    }
}

/// Removes credentials and national ids before a prompt leaves the machine. Reversible by map.
pub fn redact(t: &str) -> (String, Vec<V>) {
    const PREFIX: &[&str] = &[
        "sk-ant-",
        "sk-or-",
        "sk-",
        "sk_live_",
        "rk_live_",
        "pk_live_",
        "whsec_",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "glrt-",
        "AIza",
        "ya29.",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxe-",
        "xapp-",
        "AKIA",
        "ASIA",
        "hf_",
        "gsk_",
        "npm_",
        "pypi-",
        "dop_v1_",
        "shpat_",
        "sq0atp-",
        "SG.",
        "sbp_",
        "eyJ",
    ];
    const NAMES: &[&str] = &["API_KEY", "APIKEY", "API-KEY", "ACCESS_KEY", "SIGNING_KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PRIVATE_KEY", "PRIVATE-KEY", "CREDENTIAL"];
    let mut map = Redactor { source: t, map: Vec::new(), next: 0 };
    let mut o = String::new();
    let mut in_key = String::new();
    for line in t.split_inclusive('\n') {
        let tl = line.trim();
        if !in_key.is_empty() || (tl.starts_with("-----BEGIN") && tl.contains("PRIVATE KEY")) {
            in_key.push_str(line);
            if tl.starts_with("-----END") {
                let body = in_key.trim_end();
                o.push_str(&map.put(body, None));
                o.push_str(&in_key[body.len()..]);
                in_key.clear();
            }
            continue;
        }
        let mut pos = 0;
        let b = line.as_bytes();
        while pos < b.len() {
            let at_start = pos == 0 || !(b[pos - 1].is_ascii_alphanumeric() || matches!(b[pos - 1], b'_' | b'-'));
            if at_start && b[pos].is_ascii_alphanumeric() {
                let mut e = pos;
                while e < b.len() && tokenlike(&b[e..e + 1]) {
                    e += 1;
                }
                let w = &line[pos..e];
                let w = w.trim_end_matches(['.', '/', '=']);
                let wl = w.len();
                let pre = PREFIX.iter().any(|p| w.starts_with(p) && wl >= p.len() + 12 && w.bytes().any(|c| c.is_ascii_digit()));
                let wb = w.as_bytes();
                let rrn = wl == 14 && wb[6] == b'-' && digits(&wb[..6]) && digits(&wb[7..]) && matches!(wb[7], b'1'..=b'8');
                if pre || rrn {
                    o.push_str(&map.put(w, None));
                    pos += wl;
                    continue;
                }
                // On to the next part: a key can follow a slash or an equals sign, as in `?key=...`.
                let part = w.find(['/', '=', '+', '.']).map_or(wl.max(1), |p| p + 1);
                o.push_str(&line[pos..pos + part]);
                pos += part;
                continue;
            }
            let ch = line[pos..].chars().next().unwrap();
            o.push(ch);
            pos += ch.len_utf8();
        }
    }
    if !in_key.is_empty() {
        let body = in_key.trim_end();
        o.push_str(&map.put(body, None));
        o.push_str(&in_key[body.len()..]);
    }
    // NAME=value forms: scan every match on each line so a second secret on the same line never leaks.
    let mut named_out = String::with_capacity(o.len());
    for line in o.split_inclusive('\n') {
        let up = line.to_ascii_uppercase();
        let b = line.as_bytes();
        let mut cursor = 0;
        while cursor < b.len() {
            let next = NAMES.iter().filter_map(|n| up[cursor..].find(n).map(|k| (cursor + k, cursor + k + n.len()))).min_by_key(|x| x.0);
            let Some((_, mut i)) = next else {
                named_out.push_str(&line[cursor..]);
                break;
            };
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let mut j = i;
            while j < b.len() && matches!(b[j], b' ' | b'"' | b'\'') {
                j += 1;
            }
            let mut replaced = false;
            if j < b.len() && matches!(b[j], b'=' | b':') {
                j += 1;
                while j < b.len() && matches!(b[j], b' ' | b'"' | b'\'') {
                    j += 1;
                }
                let mut e = j;
                while e < b.len() && !matches!(b[e], b' ' | b'"' | b'\'' | b'\n' | b'\r' | b',' | b';' | b')' | b'}') {
                    e += 1;
                }
                let v = &line[j..e];
                if v.len() >= 8 && !v.starts_with("[REDACTED") && !v.starts_with('$') && !v.starts_with("os.") && !v.starts_with("process.") {
                    let m = map.put(v, None);
                    named_out.push_str(&line[cursor..j]);
                    named_out.push_str(&m);
                    cursor = e;
                    replaced = true;
                }
            }
            if !replaced {
                named_out.push_str(&line[cursor..i]);
                cursor = i;
            }
        }
    }
    // "Bearer <token>" forms: scan every match on each line.
    let mut res = String::with_capacity(named_out.len());
    for line in named_out.split_inclusive('\n') {
        let mut cursor = 0;
        while let Some(rel) = line[cursor..].find("Bearer ") {
            let s = cursor + rel + 7;
            let e = line[s..].find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';')).map_or(line.len(), |x| s + x);
            res.push_str(&line[cursor..s]);
            if e - s >= 12 && !line[s..e].starts_with("[REDACTED") {
                res.push_str(&map.put(&line[s..e], None));
                cursor = e;
            } else {
                cursor = s;
            }
        }
        res.push_str(&line[cursor..]);
    }
    let res = url_credentials(&res, &mut map);
    let out = pii(&res, &mut map);
    (out, map.map)
}

/// Restores `[REDACTED_*]` placeholders using a map returned by `redact`.
/// Single-pass and longest-mark-first so restored values cannot trigger recursive expansion or
/// collide between `[REDACTED_1]` and `[REDACTED_10]`.
pub fn unredact(text: &str, map: &[V]) -> (String, usize) {
    let mut pairs: Vec<(&str, &str)> = map
        .iter()
        .filter_map(|m| {
            let mark = m.get("mark").s();
            if mark.is_empty() {
                None
            } else {
                Some((mark, m.get("value").s()))
            }
        })
        .collect();
    if pairs.is_empty() || text.is_empty() {
        return (text.to_string(), 0);
    }
    pairs.sort_by_key(|p| core::cmp::Reverse(p.0.len()));
    let mut out = String::with_capacity(text.len());
    let mut restored = 0usize;
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let mut hit = None;
        for &(mark, val) in &pairs {
            if b[i] == mark.as_bytes()[0] && text[i..].starts_with(mark) {
                hit = Some((mark.len(), val));
                break;
            }
        }
        if let Some((mlen, val)) = hit {
            out.push_str(val);
            restored += 1;
            i += mlen;
        } else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, restored)
}

const MAX_EXPAND_BYTES: usize = 16 * 1024 * 1024;
/// References replaced in one call. An archive whose originals reference each other many times
/// over could otherwise make a tiny input do an exponential amount of work.
const MAX_EXPANSIONS: usize = 100_000;
/// A reference marker is one short line. Bounding the search keeps text full of `[` linear.
const MAX_MARKER_BYTES: usize = 4096;

pub struct ExpandOut {
    pub text: String,
    pub expanded: Vec<String>,
    pub missing: Vec<String>,
    pub cycles: usize,
    pub truncated: bool,
}

fn is_ref_id(s: &str) -> bool {
    (6..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

struct Marker<'a> {
    id: &'a str,
    len: usize,
    /// How many `~` stand before the reference. Any makes it literal text.
    literal: usize,
    /// For `[#id log N lines, M distinct]`: M, the most sample lines `compress` kept after it.
    log_samples: Option<usize>,
}

/// Parses a `[#id ...]` or `[same as #id]` reference at the start of `s`, or one marked as literal
/// text with `~` after the bracket.
fn parse_marker(s: &str) -> Option<Marker<'_>> {
    let rest = s.strip_prefix('[')?;
    let body = rest.trim_start_matches('~');
    let literal = rest.len() - body.len();
    let close = body.bytes().take(MAX_MARKER_BYTES).position(|c| c == b']' || c == b'\n' || c == b'\r')?;
    if body.as_bytes()[close] != b']' {
        return None;
    }
    let inner = &body[..close];
    let len = 1 + literal + close + 1;
    if let Some(rest) = inner.strip_prefix('#') {
        let mut words = rest.split_whitespace();
        let id = words.next()?;
        if !is_ref_id(id) {
            return None;
        }
        let log_samples = if words.next() == Some("log") {
            let w: Vec<&str> = rest.split_whitespace().collect();
            w.iter().position(|x| *x == "distinct").and_then(|p| p.checked_sub(1)).and_then(|p| w[p].parse().ok())
        } else {
            None
        };
        return Some(Marker { id, len, literal, log_samples });
    }
    let id = inner.strip_prefix("same as #")?.trim();
    let id = id.strip_suffix(", shown above").unwrap_or(id);
    is_ref_id(id).then_some(Marker { id, len, literal, log_samples: None })
}

/// Adds or removes one `~` in everything that reads as a reference. The two are exact inverses, as
/// `~` does not change where a reference starts or ends.
fn mark_refs(t: &str, add: bool) -> String {
    let mut o = String::with_capacity(t.len());
    let (mut i, mut plain) = (0, 0);
    while let Some(rel) = t[i..].find('[') {
        i += rel;
        let Some(m) = parse_marker(&t[i..]) else {
            i += 1;
            continue;
        };
        if add || m.literal > 0 {
            o.push_str(&t[plain..=i]);
            if add {
                o.push('~');
            }
            plain = i + 1 + usize::from(!add);
        }
        i += m.len;
    }
    o.push_str(&t[plain..]);
    o
}

fn escape_refs(t: &str) -> String {
    mark_refs(t, true)
}

/// Bytes of the sample lines that `compress` kept after a log reference: lines of the original
/// run, each optionally followed by ` (xN)`. Expanding the reference makes them redundant.
fn log_sample_len(rest: &str, body: &str, max_lines: usize) -> usize {
    if !rest.starts_with('\n') {
        return 0;
    }
    let lines: BTreeSet<&str> = body.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let mut skip = 0;
    for _ in 0..max_lines {
        let Some(tail) = rest[skip..].strip_prefix('\n') else { break };
        let line = tail.split('\n').next().unwrap_or("");
        let shown = mark_refs(line.trim_end_matches('\r'), false);
        let base = match shown.rfind(" (x") {
            Some(p) if shown.ends_with(')') && shown.len() > p + 4 && shown[p + 3..shown.len() - 1].bytes().all(|c| c.is_ascii_digit()) => &shown[..p],
            _ => shown.as_str(),
        };
        if shown.is_empty() || !(lines.contains(base) || lines.contains(shown.as_str())) {
            break;
        }
        skip += 1 + line.len();
    }
    skip
}

/// Ids in order of appearance, each once.
#[derive(Default)]
struct IdList {
    list: Vec<String>,
    have: BTreeSet<String>,
}

impl IdList {
    fn add(&mut self, id: &str) {
        if !self.have.contains(id) {
            self.have.insert(id.to_string());
            self.list.push(id.to_string());
        }
    }
}

struct Expander<'a> {
    archive: BTreeMap<&'a str, &'a str>,
    only: &'a [String],
    limit_depth: usize,
    visiting: Vec<String>,
    expanded: IdList,
    missing: IdList,
    cycles: usize,
    budget: usize,
    truncated: bool,
    out: String,
}

impl Expander<'_> {
    fn push_capped(&mut self, s: &str) {
        let room = MAX_EXPAND_BYTES.saturating_sub(self.out.len());
        if s.len() <= room {
            self.out.push_str(s);
        } else {
            let mut cut = room;
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.out.push_str(&s[..cut]);
            self.truncated = true;
        }
    }

    fn walk(&mut self, src: &str, depth: usize) {
        let mut i = 0;
        let mut plain = 0;
        while i < src.len() {
            if self.truncated {
                return;
            }
            let Some(rel) = src[i..].find('[') else { break };
            i += rel;
            let Some(m) = parse_marker(&src[i..]) else {
                i += 1;
                continue;
            };
            if m.literal > 0 {
                // Only the text itself was written by `compress`. An original is shown as it is, and
                // a partial expansion keeps the marks for the next one.
                if depth == 0 && self.only.is_empty() {
                    self.push_capped(&src[plain..=i]);
                    plain = i + 2;
                }
                i += m.len;
                continue;
            }
            let allowed = self.only.is_empty() || self.only.iter().any(|x| x.trim_start_matches('#') == m.id);
            if !allowed {
                i += m.len;
                continue;
            }
            let Some(&body) = self.archive.get(m.id) else {
                self.missing.add(m.id);
                i += m.len;
                continue;
            };
            if self.visiting.iter().any(|v| v == m.id) {
                self.cycles += 1;
                i += m.len;
                continue;
            }
            if self.budget == 0 {
                self.truncated = true;
                i += m.len;
                continue;
            }
            self.budget -= 1;
            self.push_capped(&src[plain..i]);
            self.expanded.add(m.id);
            if depth + 1 < self.limit_depth {
                self.visiting.push(m.id.to_string());
                self.walk(body, depth + 1);
                self.visiting.pop();
            } else {
                self.push_capped(body);
            }
            i += m.len;
            if let Some(n) = m.log_samples {
                i += log_sample_len(&src[i..], body, n);
            }
            plain = i;
        }
        if !self.truncated {
            self.push_capped(&src[plain..]);
        }
    }
}

/// Rehydrates `[#id ...]` and `[same as #id]` references against an archive object (`id -> body`).
/// Originals that contain references are expanded too, up to `max_depth` levels. A reference to an
/// id already being expanded is a cycle and stays as it is. For a log reference, the sample lines
/// that `compress` kept after it are dropped, as the original contains them. With `max_depth` 1 this
/// is the exact inverse of `compress`: references that were part of the original stay references.
pub fn expand(text: &str, archive: &V, only: &[String], max_depth: usize) -> ExpandOut {
    let mut index: BTreeMap<&str, &str> = BTreeMap::new();
    if let V::Obj(items) = archive {
        // An exact id wins over one written with its `#`.
        for hashed in [false, true] {
            for (id, body) in items {
                if let (V::Str(b), true) = (body, id.starts_with('#') == hashed) {
                    index.entry(id.strip_prefix('#').unwrap_or(id)).or_insert(b);
                }
            }
        }
    }
    let mut x = Expander {
        archive: index,
        only,
        limit_depth: max_depth.clamp(1, 8),
        visiting: Vec::new(),
        expanded: IdList::default(),
        missing: IdList::default(),
        cycles: 0,
        budget: MAX_EXPANSIONS,
        truncated: false,
        out: String::with_capacity(text.len()),
    };
    x.walk(text, 0);
    ExpandOut { text: x.out, expanded: x.expanded.list, missing: x.missing.list, cycles: x.cycles, truncated: x.truncated }
}

/// Every distinct archive id referenced as `[#id ...]` or `[same as #id]`, in order of appearance.
pub fn ref_ids(text: &str) -> Vec<String> {
    let mut ids = IdList::default();
    let mut i = 0;
    while let Some(rel) = text[i..].find('[') {
        i += rel;
        match parse_marker(&text[i..]) {
            Some(m) => {
                if m.literal == 0 {
                    ids.add(m.id);
                }
                i += m.len;
            }
            None => i += 1,
        }
    }
    ids.list
}

/// `scheme://user:password@host`: the password goes, the rest of the address stays readable.
fn url_credentials(t: &str, map: &mut Redactor) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`' | '>' | ')')).unwrap_or(tail.len());
        let auth = &tail[..end];
        if let Some(at) = auth.rfind('@') {
            if let Some(colon) = auth[..at].find(':') {
                let secret = &auth[colon + 1..at];
                if !secret.is_empty() && !secret.starts_with("[REDACTED") {
                    let mark = map.put(secret, None);
                    out.push_str(&auth[..colon + 1]);
                    out.push_str(&mark);
                    out.push_str(&tail[at..end]);
                    rest = &tail[end..];
                    continue;
                }
            }
        }
        out.push_str(auth);
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn luhn(d: &[u8]) -> bool {
    let (mut sum, mut alt) = (0u32, false);
    for c in d.iter().rev() {
        let mut n = (*c - b'0') as u32;
        if alt {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
        alt = !alt;
    }
    sum % 10 == 0
}

fn group_lens(s: &str) -> Vec<usize> {
    s.split(['-', ' ']).map(str::len).collect()
}

/// Which kind of personal number this digit group is. Dates, versions and ports match nothing.
fn number_kind(s: &str) -> Option<&'static str> {
    let d: Vec<u8> = s.bytes().filter(u8::is_ascii_digit).collect();
    let g = group_lens(s);
    let dashed = s.contains('-') && !s.contains(' ');
    if (13..=19).contains(&d.len()) && luhn(&d) && (g.len() == 1 || g.iter().all(|x| *x >= 3)) {
        return Some("CARD");
    }
    if dashed && g == [3, 2, 4] && &d[..3] != b"000" && &d[..3] != b"666" && d[0] != b'9' && &d[3..5] != b"00" && &d[5..] != b"0000" {
        return Some("SSN");
    }
    if dashed && d.len() >= 9 && d.len() <= 11 && g.len() == 3 {
        let kr = d[0] == b'0' && (g[0] == 2 || g[0] == 3) && (g[1] == 3 || g[1] == 4) && g[2] == 4;
        let us = g == [3, 3, 4] && d[0] != b'0' && d[0] != b'1';
        if kr || us {
            return Some("PHONE");
        }
    }
    None
}

/// Same categories as sentinel-kit's local redactor, here so every host gets them, browsers included.
fn pii(t: &str, map: &mut Redactor) -> String {
    let b = t.as_bytes();
    let mut o = String::with_capacity(t.len());
    let mut i = 0;
    let word = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-');
    while i < b.len() {
        let c = b[i];
        let boundary = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b'.' | b'-' | b'_' | b'+' | b'/' | b'#' | b'@'));
        if boundary && word(c) && c != b'.' {
            let mut e = i;
            while e < b.len() && word(b[e]) {
                e += 1;
            }
            if e < b.len() && b[e] == b'@' {
                let mut z = e + 1;
                while z < b.len() && (b[z].is_ascii_alphanumeric() || matches!(b[z], b'.' | b'-')) {
                    z += 1;
                }
                let dom = t[e + 1..z].trim_end_matches(['.', '-']);
                let tld = dom.rsplit('.').next().unwrap_or("");
                if dom.contains('.') && tld.len() >= 2 && tld.bytes().all(|x| x.is_ascii_alphabetic()) {
                    let end = e + 1 + dom.len();
                    o.push_str(&map.put(&t[i..end], Some("EMAIL")));
                    i = end;
                    continue;
                }
            }
        }
        if boundary && c.is_ascii_digit() {
            let mut e = i;
            while e < b.len() && (b[e].is_ascii_digit() || (matches!(b[e], b'-' | b' ') && e + 1 < b.len() && b[e + 1].is_ascii_digit() && e - i < 24)) {
                e += 1;
            }
            let after = e >= b.len() || !(b[e].is_ascii_alphanumeric() || matches!(b[e], b'-' | b'_'));
            if after {
                if let Some(kind) = number_kind(&t[i..e]) {
                    o.push_str(&map.put(&t[i..e], Some(kind)));
                    i = e;
                    continue;
                }
            }
            o.push_str(&t[i..e]);
            i = e;
            continue;
        }
        let ch = t[i..].chars().next().unwrap();
        o.push(ch);
        i += ch.len_utf8();
    }
    o
}
