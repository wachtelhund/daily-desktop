//! The app is called "Quest!" wherever a person reads its name (v0.9.0,
//! docs/NAMING.md). This test reads the UI sources and fails on a string literal
//! that still calls the app "nod"/"Nod". Allowed: the CLI (`nod <subcommand>`),
//! paths and identifiers (`~/.nod`, `nod-pair`, `Nod.app`). Test code is skipped.

use clap::CommandFactory;
use std::path::{Path, PathBuf};

/// Sources with text a person sees in the app.
fn ui_sources() -> Vec<PathBuf> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = vec![src.join("theme.rs"), src.join("notify.rs")];
    let mut dirs = vec![src.join("ui")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).expect("ui dir").flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("app_name.rs") {
                out.push(p);
            }
        }
    }
    out
}

/// The string literals of `code` (plain "..." literals; enough for this check).
fn literals(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut chars = code.chars().peekable();
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        match (&mut cur, c) {
            (Some(s), '\\') => {
                if let Some(n) = chars.next() {
                    s.push('\\');
                    s.push(n);
                }
            }
            (Some(_), '"') => out.push(cur.take().unwrap_or_default()),
            (Some(s), c) => s.push(c),
            // Skip char literals like '"' and comments.
            (None, '"') if prev != '\'' => cur = Some(String::new()),
            (None, '/') if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
        prev = c;
    }
    out
}

/// "nod"/"Nod" used as the app's name in `s`, if any.
fn names_app(s: &str, subcommands: &[String]) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(at) = s[i..].find(['n', 'N']).map(|k| k + i) {
        i = at + 1;
        let word = s.get(at..at + 3);
        if !matches!(word, Some("nod" | "Nod")) {
            continue;
        }
        let before = at.checked_sub(1).map(|k| b[k] as char);
        let after = b.get(at + 3).map(|&c| c as char);
        let ident =
            |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "_-/`~#$".contains(c));
        // A dot joins only when a word follows (Nod.app, ~/.nod), not at a sentence end.
        let dotted_after =
            after == Some('.') && b.get(at + 4).is_some_and(u8::is_ascii_alphanumeric);
        if ident(before) || before == Some('.') || ident(after) || dotted_after {
            continue; // part of a word, path or identifier: nodes, ~/.nod, nod-pair, Nod.app
        }
        // The CLI: `nod <subcommand>` (also `nod --json …`).
        let rest = s[at + 3..].trim_start();
        let next: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '-')
            .collect();
        if after == Some(' ') && (next.starts_with("--") || subcommands.contains(&next)) {
            continue;
        }
        return true;
    }
    false
}

fn subcommands() -> Vec<String> {
    crate::cli::Cli::command()
        .get_subcommands()
        .map(|c| c.get_name().to_owned())
        .collect()
}

#[test]
fn no_ui_text_calls_the_app_nod() {
    let subs = subcommands();
    let mut bad = Vec::new();
    for p in ui_sources() {
        let code = std::fs::read_to_string(&p).expect("read");
        // Test modules are not shown to anyone.
        let code = code
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or_default();
        for l in literals(code) {
            if names_app(&l, &subs) {
                bad.push(format!(
                    "{}: {l:?}",
                    p.file_name().unwrap_or_default().display()
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "UI text still calls the app nod (use daily_core::APP_NAME): {bad:#?}"
    );
}

#[test]
fn the_check_itself() {
    let subs = subcommands();
    for s in [
        "nod",
        "Nod v0.8.3",
        "Everything Nod has cached",
        "Nod Dark",
        "Restart nod.",
    ] {
        assert!(names_app(s, &subs), "{s}");
    }
    for s in [
        "It pushes them with nod ingest matters.",
        "run nod --json status",
        "Add ~/.nod/agent.json",
        "https://x.invalid/#nod-pair=NODP",
        "Nod.app",
        "`nod status`",
        "nodes and node",
        "Quest! v0.9.0",
    ] {
        assert!(!names_app(s, &subs), "{s}");
    }
    assert_eq!(
        literals(r#"a("x \"nod\" y"); // "Nod""#),
        vec![r#"x \"nod\" y"#]
    );
}
