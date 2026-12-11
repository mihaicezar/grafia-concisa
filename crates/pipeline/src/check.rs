//! The data checks of the rule files, on an export of dexonline (`grafia-pipeline check`, and
//! `build --export`, which stops on an error): the messages are in Romanian, by file, line and
//! column, like the loading checks of `grafia-reguli`.
//! - `reper_dex`: each word is a DEX-MDA-DOOM lemma, and the entry of a table or the step that
//!   cites it decides, by the fallback rules alone, at least one of its pairs that can change a
//!   spelling; dexonline's syllabification, which is DOOM's, cuts each of them as the rule does,
//!   or, where it doesn't cover the pair, the lemma's note of DEX '98/'96 does;
//! - the lemmas of the lists that act only on dexonline's records (`leme`, `iare_pastrate`,
//!   `iea_pastrate`) are lemmas of dexonline: a warning, since the entry then applies to no word,
//!   but an error for `actuala`, whose forms pair those of the obsolete lemma. The other lists
//!   apply to unknown words too;
//! - `paradigme.yaml`: each model is a lemma of dexonline with a paradigm, each of whose forms
//!   starts with the model without its ending; each example is a lemma of dexonline without a
//!   paradigm; each exception too, or else a warning, since it then excepts no word.
use std::collections::{BTreeMap, HashMap, HashSet};

use grafia_concisa::build::{Fields, Paradigms, Record, iere_lemma, valid};
use grafia_concisa::rules::{Origin, PARADIGMS, Pair, Rule, STEPS, TABLES, dexonline_cuts, rule_pairs, step_name};
use grafia_reguli::{LEME, Level, Message, PARADIGME, PASI, Paradigm, Rules, Value};

use crate::report::{counted, result};

/// The lemmas of an export's records.
#[derive(Default)]
pub struct Lemmas {
    /// Each lemma as the build syllabifies it (a long infinitive in -iare as its -iere form), with
    /// its hyphenation and verb flag → whether it is DEX-MDA-DOOM (one of its records is).
    pub syllabified: BTreeMap<(String, String, bool), bool>,
    /// Each lemma as dexonline writes it, normalized.
    pub written: HashSet<String>,
    /// What the records say of the lemmas of `paradigme.yaml` and of its models.
    pub paradigms: Paradigms,
}

/// The lemmas of `records`.
pub fn lemmas(records: impl IntoIterator<Item = Record>) -> Lemmas {
    let mut lemmas = Lemmas::default();
    for record in records {
        let fields = record.fields();
        if valid(&fields) {
            lemmas.paradigms.see(&fields);
        }
        let Fields {
            mut lemma,
            mut hyphenation,
            flags,
            ..
        } = fields;
        lemmas.written.insert(lemma.clone());
        if let Some(iere) = iere_lemma(&lemma, &hyphenation, flags.contains("F")) {
            (lemma, hyphenation) = iere;
        }
        let dex = (lemmas.syllabified)
            .entry((lemma, hyphenation, flags.contains("V")))
            .or_default();
        *dex = *dex || flags.contains("D");
    }
    lemmas
}

/// What cuts a pair of vowels of a lemma, for `reper_dex`: dexonline's syllabification, which is
/// DOOM's, where it covers the pair, or else the lemma's note of DEX '98/'96.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Dexonline,
    Note,
}

/// How a source cuts a pair: whether it cuts it, the source, and its syllabification.
pub type Cut = (bool, Source, String);

/// Whether the source of `Source` cuts the pair before `at` of `word`, by `hyphenation` or else
/// `note`, with the source and its syllabification (the first variant); None if neither covers
/// the pair (or fits the word).
pub fn cut_by(word: &[char], at: usize, hyphenation: &str, note: Option<&str>) -> Option<Cut> {
    let first = |s: &str| s.split(',').next().unwrap_or("").trim().to_string();
    let covers = |s: &str| dexonline_cuts(word, s).filter(|(_, lo, hi)| (*lo..=*hi).contains(&at));
    if let Some((cuts, ..)) = covers(hyphenation) {
        return Some((cuts.contains(&at), Source::Dexonline, first(hyphenation)));
    }
    let note = note?;
    covers(note).map(|(cuts, ..)| (cuts.contains(&at), Source::Note, first(note)))
}

/// The pairs of `word` that `rule` decides by the fallback rules alone (`alone`, as `rule_pairs`
/// gives them), among those that can change a spelling (`counted`).
pub fn decided<'a>(word: &[char], alone: &'a [Pair], rule: Rule, verb: bool) -> Vec<&'a Pair> {
    (alone.iter())
        .filter(|p| counted(word, p.at, verb) && matches!(p.origin, Origin::Rule(r) if same(r, rule)))
        .collect()
}

/// True if `a` and `b` are the same step, or the same entry of the same table.
fn same(a: Rule, b: Rule) -> bool {
    match (a, b) {
        (Rule::Step(i), Rule::Step(j)) => i == j,
        (Rule::Entry(t, i), Rule::Entry(u, j)) => t.file == u.file && i == j,
        _ => false,
    }
}

/// The data checks of `rules`, which must be those the core was built with, on the lemmas of an
/// export, its known words (for the prefix step) and the notes of DEX '98/'96 by headword.
pub fn check(rules: &Rules, lemmas: &Lemmas, known: &HashSet<String>, notes: &HashMap<String, String>) -> Vec<Message> {
    if let Some(m) = built_with(rules) {
        return vec![m];
    }
    checks(rules, lemmas, known, notes)
}

/// The data checks of `check`, on `rules` taken to be those the core was built with.
fn checks(rules: &Rules, lemmas: &Lemmas, known: &HashSet<String>, notes: &HashMap<String, String>) -> Vec<Message> {
    let mut messages = Vec::new();
    for t in TABLES {
        for (i, entry) in rules.tables[t.file].iter().enumerate() {
            for w in &entry.reper_dex {
                reper(Rule::Entry(t, i), t.file, w, lemmas, known, notes, &mut messages);
            }
        }
    }
    for (i, step) in rules.pasi.iter().enumerate() {
        for w in &step.entry.reper_dex {
            reper(Rule::Step(i), PASI, w, lemmas, known, notes, &mut messages);
        }
    }
    // all in invechite.yaml
    let lists = (rules.leme.iter().map(|o| &o.lema))
        .chain(&rules.lists["IARE_KEPT"])
        .chain(&rules.lists["IEA_KEPT"]);
    for w in lists {
        let lemma = w.text.replace('-', "");
        if !lemmas.written.contains(&lemma) {
            messages.push(message(
                LEME.0,
                w,
                Level::Warning,
                format!("„{lemma}” nu e o lemă din dexonline, deci intrarea nu se aplică niciunui cuvânt."),
            ));
        }
    }
    for o in &rules.leme {
        if !lemmas.written.contains(&o.actuala.text) {
            messages.push(message(
                LEME.0,
                &o.actuala,
                Level::Error,
                format!(
                    "„{}”, lema actuală, nu e o lemă din dexonline, deci formele lui „{}” n-au cu ce forme să se potrivească.",
                    o.actuala.text,
                    o.lema.text.replace('-', "")
                ),
            ));
        }
    }
    for p in &rules.paradigme {
        paradigm(p, &lemmas.paradigms, &mut messages);
    }
    messages
}

/// The data checks of the entry `p` of `paradigme.yaml`, on what the records say of its lemmas.
fn paradigm(p: &Paradigm, paradigms: &Paradigms, messages: &mut Vec<Message>) {
    let mut push = |v: &Value, level: Level, text: String| messages.push(message(PARADIGME, v, level, text));
    let model = &p.model.text;
    match paradigms.unclassified(model) {
        None => push(
            &p.model,
            Level::Error,
            format!("„{model}” nu e o lemă din dexonline, deci intrarea n-are de unde lua forme."),
        ),
        Some(true) => push(
            &p.model,
            Level::Error,
            format!("„{model}” n-are paradigmă în dexonline, deci nu poate fi model; alege o lemă cu paradigmă."),
        ),
        Some(false) => {
            let stem = &model[..model.len() - p.terminatie.text.len()];
            let mut seen = HashSet::new();
            for (form, ..) in paradigms.forms(model) {
                if !form.starts_with(stem) && seen.insert(form) {
                    push(
                        &p.model,
                        Level::Error,
                        format!(
                            "forma „{form}” a modelului nu începe cu „{stem}”, deci nu trece la alte leme; alege alt model."
                        ),
                    );
                }
            }
        }
    }
    for w in &p.exemple {
        match paradigms.unclassified(&w.text) {
            None => push(w, Level::Error, format!("„{}” nu e o lemă din dexonline.", w.text)),
            Some(false) => push(
                w,
                Level::Error,
                format!(
                    "„{}” are paradigmă în dexonline, deci intrarea nu-i dă forme; alege o lemă pe care dexonline o dă fără paradigmă.",
                    w.text
                ),
            ),
            Some(true) => {}
        }
    }
    for w in &p.exceptii {
        if paradigms.unclassified(&w.text) != Some(true) {
            push(
                w,
                Level::Warning,
                format!(
                    "„{}” nu e o lemă pe care dexonline o dă fără paradigmă, deci excepția nu se aplică niciunui cuvânt.",
                    w.text
                ),
            );
        }
    }
}

/// A message on the value `v` of the rule file `file`.
fn message(file: &str, v: &Value, level: Level, text: String) -> Message {
    Message {
        dir: "reguli".into(),
        file: file.into(),
        line: v.line,
        col: v.col,
        level,
        text,
    }
}

/// An error if `rules` are not those the core was built with: their steps and their tables'
/// entries, by their names and patterns, and the entries of `paradigme.yaml`.
pub fn built_with(rules: &Rules) -> Option<Message> {
    let patterns = |ps: &[Value]| ps.iter().map(|p| p.text.clone()).collect::<Vec<_>>();
    let tables = TABLES.iter().all(|t| {
        let built = t
            .entries
            .iter()
            .map(|e| e.tipar.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        (rules.tables.get(t.file)).is_some_and(|es| es.iter().map(|e| patterns(&e.tipar)).eq(built))
    });
    let steps = (rules.pasi.iter())
        .map(|s| (s.pas.text.clone(), patterns(&s.entry.tipar)))
        .eq((0..STEPS.len()).map(|i| {
            (
                step_name(i).0.to_string(),
                STEPS[i].when.tipar.iter().map(|p| p.to_string()).collect(),
            )
        }));
    let paradigms = (rules.paradigme.iter())
        .map(|p| (p.terminatie.text.as_str(), p.model.text.as_str(), patterns(&p.exceptii)))
        .eq(PARADIGMS
            .iter()
            .map(|&(t, m, e)| (t, m, e.iter().map(|x| x.to_string()).collect())));
    (!(tables && steps && paradigms)).then(|| Message {
        dir: "reguli".into(),
        file: String::new(),
        line: 0,
        col: 0,
        level: Level::Error,
        text: "regulile s-au schimbat de când a fost compilat programul; rulează-l din nou cu cargo, care îl recompilează.".into(),
    })
}

/// The checks of the word `w` of the `reper_dex` of `rule`, in `file`.
fn reper(
    rule: Rule,
    file: &str,
    w: &Value,
    lemmas: &Lemmas,
    known: &HashSet<String>,
    notes: &HashMap<String, String>,
    messages: &mut Vec<Message>,
) {
    if let Err(errors) = backing(&w.text, rule, lemmas, known, notes) {
        for text in errors {
            messages.push(message(
                file,
                w,
                Level::Error,
                format!("reper_dex „{}”: {text}", w.text),
            ));
        }
    }
}

/// What backs `lemma` as a `reper_dex` of `rule`: the syllabifications that cut each pair of it
/// that the rule decides by the fallback rules alone, among those that can change a spelling, as
/// the rule does (dexonline's, or DEX '98/'96: and its note), with whether dexonline syllabifies
/// the lemma completely; or the errors, in Romanian. The lemma must be DEX-MDA-DOOM. Each pair is
/// cut by a DEX-MDA-DOOM lexeme of the lemma whose syllabification covers it (or else by the
/// note), and by each of them the same way; a lexeme that covers no pair (a name, with no
/// syllabification) backs nothing and contradicts nothing.
pub fn backing(
    lemma: &str,
    rule: Rule,
    lemmas: &Lemmas,
    known: &HashSet<String>,
    notes: &HashMap<String, String>,
) -> Result<(Vec<String>, bool), Vec<String>> {
    let (subject, it) = match rule {
        Rule::Step(_) => ("pasul acesta", "el"),
        Rule::Entry(..) => ("intrarea aceasta", "ea"),
    };
    let lexemes: Vec<(&str, bool, bool)> = (lemmas.syllabified)
        .range((lemma.to_string(), String::new(), false)..)
        .take_while(|((l, ..), _)| l == lemma)
        .map(|((_, hyphenation, verb), dex)| (hyphenation.as_str(), *verb, *dex))
        .collect();
    if lexemes.is_empty() {
        return Err(vec!["nu e o lemă din dexonline.".into()]);
    }
    if !lexemes.iter().any(|(.., dex)| *dex) {
        return Err(vec![
            "lema nu e DEX-MDA-DOOM: n-are o definiție a ei în MDA, DEX, NODEX sau DOOM.".into(),
        ]);
    }
    let word: Vec<char> = lemma.chars().collect();
    let note = notes.get(lemma).map(String::as_str);
    // each pair that the rule decides, by its place: how it cuts it, and what each lexeme says
    let mut pairs: BTreeMap<usize, (bool, Vec<Cut>)> = BTreeMap::new();
    let mut complete = false;
    for (hyphenation, verb, _) in lexemes.into_iter().filter(|(.., dex)| *dex) {
        let alone = rule_pairs(lemma, known, verb);
        for p in decided(&word, &alone, rule, verb) {
            let (_, cuts) = pairs.entry(p.at).or_insert((p.cut, Vec::new()));
            if let Some(cut) = cut_by(&word, p.at, hyphenation, None) {
                cuts.push(cut);
            }
        }
        complete =
            complete || dexonline_cuts(&word, hyphenation).is_some_and(|(_, lo, hi)| lo <= 1 && hi + 1 >= word.len());
    }
    // the note, only where no lexeme's dexonline syllabification covers the pair
    for (&at, (_, cuts)) in &mut pairs {
        if cuts.is_empty()
            && let Some(cut) = cut_by(&word, at, "", note)
        {
            cuts.push(cut);
        }
    }
    if pairs.is_empty() {
        return Err(vec![format!(
            "{subject} nu decide nicio pereche a lui (ie, ia, ea, oa, sau ii la sfârșitul unui verb) prin regulile de rezervă; alege o lemă pe care o decide {it}."
        )]);
    }
    let (mut errors, mut shown) = (Vec::new(), Vec::new());
    for (at, (rule_cut, cuts)) in pairs {
        let pair: String = word[at - 1..=at].iter().collect();
        if cuts.is_empty() {
            errors.push(format!(
                "nici dexonline, nici DEX '98/'96 nu silabisesc perechea {pair}; alege o lemă a cărei silabisire o cuprinde."
            ));
        }
        for (cut, source, syllabification) in cuts {
            if cut == rule_cut {
                // dexonline's first, then the notes
                let (s, at) = match source {
                    Source::Dexonline => (
                        syllabification,
                        shown.iter().take_while(|s: &&String| !s.starts_with("DEX")).count(),
                    ),
                    Source::Note => (format!("DEX '98/'96: {syllabification}"), shown.len()),
                };
                if !shown.contains(&s) {
                    shown.insert(at, s);
                }
                continue;
            }
            let (by, rest) = match source {
                Source::Dexonline => ("dexonline (DOOM)", ""),
                Source::Note => ("DEX '98/'96", " (dexonline n-o cuprinde)"),
            };
            let mut text = format!(
                "{by} îl silabisește {syllabification}{rest}, deci {pair} e {} acolo, iar {subject} face perechea {}.",
                result(cut),
                result(rule_cut)
            );
            // the note agrees with the rule, but DOOM comes first
            if source == Source::Dexonline
                && let Some((note_cut, _, note)) = note.and_then(|n| cut_by(&word, at, "", Some(n)))
                && note_cut == rule_cut
            {
                text += &format!(" DEX '98/'96 dă {note}, dar DOOM are întâietate.");
            }
            if !errors.contains(&text) {
                errors.push(text);
            }
        }
    }
    if errors.is_empty() {
        Ok((shown, complete))
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a case adds its word: to the `reper_dex` of the entry of a table by its file and first
    /// pattern, or of a step by its name; to the `exceptii` of the entry of `paradigme.yaml` by its
    /// ending; or nowhere.
    #[derive(Clone, Copy)]
    enum At {
        Entry(&'static str, &'static str),
        Step(&'static str),
        Exception(&'static str),
        None,
    }

    /// A case of the data checks: a word added to the `reper_dex` of a rule, the records of the
    /// export beside those of the lemmas of the lists, the notes of DEX '98/'96, the lemmas of the
    /// lists left out of the records, and the messages expected (file: level: text).
    struct Case {
        at: At,
        word: &'static str,
        records: &'static [&'static [&'static str]],
        notes: &'static [(&'static str, &'static str)],
        missing: &'static [&'static str],
        expected: &'static [&'static str],
    }

    const EAT: At = At::Entry("hiat-ea.yaml", "eat");
    const LABIAL: At = At::Step("ie după labială sau palatală");

    /// One line per case; each error of the data checks has one.
    #[rustfmt::skip]
    const DATA_CHECKS: &[Case] = &[
        // dexonline cuts the pair as the entry does, or, where it doesn't cover it, the note
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-re-at", "S", "", "D"]], notes: &[], missing: &[], expected: &[] },
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "", "S", "", "D"]], notes: &[("laureat", "la-u-re-at")], missing: &[], expected: &[] },
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-", "S", "", "D"]], notes: &[("laureat", "-re-at")], missing: &[], expected: &[] },
        // no DEX-MDA-DOOM lemma
        Case { at: EAT, word: "laureat", records: &[], notes: &[], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „laureat”: nu e o lemă din dexonline."] },
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-re-at", "S"]], notes: &[], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „laureat”: lema nu e DEX-MDA-DOOM: n-are o definiție a ei în MDA, DEX, NODEX sau DOOM."] },
        // a lemma whose pairs another entry decides (real: eal$)
        Case { at: EAT, word: "real", records: &[&["real", "real", "re-al", "S", "", "D"]], notes: &[], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „real”: intrarea aceasta nu decide nicio pereche a lui (ie, ia, ea, oa, sau ii la sfârșitul unui verb) prin regulile de rezervă; alege o lemă pe care o decide ea."] },
        Case { at: LABIAL, word: "real", records: &[&["real", "real", "re-al", "S", "", "D"]], notes: &[], missing: &[], expected: &["pasi.yaml: eroare: reper_dex „real”: pasul acesta nu decide nicio pereche a lui (ie, ia, ea, oa, sau ii la sfârșitul unui verb) prin regulile de rezervă; alege o lemă pe care o decide el."] },
        // neither dexonline nor the note covers the pair
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-", "S", "", "D"]], notes: &[("laureat", "la-u-")], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „laureat”: nici dexonline, nici DEX '98/'96 nu silabisesc perechea ea; alege o lemă a cărei silabisire o cuprinde."] },
        // dexonline cuts it otherwise, even where the note agrees: DOOM comes first
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-reat", "S", "", "D"]], notes: &[], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „laureat”: dexonline (DOOM) îl silabisește la-u-reat, deci ea e diftong acolo, iar intrarea aceasta face perechea hiat."] },
        Case { at: LABIAL, word: "piemont", records: &[&["piemont", "piemont", "pi-e-mont", "S", "", "D"]], notes: &[("piemont", "pie-mont")], missing: &[], expected: &["pasi.yaml: eroare: reper_dex „piemont”: dexonline (DOOM) îl silabisește pi-e-mont, deci ie e hiat acolo, iar pasul acesta face perechea diftong. DEX '98/'96 dă pie-mont, dar DOOM are întâietate."] },
        // the note cuts it otherwise, where dexonline doesn't cover it
        Case { at: LABIAL, word: "piemont", records: &[&["piemont", "piemont", "", "S", "", "D"]], notes: &[("piemont", "pi-e-mont")], missing: &[], expected: &["pasi.yaml: eroare: reper_dex „piemont”: DEX '98/'96 îl silabisește pi-e-mont (dexonline n-o cuprinde), deci ie e hiat acolo, iar pasul acesta face perechea diftong."] },
        // a DEX-MDA-DOOM lexeme with no syllabification of the pair (a name: Boier) backs nothing and contradicts nothing
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-re-at", "S", "", "D"], &["Laureat", "Laureat", "", "S", "", "D"]], notes: &[], missing: &[], expected: &[] },
        // nor does the note through it, where another lexeme's dexonline syllabification covers the pair
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-re-at", "S", "", "D"], &["Laureat", "Laureat", "", "S", "", "D"]], notes: &[("laureat", "la-u-reat")], missing: &[], expected: &[] },
        // each DEX-MDA-DOOM lexeme of the lemma that covers the pair agrees
        Case { at: EAT, word: "laureat", records: &[&["laureat", "laureat", "la-u-re-at", "S", "", "D"], &["laureat", "laureat", "la-u-reat", "S", "V", "D"]], notes: &[], missing: &[], expected: &["hiat-ea.yaml: eroare: reper_dex „laureat”: dexonline (DOOM) îl silabisește la-u-reat, deci ea e diftong acolo, iar intrarea aceasta face perechea hiat."] },
        // the lemmas of the lists that act on dexonline's records only
        Case { at: At::None, word: "", records: &[], notes: &[], missing: &["alinia"], expected: &["invechite.yaml: eroare: „alinia”, lema actuală, nu e o lemă din dexonline, deci formele lui „alinea” n-au cu ce forme să se potrivească."] },
        Case { at: At::None, word: "", records: &[], notes: &[], missing: &["alinea", "fiare", "hygiea"], expected: &["invechite.yaml: avertisment: „alinea” nu e o lemă din dexonline, deci intrarea nu se aplică niciunui cuvânt.", "invechite.yaml: avertisment: „fiare” nu e o lemă din dexonline, deci intrarea nu se aplică niciunui cuvânt.", "invechite.yaml: avertisment: „hygiea” nu e o lemă din dexonline, deci intrarea nu se aplică niciunui cuvânt."] },
        // paradigme.yaml: a model with a paradigm, each of its forms starting with its stem
        Case { at: At::None, word: "", records: &[], notes: &[], missing: &["boiereasă"], expected: &["paradigme.yaml: eroare: „boiereasă” nu e o lemă din dexonline, deci intrarea n-are de unde lua forme."] },
        Case { at: At::None, word: "", records: &[&["boiereasă", "boiereasă", "", "S", "", "", "F", "I85.0"]], notes: &[], missing: &["boiereasă"], expected: &["paradigme.yaml: eroare: „boiereasă” n-are paradigmă în dexonline, deci nu poate fi model; alege o lemă cu paradigmă."] },
        Case { at: At::None, word: "", records: &[&["buieresei", "boiereasă", "", "S", "", "", "F", "I14.0"]], notes: &[], missing: &[], expected: &["paradigme.yaml: eroare: forma „buieresei” a modelului nu începe cu „boier”, deci nu trece la alte leme; alege alt model."] },
        // ...examples without a paradigm, and exceptions too, or else they except no word
        Case { at: At::None, word: "", records: &[], notes: &[], missing: &["casiereasă"], expected: &["paradigme.yaml: eroare: „casiereasă” nu e o lemă din dexonline."] },
        Case { at: At::None, word: "", records: &[&["casiereasa", "casiereasă", "", "S", "", "", "F", "I13.0"]], notes: &[], missing: &[], expected: &["paradigme.yaml: eroare: „casiereasă” are paradigmă în dexonline, deci intrarea nu-i dă forme; alege o lemă pe care dexonline o dă fără paradigmă."] },
        Case { at: At::Exception("iare"), word: "variare", records: &[&["variarea", "variare", "", "S", "", "", "F", "I13.0"]], notes: &[], missing: &[], expected: &["paradigme.yaml: avertisment: „variare” nu e o lemă pe care dexonline o dă fără paradigmă, deci excepția nu se aplică niciunui cuvânt."] },
    ];

    /// The rules of reguli/, with no reper_dex: a case adds its own.
    fn rules() -> Rules {
        let (rules, messages) = grafia_reguli::load(&grafia_reguli::default_dir());
        let mut rules = rules.unwrap_or_else(|| panic!("reguli/ doesn't load: {messages:?}"));
        for entry in rules.tables.values_mut().flatten() {
            entry.reper_dex.clear();
        }
        for step in &mut rules.pasi {
            step.entry.reper_dex.clear();
        }
        rules
    }

    /// A message as the cases give it: its file, its level and its text.
    fn shown(m: &Message) -> String {
        let level = if m.level == Level::Error {
            "eroare"
        } else {
            "avertisment"
        };
        format!("{}: {level}: {}", m.file, m.text)
    }

    #[test]
    fn data_checks() {
        let mut failures = Vec::new();
        for case in DATA_CHECKS {
            let mut rules = rules();
            let word = Value {
                text: case.word.into(),
                line: 0,
                col: 0,
            };
            match case.at {
                At::Entry(file, pattern) => {
                    let entries = rules.tables.get_mut(file).expect("a table");
                    let entry = (entries.iter_mut())
                        .find(|e| e.tipar[0].text == pattern)
                        .expect("an entry");
                    entry.reper_dex.push(word);
                }
                At::Step(name) => {
                    let step = (rules.pasi.iter_mut()).find(|s| s.pas.text == name).expect("a step");
                    step.entry.reper_dex.push(word);
                }
                At::Exception(ending) => {
                    let entry = (rules.paradigme.iter_mut())
                        .find(|p| p.terminatie.text == ending)
                        .expect("an entry of paradigme.yaml");
                    entry.exceptii.push(word);
                }
                At::None => {}
            }
            // the lemmas of paradigme.yaml, but those missing: each model with a paradigm, each
            // example and exception without one
            let mut paradigm: Vec<(String, &str)> = Vec::new();
            for p in &rules.paradigme {
                paradigm.push((p.model.text.clone(), "I9.0"));
                paradigm.extend((p.exemple.iter().chain(&p.exceptii)).map(|w| (w.text.clone(), "I85.0")));
            }
            // the lemmas of the lists, but those missing, and those of paradigme.yaml
            let listed = (rules.leme.iter())
                .flat_map(|o| [o.lema.text.replace('-', ""), o.actuala.text.clone()])
                .chain(rules.lists["IARE_KEPT"].iter().map(|w| w.text.clone()))
                .chain(rules.lists["IEA_KEPT"].iter().map(|w| w.text.clone()));
            let mut records: Vec<Record> = listed
                .filter(|w| !case.missing.contains(&w.as_str()) && !paradigm.iter().any(|(x, _)| x == w))
                .map(|w| Record::new(&[&w, &w, "", "S"]))
                .collect();
            records.extend(
                (paradigm.iter())
                    .filter(|(w, _)| !case.missing.contains(&w.as_str()))
                    .map(|(w, i)| Record::new(&[w, w, "", "S", "", "", "F", i])),
            );
            records.extend(case.records.iter().map(|r| Record::new(r)));
            let notes = (case.notes.iter())
                .map(|(w, n)| (w.to_string(), n.to_string()))
                .collect();
            // an exception added to paradigme.yaml makes them other rules than the core's
            let messages = checks(&rules, &lemmas(records), &HashSet::new(), &notes);
            let got: Vec<String> = messages.iter().map(shown).collect();
            if got != case.expected {
                failures.push(format!(
                    "{} {}:\n  got      {got:?}\n  expected {:?}",
                    case.word,
                    case.missing.join(" "),
                    case.expected
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Rules other than those the core was built with (a step, an entry of paradigme.yaml): one
    /// error, and no other check.
    #[test]
    fn other_rules() {
        let changes: [fn(&mut Rules); 2] = [
            |r| r.pasi[0].pas.text = "altul".into(),
            |r| {
                let zz = Value {
                    text: "zzeasă".into(),
                    line: 0,
                    col: 0,
                };
                r.paradigme[0].exceptii.push(zz);
            },
        ];
        for change in changes {
            let mut rules = rules();
            change(&mut rules);
            let messages = check(&rules, &Lemmas::default(), &HashSet::new(), &HashMap::new());
            let got: Vec<String> = messages.iter().map(|m| m.to_string()).collect();
            assert_eq!(
                got,
                [
                    "reguli/: eroare: regulile s-au schimbat de când a fost compilat programul; rulează-l din nou cu cargo, care îl recompilează."
                ]
            );
        }
    }

    /// What cuts a pair: dexonline's first variant where it covers the pair, or else the note; none
    /// if neither covers it, or fits the word.
    #[test]
    fn cut_by_sources() {
        let word: Vec<char> = "laureat".chars().collect();
        // ea is the pair before 5
        assert_eq!(
            cut_by(&word, 5, "la-u-re-at", None),
            Some((true, Source::Dexonline, "la-u-re-at".into()))
        );
        assert_eq!(
            cut_by(&word, 5, "la-u-reat, la-u-re-at", None),
            Some((false, Source::Dexonline, "la-u-reat".into()))
        );
        assert_eq!(
            cut_by(&word, 5, "la-", Some("-re-at")),
            Some((true, Source::Note, "-re-at".into()))
        );
        assert_eq!(cut_by(&word, 5, "la-", Some("blö")), None);
        assert_eq!(cut_by(&word, 5, "", None), None);
    }
}
