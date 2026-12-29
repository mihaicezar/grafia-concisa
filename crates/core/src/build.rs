//! Build the word database from inflected-form records.
//!
//! A record is (form, lemma, lemma_hyphenation, number, *flags):
//!   - lemma_hyphenation: dexonline's hyphenation of the lemma, complete, partial
//!     or empty; completed by the fallback rules (see rules::syllabify);
//!   - number: 'P' for plural, anything else singular;
//!   - flags, in any order (others, '' included, are ignored): 'V' if the lemma is a
//!     verb; 'D' if it is DEX-MDA-DOOM (a definition of its own in MDA*, DEX*, NODEX*
//!     or DOOM*), which picks the form an -ee spelling reverts to; 'F' if it is a
//!     lowercase feminine noun or unclassified (dexonline model F, T or IL), which
//!     marks a lemma in -iare as a long infinitive (rules::long_infinitive); 'I' and the
//!     form's inflection and variant (I52.0), which pair the forms of an obsolete lemma
//!     with those of its current lemma (rules::OBSOLETE), and, I85 with 'F' in every
//!     record of a lemma, mark a lemma that dexonline lists without a paradigm, which
//!     rules::PARADIGMS gives forms to (see `Paradigms`); 'M' if it is a masculine noun or
//!     an adjective (dexonline model M or A), which makes a lemma in -eu the masculine of
//!     its -ee feminine for the -ee rule (zee <- zeu: zeẹle, not zeile).
//!
//! A record with fewer than four fields is a syllabified headword (dev/test input).
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;
use indexmap::IndexMap;

use crate::Dictionary;
use crate::rules::{
    AE_OE, CANDIDATE, EE_NOT_MASCULINE, EE_SPELLING, EURI, HIATUS_SUFFIX, IARE_KEPT, Known, NAMES, OBSOLETE,
    OBSOLETE_LINES, Origin, PARADIGMS, Pair, Row, Source, concise_ee, concise_from_reference, concise_from_syllables,
    dexonline_cuts, ee_final, found, iere_spelling, is_vowel, long_infinitive, normalize, obsolete, revert_text,
    syllabifications, syllabify_all, syllabify_traced,
};

/// A record: its fields as read (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record(pub Vec<String>);

impl Record {
    pub fn new(fields: &[&str]) -> Record {
        Record(fields.iter().map(|f| f.to_string()).collect())
    }

    /// Its fields, normalized; the flags in upper case. A syllabified headword is its own lemma.
    pub fn fields(&self) -> Fields {
        let fields = &self.0;
        if fields.len() < 4 {
            let hyphenation = clean(fields.first().map_or("", String::as_str));
            let form = hyphenation.replace('-', "");
            return Fields {
                lemma: form.clone(),
                form,
                hyphenation,
                number: String::new(),
                flags: HashSet::new(),
            };
        }
        Fields {
            form: clean(&fields[0]),
            lemma: clean(&fields[1]),
            hyphenation: clean(&fields[2]),
            number: clean(&fields[3]),
            flags: fields[4..].iter().map(|x| clean(x).to_uppercase()).collect(),
        }
    }
}

/// The fields of a record (see the module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub form: String,
    pub lemma: String,
    pub hyphenation: String,
    pub number: String,
    pub flags: HashSet<String>,
}

/// What a record's form is spelled from: the spelling to convert, and the lemma whose
/// syllabification gives its cuts, with that lemma's hyphenation and verb flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spelling {
    /// the form, or the -iere spelling of a form of a long infinitive in -iare (apreciere)
    pub spelled: String,
    pub lemma: String,
    pub hyphenation: String,
    pub verb: bool,
    /// a form of a long infinitive in -iare
    pub long_infinitive: bool,
}

/// What the form of a record (`form`, `lemma`, its `hyphenation`, `verb`, and `feminine`: the
/// flag F) is spelled from. A form of SYLLABIFICATIONS is its own lemma (Cezar's syllabification
/// decides it, so the verb flag plays no role); a form of a long infinitive in -iare is spelled
/// as its -iere form, from the -iere lemma (apreciare <- apreciere, a-pre-ci-e-re: only the first
/// hyphenation variant is used, as in rules::dexonline_cuts).
pub fn spelled_from(form: &str, lemma: &str, hyphenation: &str, verb: bool, feminine: bool) -> Spelling {
    let mut spelling = Spelling {
        spelled: form.to_string(),
        lemma: lemma.to_string(),
        hyphenation: hyphenation.to_string(),
        verb,
        long_infinitive: false,
    };
    if syllabifications(form).is_some() {
        (spelling.lemma, spelling.hyphenation, spelling.verb) = (form.to_string(), String::new(), false);
    } else if let Some((iere, hyphenation)) = iere_lemma(lemma, hyphenation, feminine) {
        spelling.spelled = iere_spelling(form);
        (spelling.lemma, spelling.hyphenation) = (iere, hyphenation);
        spelling.long_infinitive = true;
    }
    spelling
}

/// The -iere form of a long infinitive in -iare (`lemma`, with `feminine`: the flag F) and its
/// hyphenation, which it is syllabified as: apreciare, a-pre-ci-a-re -> apreciere, a-pre-ci-e-re
/// (only the first hyphenation variant is used, as in rules::dexonline_cuts). None for any other
/// lemma.
pub fn iere_lemma(lemma: &str, hyphenation: &str, feminine: bool) -> Option<(String, String)> {
    if !(feminine && long_infinitive(lemma)) {
        return None;
    }
    let first = hyphenation.split(',').next().unwrap_or("").trim();
    Some((iere_spelling(lemma), iere_spelling(first)))
}

/// The readings of a lemma, the default first: an obsolete lemma's own syllabification
/// (`invechite.yaml: leme`), which gives its spelling on the switch, otherwise those of
/// `syllabify_all`.
pub fn readings(lemma: &str, hyphenation: &str, verb: bool, known: &Known) -> Vec<(String, Source)> {
    match obsolete(lemma) {
        Some((_, syllabified, _)) => vec![(syllabified.to_string(), Source::Manual)],
        None => syllabify_all(lemma, hyphenation, known, verb),
    }
}

/// The first reading of a lemma, as `readings` gives it, and what decided each of its pairs of
/// vowels: for an obsolete lemma, its line in `invechite.yaml`; otherwise as `syllabify_traced`
/// says.
pub fn reading_traced(lemma: &str, hyphenation: &str, verb: bool, known: &Known) -> (String, Source, Vec<Pair>) {
    let Some((place, syllabified, _)) = obsolete(lemma) else {
        return syllabify_traced(lemma, hyphenation, known, verb);
    };
    let word: Vec<char> = lemma.chars().collect();
    // a complete syllabification, with the lemma's letters (a loading check of invechite.yaml)
    let (cuts, _, _) = dexonline_cuts(&word, syllabified).unwrap_or_default();
    let pairs = (1..word.len())
        .filter(|&b| is_vowel(word[b - 1]) && is_vowel(word[b]))
        .map(|b| Pair {
            at: b,
            cut: cuts.contains(&b),
            origin: Origin::Obsolete(OBSOLETE_LINES[place]),
        })
        .collect();
    (syllabified.to_string(), Source::Manual, pairs)
}

/// The inflection of the one form that dexonline gives a lexeme it has not classified (model T),
/// as the flag 'I' writes it (I85.0).
const UNCLASSIFIED: &str = "I85.";

/// True if the `flags` of a record say that its lexeme has no paradigm in dexonline: the
/// inflection UNCLASSIFIED, and the flag F (a lowercase lemma).
pub fn unclassified(flags: &HashSet<String>) -> bool {
    flags.contains("F") && flags.iter().any(|f| f.starts_with(UNCLASSIFIED))
}

/// The place in rules::PARADIGMS of the entry that gives its forms to `lemma`, if dexonline lists
/// it without a paradigm: the first whose ending it has and whose exceptions don't hold it; none
/// for a lemma of rules::IARE_KEPT, which is no long infinitive (mobiliare).
pub fn paradigm(lemma: &str) -> Option<usize> {
    if IARE_KEPT.contains(&lemma) {
        return None;
    }
    PARADIGMS
        .iter()
        .position(|(ending, _, except)| lemma.ends_with(ending) && !except.contains(&lemma))
}

/// What the records say of the lemmas that rules::PARADIGMS may give forms to (those with one of
/// its endings) and of its models: whether dexonline gives each a paradigm, and the forms of each
/// model.
#[derive(Debug, Default)]
pub struct Paradigms {
    lemmas: IndexMap<String, Lemma>,
}

/// A lemma of `Paradigms`.
#[derive(Debug)]
struct Lemma {
    /// the hyphenation and the flags of its first record, but its inflection, which its generated
    /// records take
    hyphenation: String,
    flags: Vec<String>,
    /// every record of it is `unclassified`
    unclassified: bool,
    /// a model's records: (form, number, inflection)
    forms: Vec<(String, String, String)>,
}

impl Paradigms {
    /// Takes in a record.
    pub fn see(&mut self, f: &Fields) {
        let model = PARADIGMS.iter().any(|(_, m, _)| *m == f.lemma);
        if !model && !PARADIGMS.iter().any(|(ending, ..)| f.lemma.ends_with(ending)) {
            return;
        }
        let inflection = f.flags.iter().find(|x| x.starts_with('I')).cloned().unwrap_or_default();
        let lemma = self.lemmas.entry(f.lemma.clone()).or_insert_with(|| {
            let mut flags: Vec<String> = f.flags.iter().filter(|x| !x.starts_with('I')).cloned().collect();
            flags.sort();
            Lemma {
                hyphenation: f.hyphenation.clone(),
                flags,
                unclassified: true,
                forms: Vec::new(),
            }
        });
        lemma.unclassified = lemma.unclassified && unclassified(&f.flags);
        if model {
            lemma.forms.push((f.form.clone(), f.number.clone(), inflection));
        }
    }

    /// Whether dexonline lists `lemma` without a paradigm; None if no record of it was taken in.
    pub fn unclassified(&self, lemma: &str) -> Option<bool> {
        self.lemmas.get(lemma).map(|l| l.unclassified)
    }

    /// The records of `model`, a model of rules::PARADIGMS: (form, number, inflection).
    pub fn forms(&self, model: &str) -> &[(String, String, String)] {
        self.lemmas.get(model).map_or(&[], |l| l.forms.as_slice())
    }

    /// The records of the forms that rules::PARADIGMS gives to the lemmas dexonline lists without a
    /// paradigm, each with the place of its entry: each form of the entry's model, the model's
    /// ending replaced by the lemma's (rachiaresei <- boieresei), but the lemma itself, with the
    /// lemma's hyphenation and flags, and the model's number and inflection.
    pub fn records(&self) -> Vec<(Record, usize)> {
        let mut out = Vec::new();
        for (lemma, l) in &self.lemmas {
            let Some(i) = paradigm(lemma).filter(|_| l.unclassified) else {
                continue;
            };
            let (ending, model, _) = PARADIGMS[i];
            let stem = &model[..model.len() - ending.len()];
            let base = &lemma[..lemma.len() - ending.len()];
            for (form, number, inflection) in self.forms(model) {
                let Some(rest) = form.strip_prefix(stem) else {
                    continue;
                };
                let form = format!("{base}{rest}");
                if form == *lemma {
                    continue;
                }
                let mut fields = vec![form, lemma.clone(), l.hyphenation.clone(), number.clone()];
                fields.extend(l.flags.iter().cloned());
                fields.push(inflection.clone());
                out.push((Record(fields), i));
            }
        }
        out
    }
}

/// The database: the tables of the spec's *Data* section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tables {
    /// normalized standard spelling -> its spellings
    pub forms: BTreeMap<String, Row>,
    /// normalized lemmas in -eu, for plurals missing from dexonline (bombeele <- bombeu)
    pub eu_lemmas: BTreeSet<String>,
    /// normalized lemmas in -ea, for genitives missing from dexonline (Andreei <- Andreea)
    pub ea_lemmas: BTreeSet<String>,
    /// normalized lemmas in -iesc and their syllabification, for adjective forms missing
    /// from dexonline (harabagiasca <- harabagi-esc)
    pub iesc_lemmas: BTreeMap<String, String>,
    /// a spelling with the -ee rule (aleẹ) -> the standard form it reverts to (alee, not
    /// aleie) and the other forms of a tie (bordeẹ: bordeie or bordee)
    pub ee_revert: BTreeMap<String, (String, Vec<String>)>,
}

impl Dictionary for Tables {
    fn form(&self, form: &str) -> Option<Row> {
        self.forms.get(form).cloned()
    }

    fn eu_lemma(&self, lemma: &str) -> bool {
        self.eu_lemmas.contains(lemma)
    }

    fn ea_lemma(&self, lemma: &str) -> bool {
        self.ea_lemmas.contains(lemma)
    }

    fn iesc_lemma(&self, lemma: &str) -> Option<String> {
        self.iesc_lemmas.get(lemma).cloned()
    }

    fn ee_revert(&self, concise: &str) -> Option<(String, Vec<String>)> {
        self.ee_revert.get(concise).cloned()
    }
}

/// Counts of what the build read and wrote, by name.
pub type Stats = BTreeMap<String, i64>;

fn add(stats: &mut Stats, key: &str, n: i64) {
    *stats.entry(key.to_string()).or_insert(0) += n;
}

static WORD_FULL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[\p{L}\p{Nl}\p{No}]+\z").expect("valid pattern"));

// Romanian alphabetical order: ă, â after a, î after i, ș after s, ț after t
const RO_ALPHABET: &str = "aăâbcdefghiîjklmnopqrsștțuvwxyz";

/// A sort key for Romanian alphabetical order: ă, â after a, î after i, ș after s, ț after t.
pub fn ro_order(word: &str) -> Vec<u32> {
    word.chars()
        .map(|c| {
            RO_ALPHABET
                .chars()
                .position(|x| x == c)
                .map_or(c as u32, |i| 0x10000 + i as u32)
        })
        .collect()
}

fn clean(value: &str) -> String {
    normalize(value.trim())
}

/// The form of the current lemma that an obsolete `form` pairs with, among `forms`, the current
/// lemma's forms of the inflection and variant of one of its records: the one that ends like it
/// the longest, the first of a tie (mediteraneanu: mediteraneeanu, not mediteraneeanul, which
/// dexonline gives the same inflection and variant).
fn paired<'a>(form: &str, forms: &'a [String]) -> Option<&'a String> {
    let common = |c: &String| {
        form.chars()
            .rev()
            .zip(c.chars().rev())
            .take_while(|(a, b)| a == b)
            .count()
    };
    // max_by_key keeps the last of a tie: in reverse order, the first
    forms.iter().rev().max_by_key(|c| common(c))
}

/// A form's best reading so far: is the spelling the form's own, is it backed by
/// more than rules, is the form the lemma itself, and the source of the cuts.
type Priority = (bool, bool, bool, Source);

struct Entry {
    concise: String,
    priority: Priority,
    /// (plural, lemma) readings, for the -ee rule
    readings: Vec<(bool, String)>,
    /// spelling -> backed by more than rules
    spellings: IndexMap<String, bool>,
    /// DEX-MDA-DOOM
    dex: bool,
    /// a record of a lemma that is not obsolete
    current_word: bool,
    /// a record of a lowercase lemma: not only a name
    common: bool,
    /// the lemmas of its records
    lemmas: Vec<String>,
    /// (place in rules::OBSOLETE, current lemma, inflection, own spelling) of each record of an
    /// obsolete lemma, in their order
    obsolete: Vec<(usize, String, String, String)>,
    /// (its own spelling, its -iere form) of the first record of a long infinitive in -iare
    long_infinitive: Option<(String, String)>,
}

/// Build the tables.
///
/// `known`: the word forms that the rules' prefix step may find (see `known`).
///
/// Only forms that can differ are stored (ie/ia/ea/oa/iăr, final -ee/-eea/-eei/-eele/
/// -eelor/-euri/-eurile/-eurilor/-oae, the forms of the lemmas in rules::AE_OE, or the
/// stem of an obsolete lemma).
/// A form of a long infinitive in -iare (flag 'F', rules::long_infinitive) is
/// converted as its -iere spelling (apreciare, apreciări -> apreciere, aprecieri),
/// unless another record gives the same form (conciliare: the adjective conciliar); it is
/// obsolete, unless it is its -iere spelling already (avantagieri).
/// A form whose every record is of an obsolete lemma (rules::OBSOLETE) takes the
/// spelling of the current lemma's form with the same inflection as one of its records, the
/// first that has one (chelean: the noun, with cheleean), the one that ends like it of several
/// (mediteraneanu: mediteraneeanu, not mediteraneeanul), and its own spelling
/// (from its own syllabification) is its one alternative (alineează: aliniėză, or
/// alineēză); the row records the current form, for the footnote.
/// A form in rules::SYLLABIFICATIONS takes all its spellings from there, whatever
/// its lemma, the default first (piei: pẹi, then piei; by its records, piei <- pia pi-a
/// would win alone).
/// A lemma that dexonline lists without a paradigm gets the forms of rules::PARADIGMS (see
/// `Paradigms`), read after dexonline's records: a form that these give, of any lemma, is not
/// generated (rachiareasa, rachiaresei <- rachiareasă, like boiereasa, boieresei).
/// All lemmas in -eu and -ea are stored too (tables eu_lemmas, ea_lemmas), for
/// the -ee rule on unknown words: plurals in -eele/-eelor (bombeele <- bombeu)
/// and genitives in -eei (Andreei <- Andreea). So are the lemmas in -iesc, with
/// their syllabification (iesc_lemmas), for the forms of adjectives missing from
/// dexonline (harabagiasca <- harabagi-esc).
/// Base form: any record beats one of a long infinitive (above); then a record
/// backed by an explicit, dexonline or partial syllabification beats one from
/// rules alone (agreare <- agrea a-gre-a, not the headword agreare by rules);
/// then a record where the form is the lemma itself (its own syllabification)
/// beats one derived from another lemma; then an explicit syllabification beats
/// dexonline, which beats a partial one; otherwise the first record wins. The
/// winner is the default spelling; the others become alternatives (see below).
/// -ee form: computed from the final base form; a singular reading beats a plural. An -ee
/// lemma has a masculine when its -eu form is a lemma with the flag 'M' (zee <- zeu).
///
/// Alternatives: the other spellings a form gets from its records (a
/// homograph: ia = the verb lua or the articulated ie). Only spellings backed
/// by an explicit, dexonline or partial syllabification count; one from rules
/// alone is likely a rules error, not a second reading. Except: when one
/// record gives the -ėză/-ėscă/-ėsca suffix, every spelling counts (liază:
/// the noun liază or the verb lia, liėză).
///
/// Reverse -ee (table ee_revert): a spelling with the -ee rule reverts to one of
/// the forms that give it, with the rule or unchanged (zeii: the form zeii, or
/// zeei by the rule). A DEX-MDA-DOOM form beats one without (alee, not aleie);
/// among DEX-MDA-DOOM forms, a plural in -ee beats one in -euri (apogee, not
/// apogeuri). The forms still tied are all offered (bordeẹ: bordeie or bordee),
/// the default being the character map's result, else the first in Romanian
/// alphabetical order. Stored only where the character map alone is not the answer.
/// A DEX-MDA-DOOM plural in -eie beats the -ee plural of the same lemma (curcubeẹ: curcubeie).
/// The genitive and articulated plural of the names of rules::NAMES that the records list are
/// added when missing (Andreei, Andreele, Andreelor <- Andreea).
/// Except: a spelling of a word in -ae/-oe/-oae, or a genitive or plural that a kept feminine
/// writes with ẹ, whose character-map reading is a form too (Naẹ: naie, zeẹi: zeiei), reverts to
/// its source when that is a name (a capitalized lemma, not in -oae), with the other form on
/// the switch (Naẹ: Nae or naie), and otherwise to the character map's form (baẹ -> baie,
/// Fōẹ -> foaie, zeẹi -> zeiei).
pub fn build(records: impl IntoIterator<Item = Record>, known: &Known) -> (Tables, Stats) {
    let mut stats: Stats = [
        "read",
        "invalid",
        "no_candidate",
        "derived",
        "ee_no_rule",
        "homographs",
        "obsolete",
        "paradigm_records",
    ]
    .into_iter()
    .map(|k| (k.to_string(), 0))
    .collect();
    // (lemma, hyphenation, verb) -> [(syllabified, source)], one per reading
    let mut references: HashMap<(String, String, bool), Vec<(String, Source)>> = HashMap::new();
    let mut rows: IndexMap<String, Entry> = IndexMap::new();
    // forms with no candidate, spelled like an -ee spelling (zeii) -> DEX-MDA-DOOM
    let mut unchanged: IndexMap<String, bool> = IndexMap::new();
    // (current lemma, inflection) -> its forms, in their order, for the forms of obsolete lemmas;
    // dexonline may give several the same inflection and variant (mediteraneeanul, mediteraneeanu)
    let mut currents: HashMap<(String, String), Vec<String>> = HashMap::new();
    // lemmas in -ee with a masculine: their -eu form is a masculine noun or an adjective (flag 'M'),
    // for the -ee rule (zee <- zeu; not coree <- coreu: EE_NOT_MASCULINE)
    let mut with_masculine: HashSet<String> = HashSet::new();
    // the names of rules::NAMES that dexonline lists, for their genitive and plural
    let mut names: HashSet<String> = HashSet::new();
    let mut tables = Tables::default();
    // the lemmas that rules::PARADIGMS may give forms to, then the records of the forms it gives,
    // read after dexonline's
    let mut paradigms = Paradigms::default();
    let mut generated_records: Option<std::vec::IntoIter<(Record, usize)>> = None;
    // the rows of dexonline's records, which come before those of the generated ones; the records
    // end at their first None (fused: a stream that stops at an error could go on after it)
    let mut read_rows = 0;
    let mut records = records.into_iter().fuse();

    loop {
        let (record, generated) = match records.next() {
            Some(record) => (record, false),
            None => {
                let next = generated_records
                    .get_or_insert_with(|| {
                        read_rows = rows.len();
                        paradigms.records().into_iter()
                    })
                    .next();
                match next {
                    Some((record, _)) => (record, true),
                    None => break,
                }
            }
        };
        if !generated {
            add(&mut stats, "read", 1);
        }
        let fields = record.fields();
        if !valid(&fields) {
            add(&mut stats, "invalid", 1);
            continue;
        }
        if !generated {
            paradigms.see(&fields);
        }
        let Fields {
            form,
            lemma,
            hyphenation: hyph,
            number,
            flags,
        } = fields;
        let (verb, dex) = (flags.contains("V"), flags.contains("D"));
        let inflection = flags.iter().find(|f| f.starts_with('I')).cloned();
        if let Some(i) = &inflection
            && OBSOLETE.iter().any(|(_, current, ..)| *current == lemma)
        {
            let forms = currents.entry((lemma.clone(), i.clone())).or_default();
            if !forms.contains(&form) {
                forms.push(form.clone());
            }
        }
        // a generated form that dexonline gives, of any lemma, is not generated
        if generated && rows.get_index_of(&form).is_some_and(|i| i < read_rows) {
            continue;
        }
        if lemma.ends_with("eu") {
            tables.eu_lemmas.insert(lemma.clone());
            let feminine = format!("{}ee", &lemma[..lemma.len() - 2]);
            if flags.contains("M") && !EE_NOT_MASCULINE.contains(&feminine.as_str()) {
                with_masculine.insert(feminine);
            }
        }
        if lemma.ends_with("ea") {
            tables.ea_lemmas.insert(lemma.clone());
        }
        if NAMES.contains(&lemma.as_str()) {
            names.insert(lemma.clone());
        }
        if lemma.ends_with("iesc") && !tables.iesc_lemmas.contains_key(&lemma) {
            let reference = syllabify_all(&lemma, &hyph, known, verb).swap_remove(0).0;
            tables.iesc_lemmas.insert(lemma.clone(), reference);
        }
        // a form with no candidate digraph is stored only for an obsolete lemma (alineez,
        // not alinat)
        let ee_form = ee_final(&form);
        let candidate = found(&CANDIDATE, &form) || ee_form || obsolete(&lemma).is_some();
        if !candidate {
            if generated {
                continue;
            }
            add(&mut stats, "no_candidate", 1);
            if found(&EE_SPELLING, &form) {
                let entry = unchanged.entry(form).or_insert(false);
                *entry = *entry || dex;
            }
            continue;
        }

        if generated {
            add(&mut stats, "paradigm_records", 1);
        }
        // the spelling to convert, and its lemma
        let spelling = spelled_from(&form, &lemma, &hyph, verb, flags.contains("F"));
        let (spelled, long_inf) = (spelling.spelled, spelling.long_infinitive);
        let reference = (spelling.lemma, spelling.hyphenation, spelling.verb);
        if long_inf {
            add(&mut stats, "long_infinitive", 1);
        }
        if !references.contains_key(&reference) {
            let readings = readings(&reference.0, &reference.1, verb, known);
            add(&mut stats, &format!("lemma_{}", readings[0].1.name()), 1);
            references.insert(reference.clone(), readings);
        }
        // a long infinitive's own spelling, with the cuts of its -iere form (apreciare <-
        // a-pre-ci-e-re: apreciare, not aprecėre)
        let own = long_inf.then(|| concise_from_reference(&form, &references[&reference][0].0, verb));

        let current_lemma = obsolete(&lemma).map(|(i, _, current)| (i, current));
        let old = current_lemma.is_some();
        // the record's spelling of its first reading: an obsolete lemma's own spelling
        let mut first = None;

        for (syllabified, rank) in &references[&reference] {
            // a long infinitive or an obsolete lemma loses to any other record (conciliare:
            // the adjective; alinea: the imperfect of alini),
            // and rules alone to a backed syllabification (agreare <- agrea a-gre-a)
            let priority = (
                spelled == form && !old,
                *rank > Source::Rules,
                spelled == reference.0,
                *rank,
            );
            let concise = concise_from_reference(&spelled, syllabified, reference.2);
            first.get_or_insert_with(|| concise.clone());
            match rows.get_mut(&form) {
                None => {
                    add(&mut stats, "derived", i64::from(!priority.2));
                    let entry = Entry {
                        concise: concise.clone(),
                        priority,
                        readings: Vec::new(),
                        spellings: IndexMap::new(),
                        dex: false,
                        current_word: false,
                        common: false,
                        lemmas: Vec::new(),
                        obsolete: Vec::new(),
                        long_infinitive: None,
                    };
                    rows.insert(form.clone(), entry);
                }
                Some(row) if priority > row.priority => {
                    add(&mut stats, "derived", i64::from(row.priority.2) - i64::from(priority.2));
                    (row.concise, row.priority) = (concise.clone(), priority);
                }
                Some(_) => {}
            }
            // a long infinitive's -iere spelling changes letters, not cuts: no alternative;
            // nor is an obsolete lemma's spelling one on a current word's form (alinea <- alini)
            let backed = *rank > Source::Rules && spelled == form && !old;
            let spelling = rows[&form].spellings.entry(concise).or_insert(false);
            *spelling = *spelling || backed;
        }
        let row = &mut rows[&form];
        row.dex = row.dex || dex;
        // the form as read, before normalization: Nae, of a name (dexonline capitalizes the forms of
        // names), or lae
        row.common = row.common
            || !record
                .0
                .first()
                .is_some_and(|f| f.trim().starts_with(char::is_uppercase));
        if !row.lemmas.contains(&lemma) {
            row.lemmas.push(lemma.clone());
        }
        match (own, current_lemma) {
            (Some(own), _) => {
                if row.long_infinitive.is_none() {
                    row.long_infinitive = Some((own, spelled));
                }
            }
            (None, Some((place, current))) => {
                if let Some(i) = inflection {
                    let own = first.expect("a reading");
                    row.obsolete.push((place, current.to_string(), i, own));
                }
            }
            (None, None) => row.current_word = true,
        }

        let reading = (number.to_uppercase() == "P", lemma);
        if ee_form && !row.readings.contains(&reading) {
            row.readings.push(reading);
        }
    }

    // spelling with the -ee rule -> [(form, -ee rule applied)]
    let mut by_spelling: IndexMap<String, Vec<(String, bool)>> = IndexMap::new();
    // a spelling like that of an -aie/-oaie/-eie word -> (its form, a name)
    let mut like_aie: HashMap<String, (String, bool)> = HashMap::new();
    for (form, row) in &rows {
        // an obsolete form: (its spellings, default first; its current forms); not a form of a long
        // infinitive that is already its -iere spelling (avantagieri)
        let obsolete = if row.current_word {
            None
        } else if let Some((own, current)) = &row.long_infinitive {
            (current != form).then(|| (vec![row.concise.clone(), own.clone()], vec![current.clone()]))
        } else {
            // each obsolete lemma's reading, in the order of rules::OBSOLETE: that of its first record
            // with a current form of the same inflection (chelean: the noun, paired with cheleean, not
            // the adjective, which has no -eean form)
            let mut readings: Vec<(usize, &String, &String)> = Vec::new();
            for (place, lemma, inflection, own) in &row.obsolete {
                if !readings.iter().any(|(p, ..)| p == place)
                    && let Some(c) = currents
                        .get(&(lemma.clone(), inflection.clone()))
                        .and_then(|forms| paired(form, forms))
                {
                    readings.push((*place, c, own));
                }
            }
            readings.sort_by_key(|(place, ..)| *place);
            let mut current: Vec<String> = Vec::new();
            for (_, c, _) in &readings {
                if !current.contains(c) {
                    current.push(c.to_string());
                }
            }
            let own = readings.iter().map(|(.., own)| own.to_string());
            match current.as_slice() {
                // its current form is the form itself, a form of the current lemma too, whose record
                // is not stored without a digraph (mediteraneeni, of mediteranean and mediteraneean)
                _ if current.contains(form) => None,
                [] => None,
                // one current form: its spelling, then the obsolete ones (alineează: aliniėză, alineēză)
                [one] => {
                    let concise = rows.get(one).map_or(one, |r| &r.concise).clone();
                    Some((std::iter::once(concise).chain(own).collect(), current))
                }
                // several: only the obsolete spellings (alineam: alineam, alinēm)
                _ => Some((own.collect(), current)),
            }
        };
        if let Some((mut spellings, current)) = obsolete {
            let mut seen = HashSet::new();
            spellings.retain(|s| seen.insert(s.clone()));
            let concise = spellings.remove(0);
            add(&mut stats, "obsolete", 1);
            let row = Row {
                concise,
                concise_ee: None,
                alternatives: spellings,
                current,
            };
            tables.forms.insert(form.clone(), row);
            continue;
        }
        let mut readings = row.readings.clone();
        readings.sort_by_key(|(plural, _)| *plural);
        let ee = readings.iter().find_map(|(plural, lemma)| {
            concise_ee(form, &row.concise, lemma, *plural, with_masculine.contains(lemma)).map(|e| (e, lemma))
        });
        add(
            &mut stats,
            "ee_no_rule",
            i64::from(!readings.is_empty() && ee.is_none()),
        );
        // the spelling of a word in -ae/-oe/-oae, or of the genitive or plural that a kept
        // feminine writes with ẹ (not an -eu lemma's plural, as before: bombeẹle), reads by
        // character map as a word in -aie/-oaie/-eie, which may exist too (Naẹ: naie, zeẹi: zeiei)
        if let Some((e, lemma)) = &ee
            && (form.ends_with("oae")
                || AE_OE.contains(&lemma.as_str())
                || e.ends_with("ẹi")
                || (e.ends_with("ẹle") || e.ends_with("ẹlor")) && !lemma.ends_with("eu"))
        {
            // a name, unless in -oae (Foae: foaie)
            let name = !row.common && !form.ends_with("oae");
            like_aie.insert(e.clone(), (form.clone(), name));
        }
        let ee = ee.map(|(e, ..)| e);
        let suffix = row.spellings.keys().any(|x| found(&HIATUS_SUFFIX, x));
        let alts: Vec<String> = row
            .spellings
            .iter()
            .filter(|&(x, &backed)| (backed || suffix) && *x != row.concise)
            .map(|(x, _)| x.clone())
            .collect();
        add(&mut stats, "homographs", i64::from(!alts.is_empty()));
        let ee = ee.filter(|e| *e != row.concise);
        let spelling = ee.clone().unwrap_or_else(|| row.concise.clone());
        by_spelling
            .entry(spelling)
            .or_default()
            .push((form.clone(), ee.is_some()));
        tables.forms.insert(
            form.clone(),
            Row {
                concise: row.concise.clone(),
                concise_ee: ee,
                alternatives: alts,
                current: Vec::new(),
            },
        );
    }
    // the genitive and articulated plural of the names of rules::NAMES that dexonline lists
    // without them (Andreei, Andreele, Andreelor <- Andreea; Zoei <- Zoe)
    let mut generated: Vec<String> = Vec::new();
    for name in NAMES.iter().filter(|n| names.contains(**n)) {
        let base = name.strip_suffix('a').unwrap_or(name);
        for (end, plural) in [("i", false), ("le", true), ("lor", true)] {
            let form = format!("{base}{end}");
            if tables.forms.contains_key(&form) {
                continue;
            }
            let concise = concise_from_syllables(&syllabify_all(&form, "", known, false).swap_remove(0).0);
            let ee = concise_ee(&form, &concise, name, plural, false).filter(|e| *e != concise);
            if let Some(e) = &ee {
                like_aie.insert(e.clone(), (form.clone(), true));
            }
            let spelling = ee.clone().unwrap_or_else(|| concise.clone());
            by_spelling
                .entry(spelling)
                .or_default()
                .push((form.clone(), ee.is_some()));
            let row = Row {
                concise,
                concise_ee: ee,
                alternatives: Vec::new(),
                current: Vec::new(),
            };
            tables.forms.insert(form.clone(), row);
            generated.push(form);
        }
    }
    for form in unchanged.keys() {
        by_spelling.entry(form.clone()).or_default().push((form.clone(), false));
    }
    let dex: HashMap<&str, bool> = rows
        .iter()
        .map(|(f, row)| (f.as_str(), row.dex))
        .chain(unchanged.iter().map(|(f, &d)| (f.as_str(), d)))
        .chain(generated.iter().map(|f| (f.as_str(), false)))
        .collect();
    let lemmas = |f: &str| rows.get(f).map_or(&[][..], |r| r.lemmas.as_slice());
    for (spelling, forms) in &by_spelling {
        if !forms.iter().any(|&(_, changed)| changed) {
            continue;
        }
        let plain = revert_text(spelling);
        // the -aie/-oaie/-eie word of a spelling like_aie exists: a name is the default, with
        // that word on the switch (Naẹ: Nae or naie); a common word is an old spelling of it,
        // which the character map gives (baẹ -> baie, Fōẹ -> foaie, zeẹi -> zeiei)
        if let Some((form, name)) = like_aie.get(spelling)
            && forms.iter().any(|(f, _)| *f == plain)
        {
            if *name {
                tables.ee_revert.insert(spelling.clone(), (form.clone(), vec![plain]));
            }
            continue;
        }
        let rank = |f: &str| (dex[f], dex[f] && !found(&EURI, f));
        let top = forms.iter().map(|(f, _)| rank(f)).max().expect("a form");
        let mut tied: Vec<&String> = forms.iter().map(|(f, _)| f).filter(|f| rank(f) == top).collect();
        tied.sort_by_key(|f| ro_order(f));
        // a DEX-MDA-DOOM plural in -eie beats the -ee plural of its own lemma (curcubeẹ: curcubeie,
        // not curcubee), but not another lemma's (bordeẹ: bordeie of bordei, or bordee of bordeu)
        if ["eie", "eiele", "eielor"].iter().any(|end| plain.ends_with(end))
            && tied.contains(&&plain)
            && dex[plain.as_str()]
            && tied
                .iter()
                .all(|f| **f == plain || lemmas(f).iter().any(|l| lemmas(&plain).contains(l)))
        {
            tied.retain(|f| **f == plain);
        }
        let best = if tied.contains(&&plain) {
            plain.clone()
        } else {
            tied[0].clone()
        };
        let alts: Vec<String> = tied.into_iter().filter(|f| **f != best).cloned().collect();
        if best != plain || !alts.is_empty() {
            tables.ee_revert.insert(spelling.clone(), (best, alts));
        }
    }

    let count = |n: usize| i64::try_from(n).expect("a count");
    add(&mut stats, "stored", count(rows.len()));
    add(&mut stats, "names_generated", count(generated.len()));
    add(
        &mut stats,
        "ee",
        count(tables.forms.values().filter(|r| r.concise_ee.is_some()).count()),
    );
    add(&mut stats, "ee_revert", count(tables.ee_revert.len()));
    add(
        &mut stats,
        "ee_revert_ties",
        count(tables.ee_revert.values().filter(|(_, a)| !a.is_empty()).count()),
    );
    add(&mut stats, "eu_lemmas", count(tables.eu_lemmas.len()));
    add(&mut stats, "ea_lemmas", count(tables.ea_lemmas.len()));
    add(&mut stats, "iesc_lemmas", count(tables.iesc_lemmas.len()));
    (tables, stats)
}

/// The words of the prefix step: the `frequent` ones, and those of `records`, every form of a
/// common (lowercase) lemma.
pub fn known(frequent: HashSet<String>, records: impl IntoIterator<Item = Record>) -> Known {
    let common = |lemma: &str| lemma.trim_start().starts_with(char::is_lowercase);
    let all = records
        .into_iter()
        .filter_map(|Record(fields)| match fields.as_slice() {
            [form, lemma, _, _, ..] if common(lemma) => Some(clean(form)),
            _ => None,
        })
        .collect();
    Known { frequent, all }
}

/// True if the form and the lemma of a record are one word each: the build skips the other
/// records, so `Paradigms` takes in only these, wherever it is fed.
pub fn valid(f: &Fields) -> bool {
    found(&WORD_FULL, &f.form) && found(&WORD_FULL, &f.lemma)
}
