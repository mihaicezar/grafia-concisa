//! `grafia-pipeline report`: the report of the fallback rules, in Romanian (`raport.md`). For each
//! step of `pasi.yaml` and each entry of its tables, it counts the lemmas whose pairs of vowels the
//! rule decides in the conversion, and compares the rules alone (`rule_pairs`: no explicit
//! syllabification, no dexonline) with dexonline's syllabification, pair by pair, where it covers
//! the pair: the disagreements, and the DEX-MDA-DOOM lemmas that agree, candidates for `reper_dex`.
//! It reads only the export, so CI runs it with no MariaDB.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;

use grafia_concisa::build::{Fields, Record, iere_lemma, reading_traced, ro_order};
use grafia_concisa::rules::{
    DIGRAPHS, Origin, Rule, STEPS, SYLLABIFICATION_LINES, SYLLABIFICATIONS, Table, dexonline_cuts, rule_pairs,
    step_name,
};

/// At most this many words on a line of the report.
const MAX: usize = 10;

/// A rule of the report: a step of STEPS (its index), with the index of an entry of its table.
type Key = (usize, Option<usize>);

fn key(rule: Rule) -> Key {
    match rule {
        Rule::Step(i) => (i, None),
        Rule::Entry(table, e) => (step_of(table), Some(e)),
    }
}

/// The step that consults `table` (a loading check: exactly one).
fn step_of(table: &Table) -> usize {
    STEPS
        .iter()
        .position(|s| s.tabel.is_some_and(|t| t.file == table.file))
        .expect("a step consults each table")
}

/// Every rule, in the order of `pasi.yaml`: a step with a table stands for its entries.
fn rules() -> Vec<Key> {
    let mut keys = Vec::new();
    for (i, step) in STEPS.iter().enumerate() {
        match step.tabel {
            None => keys.push((i, None)),
            Some(table) => keys.extend((0..table.entries.len()).map(|e| (i, Some(e)))),
        }
    }
    keys
}

/// A rule, in Romanian: a step by its line and name, an entry by its line and its patterns.
pub fn rule_name(rule: Rule) -> String {
    name(key(rule))
}

fn name((i, entry): Key) -> String {
    match (entry, STEPS[i].tabel) {
        (Some(e), Some(table)) => format!(
            "`{}:{}` `{}`",
            table.file,
            table.line(e),
            table.entries[e].tipar.join(", ")
        ),
        _ => {
            let (name, line) = step_name(i);
            format!("`pasi.yaml:{line}` „{name}”")
        }
    }
}

/// What decided a pair of vowels, in Romanian.
pub fn origin_name(origin: Origin) -> String {
    match origin {
        Origin::Explicit(line) => format!("`silabisiri.yaml:{line}`"),
        Origin::Obsolete(line) => format!("`invechite.yaml:{line}`"),
        Origin::Dexonline => "dexonline".into(),
        Origin::Partial => "dexonline (parțial)".into(),
        Origin::Rule(rule) => rule_name(rule),
    }
}

/// A pair's result in Romanian: hiat (cut) or diftong.
pub fn result(cut: bool) -> &'static str {
    if cut { "hiat" } else { "diftong" }
}

/// True if the cut of the pair of vowels before `at` (word[at-1], word[at]) can change a spelling:
/// ie, ia, ea and oa, which the spelling writes ẹ, ė, ē, ō, and the final ii of a verb, whose forms
/// keep its cut (sfii: sfiește, priască). Not the ie and ea of an iea, which is written iė or kept,
/// whatever their cuts (gingiea).
pub fn counted(word: &[char], at: usize, verb: bool) -> bool {
    let pair = [word[at - 1], word[at]];
    let iea = |i: usize| word.get(i..i + 3) == Some(&['i', 'e', 'a'][..]);
    if iea(at - 1) || at >= 2 && iea(at - 2) {
        return false;
    }
    DIGRAPHS.iter().any(|(digraph, _)| *digraph == pair) || (verb && pair == ['i', 'i'] && at + 1 == word.len())
}

/// A number of things, in Romanian: 1 lemă, 3 leme, 20 de leme, 101 leme.
pub fn count(n: usize, (one, many): (&str, &str)) -> String {
    match n % 100 {
        _ if n == 1 => format!("1 {one}"),
        1..=19 => format!("{n} {many}"),
        _ => format!("{n} de {many}"),
    }
}

const LEMMAS: (&str, &str) = ("lemă", "leme");

/// A lemma in a list: its dexonline syllabification (the first variant, the one compared), and
/// its line in `silabisiri.yaml`, if it is there.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    lemma: String,
    hyphenation: String,
    explicit: Option<usize>,
}

impl Listed {
    fn show(&self) -> String {
        match self.explicit {
            Some(line) => format!("`{}` ({}; silabisiri.yaml:{line})", self.lemma, self.hyphenation),
            None => format!("`{}` ({})", self.lemma, self.hyphenation),
        }
    }
}

/// What the report says of one rule.
#[derive(Default)]
struct Tally {
    /// the lemmas where it decides a pair in the conversion, and those of them that are DEX-MDA-DOOM
    decided: BTreeSet<String>,
    decided_dex: BTreeSet<String>,
    /// the lemmas where it decides alone a pair that dexonline's syllabification covers
    compared: BTreeSet<String>,
    /// the pairs where dexonline cuts otherwise: (the pair, DEX-MDA-DOOM, the lemma)
    disagreements: Vec<(String, bool, Listed)>,
    /// the DEX-MDA-DOOM lemmas where dexonline cuts the pair as it does: (complete, the lemma)
    candidates: Vec<(bool, Listed)>,
}

/// The report, in Markdown: from the export's records, its known words (for the prefix step) and
/// the date of its data.
pub fn report(records: impl IntoIterator<Item = Record>, known: &HashSet<String>, date: &str) -> String {
    // each lemma, as the build syllabifies it (a long infinitive in -iare as its -iere form), with
    // its hyphenation and verb flag -> DEX-MDA-DOOM
    let mut lemmas: BTreeMap<(String, String, bool), bool> = BTreeMap::new();
    for record in records {
        let Fields {
            mut lemma,
            mut hyphenation,
            flags,
            ..
        } = record.fields();
        if let Some(iere) = iere_lemma(&lemma, &hyphenation, flags.contains("F")) {
            (lemma, hyphenation) = iere;
        }
        let dex = lemmas.entry((lemma, hyphenation, flags.contains("V"))).or_default();
        *dex = *dex || flags.contains("D");
    }

    let mut tallies: BTreeMap<Key, Tally> = BTreeMap::new();
    for ((lemma, hyphenation, verb), &dex) in &lemmas {
        let word: Vec<char> = lemma.chars().collect();
        let (_, _, pairs) = reading_traced(lemma, hyphenation, *verb, known);
        for pair in pairs.iter().filter(|p| counted(&word, p.at, *verb)) {
            if let Origin::Rule(rule) = pair.origin {
                let tally = tallies.entry(key(rule)).or_default();
                tally.decided.insert(lemma.clone());
                if dex {
                    tally.decided_dex.insert(lemma.clone());
                }
            }
        }
        let Some((cuts, lo, hi)) = dexonline_cuts(&word, hyphenation) else {
            continue;
        };
        let listed = Listed {
            lemma: lemma.clone(),
            hyphenation: hyphenation.split(',').next().unwrap_or("").trim().to_string(),
            explicit: SYLLABIFICATIONS
                .iter()
                .position(|(w, _)| w == lemma)
                .map(|i| SYLLABIFICATION_LINES[i]),
        };
        let complete = lo <= 1 && hi + 1 >= word.len();
        for pair in rule_pairs(lemma, known, *verb) {
            if !(lo..=hi).contains(&pair.at) || !counted(&word, pair.at, *verb) {
                continue;
            }
            let Origin::Rule(rule) = pair.origin else {
                unreachable!("rule_pairs decides by the rules alone")
            };
            let tally = tallies.entry(key(rule)).or_default();
            tally.compared.insert(lemma.clone());
            if cuts.contains(&pair.at) != pair.cut {
                // once per pair and lemma, though its records may differ in the verb flag
                let letters: String = word[pair.at - 1..=pair.at].iter().collect();
                match (tally.disagreements.iter_mut()).find(|(p, _, l)| *p == letters && *l == listed) {
                    Some((_, d, _)) => *d = *d || dex,
                    None => tally.disagreements.push((letters, dex, listed.clone())),
                }
            } else if dex && !tally.candidates.iter().any(|(_, l)| *l == listed) {
                tally.candidates.push((complete, listed.clone()));
            }
        }
    }
    render(&tallies, date)
}

fn render(tallies: &BTreeMap<Key, Tally>, date: &str) -> String {
    let empty = Tally::default();
    let tally = |k: &Key| tallies.get(k).unwrap_or(&empty);
    let rules = rules();
    let mut out = String::new();
    let date = if date.is_empty() {
        "fără dată".into()
    } else {
        format!("din {date}")
    };
    let _ = write!(
        out,
        "# Raportul regulilor

Regulile de rezervă din `reguli/pasi.yaml` și tabelele lui, pe datele dexonline {date}, comparate cu silabisirile din dexonline, care sunt ale DOOM. Un pas e numit după rândul și numele lui, o intrare a unui tabel după rândul și tiparele ei.

Se numără lemele, și în ele doar perechile de vocale care pot schimba o grafie: ie, ia, ea și oa, și ii la sfârșitul unui verb, a cărui despărțire o păstrează formele lui (*sfii*: *sfiește*, *priască*). Coloanele:
- **Decise**: lemele în care regula decide o pereche în conversie, acolo unde n-o decid nici `silabisiri.yaml`, nici dexonline;
- **Comparate**: lemele în care regulile singure, fără `silabisiri.yaml` și fără dexonline, decid prin regulă o pereche pe care silabisirea din dexonline o acoperă;
- **Dezacorduri**: lemele dintre acestea în care dexonline desparte perechea altfel;
- **DEX-MDA-DOOM**: lemele care au o definiție a lor în MDA, DEX, NODEX sau DOOM.

## Regulile

| Regula | Rezultat | Decise | DEX-MDA-DOOM | Comparate | Dezacorduri | DEX-MDA-DOOM |
|---|---|--:|--:|--:|--:|--:|
"
    );
    for k in &rules {
        let (i, entry) = *k;
        if entry == Some(0)
            && let Some(table) = STEPS[i].tabel
        {
            let _ = writeln!(
                out,
                "| {}, tabelul `{}` | {} | | | | | |",
                name((i, None)),
                table.file,
                result(STEPS[i].cut)
            );
        }
        let t = tally(k);
        let lemmas = |dex: Option<bool>| {
            let found = t
                .disagreements
                .iter()
                .filter(|(_, d, _)| dex.is_none_or(|dex| *d == dex));
            found.map(|(_, _, l)| &l.lemma).collect::<BTreeSet<_>>().len()
        };
        let _ = writeln!(
            out,
            "| {}{} | {} | {} | {} | {} | {} | {} |",
            if entry.is_some() { "↳ " } else { "" },
            name(*k),
            result(STEPS[i].cut),
            t.decided.len(),
            t.decided_dex.len(),
            t.compared.len(),
            lemmas(None),
            lemmas(Some(true)),
        );
    }

    let none: Vec<String> = rules
        .iter()
        .filter(|k| tally(k).decided.is_empty())
        .map(|k| format!("- {}", name(*k)))
        .collect();
    out += "\n## Regulile care nu decid nicio lemă în conversie\n\n";
    out += &if none.is_empty() {
        "Niciuna.".into()
    } else {
        none.join("\n")
    };
    out += "\n";

    let _ = write!(
        out,
        "\n## Dezacordurile cu dexonline\n\nPentru fiecare regulă și pereche, lemele DEX-MDA-DOOM, apoi celelalte, în ordine alfabetică; cel mult {MAX} pe rând. Între paranteze, silabisirea din dexonline.\n"
    );
    let mut any = false;
    for k in &rules {
        let t = tally(k);
        if t.disagreements.is_empty() {
            continue;
        }
        any = true;
        let lemmas: BTreeSet<&str> = t.disagreements.iter().map(|(_, _, l)| l.lemma.as_str()).collect();
        let dex: BTreeSet<&str> = (t.disagreements.iter().filter(|(_, d, _)| *d))
            .map(|(_, _, l)| l.lemma.as_str())
            .collect();
        let cut = STEPS[k.0].cut;
        let _ = write!(
            out,
            "\n### {}: {}, {} DEX-MDA-DOOM\n\nRegula face perechea {}; dexonline o face {}.\n\n",
            name(*k),
            count(lemmas.len(), LEMMAS),
            dex.len(),
            result(cut),
            result(!cut)
        );
        let pairs: BTreeSet<&str> = t.disagreements.iter().map(|(p, ..)| p.as_str()).collect();
        for pair in pairs {
            for (dex, label) in [(true, "DEX-MDA-DOOM"), (false, "celelalte")] {
                let listed = (t.disagreements.iter())
                    .filter(|(p, d, _)| p == pair && *d == dex)
                    .map(|(.., l)| l);
                let mut listed: Vec<&Listed> = listed.collect();
                listed.sort_by_key(|l| (ro_order(&l.lemma), l.hyphenation.clone()));
                if !listed.is_empty() {
                    let _ = writeln!(out, "- **{pair}**, {label} ({}): {}", listed.len(), words(&listed));
                }
            }
        }
    }
    if !any {
        out += "\nNiciunul.\n";
    }

    let _ = write!(
        out,
        "\n## Candidații pentru `reper_dex`\n\nLemele DEX-MDA-DOOM pe care dexonline le silabisește ca regula: cele silabisite complet întâi, apoi în ordine alfabetică; cel mult {MAX} pe rând.\n\n"
    );
    let mut any = false;
    for k in &rules {
        let mut candidates: Vec<&(bool, Listed)> = tally(k).candidates.iter().collect();
        if candidates.is_empty() {
            continue;
        }
        any = true;
        candidates.sort_by_key(|(complete, l)| (!complete, ro_order(&l.lemma), l.hyphenation.clone()));
        let listed: Vec<&Listed> = candidates.iter().map(|(_, l)| l).collect();
        let _ = writeln!(out, "- {} ({}): {}", name(*k), listed.len(), words(&listed));
    }
    if !any {
        out += "Niciunul.\n";
    }
    out
}

/// At most MAX lemmas, then how many more.
fn words(listed: &[&Listed]) -> String {
    let mut shown: Vec<String> = listed.iter().take(MAX).map(|l| l.show()).collect();
    if listed.len() > MAX {
        shown.push(format!("… și încă {}", listed.len() - MAX));
    }
    shown.join(", ")
}

/// `text` with each `{pasi.yaml:name}` replaced by `pasi.yaml:` and the line of the step, and each
/// `{file:pattern}` by `file:` and the line of the entry of that table whose first pattern it is,
/// so that a comment added to a rule file, which moves the lines below it, breaks no test.
#[cfg(test)]
pub(crate) fn with_lines(text: &str) -> String {
    use grafia_concisa::rules::TABLES;
    let mut out = text.to_string();
    for i in 0..STEPS.len() {
        let (name, line) = step_name(i);
        out = out.replace(&format!("{{pasi.yaml:{name}}}"), &format!("pasi.yaml:{line}"));
    }
    for table in TABLES {
        for (e, entry) in table.entries.iter().enumerate() {
            let placeholder = format!("{{{}:{}}}", table.file, entry.tipar[0]);
            out = out.replace(&placeholder, &format!("{}:{}", table.file, table.line(e)));
        }
    }
    assert!(!out.contains("yaml:{") && !out.contains(".yaml:}"), "{out}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line of the report that starts with `start`.
    fn line<'a>(report: &'a str, start: &str) -> &'a str {
        report
            .lines()
            .find(|l| l.starts_with(start))
            .unwrap_or_else(|| panic!("no line {start:?} in:\n{report}"))
    }

    #[test]
    fn reports() {
        let records = [
            // decided by an entry in the conversion, not compared: no dexonline syllabification;
            // DEX-MDA-DOOM, since one of its records is
            Record::new(&["real", "real", "", "S"]),
            Record::new(&["reală", "real", "", "S", "", "D"]),
            // dexonline agrees with the entry on ea; au is not counted
            Record::new(&["laureat", "laureat", "la-u-re-at", "S", "", "D"]),
            // dexonline disagrees with a step, for two DEX-MDA-DOOM lemmas and another
            Record::new(&["bielă", "bielă", "bi-e-lă", "S", "", "D"]),
            Record::new(&["abietin", "abietin", "a-bi-e-tin", "S", "", "D"]),
            Record::new(&["megieșă", "megieșă", "me-gi-e-șă", "S"]),
            // the same lemma, with the verb flag: listed once
            Record::new(&["megieșă", "megieșă", "me-gi-e-șă", "S", "V"]),
            // and agrees: candidates, the complete syllabification first (piept), but not pieptene,
            // which is no DEX-MDA-DOOM
            Record::new(&["piemont", "piemont", "pie-", "S", "", "D"]),
            Record::new(&["piept", "piept", "piept", "S", "", "D"]),
            Record::new(&["fierar", "fierar", "fie-", "S", "", "D"]),
            Record::new(&["pieptene", "pieptene", "piep-te-ne", "S"]),
            // a partial syllabification compares only the pairs of its span: ia is left to the rules
            Record::new(&["piatră", "piatră", "-tră", "S", "", "D"]),
            // a long infinitive in -iare, compared as its -iere form; not another feminine noun in -iar-
            Record::new(&["apreciare", "apreciare", "a-pre-ci-a-re", "S", "", "D", "F"]),
            Record::new(&["ghiară", "ghiară", "ghia-ră", "S", "", "D", "F"]),
            // an explicit syllabification decides it in the conversion; dexonline is compared
            Record::new(&["miază", "miază", "mi-a-ză", "S", "", "D"]),
            // the final ii of a verb is counted
            Record::new(&["sfii", "sfii", "", "S", "V"]),
        ];
        let report = report(records, &HashSet::new(), "2026-11-11");
        assert!(report.contains("pe datele dexonline din 2026-11-11"));
        assert!(!report.contains("<details"), "no HTML");
        // the line of the report that starts with `start`, and the whole line expected, each with
        // the lines of the rules (with_lines)
        let has = |start: &str, expected: &str| {
            assert_eq!(line(&report, &with_lines(start)), with_lines(expected));
        };
        // | rule | result | decided | DEX | compared | disagreements | DEX |
        has(
            "| ↳ `{hiat-ea.yaml:eal$}` `eal$`",
            "| ↳ `{hiat-ea.yaml:eal$}` `eal$` | hiat | 1 | 1 | 0 | 0 | 0 |",
        );
        has(
            "| ↳ `{hiat-ea.yaml:eat}` `eat`",
            "| ↳ `{hiat-ea.yaml:eat}` `eat` | hiat | 0 | 0 | 1 | 0 | 0 |",
        );
        // the step of a table: one row, before its entries
        assert!(report.contains(&with_lines(
            "| `{pasi.yaml:ea în neologisme}` „ea în neologisme”, tabelul `hiat-ea.yaml` | hiat | | | | | |\n| ↳ `{hiat-ea.yaml:eal$}`"
        )));
        assert_eq!(report.matches("tabelul `hiat-ea.yaml`").count(), 1);
        has(
            "| ↳ `{diftong-ia.yaml:piatr}` `piatr`",
            "| ↳ `{diftong-ia.yaml:piatr}` `piatr` | diftong | 1 | 1 | 0 | 0 | 0 |",
        );
        has(
            "| `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală”",
            "| `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală” | diftong | 0 | 0 | 7 | 3 | 2 |",
        );
        has(
            "| `{pasi.yaml:-iere, infinitive lungi}` „-iere, infinitive lungi”",
            "| `{pasi.yaml:-iere, infinitive lungi}` „-iere, infinitive lungi” | hiat | 0 | 0 | 1 | 0 | 0 |",
        );
        has(
            "| `{pasi.yaml:-ii final la verbe}` „-ii final la verbe”",
            "| `{pasi.yaml:-ii final la verbe}` „-ii final la verbe” | hiat | 1 | 0 | 0 | 0 | 0 |",
        );
        // no pair ee: it decides none
        has(
            "| `{pasi.yaml:e-e}` „e-e”",
            "| `{pasi.yaml:e-e}` „e-e” | hiat | 0 | 0 | 0 | 0 | 0 |",
        );
        assert!(report.contains(&with_lines("- `{pasi.yaml:e-e}` „e-e”\n")));
        assert!(report.contains(&with_lines(
            "### `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală”: 3 leme, 2 DEX-MDA-DOOM\n\nRegula face perechea diftong; dexonline o face hiat.\n\n- **ie**, DEX-MDA-DOOM (2): `abietin` (a-bi-e-tin), `bielă` (bi-e-lă)\n- **ie**, celelalte (1): `megieșă` (me-gi-e-șă)\n"
        )));
        assert!(report.contains(&with_lines(
            "### `{diftong-ia.yaml:miaz}` `miaz`: 1 lemă, 1 DEX-MDA-DOOM\n\nRegula face perechea diftong; dexonline o face hiat.\n\n- **ia**, DEX-MDA-DOOM (1): `miază` (mi-a-ză; silabisiri.yaml:"
        )));
        // complete syllabifications first
        has(
            "- `{hiat-ea.yaml:eat}` `eat` (",
            "- `{hiat-ea.yaml:eat}` `eat` (1): `laureat` (la-u-re-at)",
        );
        has(
            "- `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală” (",
            "- `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală” (3): `piept` (piept), `fierar` (fie-), `piemont` (pie-)",
        );
        has(
            "- `{pasi.yaml:-iere, infinitive lungi}` „-iere, infinitive lungi” (",
            "- `{pasi.yaml:-iere, infinitive lungi}` „-iere, infinitive lungi” (1): `apreciere` (a-pre-ci-e-re)",
        );
        has(
            "- `{diftong-ia.yaml:ghia}` `ghia` (",
            "- `{diftong-ia.yaml:ghia}` `ghia` (1): `ghiară` (ghia-ră)",
        );
    }

    #[test]
    fn empty() {
        // no disagreement and no candidate; no date
        let report = report([Record::new(&["fier", "fier", "", "S"])], &HashSet::new(), "");
        assert!(report.contains("pe datele dexonline fără dată"));
        assert!(report.contains("silabisirea din dexonline.\n\nNiciunul.\n\n## Candidații"));
        assert!(report.ends_with("cel mult 10 pe rând.\n\nNiciunul.\n"));
    }

    #[test]
    fn counted_pairs() {
        // (word, the index of the pair's second vowel, verb, counted)
        let cases = [
            ("fier", 2, false, true),
            ("real", 2, false, true),
            ("piatră", 2, false, true),
            ("soare", 2, false, true),
            ("laureat", 2, false, false), // au: no spelling
            ("idee", 3, false, false),    // ee: no spelling
            ("sfii", 3, true, true),      // the final ii of a verb
            ("sfii", 3, false, false),    // not of another word
            ("copiii", 4, true, false),   // not final
            ("copiii", 5, true, true),
            ("gingiea", 5, false, false), // the ie and ea of an iea: written iė, whatever their cuts
            ("gingiea", 6, false, false),
            ("gingiea", 4, false, false), // gi: no spelling
            ("ia", 1, false, true),       // at the start of the word
            ("ea", 1, false, true),
        ];
        for (word, at, verb, expected) in cases {
            let w: Vec<char> = word.chars().collect();
            assert_eq!(counted(&w, at, verb), expected, "{word} {at} {verb}");
        }
    }

    #[test]
    fn counts() {
        let counts = [1, 2, 19, 20, 100, 101, 119, 120].map(|n| count(n, LEMMAS));
        assert_eq!(
            counts,
            [
                "1 lemă",
                "2 leme",
                "19 leme",
                "20 de leme",
                "100 de leme",
                "101 leme",
                "119 leme",
                "120 de leme"
            ]
        );
    }

    #[test]
    fn lists() {
        let listed: Vec<Listed> = (0..12)
            .map(|i| Listed {
                lemma: format!("w{i:02}"),
                hyphenation: "w".into(),
                explicit: None,
            })
            .collect();
        let refs: Vec<&Listed> = listed.iter().collect();
        assert!(words(&refs).ends_with("`w09` (w), … și încă 2"));
        assert_eq!(words(&refs[..1]), "`w00` (w)");
        assert!(words(&refs[..MAX]).ends_with("`w09` (w)"));
    }
}
