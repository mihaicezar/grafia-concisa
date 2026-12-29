//! The concise spelling of a form, from the cuts of its syllabified lemma.
use std::collections::HashSet;

use super::*;

/// Concise spelling of `form`, with syllable cuts taken from `reference`.
///
/// `reference` is the syllabified lemma, which is the form itself when the
/// form is a headword. Both normalized. For a vowel pair at i, i+1:
///   - both letters in the prefix shared with the lemma: lemma's cut decides
///     (reală <- re-al: hiatus; soarele <- soa-re: diphthong);
///   - an i whose following lemma vowel is replaced at the same place:
///     lemma's cut decides (familia <- fa-mi-li-e: hiatus; femeia <-
///     fe-me-ie: diphthong), except that replacing the final u of an -iu
///     lemma gives a hiatus (argintie <- ar-gin-tiu, cheflie <- che-fliu);
///   - an ending appended after the final i of a verb (`verb`) whose i
///     follows a consonant: hiatus (știa, știam <- ști, neștie <- ne-ști;
///     not locuia <- lo-cu-i);
///   - otherwise (appended ending, stem alternation, or o/e before a
///     replaced vowel): diphthong (ideea <- i-de-e, creează <- cre-a,
///     doarme <- dor-mi, ploaie <- plo-ua, scheaună <- sche-u-na).
///
/// The old spelling iea is written iė, an i and the diphthong ia (gingiea, vieață, boiească <-
/// boiesc), except in the forms of the lemmas of IEA_KEPT, which keep it (șalviealbă).
///
/// The suffix -ează/-ească after a hiatus i keeps an e form, as in the other
/// forms: -ază of an i-a verb -> -ėză (studiază <- stu-di-a, like studiez),
/// -ască of an i-i verb -> -ėscă (sfiască <- sfi-i, like sfiesc), -ască/-asca
/// of an i-esc adjective -> -ėscă/-ėsca (fiască, fiasca <- fi-esc, like fiesc).
pub fn concise_from_reference(form: &str, reference: &str, verb: bool) -> String {
    let derived = Derived::new(form, reference);
    let (f, lemma) = (&derived.form, &derived.lemma);

    let mut out = Vec::with_capacity(f.len() + 1);
    let mut i = usize::from(derived.elided);
    for group in groups(&derived, verb) {
        match group {
            Group::Pair { at, cut: true, .. } => out.extend(&f[i..at + 1]),
            Group::Pair { at, .. } => {
                out.extend(&f[i..at]);
                out.extend(digraph(f[at], f[at + 1]));
            }
            Group::Iea { at, kept: true } => out.extend(&f[i..at + 3]),
            Group::Iea { at, .. } => {
                out.extend(&f[i..at]);
                out.extend(['i', 'ė']);
            }
        }
        i = match group {
            Group::Pair { at, cut: true, .. } => at + 1,
            Group::Pair { at, .. } => at + 2,
            Group::Iea { at, .. } => at + 3,
        };
    }
    out.extend(&f[i..]);
    let (form, lemma) = (text(f), text(lemma));
    if reference.ends_with("i-a") && form == lemma.clone() + "ză" {
        return drop_last(&out, 3) + "ėză";
    }
    if reference.ends_with("i-i") && form == drop_last(&chars(&lemma), 1) + "ască" {
        return drop_last(&out, 4) + "ėscă";
    }
    let stem = drop_last(&chars(&lemma), 3);
    if reference.ends_with("i-esc") && (form == stem.clone() + "ască" || form == stem + "asca") {
        return drop_last(&out, 4) + "ė" + &text(&f[f.len() - 3..]);
    }
    text(&out)
}

/// The row of the derivation table (the spec's *Syllabification source*) that decides whether a
/// pair of vowels of a form is cut, from its lemma's syllabification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Derivation {
    /// both letters in the prefix shared with the lemma: the lemma's cut
    Shared,
    /// an i, and the lemma's next vowel replaced at the same place: the lemma's cut
    Replaced,
    /// the final u of an -iu lemma replaced: a hiatus
    ReplacedU,
    /// an ending appended after the final i of a verb in consonant + i: a hiatus
    AfterVerbI,
    /// an appended ending, a stem alternation, or o/e before a replaced vowel: a diphthong
    Other,
}

/// A form, and the lemma it is derived from: the lemma's letters and cuts, and the length of the
/// prefix they share.
pub struct Derived {
    /// with the lemma's initial î, even when the form is written without it (`elided`)
    pub form: Vec<char>,
    /// the form is written without the lemma's initial î, which changes no cut: nchiria is cut
    /// like închiria
    elided: bool,
    pub lemma: Vec<char>,
    cuts: HashSet<usize>,
    shared: usize,
}

impl Derived {
    /// `form` and its syllabified lemma, `reference`. Both normalized.
    pub fn new(form: &str, reference: &str) -> Derived {
        let lemma: Vec<char> = reference.chars().filter(|&c| c != '-').collect();
        let elided = lemma.first() == Some(&'î') && !form.starts_with('î');
        let form: Vec<char> = elided.then_some('î').into_iter().chain(form.chars()).collect();
        let parts: Vec<&str> = reference.split('-').collect();
        let (mut cuts, mut k) = (HashSet::new(), 0);
        for part in &parts[..parts.len() - 1] {
            k += part.chars().count();
            cuts.insert(k);
        }
        let mut shared = 0;
        while shared < form.len().min(lemma.len()) && form[shared] == lemma[shared] {
            shared += 1;
        }
        Derived {
            form,
            elided,
            lemma,
            cuts,
            shared,
        }
    }

    /// Whether the pair form[i], form[i+1] is cut (a hiatus), and the row that decides it. For
    /// the rows Shared and Replaced, the lemma's pair is the one before the same index, i+1.
    pub fn pair(&self, i: usize, verb: bool) -> (bool, Derivation) {
        let (f, lemma, p) = (&self.form, &self.lemma, self.shared);
        if i + 1 < p {
            return (self.cuts.contains(&(i + 1)), Derivation::Shared);
        }
        if i + 1 == p && p < lemma.len() && is_vowel(lemma[p]) && f[i] == 'i' {
            if lemma[p - 1..] == ['i', 'u'] {
                return (true, Derivation::ReplacedU);
            }
            return (self.cuts.contains(&p), Derivation::Replaced);
        }
        // știa, știam <- ști; not locuia <- lo-cu-i
        if verb && i + 1 == p && p == lemma.len() && f[i] == 'i' && p >= 2 && !is_vowel(lemma[p - 2]) {
            return (true, Derivation::AfterVerbI);
        }
        (false, Derivation::Other)
    }
}

/// A group of letters of a form that its spelling decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// the pair of vowels form[at], form[at+1] of a digraph: cut (a hiatus) or not, by its row
    Pair { at: usize, cut: bool, row: Derivation },
    /// the old spelling iea at `at`, written iė, or kept as written in the forms of a lemma of
    /// IEA_KEPT
    Iea { at: usize, kept: bool },
}

/// The groups of `derived`'s form that its spelling decides, left to right, as the conversion
/// scans them: a diphthong takes both its letters (ploaie: oa, then ie), and a hiatus only its
/// first (aceea: e-e, then ea).
pub fn groups(derived: &Derived, verb: bool) -> Vec<Group> {
    let f = &derived.form;
    let kept = IEA_KEPT.contains(&text(&derived.lemma).as_str());
    let (mut groups, mut i) = (Vec::new(), 0);
    while i + 1 < f.len() {
        if f[i..].starts_with(&['i', 'e', 'a']) {
            groups.push(Group::Iea { at: i, kept });
            i += 3;
        } else if digraph(f[i], f[i + 1]).is_some() {
            let (cut, row) = derived.pair(i, verb);
            groups.push(Group::Pair { at: i, cut, row });
            i += if cut { 1 } else { 2 };
        } else {
            i += 1;
        }
    }
    groups
}

pub(super) fn digraph(a: char, b: char) -> Option<char> {
    DIGRAPHS.iter().find(|(pair, _)| *pair == [a, b]).map(|&(_, c)| c)
}

/// 'soa-re' -> 'sōre'; 're-al' -> 'real'. Input must be normalized.
pub fn concise_from_syllables(syllabified: &str) -> String {
    concise_from_reference(&syllabified.replace('-', ""), syllabified, false)
}
