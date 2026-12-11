//! `grafia-pipeline check` and `build --export` on a small export, with the rule files of reguli/:
//! the export lacks the lemmas of their reper_dex and of invechite.yaml, so the data checks find
//! errors; check prints them, and build stops on them, writing no data file.
#![allow(clippy::disallowed_methods)] // a test: files and processes
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// An export in a directory of its own: one record, which build would store.
fn export(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    for (file, text) in [
        ("records.tsv", "fier\tfier\tfier\tS\t\tD\n"),
        ("known.txt", ""),
        ("date.txt", "2026-12-08\n"),
        ("dex-pronuntie.tsv", ""),
    ] {
        fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn run(args: &[&std::ffi::OsStr]) -> (Output, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_grafia-pipeline"))
        .args(args)
        .env_remove("GITHUB_ACTIONS")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (output, stdout)
}

#[test]
fn check_reports_errors() {
    let dir = export("cli-check");
    let (output, stdout) = run(&["check".as_ref(), "--export".as_ref(), dir.as_os_str()]);
    assert!(!output.status.success(), "{stdout}");
    assert!(
        stdout.contains(": eroare: reper_dex „laureat”: nu e o lemă din dexonline."),
        "{stdout}"
    );
    assert!(
        stdout.contains(": eroare: „alinia”, lema actuală, nu e o lemă din dexonline"),
        "{stdout}"
    );
    assert!(
        stdout.contains(": avertisment: „fiare” nu e o lemă din dexonline"),
        "{stdout}"
    );
}

#[test]
fn build_stops_on_errors() {
    let dir = export("cli-build");
    let out = dir.join("grafia.dat");
    let (output, stdout) = run(&[
        "build".as_ref(),
        "--export".as_ref(),
        dir.as_os_str(),
        "--out".as_ref(),
        out.as_os_str(),
    ]);
    assert!(!output.status.success(), "{stdout}");
    // its errors only, not the warnings
    assert!(stdout.contains(": eroare: reper_dex „laureat”"), "{stdout}");
    assert!(!stdout.contains("avertisment"), "{stdout}");
    assert!(!out.exists());
}
