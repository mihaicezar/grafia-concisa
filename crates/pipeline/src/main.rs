//! grafia-pipeline: builds the data file `grafia.dat` from dexonline.
//!
//! Run from the repository root (the defaults are under `data/`):
//!   cargo run --release -p grafia-pipeline -- load --download --client mariadb --port 3307
//!   cargo run --release -p grafia-pipeline -- build --mysql --port 3307
//!   cargo run --release -p grafia-pipeline -- build --export DIR
//!   cargo run --release -p grafia-pipeline -- build --text records.tsv [--known known.txt] [--date date.txt]
//!   cargo run --release -p grafia-pipeline -- check --export DIR
//!   cargo run --release -p grafia-pipeline -- export --port 3307
//!   cargo run --release -p grafia-pipeline -- report --export DIR [--out data/raport.md]
//!   cargo run --release -p grafia-pipeline -- explain --export DIR WORD…
//!   cargo run --release -p grafia-pipeline -- seed
//!
//! `cargo xtask data` runs build on the pinned export, `cargo xtask reguli` check, and `cargo xtask
//! report` and `cargo xtask explain WORD…` report and explain.
mod check;
mod explain;
mod load;
mod records;
mod report;
mod seed;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser};
use grafia_concisa::build::{Stats, Tables, build};
use grafia_concisa::rules::Known;
use grafia_concisa::{RULES_HASH, datafile};
use grafia_reguli::Level;

#[derive(Parser)]
#[command(version, about = "Builds the grafia concisă data file from dexonline.")]
enum Command {
    /// Load dexonline's database dump into a local MariaDB or MySQL server
    Load(load::LoadArgs),
    /// Build the data file from an export of dexonline, after the data checks of the rule files (it
    /// stops on an error), or, with no checks, from dexonline in MariaDB or MySQL or from records in a text file
    Build(BuildArgs),
    /// The data checks of the rule files of reguli/, in Romanian, on an export of dexonline:
    /// the reper_dex of the tables and the steps, and the lemmas of the lists; it writes no file
    Check {
        /// The export: records.tsv, known.txt and dex-pronuntie.tsv
        #[arg(long, value_name = "DIR")]
        export: PathBuf,
    },
    /// Write dexonline's records from MariaDB or MySQL as text files, for build --text and the snapshot example,
    /// and the pronunciation notes of DEX '98 and DEX '96, for the report
    Export {
        #[command(flatten)]
        server: Server,
        /// The directory for records.tsv, known.txt, date.txt and dex-pronuntie.tsv
        #[arg(long, default_value = "data")]
        out: PathBuf,
    },
    /// Write the report of the fallback rules, in Romanian: what each step and each entry of a
    /// table decides, and how the rules alone compare with dexonline and with DEX '98/'96's notes
    Report {
        /// The export: records.tsv, known.txt, date.txt and dex-pronuntie.tsv
        #[arg(long, value_name = "DIR")]
        export: PathBuf,
        #[arg(long, default_value = "data/raport.md")]
        out: PathBuf,
    },
    /// Explain, in Romanian, what gives each word its spelling: its records, the source of each
    /// cut, and the derivation of the form from its lemma
    Explain {
        /// The export: records.tsv, known.txt and dex-pronuntie.tsv
        #[arg(long, value_name = "DIR")]
        export: PathBuf,
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Build a small development data file, without MariaDB
    Seed {
        #[arg(long, default_value = "data/grafia.dat")]
        out: PathBuf,
    },
}

/// The MariaDB or MySQL server holding dexonline.
#[derive(Args)]
struct Server {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 3306)]
    port: u16,
    #[arg(long, default_value = "root")]
    user: String,
    #[arg(long, default_value = "")]
    password: String,
    #[arg(long, default_value = "dexonline")]
    database: String,
}

#[derive(Args)]
#[group(id = "source", required = true, multiple = false, args = ["export", "mysql", "text"])]
struct BuildArgs {
    /// Read the export: records.tsv, known.txt, date.txt and dex-pronuntie.tsv; the data checks
    /// of the rule files run first
    #[arg(long, value_name = "DIR")]
    export: Option<PathBuf>,
    /// Read dexonline from the server
    #[arg(long)]
    mysql: bool,
    /// Read the records from FILE, one per line, tab-separated: form, lemma, the lemma's
    /// hyphenation (complete, partial or empty), number (S/P), then optional flags in any
    /// order: V (a verb), D (DEX-MDA-DOOM), F (a lowercase feminine noun or unclassified),
    /// I and the inflection and variant (I52.0: pairs the forms of an obsolete lemma),
    /// M (a masculine noun or an adjective: zeu, the masculine of zee).
    /// A line with one column is a syllabified headword; empty lines and # comments are skipped.
    #[arg(long, value_name = "FILE")]
    text: Option<PathBuf>,
    /// With --text: the frequent words, one per line, for the prefix step
    #[arg(long, value_name = "FILE", requires = "text")]
    known: Option<PathBuf>,
    /// With --text: the date of the data (YYYY-MM-DD), which export writes to date.txt
    #[arg(long, value_name = "FILE", requires = "text")]
    date: Option<PathBuf>,
    #[command(flatten)]
    server: Server,
    #[arg(long, default_value = "data/grafia.dat")]
    out: PathBuf,
}

fn main() -> Result<()> {
    match Command::parse() {
        Command::Load(args) => load::load(&args),
        Command::Build(args) => {
            if let Some(export) = &args.export {
                let records = read(&export.join("records.tsv"))?;
                let known = known(&read(&export.join("known.txt"))?, &records)?;
                let date = records::date_from_text(&read(&export.join("date.txt"))?)?;
                let messages = data_checks(&records, &known, &notes(export)?)?;
                let errors: Vec<_> = messages.into_iter().filter(|m| m.level == Level::Error).collect();
                ensure!(
                    grafia_reguli::print(&errors, "reguli"),
                    "the data checks of reguli/ failed"
                );
                let (tables, stats) = build(records::from_text(&records)?, &known);
                return write(&args.out, &tables, &stats, &date);
            }
            let (tables, stats, date) = match &args.text {
                Some(path) => {
                    let text = read(path)?;
                    let frequent = match &args.known {
                        Some(path) => read(path)?,
                        None => String::new(),
                    };
                    let known = known(&frequent, &text)?;
                    let date = match &args.date {
                        Some(path) => {
                            records::date_from_text(&read(path)?).with_context(|| path.display().to_string())?
                        }
                        None => String::new(),
                    };
                    let (tables, stats) = build(records::from_text(&text)?, &known);
                    (tables, stats, date)
                }
                None => records::build_from_mysql(&args.server)?,
            };
            write(&args.out, &tables, &stats, &date)
        }
        Command::Export { server, out } => {
            let (n, notes, date) = records::export_from_mysql(&server, &out)?;
            println!(
                "{}: records.tsv ({n} records), known.txt, date.txt ({date}), dex-pronuntie.tsv ({notes} notes)",
                out.display()
            );
            Ok(())
        }
        Command::Check { export } => {
            let records = read(&export.join("records.tsv"))?;
            let known = known(&read(&export.join("known.txt"))?, &records)?;
            let messages = data_checks(&records, &known, &notes(&export)?)?;
            ensure!(
                grafia_reguli::print(&messages, "reguli"),
                "the data checks of reguli/ failed"
            );
            Ok(())
        }
        Command::Report { export, out } => {
            let records = read(&export.join("records.tsv"))?;
            let known = known(&read(&export.join("known.txt"))?, &records)?;
            let date = records::date_from_text(&read(&export.join("date.txt"))?)?;
            let notes = notes(&export)?;
            let rules = rules()?;
            // cited keys its words by the indices of the compiled steps and entries
            if let Some(m) = check::built_with(&rules) {
                grafia_reguli::print(&[m], "reguli");
                bail!("reguli/ changed since the pipeline was built");
            }
            let cited = report::cited(&rules);
            let text = report::report(records::from_text(&records)?, &known, &notes, &date, &cited);
            if let Some(dir) = out.parent() {
                fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            }
            fs::write(&out, text).with_context(|| format!("writing {}", out.display()))?;
            println!("{}", out.display());
            Ok(())
        }
        Command::Explain { export, words } => {
            let text = read(&export.join("records.tsv"))?;
            let known = known(&read(&export.join("known.txt"))?, &text)?;
            let records: Vec<_> = records::from_text(&text)?.collect();
            print!("{}", explain::explain(&records, &known, &notes(&export)?, &words));
            Ok(())
        }
        Command::Seed { out } => {
            let (tables, stats) = build(seed::records(), &Known::default());
            write(&out, &tables, &stats, "")
        }
    }
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

/// The pronunciation notes of DEX '98/'96 of an export, which every export since 2026-12 has.
fn notes(export: &Path) -> Result<HashMap<String, String>> {
    let path = export.join("dex-pronuntie.tsv");
    records::notes_from_text(&read(&path)?).with_context(|| path.display().to_string())
}

/// The rules of reguli/, loaded with the line and column of each value; an error with their
/// messages if they don't load (the core's build, which the pipeline's needs, would have stopped).
fn rules() -> Result<grafia_reguli::Rules> {
    let (rules, messages) = grafia_reguli::load(&grafia_reguli::default_dir());
    match rules {
        Some(rules) => Ok(rules),
        None => {
            grafia_reguli::print(&messages, "reguli");
            bail!("reguli/ doesn't load")
        }
    }
}

/// The words of the prefix step: the frequent ones (the text of known.txt), and those of the
/// records (the text of records.tsv).
fn known(frequent: &str, records: &str) -> Result<Known> {
    let frequent = records::known_from_text(frequent);
    Ok(grafia_concisa::build::known(frequent, records::from_text(records)?))
}

/// The data checks of reguli/ on the records of an export (the text of records.tsv), its known
/// words and its notes of DEX '98/'96.
fn data_checks(records: &str, known: &Known, notes: &HashMap<String, String>) -> Result<Vec<grafia_reguli::Message>> {
    let lemmas = check::lemmas(records::from_text(records)?);
    Ok(check::check(&rules()?, &lemmas, known, notes))
}

/// Writes the data file atomically, then prints its size and the build's stats.
fn write(out: &Path, tables: &Tables, stats: &Stats, date: &str) -> Result<()> {
    ensure!(stats["stored"] > 0, "no forms to store: {stats:?}");
    let bytes = datafile::write(tables, date)?;
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = out.with_file_name(format!("{}.tmp", out.file_name().context("no file name")?.display()));
    let written = fs::write(&tmp, &bytes).and_then(|()| fs::rename(&tmp, out));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", out.display()))?;
    let date = if date.is_empty() { "no date" } else { date };
    let size = bytes.len();
    println!(
        "{}: {size} bytes, dexonline data of {date}, rules {RULES_HASH:016x}",
        out.display()
    );
    let stats: Vec<String> = stats.iter().map(|(k, v)| format!("{k} {v}")).collect();
    println!("{}", stats.join(", "));
    Ok(())
}
