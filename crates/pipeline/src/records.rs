//! The build's input: inflected-form records and the words the prefix rule may
//! find, from dexonline in MariaDB or MySQL, or from text files, which `export`
//! writes from the server. `export` also writes the pronunciation notes of DEX '98 and DEX '96,
//! for the report of the rules and the explanation of a word (`notes_from_text` reads them).
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use grafia_concisa::build::{Record, Stats, Tables, build, known};
use grafia_concisa::rules::normalize;
use mysql::prelude::Queryable;
use mysql::{Conn, OptsBuilder, Value, from_value_opt};

use crate::Server;

// One row per inflected form with nine columns:
//   form ('ideea'), lemma ('idee'), the lemma's dexonline hyphenation
//   (complete, partial such as '-li-e', or ''), number ('S' or 'P'),
//   'V' if the lemma is a verb, else '',
//   'D' if the lexeme is DEX-MDA-DOOM, else '': it has an active definition of its own
//   (headword = the lexeme, not just mentioned in another word's definition: acneie
//   under coș) from a source named MDA*, DEX*, NODEX* or DOOM* (MDA2, DEX '09, NODEX,
//   DOOM 3; not 'dexonline'),
//   'F' if the lexeme is lowercase and of model F, T or IL (a feminine noun or
//   unclassified), else '': a lemma in -iare is then a long infinitive (apreciare),
//   'I' + the form's inflection and variant ('I52.0'), which pair the forms of an obsolete
//   lemma with those of its current lemma (rules::OBSOLETE: alineează -> aliniază),
//   'M' if the lexeme is of model M or A (a masculine noun or an adjective), else '': a lemma
//   in -eu is then the masculine of its -ee feminine for the -ee rule (zee <- zeu).
// Partial and missing hyphenations are completed by rules::syllabify.
// The order is fixed, since the first record wins a tie (the spec's priority list):
// the oldest lexeme first, then its oldest form.
const SOURCE_QUERY: &str = "
SELECT f.formNoAccent, l.formNoAccent, IFNULL(l.hyphenations, ''), IF(i.number = 2, 'P', 'S'),
       IF(l.modelType IN ('V', 'VT'), 'V', ''), IF(dex.lexemeId IS NULL, '', 'D'),
       IF(l.modelType IN ('F', 'T', 'IL') AND l.formNoAccent COLLATE utf8mb4_bin REGEXP '^[a-zăâîșț]',
          'F', ''),
       CONCAT('I', f.inflectionId, '.', f.variant), IF(l.modelType IN ('M', 'A'), 'M', '')
FROM InflectedForm f
JOIN Lexeme l ON l.id = f.lexemeId
JOIN Inflection i ON i.id = f.inflectionId
LEFT JOIN (
    SELECT DISTINCT el.lexemeId
    FROM EntryLexeme el
    JOIN Lexeme dl ON dl.id = el.lexemeId
    JOIN EntryDefinition ed ON ed.entryId = el.entryId
    JOIN Definition d ON d.id = ed.definitionId AND d.status = 0 AND d.lexicon = dl.formNoAccent
    JOIN Source s ON s.id = d.sourceId
    WHERE s.shortName COLLATE utf8mb4_bin REGEXP '^(MDA|DEX|NODEX|DOOM)'
) dex ON dex.lexemeId = l.id
WHERE f.formNoAccent REGEXP '^[a-zăâîșț]+$'
ORDER BY l.id, f.id
";

// The frequent words, for the prefix step: every form of a common (lowercase), frequent lexeme.
// The rare ones, like 'agră' (ne-agră), come from the records.
const KNOWN_QUERY: &str = "
SELECT DISTINCT f.formNoAccent
FROM InflectedForm f
JOIN Lexeme l ON l.id = f.lexemeId
WHERE l.formNoAccent COLLATE utf8mb4_bin REGEXP '^[a-zăâîșț]' AND l.frequency >= 0.9
";

// The definitions of DEX '98 and DEX '96 with a pronunciation note ([#Pr.#: $la-u-re-at$]), active,
// by their headword: DEX '98 first, then in the order they were added.
const PRONUNCIATION_QUERY: &str = "
SELECT d.lexicon, d.internalRep
FROM Definition d
JOIN Source s ON s.id = d.sourceId
WHERE s.shortName IN ('DEX ''98', 'DEX ''96') AND d.status = 0 AND d.internalRep LIKE '%[#Pr.#:%'
ORDER BY s.shortName = 'DEX ''96', d.id
";

// The date of the data: the day (UTC) of dexonline's latest change to a lexeme or a definition.
const DATE_QUERY: &str = "
SELECT DATE(FROM_UNIXTIME(GREATEST((SELECT MAX(modDate) FROM Lexeme), (SELECT MAX(modDate) FROM Definition))))
";

/// The records of a text file (see `build --help`).
pub fn from_text(text: &str) -> Result<impl Iterator<Item = Record> + '_> {
    let records = || {
        text.lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|(i, line)| (i + 1, line.split('\t').collect::<Vec<_>>()))
    };
    if let Some((n, _)) = records().find(|(_, fields)| matches!(fields.len(), 2 | 3)) {
        bail!("line {n}: a record has one field (a syllabified headword) or at least four");
    }
    Ok(records().map(|(_, fields)| Record::new(&fields)))
}

/// The known words of a text file, one per line; empty lines and # comments are skipped.
pub fn known_from_text(text: &str) -> HashSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|word| !word.is_empty() && !word.starts_with('#'))
        .map(normalize)
        .collect()
}

/// The pronunciation notes of `dex-pronuntie.tsv`, one `headword<TAB>note` per line, by the
/// normalized headword; the first note of a headword counts.
pub fn notes_from_text(text: &str) -> Result<HashMap<String, String>> {
    let mut notes = HashMap::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let Some((headword, note)) = line.split_once('\t').filter(|(_, note)| !note.contains('\t')) else {
            bail!("not headword<TAB>note: {line:?}");
        };
        notes.entry(normalize(headword)).or_insert_with(|| note.to_string());
    }
    Ok(notes)
}

fn connect(server: &Server) -> Result<Conn> {
    let opts = OptsBuilder::new()
        .ip_or_hostname(Some(&server.host))
        .tcp_port(server.port)
        .user(Some(&server.user))
        .pass(Some(&server.password).filter(|p| !p.is_empty()))
        .db_name(Some(&server.database))
        .prefer_socket(false)
        .init(vec!["SET NAMES utf8mb4", "SET time_zone = '+00:00'"]);
    Conn::new(opts).with_context(|| format!("connecting to {}:{}", server.host, server.port))
}

fn known_words(conn: &mut Conn) -> Result<HashSet<String>> {
    conn.query_iter(KNOWN_QUERY)?
        .map(|row| Ok(normalize(&field(row?.unwrap().swap_remove(0))?)))
        .collect()
}

/// The records, one per row of SOURCE_QUERY, in its order.
fn records(conn: &mut Conn) -> Result<impl Iterator<Item = Result<Record>> + '_> {
    Ok(conn.query_iter(SOURCE_QUERY)?.map(|row| {
        let fields = row?.unwrap().into_iter().map(field).collect::<Result<_>>()?;
        Ok(Record(fields))
    }))
}

/// The date of the data (DATE_QUERY), empty if the tables are empty.
fn date(conn: &mut Conn) -> Result<String> {
    let date: Option<Option<String>> = conn.query_first(DATE_QUERY)?;
    Ok(date.flatten().unwrap_or_default())
}

/// Builds the tables from dexonline on the server; also returns the date of its data.
pub fn build_from_mysql(server: &Server) -> Result<(Tables, Stats, String)> {
    let mut conn = connect(server)?;
    let date = date(&mut conn)?;
    let frequent = known_words(&mut conn)?;
    // the records are streamed, into the known words, then into the build; the first error stops them
    let mut failed = None;
    let known = {
        let records = records(&mut conn)?.map_while(|record| record.map_err(|e| failed = Some(e)).ok());
        known(frequent, records)
    };
    let records = records(&mut conn)?.map_while(|record| record.map_err(|e| failed = Some(e)).ok());
    let (tables, stats) = build(records, &known);
    match failed {
        Some(e) => Err(e.context("reading the records")),
        None => Ok((tables, stats, date)),
    }
}

/// The pronunciation note of a definition, as dexonline writes it: the `$…$` that opens the first
/// `[#Pr.#:` (none if something else does), up to its first `.`, `;`, `,`, `(` or space (`[#Pr.#: $-gre-u-.$ - #Prez. ind.# …]`:
/// `-gre-u-`). A note may transcribe the pronunciation of a foreign word (*bleu*: `blö`): the
/// report will ignore it, since it doesn't fit the word's letters.
pub fn pronunciation(definition: &str) -> Option<String> {
    let (_, after) = definition.split_once("[#Pr.#:")?;
    let after = after.trim_start().strip_prefix('$')?;
    let (note, _) = after.split_once('$')?;
    let note = note.split(['.', ';', ',', '(', ' ']).next().unwrap_or_default();
    (!note.is_empty()).then(|| note.to_string())
}

/// The note of each headword, from (headword, definition) in the order of PRONUNCIATION_QUERY:
/// the first definition with a note gives it.
pub fn pronunciations(definitions: impl IntoIterator<Item = (String, String)>) -> BTreeMap<String, String> {
    let mut notes = BTreeMap::new();
    for (headword, definition) in definitions {
        if let Some(note) = pronunciation(&definition) {
            notes.entry(headword).or_insert(note);
        }
    }
    notes
}

/// Writes dexonline's records, known words and the date of its data from the server
/// into `dir`: `records.tsv`, `known.txt` and `date.txt`, in the formats of `build --text`,
/// `--known` and `--date`; and `dex-pronuntie.tsv`, the pronunciation note of each headword of
/// DEX '98 and DEX '96, one `headword<TAB>note` per line. Returns the number of records and of
/// notes, and the date.
pub fn export_from_mysql(server: &Server, dir: &Path) -> Result<(usize, usize, String)> {
    let mut conn = connect(server)?;
    let date = date(&mut conn)?;
    let mut known: Vec<String> = known_words(&mut conn)?.into_iter().collect();
    known.sort();
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join("records.tsv");
    let mut out = BufWriter::new(File::create(&path).with_context(|| format!("writing {}", path.display()))?);
    let mut n = 0;
    for record in records(&mut conn)? {
        out.write_all(text_line(&record?)?.as_bytes())?;
        n += 1;
    }
    out.flush()?;
    let known: String = known.iter().map(|word| format!("{word}\n")).collect();
    fs::write(dir.join("known.txt"), known).with_context(|| format!("writing {}", dir.display()))?;
    fs::write(dir.join("date.txt"), format!("{date}\n")).with_context(|| format!("writing {}", dir.display()))?;
    let definitions: Vec<(String, String)> = conn
        .query_iter(PRONUNCIATION_QUERY)?
        .map(|row| {
            let mut fields = row?.unwrap().into_iter();
            let mut next = || field(fields.next().unwrap_or(Value::NULL));
            Ok((next()?, next()?))
        })
        .collect::<Result<_>>()?;
    let notes = pronunciations(definitions);
    let mut text = String::new();
    for (headword, note) in &notes {
        text += &text_line(&Record::new(&[headword, note]))?;
    }
    fs::write(dir.join("dex-pronuntie.tsv"), text).with_context(|| format!("writing {}", dir.display()))?;
    Ok((n, notes.len(), date))
}

/// The date of a text file that `export` wrote: YYYY-MM-DD, or empty.
pub fn date_from_text(text: &str) -> Result<String> {
    let date = text.trim();
    let valid = date.len() == 10
        && (date.bytes().enumerate()).all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if !date.is_empty() && !valid {
        bail!("not a date (YYYY-MM-DD): {date:?}");
    }
    Ok(date.to_string())
}

/// A record as a line of a text file (see `from_text`).
fn text_line(Record(fields): &Record) -> Result<String> {
    if let Some(field) = fields.iter().find(|f| f.contains(['\t', '\n', '\r'])) {
        bail!("a field holds a tab or a line break: {field:?}");
    }
    Ok(fields.join("\t") + "\n")
}

/// A column's text; NULL reads as ''.
fn field(value: Value) -> Result<String> {
    Ok(match value {
        Value::NULL => String::new(),
        value => from_value_opt(value)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_records() {
        let records: Vec<Record> = from_text("soa-re\n\n# a comment\nideea\tidee\ti-de-e\tS\tD\n")
            .unwrap()
            .collect();
        assert_eq!(
            records,
            [
                Record::new(&["soa-re"]),
                Record::new(&["ideea", "idee", "i-de-e", "S", "D"])
            ]
        );
        let error = from_text("soa-re\nideea\tidee\ti-de-e\n").err().unwrap();
        assert_eq!(
            error.to_string(),
            "line 2: a record has one field (a syllabified headword) or at least four"
        );
        let known = known_from_text(" Abilitat \n\n# a comment\n");
        assert_eq!(known, HashSet::from(["abilitat".to_string()]));
        assert_eq!(date_from_text("2026-11-11\n").unwrap(), "2026-11-11");
        assert_eq!(date_from_text("\n").unwrap(), "");
        for bad in ["2026-11-1", "2026/11/11", "2026-11-1x", "2026-11-ăă"] {
            assert!(date_from_text(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn pronunciation_notes() {
        // (a definition, its note)
        let cases = [
            (
                "@LAURE'AT,@ ... [#Pr.#: $la-u-re-at$] - Din #fr.# @lauréat@.",
                Some("la-u-re-at"),
            ),
            ("... [#Pr.#: $-gre-u-.$ - #Prez. ind.# și: $îngr'eui$]", Some("-gre-u-")),
            ("... [#Pr.#: $ba-ie-. -$ #Pl.# și: $baieri.$]", Some("ba-ie-")),
            ("... [#Pr.#: $chiz-;$ Sil.: $chi-ze-$]", Some("chiz-")),
            ("... [#Pr.#:$a-u-$]", Some("a-u-")),
            ("... [#Pr.#: $blö$]", Some("blö")),
            ("... [#Pr.#: $checi-ch'en)$]", Some("checi-ch'en)")),
            ("... [#Pr.#: $(fi-)$]", None),
            ("... [#Pr.#: #fr.#]", None),
            ("@FIER,@ $fiare,$ #s. n.#", None),
        ];
        for (definition, note) in cases {
            assert_eq!(pronunciation(definition).as_deref(), note, "{definition}");
        }
        // the first note of each headword: DEX '98's, as the query gives it first
        let notes = pronunciations([
            ("radia".to_string(), "[#Pr.#: $-di-a$]".to_string()),
            ("fier".to_string(), "@FIER,@".to_string()),
            ("radia".to_string(), "[#Pr.#: $di-a$]".to_string()),
            ("fiestă".to_string(), "[#Pr.#: $fi-es-$]".to_string()),
        ]);
        let notes: Vec<(&str, &str)> = notes.iter().map(|(h, n)| (h.as_str(), n.as_str())).collect();
        assert_eq!(notes, [("fiestă", "fi-es-"), ("radia", "-di-a")]);

        // dex-pronuntie.tsv, read back: by the normalized headword, the first note of each
        let notes = notes_from_text("fiestă\tfi-es-\nRadia\t-di-a\n\nradia\tdi-a\nbleu\tblö\n").unwrap();
        let mut notes: Vec<(&str, &str)> = notes.iter().map(|(h, n)| (h.as_str(), n.as_str())).collect();
        notes.sort();
        assert_eq!(notes, [("bleu", "blö"), ("fiestă", "fi-es-"), ("radia", "-di-a")]);
        for bad in ["fiestă\n", "fiestă\tfi-es-\tx\n"] {
            assert!(notes_from_text(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn exported_records() {
        // as SOURCE_QUERY gives them: nine fields, some empty
        let records = [
            Record::new(&["ideea", "idee", "i-de-e", "S", "", "D", "", "I13.0", ""]),
            Record::new(&["zeii", "zeu", "", "P", "", "D", "", "I37.0", "M"]),
        ];
        let text: String = records.iter().map(|r| text_line(r).unwrap()).collect();
        assert_eq!(
            text,
            "ideea\tidee\ti-de-e\tS\t\tD\t\tI13.0\t\nzeii\tzeu\t\tP\t\tD\t\tI37.0\tM\n"
        );
        assert_eq!(from_text(&text).unwrap().collect::<Vec<_>>(), records);
        assert!(text_line(&Record::new(&["a\tb", "a", "", "S"])).is_err());
    }
}
