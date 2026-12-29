//! `grafia-pipeline explain WORD…`: for each record of a word, in Romanian, its lemma, the lemma's
//! dexonline syllabification, its pronunciation note of DEX '98 or DEX '96, and a link to its
//! dexonline page, what decided each pair of vowels
//! (a file and its line, dexonline, or a step), the row of the derivation that gives the form's
//! pairs from the lemma's, and its spelling; then the word's spellings in the database, the
//! default first. A word that dexonline doesn't give, but that `paradigme.yaml` gives a lemma
//! without a paradigm, is explained by the records the build generates for it. A Latin name, which
//! the conversion leaves as it is and never looks up, is explained by the rule that keeps it. It
//! reads only the export.
use std::collections::HashMap;
use std::fmt::Write;

use grafia_concisa::build::{Fields, Paradigms, Record, Tables, build, reading_traced, readings, spelled_from, valid};
use grafia_concisa::rules::{
    Derivation, Derived, Group, Known, NO_CONVERT, PARADIGM_LINES, PARADIGMS, Pair, Source, concise_from_reference,
    convert_text, groups, no_convert, normalize, obsolete, syllabifications, syllabify_traced,
};

use crate::report::{counted, origin_name, result};

/// The explanation of each of `words`, from the export's records, its known words and the
/// pronunciation notes of DEX '98/'96 by headword.
pub fn explain(records: &[Record], known: &Known, notes: &HashMap<String, String>, words: &[String]) -> String {
    let (tables, _) = build(records.iter().cloned(), known);
    let fields: Vec<Fields> = records.iter().map(Record::fields).collect();
    // the records of the forms that paradigme.yaml gives the lemmas without a paradigm
    let mut paradigms = Paradigms::default();
    for f in fields.iter().filter(|f| valid(f)) {
        paradigms.see(f);
    }
    let generated: Vec<(Fields, usize)> = (paradigms.records().into_iter())
        .map(|(r, i)| (r.fields(), i))
        .collect();
    let mut out = String::new();
    for typed in words {
        let word = normalize(typed.trim());
        if word.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{word}");
        // the -us rule needs the word as typed, with its capital
        if no_convert(typed.trim()) {
            let _ = writeln!(out, "  {}\n", latin(&word));
            continue;
        }
        // its records, or else those generated for it (with their entry of paradigme.yaml), if the
        // build stored it (not a form with no candidate: gresei), once per lemma, hyphenation and
        // flags V and F; DEX-MDA-DOOM if any is
        let mut found: Vec<(&Fields, Option<usize>)> =
            fields.iter().filter(|f| f.form == word).map(|f| (f, None)).collect();
        if found.is_empty() && tables.forms.contains_key(&word) {
            found = (generated.iter().filter(|(f, _)| f.form == word))
                .map(|(f, i)| (f, Some(*i)))
                .collect();
        }
        let mut seen: Vec<(&Fields, bool, Option<usize>)> = Vec::new();
        for (f, paradigm) in found {
            let same = |(g, ..): &(&Fields, bool, Option<usize>)| {
                g.lemma == f.lemma
                    && g.hyphenation == f.hyphenation
                    && ["V", "F"].iter().all(|x| g.flags.contains(*x) == f.flags.contains(*x))
            };
            match seen.iter_mut().find(|s| same(s)) {
                Some((_, dex, _)) => *dex = *dex || f.flags.contains("D"),
                None => seen.push((f, f.flags.contains("D"), paradigm)),
            }
        }
        if seen.is_empty() {
            unknown(&mut out, &word, &tables, known);
        }
        for (f, dex, paradigm) in seen {
            record(&mut out, f, dex, paradigm, known, notes);
        }
        spellings(&mut out, &word, &tables);
        out += "\n";
    }
    out
}

/// What a record says of its form; `paradigm`, the place in PARADIGMS of the entry that generated it.
fn record(
    out: &mut String,
    f: &Fields,
    dex: bool,
    paradigm: Option<usize>,
    known: &Known,
    notes: &HashMap<String, String>,
) {
    let verb = f.flags.contains("V");
    let mut about = vec![format!("lema {}", f.lemma)];
    if verb {
        about.push("verb".into());
    }
    if dex {
        about.push("DEX-MDA-DOOM".into());
    }
    let _ = writeln!(
        out,
        "  {}: https://dexonline.ro/definitie/{}",
        about.join(", "),
        f.lemma
    );
    if let Some(i) = paradigm {
        let (ending, model, _) = PARADIGMS[i];
        let base = &f.lemma[..f.lemma.len() - ending.len()];
        let stem = &model[..model.len() - ending.len()];
        let _ = writeln!(
            out,
            "    formă dată de `paradigme.yaml:{}`, după forma {stem}{} a modelului {model}: dexonline dă lema fără paradigmă",
            PARADIGM_LINES[i],
            &f.form[base.len()..]
        );
    }
    let hyphenation = if f.hyphenation.is_empty() {
        "—"
    } else {
        &f.hyphenation
    };
    let _ = writeln!(out, "    silabisirea din dexonline: {hyphenation}");

    let spelling = spelled_from(&f.form, &f.lemma, &f.hyphenation, verb, f.flags.contains("F"));
    if syllabifications(&f.form).is_some() && f.form != f.lemma {
        let _ = writeln!(out, "    forma e în silabisiri.yaml: e propria ei lemă");
    }
    if spelling.long_infinitive {
        let _ = writeln!(
            out,
            "    infinitiv lung în -iare: se scrie ca {}, din lema {}",
            spelling.spelled, spelling.lemma
        );
    }
    if let Some((_, _, current)) = obsolete(&spelling.lemma) {
        let _ = writeln!(out, "    lemă învechită; lema actuală e {current}");
    }
    // of the lemma as it is syllabified: a long infinitive in -iare as its -iere form
    let note = notes.get(&spelling.lemma).map_or("—", String::as_str);
    let _ = writeln!(out, "    pronunția din DEX '98/'96: {note}");

    let (lemma, hyph) = (&spelling.lemma, &spelling.hyphenation);
    let readings = readings(lemma, hyph, verb, known);
    let (_, _, pairs) = reading_traced(lemma, hyph, verb, known);
    let others: Vec<&str> = readings[1..].iter().map(|(r, _)| r.as_str()).collect();
    let _ = write!(
        out,
        "    silabisirea lemei: {} ({})",
        readings[0].0,
        source_name(readings[0].1, lemma)
    );
    if !others.is_empty() {
        let _ = write!(out, "; celelalte: {}", others.join(", "));
    }
    out.push('\n');
    let w: Vec<char> = lemma.chars().collect();
    for p in pairs.iter().filter(|p| counted(&w, p.at, verb)) {
        let _ = writeln!(
            out,
            "      {}: {}, de {}",
            letters(&w, p.at),
            result(p.cut),
            origin_name(p.origin)
        );
    }

    let derived = Derived::new(&spelling.spelled, &readings[0].0);
    let groups = groups(&derived, spelling.verb);
    if spelling.spelled != *lemma {
        let f = &derived.form;
        let rows: Vec<String> = groups
            .iter()
            .map(|group| match *group {
                Group::Pair { at, cut, row } => format!(
                    "      {}: {}, {}",
                    letters(f, at + 1),
                    result(cut),
                    derivation(row, &derived.lemma, at + 1, &pairs)
                ),
                Group::Iea { kept, .. } => format!("      iea: {}", old_iea(kept)),
            })
            .collect();
        // a form with no pair to spell (bombeurile) has no derivation to show
        if !rows.is_empty() {
            let _ = writeln!(out, "    forma {}, din lemă:\n{}", spelling.spelled, rows.join("\n"));
        }
    } else {
        iea_lines(out, &groups);
    }
    let spelled: Vec<String> = readings
        .iter()
        .map(|(r, _)| concise_from_reference(&spelling.spelled, r, spelling.verb))
        .collect();
    let _ = writeln!(out, "    grafia: {}", spelled.join(", "));
}

/// A word missing from the export: how the rules alone syllabify it, and its conversion. The
/// build adds some of these to the database: the genitive and articulated plural of a name of
/// `ee.yaml: nume` that dexonline lists without them (Andreei <- Andreea), with the words of the
/// prefix step; the app has none for an unknown word, so its rules here have none either.
fn unknown(out: &mut String, word: &str, tables: &Tables, known: &Known) {
    let none = Known::default();
    let (what, known) = match tables.forms.contains_key(word) {
        true => (
            "nu e în datele dexonline, dar e în baza de date: genitivul sau pluralul unui nume din ee.yaml: nume",
            known,
        ),
        false => ("nu e în datele dexonline: e un cuvânt necunoscut", &none),
    };
    let _ = writeln!(out, "  {what}");
    let (syllabified, _, pairs) = syllabify_traced(word, "", known, false);
    let w: Vec<char> = word.chars().collect();
    let _ = writeln!(out, "    silabisirea, din reguli: {syllabified}");
    for p in pairs.iter().filter(|p| counted(&w, p.at, false)) {
        let _ = writeln!(
            out,
            "      {}: {}, de {}",
            letters(&w, p.at),
            result(p.cut),
            origin_name(p.origin)
        );
    }
    iea_lines(out, &groups(&Derived::new(word, &syllabified), false));
    let segments = convert_text(word, tables, true, false);
    let spelled: Vec<String> = segments
        .iter()
        .map(|s| match s.alts.is_empty() {
            true => s.t.clone(),
            false => s.alts.join(" sau "),
        })
        .collect();
    let _ = writeln!(out, "    grafia: {}", spelled.concat());
}

/// Why a Latin name (`no_convert`) is left as it is, in Romanian: the name of
/// `neconvertite.yaml: nume_latine` it starts with, or else a capitalized name in -us.
fn latin(word: &str) -> String {
    match NO_CONVERT.iter().find(|name| word.starts_with(*name)) {
        Some(name) => format!("nume latin, lăsat cum e: începe cu „{name}”, din `neconvertite.yaml: nume_latine`"),
        None => "nume latin, lăsat cum e: are majusculă și se termină în -us".into(),
    }
}

/// The old spelling iea, in Romanian: written iė, or kept in a word of `invechite.yaml: iea_pastrate`.
fn old_iea(kept: bool) -> &'static str {
    match kept {
        true => "păstrat așa, de `invechite.yaml: iea_pastrate`",
        false => "grafia veche iea, scrisă iė: un i și diftongul ia",
    }
}

/// A line for each iea of a word's groups.
fn iea_lines(out: &mut String, groups: &[Group]) {
    for group in groups {
        if let Group::Iea { kept, .. } = group {
            let _ = writeln!(out, "    iea: {}", old_iea(*kept));
        }
    }
}

/// The word's spellings in the database: the default, the others, with the -eẹ/aẹ/oẹ rule, and
/// an obsolete form's current form.
fn spellings(out: &mut String, word: &str, tables: &Tables) {
    let Some(row) = tables.forms.get(word) else {
        return;
    };
    let _ = writeln!(out, "  grafia implicită: {}", row.concise);
    if !row.alternatives.is_empty() {
        let _ = writeln!(out, "  celelalte grafii: {}", row.alternatives.join(", "));
    }
    if let Some(ee) = &row.concise_ee {
        let _ = writeln!(out, "  cu comutatorul -eẹ/aẹ/oẹ: {ee}");
    }
    if !row.current.is_empty() {
        let _ = writeln!(out, "  formă învechită; forma actuală: {}", row.current.join(", "));
    }
}

/// The row of the derivation of a form's pair (before `at`), in Romanian; for the rows that keep
/// the lemma's cut, the lemma's pair and what decided it.
fn derivation(row: Derivation, lemma: &[char], at: usize, pairs: &[Pair]) -> String {
    let kept = |how: &str| {
        let origin = pairs
            .iter()
            .find(|p| p.at == at)
            .map_or(String::new(), |p| format!(", de {}", origin_name(p.origin)));
        format!("{how}: ca perechea {} a lemei{origin}", letters(lemma, at))
    };
    match row {
        Derivation::Shared => kept("în prefixul comun cu lema"),
        Derivation::Replaced => kept("un i, înaintea unei vocale a lemei înlocuite"),
        Derivation::ReplacedU => "u-ul final al lemei în -iu e înlocuit".into(),
        Derivation::AfterVerbI => "terminație adăugată după i-ul final al verbului".into(),
        Derivation::Other => "terminație adăugată, alternanță, sau o/e înaintea unei vocale înlocuite".into(),
    }
}

/// Where a lemma's first reading comes from, in Romanian.
fn source_name(source: Source, lemma: &str) -> &'static str {
    match source {
        Source::Manual if obsolete(lemma).is_some() => "invechite.yaml",
        Source::Manual => "silabisiri.yaml",
        Source::Dexonline => "dexonline",
        Source::Partial => "dexonline, în parte, și regulile",
        Source::Rules => "regulile",
    }
}

/// The two letters of the pair before `at`.
fn letters(word: &[char], at: usize) -> String {
    word[at - 1..=at].iter().collect()
}

#[cfg(test)]
mod tests {
    use grafia_concisa::rules::{OBSOLETE_LINES, SYLLABIFICATION_LINES, SYLLABIFICATIONS};

    use super::*;

    #[test]
    fn explains() {
        let records = [
            Record::new(&["fier", "fier", "", "S", "", "D"]),
            // two records of one lemma: once, DEX-MDA-DOOM since one of them is
            Record::new(&["fierului", "fier", "", "S"]),
            Record::new(&["fierului", "fier", "", "S", "", "D"]),
            Record::new(&["sfiește", "sfii", "", "S", "V"]),
            Record::new(&["apreciarea", "apreciare", "a-pre-ci-a-re", "S", "", "D", "F"]),
            // one lemma with two dexonline syllabifications: twice
            Record::new(&["miază", "miază", "mi-a-ză", "S", "", "D"]),
            Record::new(&["miază", "miază", "mia-ză", "S", "", "D"]),
            // a form of silabisiri.yaml, of two lemmas
            Record::new(&["piei", "piele", "", "P", "", "D"]),
            Record::new(&["piei", "pia", "", "P"]),
            // an obsolete lemma
            Record::new(&["alineează", "alinea", "", "S", "V"]),
            // the old iea, written iė: in a form, a headword and an unknown word; kept in a word of
            // invechite.yaml: iea_pastrate
            Record::new(&["boiească", "boiesc", "", "S", "", "D"]),
            Record::new(&["gingiea", "gingiea", "", "S", "", "D"]),
            Record::new(&["hygiea", "hygiea", "", "S"]),
            // a form with no pair of vowels to spell: no derivation
            Record::new(&["bombeurile", "bombeu", "", "P"]),
            // a name of ee.yaml: nume, whose genitive the build adds
            Record::new(&["Andreea", "Andreea", "", "S"]),
            // a lemma without a paradigm, which paradigme.yaml gives the forms of its model
            Record::new(&["boieresei", "boiereasă", "", "S", "", "D", "F", "I14.0"]),
            Record::new(&["casiereasă", "casiereasă", "", "S", "", "D", "F", "I85.0"]),
        ];
        // the notes of DEX '98/'96: apreciare's is that of its -iere form
        let notes = [("fier", "fier"), ("apreciere", "-ci-e-"), ("apreciare", "-ci-a-")];
        let notes = notes.map(|(w, n)| (w.to_string(), n.to_string())).into();
        // a word that the prefix step finds only for the words of the database
        let known = Known {
            all: ["abordabil".to_string()].into(),
            ..Known::default()
        };
        let text = explain(
            &records,
            &known,
            &notes,
            &[
                "Fierului".into(),
                "sfiește".into(),
                "apreciarea".into(),
                "fierăruși".into(),
                "neabordabil".into(),
                "miază".into(),
                "piei".into(),
                "alineează".into(),
                "boiească".into(),
                "gingiea".into(),
                "vieață".into(),
                "hygiea".into(),
                "bombeurile".into(),
                "".into(), // nothing
                "Andreei".into(),
                "casieresei".into(),
                // Latin names: never looked up, whatever their records
                "Traiană".into(),
                "Gordianus".into(),
            ],
        );
        let line = |word: &str| {
            let i = SYLLABIFICATIONS.iter().position(|(w, _)| *w == word).expect(word);
            SYLLABIFICATION_LINES[i].to_string()
        };
        let expected = "\
fierului
  lema fier, DEX-MDA-DOOM: https://dexonline.ro/definitie/fier
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: fier
    silabisirea lemei: fier (regulile)
      ie: diftong, de `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală”
    forma fierului, din lemă:
      ie: diftong, în prefixul comun cu lema: ca perechea ie a lemei, de `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală”
    grafia: fẹrului
  grafia implicită: fẹrului

sfiește
  lema sfii, verb: https://dexonline.ro/definitie/sfii
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: sfi-i (regulile)
      ii: hiat, de `{pasi.yaml:-ii final la verbe}` „-ii final la verbe”
    forma sfiește, din lemă:
      ie: hiat, un i, înaintea unei vocale a lemei înlocuite: ca perechea ii a lemei, de `{pasi.yaml:-ii final la verbe}` „-ii final la verbe”
    grafia: sfiește
  grafia implicită: sfiește

apreciarea
  lema apreciare, DEX-MDA-DOOM: https://dexonline.ro/definitie/apreciare
    silabisirea din dexonline: a-pre-ci-a-re
    infinitiv lung în -iare: se scrie ca aprecierea, din lema apreciere
    pronunția din DEX '98/'96: -ci-e-
    silabisirea lemei: a-pre-ci-e-re (dexonline)
      ie: hiat, de dexonline
    forma aprecierea, din lemă:
      ie: hiat, în prefixul comun cu lema: ca perechea ie a lemei, de dexonline
      ea: diftong, terminație adăugată, alternanță, sau o/e înaintea unei vocale înlocuite
    grafia: aprecierē
  grafia implicită: aprecierē
  celelalte grafii: apreciarē
  formă învechită; forma actuală: aprecierea

fierăruși
  nu e în datele dexonline: e un cuvânt necunoscut
    silabisirea, din reguli: fierăruși
      ie: diftong, de `{pasi.yaml:ie după labială sau palatală}` „ie după labială sau palatală”
    grafia: fẹrăruși

neabordabil
  nu e în datele dexonline: e un cuvânt necunoscut
    silabisirea, din reguli: neabordabil
      ea: diftong, de `{pasi.yaml:restul}` „restul”
    grafia: nēbordabil

miază
  lema miază, DEX-MDA-DOOM: https://dexonline.ro/definitie/miază
    silabisirea din dexonline: mi-a-ză
    pronunția din DEX '98/'96: —
    silabisirea lemei: mia-ză (silabisiri.yaml); celelalte: mi-a-ză
      ia: diftong, de `silabisiri.yaml:{miază}`
    grafia: mėză, miază
  lema miază, DEX-MDA-DOOM: https://dexonline.ro/definitie/miază
    silabisirea din dexonline: mia-ză
    pronunția din DEX '98/'96: —
    silabisirea lemei: mia-ză (silabisiri.yaml); celelalte: mi-a-ză
      ia: diftong, de `silabisiri.yaml:{miază}`
    grafia: mėză, miază
  grafia implicită: mėză
  celelalte grafii: miază

piei
  lema piele, DEX-MDA-DOOM: https://dexonline.ro/definitie/piele
    silabisirea din dexonline: —
    forma e în silabisiri.yaml: e propria ei lemă
    pronunția din DEX '98/'96: —
    silabisirea lemei: piei (silabisiri.yaml); celelalte: pi-ei
      ie: diftong, de `silabisiri.yaml:{piei}`
    grafia: pẹi, piei
  lema pia: https://dexonline.ro/definitie/pia
    silabisirea din dexonline: —
    forma e în silabisiri.yaml: e propria ei lemă
    pronunția din DEX '98/'96: —
    silabisirea lemei: piei (silabisiri.yaml); celelalte: pi-ei
      ie: diftong, de `silabisiri.yaml:{piei}`
    grafia: pẹi, piei
  grafia implicită: pẹi
  celelalte grafii: piei

alineează
  lema alinea, verb: https://dexonline.ro/definitie/alinea
    silabisirea din dexonline: —
    lemă învechită; lema actuală e alinia
    pronunția din DEX '98/'96: —
    silabisirea lemei: a-li-ne-a (invechite.yaml)
      ea: hiat, de `invechite.yaml:{alinea}`
    forma alineează, din lemă:
      ea: diftong, terminație adăugată, alternanță, sau o/e înaintea unei vocale înlocuite
    grafia: alineēză
  grafia implicită: alineēză

boiească
  lema boiesc, DEX-MDA-DOOM: https://dexonline.ro/definitie/boiesc
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: boiesc (regulile)
      ie: diftong, de `{pasi.yaml:ie, ia la început sau după vocală}` „ie, ia la început sau după vocală”
    forma boiească, din lemă:
      iea: grafia veche iea, scrisă iė: un i și diftongul ia
    grafia: boiėscă
  grafia implicită: boiėscă

gingiea
  lema gingiea, DEX-MDA-DOOM: https://dexonline.ro/definitie/gingiea
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: gingiea (regulile)
    iea: grafia veche iea, scrisă iė: un i și diftongul ia
    grafia: gingiė
  grafia implicită: gingiė

vieață
  nu e în datele dexonline: e un cuvânt necunoscut
    silabisirea, din reguli: vieață
    iea: grafia veche iea, scrisă iė: un i și diftongul ia
    grafia: viėță

hygiea
  lema hygiea: https://dexonline.ro/definitie/hygiea
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: hygiea (regulile)
    iea: păstrat așa, de `invechite.yaml: iea_pastrate`
    grafia: hygiea
  grafia implicită: hygiea

bombeurile
  lema bombeu: https://dexonline.ro/definitie/bombeu
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: bombeu (regulile)
    grafia: bombeurile
  grafia implicită: bombeurile
  cu comutatorul -eẹ/aẹ/oẹ: bombeẹle

andreei
  nu e în datele dexonline, dar e în baza de date: genitivul sau pluralul unui nume din ee.yaml: nume
    silabisirea, din reguli: andre-ei
    grafia: andreẹi
  grafia implicită: andreei
  cu comutatorul -eẹ/aẹ/oẹ: andreẹi

casieresei
  lema casiereasă, DEX-MDA-DOOM: https://dexonline.ro/definitie/casiereasă
    formă dată de `paradigme.yaml:{paradigm}`, după forma boieresei a modelului boiereasă: dexonline dă lema fără paradigmă
    silabisirea din dexonline: —
    pronunția din DEX '98/'96: —
    silabisirea lemei: casi-ereasă (regulile)
      ie: hiat, de `{pasi.yaml:ie după altă consoană}` „ie după altă consoană”
      ea: diftong, de `{pasi.yaml:restul}` „restul”
    forma casieresei, din lemă:
      ie: hiat, în prefixul comun cu lema: ca perechea ie a lemei, de `{pasi.yaml:ie după altă consoană}` „ie după altă consoană”
    grafia: casieresei
  grafia implicită: casieresei

traiană
  nume latin, lăsat cum e: începe cu „traian”, din `neconvertite.yaml: nume_latine`

gordianus
  nume latin, lăsat cum e: are majusculă și se termină în -us

"
        .replace("{paradigm}", &PARADIGM_LINES[0].to_string())
        .replace("{miază}", &line("miază"))
        .replace("{piei}", &line("piei"))
        .replace("{alinea}", &OBSOLETE_LINES[0].to_string());
        assert_eq!(text, crate::report::with_lines(&expected));
    }
}
