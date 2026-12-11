//! `cargo run -p grafia-reguli [DIR]`: the loading checks of the rule files in DIR (by default
//! the workspace's `reguli/`). It prints each message, and, with `GITHUB_ACTIONS` set (in CI),
//! also as an annotation, which GitHub shows on that line of the pull request's files. It fails
//! if a message is an error.
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let dir = env::args_os()
        .nth(1)
        .map_or_else(grafia_reguli::default_dir, PathBuf::from);
    let (_, messages) = grafia_reguli::load(&dir);
    if grafia_reguli::print(&messages, &grafia_reguli::shown(&dir)) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use grafia_reguli::count;

    #[test]
    fn romanian_counts() {
        for (n, expected) in [
            (0, "0 erori"),
            (1, "1 eroare"),
            (2, "2 erori"),
            (19, "19 erori"),
            (20, "20 de erori"),
            (99, "99 de erori"),
            (100, "100 de erori"),
            (101, "101 erori"),
            (119, "119 erori"),
            (120, "120 de erori"),
            (1000, "1000 de erori"),
        ] {
            assert_eq!(count(n, "eroare", "erori"), expected);
        }
    }
}
