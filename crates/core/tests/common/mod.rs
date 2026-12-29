//! What the test files share: the words the prefix step may find.
use grafia_concisa::rules::Known;

pub fn known() -> Known {
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect();
    Known {
        frequent: words(KNOWN),
        all: words(&[KNOWN, RARE].concat()),
    }
}

// The frequent words (the pipeline passes dexonline's).
const KNOWN: &[&str] = &[
    "abilitat",
    "oxidant",
    "organic",
    "analiză",
    "am",
    "ace",
    "are",
    "acurat",
    "curat",
    "aviz",
    "activ",
    "astă",
    "abonat",
    "actualitate",
    "egiptean",
    "aerian",
    "anual",
    "agent",
    "agregat",
    "afix",
    "acumulat",
    "aristotelic",
    "aliniament",
    "amfibie",
    "alimentar",
    "acustic",
    "istorie",
    "afectiv",
    "analitic",
    "autograf",
    "încălzi",
    "ncălzi", // in dexonline's known words too: pre + încălzi is no prea + ncălzi
];

// The words that are in dexonline, but not frequent.
const RARE: &[&str] = &["abordabil", "avenit", "andră"];
