use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

const MATCH: i32 = 16;

const WORD_START: i32 = 12;

const PREFIX: i32 = 12;

const CONSECUTIVE: i32 = 10;

const GAP: i32 = 1;

const LEAD: i32 = 1;
const MAX_LEAD: i32 = 10;

const FRECENCY: f64 = 8.0;

const HALF_LIFE_SECS: f64 = 14.0 * 86_400.0;

const NONE: i32 = i32::MIN / 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

pub fn normalize(query: &str) -> Vec<char> {
    query.chars().filter(|c| !c.is_whitespace()).map(fold).collect()
}

fn is_subsequence(query: &[char], text: &str) -> bool {
    let mut q = query.iter().peekable();
    for c in text.chars() {
        match q.peek() {
            Some(&&want) if fold(c) == want => {
                q.next();
            }
            Some(_) => {}
            None => break,
        }
    }
    q.peek().is_none()
}

fn word_start(text: &[char], j: usize) -> bool {
    let Some(&prev) = j.checked_sub(1).and_then(|p| text.get(p)) else { return true };
    let c = text[j];
    !prev.is_alphanumeric()
        || (prev.is_lowercase() && c.is_uppercase())
        || (!prev.is_ascii_digit() && c.is_ascii_digit())
}

pub fn fuzzy(query: &[char], text: &str) -> Option<Match> {
    if query.is_empty() {
        return Some(Match { score: 0, positions: Vec::new() });
    }
    if !is_subsequence(query, text) {
        return None;
    }
    let t: Vec<char> = text.chars().collect();
    let lower: Vec<char> = t.iter().map(|&c| fold(c)).collect();
    let (m, n) = (query.len(), t.len());
    let bonus = |j: usize| MATCH + if word_start(&t, j) { WORD_START } else { 0 } + if j == 0 { PREFIX } else { 0 };

    let mut dp = vec![NONE; m * n];
    let mut from = vec![0usize; m * n];
    for j in 0..n {
        if lower[j] == query[0] {
            dp[j] = bonus(j) - LEAD * (j as i32).min(MAX_LEAD);
        }
    }
    for (i, &want) in query.iter().enumerate().skip(1) {
        let (prev, row) = ((i - 1) * n, i * n);

        let (mut best, mut best_k) = (NONE, 0);
        for j in i..n {
            if j >= 2 {
                let k = j - 2;
                let v = dp[prev + k];
                if v > NONE && v + GAP * k as i32 > best {
                    best = v + GAP * k as i32;
                    best_k = k;
                }
            }
            if lower[j] != want {
                continue;
            }
            let (mut score, mut origin) = (NONE, 0);
            if best > NONE {
                score = best - GAP * (j as i32 - 1);
                origin = best_k;
            }
            let adjacent = dp[prev + j - 1];
            if adjacent > NONE && adjacent + CONSECUTIVE >= score {
                score = adjacent + CONSECUTIVE;
                origin = j - 1;
            }
            if score > NONE {
                dp[row + j] = score + bonus(j);
                from[row + j] = origin;
            }
        }
    }
    let last = (m - 1) * n;
    let (end, &score) = dp[last..].iter().enumerate().max_by_key(|&(j, s)| (*s, std::cmp::Reverse(j)))?;
    if score <= NONE {
        return None;
    }
    let mut positions = vec![0; m];
    let mut j = end;
    for i in (0..m).rev() {
        positions[i] = j;
        j = from[i * n + j];
    }
    Some(Match { score, positions })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Generic,
    Keyword,
}

#[derive(Debug, Clone, Default)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub generic: Option<String>,
    pub keywords: Vec<String>,
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub index: usize,
    pub score: i32,
    pub field: Field,
    pub positions: Vec<usize>,
}

pub fn score(query: &[char], c: &Candidate) -> Option<(i32, Field, Vec<usize>)> {
    let mut best = fuzzy(query, &c.name).map(|m| (m.score, Field::Name, m.positions));
    let mut consider = |score: i32, field: Field, positions: Vec<usize>| {
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, field, positions));
        }
    };
    if let Some(m) = c.generic.as_deref().and_then(|g| fuzzy(query, g)) {
        consider(m.score * 3 / 4, Field::Generic, m.positions);
    }
    if let Some(s) = c.keywords.iter().filter_map(|k| fuzzy(query, k)).map(|m| m.score).max() {
        consider(s / 2, Field::Keyword, Vec::new());
    }
    best
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub items: BTreeMap<String, Use>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    pub count: u32,
    pub last: u64,
}

impl History {
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                eprintln!("mojave-launcher: {}: {e}; starting a new history", path.display());
                History::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => History::default(),
            Err(e) => {
                eprintln!("mojave-launcher: {}: {e}", path.display());
                History::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    pub fn record(&mut self, id: &str, now: u64) {
        let u = self.items.entry(id.to_owned()).or_insert(Use { count: 0, last: now });
        u.count = u.count.saturating_add(1);
        u.last = now;
    }

    pub fn frecency(&self, id: &str, now: u64) -> f64 {
        self.items.get(id).map_or(0.0, |u| {
            let age = now.saturating_sub(u.last) as f64;
            f64::from(u.count) * 0.5f64.powf(age / HALF_LIFE_SECS)
        })
    }
}

pub fn rank<'a>(
    query: &str,
    items: impl IntoIterator<Item = &'a Candidate>,
    history: &History,
    now: u64,
    limit: usize,
) -> (Vec<Hit>, usize) {
    let q = normalize(query);
    let hit = |index, score, field, positions| Hit { index, score, field, positions };
    if q.is_empty() {
        let mut frecent = Vec::new();
        let mut builtins = Vec::new();
        for (i, c) in items.into_iter().enumerate() {
            let f = history.frecency(&c.id, now);
            if f > 0.0 {
                frecent.push((f, i));
            } else if c.builtin {
                builtins.push(i);
            }
        }
        frecent.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let all: Vec<Hit> =
            frecent.into_iter().map(|(_, i)| i).chain(builtins).map(|i| hit(i, 0, Field::Name, Vec::new())).collect();
        let total = all.len();
        return (all.into_iter().take(limit).collect(), total);
    }
    let mut hits: Vec<(Hit, usize)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let (s, field, positions) = score(&q, c)?;
            let boost = (history.frecency(&c.id, now).ln_1p() * FRECENCY) as i32;
            Some((hit(i, s + boost, field, positions), c.name.chars().count()))
        })
        .collect();
    hits.sort_by(|(a, alen), (b, blen)| b.score.cmp(&a.score).then(alen.cmp(blen)).then(a.index.cmp(&b.index)));
    let total = hits.len();
    (hits.into_iter().take(limit).map(|(h, _)| h).collect(), total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(q: &str, text: &str) -> Option<Match> {
        fuzzy(&normalize(q), text)
    }

    fn cand(id: &str, name: &str, generic: Option<&str>, keywords: &[&str], builtin: bool) -> Candidate {
        Candidate {
            id: id.into(),
            name: name.into(),
            generic: generic.map(Into::into),
            keywords: keywords.iter().map(|s| (*s).into()).collect(),
            builtin,
        }
    }

    fn names(items: &[Candidate], hits: &[Hit]) -> Vec<String> {
        hits.iter().map(|h| items[h.index].name.clone()).collect()
    }

    #[test]
    fn subsequence_case_insensitive() {
        assert_eq!(m("sett", "Settings").unwrap().positions, vec![0, 1, 2, 3]);
        assert_eq!(m("SETT", "settings").unwrap().positions, vec![0, 1, 2, 3]);
        assert!(m("stx", "Settings").is_none());
        assert!(m("settingss", "Settings").is_none());
        assert_eq!(m("", "Anything").unwrap(), Match { score: 0, positions: vec![] });
        assert_eq!(m("c c", "Control center").unwrap().positions, vec![0, 8]);
    }

    #[test]
    fn prefers_word_starts_over_earliest_chars() {
        assert_eq!(m("vsc", "Visual Studio Code").unwrap().positions, vec![0, 7, 14]);
        assert_eq!(m("ff", "FreeFileSync").unwrap().positions, vec![0, 4]);
    }

    #[test]
    fn prefers_consecutive_runs_and_prefixes() {
        assert_eq!(m("term", "Alacritty terminal").unwrap().positions, vec![10, 11, 12, 13]);
        assert!(m("term", "Terminal").unwrap().score > m("term", "Tea Room Emacs Mode").unwrap().score);
        assert!(m("fox", "Firefox").unwrap().score < m("fox", "Foxit Reader").unwrap().score);
    }

    #[test]
    fn name_outranks_generic_and_keywords() {
        let items = [
            cand("a", "Notes", Some("Settings editor"), &[], false),
            cand("b", "Settings", None, &[], true),
            cand("c", "Mixer", None, &["settings"], false),
        ];
        let (hits, total) = rank("sett", &items, &History::default(), 0, 10);
        assert_eq!(names(&items, &hits), ["Settings", "Notes", "Mixer"]);
        assert_eq!(total, 3);
        assert_eq!((hits[0].field, hits[1].field, hits[2].field), (Field::Name, Field::Generic, Field::Keyword));
        assert_eq!(hits[1].positions, vec![0, 1, 2, 3]);
    }

    #[test]
    fn frecency_breaks_ties_and_decays() {
        let items = [cand("files", "Files", None, &[], true), cand("fiddle", "Fiddle", None, &[], false)];
        let mut h = History::default();
        let (hits, _) = rank("fi", &items, &h, 0, 10);
        assert_eq!(names(&items, &hits), ["Files", "Fiddle"]);
        let now = 1_000_000_000;
        h.record("fiddle", now);
        h.record("fiddle", now);
        let (hits, _) = rank("fi", &items, &h, now, 10);
        assert_eq!(names(&items, &hits), ["Fiddle", "Files"]);
        assert_eq!(h.frecency("fiddle", now), 2.0);
        assert!((h.frecency("fiddle", now + 14 * 86_400) - 1.0).abs() < 1e-9);
        assert_eq!(h.frecency("files", now), 0.0);
    }

    #[test]
    fn empty_query_lists_frecent_then_builtins() {
        let items = [
            cand("files", "Files", None, &[], true),
            cand("monitor", "Monitor", None, &[], true),
            cand("settings", "Settings", None, &[], true),
            cand("gimp", "GIMP", None, &[], false),
            cand("mpv", "mpv", None, &[], false),
        ];
        let now = 10_000;
        let mut h = History::default();
        h.record("gimp", now - 100);
        h.record("settings", now);
        h.record("settings", now);
        let (hits, total) = rank("  ", &items, &h, now, 3);
        assert_eq!(names(&items, &hits), ["Settings", "GIMP", "Files"]);
        assert_eq!(total, 4);
        assert!(hits.iter().all(|h| h.positions.is_empty()));
    }

    #[test]
    fn history_roundtrip() {
        let dir = std::env::temp_dir().join(format!("mojave-launcher-test-{}", std::process::id()));
        let path = dir.join("state").join("launcher.toml");
        assert_eq!(History::load(&path), History::default());
        let mut h = History::default();
        h.record("/Applications/Safari.app", 5);
        h.record("mojave:files", 7);
        h.record("mojave:files", 9);
        h.save(&path).unwrap();
        let back = History::load(&path);
        assert_eq!(back, h);
        assert_eq!(back.items["mojave:files"], Use { count: 2, last: 9 });
        fs::write(&path, "items = 3").unwrap();
        assert_eq!(History::load(&path), History::default());
        fs::remove_dir_all(&dir).unwrap();
    }
}
