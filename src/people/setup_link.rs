//! The one-time setup link (ADR-58 decisions 1 and 16).
//!
//! Two files in the state folder can hold one. The server writes
//! `setup-link.txt` when it starts and nobody has set the instance up. The
//! command writes `setup-link-fresh.txt`, never the server's file, so the two
//! programs cannot undo each other's work. While the command's link works, it is
//! the one that counts, which is how a fresh link ends the one before it.
//!
//! The file holds the link itself, readable: whoever runs the server has to
//! read it there (ADR-61 decision 2).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::files::{PEOPLE_FILE, read_time, replace, written_time};

pub const FIRST_FILE: &str = "setup-link.txt";
pub const FRESH_FILE: &str = "setup-link-fresh.txt";

pub const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// The page of the web app the link opens. The code sits behind the `#`, a
/// part of an address the browser keeps to itself, so it reaches no proxy's
/// log and no server's.
const PAGE: &str = "/setup#";

const ENDS_LINE: &str = "# It works once, until ";

/// A link as a file holds it.
struct Written {
    code: String,
    ends: SystemTime,
}

/// Make a link that starts with `address`, put it in `file`, and return it.
pub fn write(
    state_dir: &Path,
    file: &str,
    address: &str,
    now: SystemTime,
) -> Result<String, String> {
    let link = format!("{address}{PAGE}{}", super::fingerprint::new_code()?);
    let contents = format!(
        "# Open this link in a browser to set up Hatchdoor. Whoever does becomes its first admin.\n\
         # If you open Hatchdoor at another address, put that address in place of {address}\n\
         {ENDS_LINE}{}\n\
         {link}\n",
        written_time(now + LIFETIME)
    );
    // The command can run as `root` beside a server that runs as someone else,
    // and that server has to be able to read the file.
    let server = state_dir.join(PEOPLE_FILE);
    replace(&state_dir.join(file), contents.as_bytes(), Some(&server))?;
    Ok(link)
}

/// The file holding the link that works at `now`, if there is one.
pub fn live_file(state_dir: &Path, now: SystemTime) -> Option<PathBuf> {
    live(state_dir, now).map(|(path, _)| path)
}

/// The code of the link that works at `now`.
pub fn live_code(state_dir: &Path, now: SystemTime) -> Option<String> {
    live(state_dir, now).map(|(_, written)| written.code)
}

/// Whether `code` is the one in the link that works at `now`.
pub fn is_live(state_dir: &Path, code: &str, now: SystemTime) -> bool {
    live(state_dir, now).is_some_and(|(_, written)| {
        crate::auth::constant_time_eq(code.as_bytes(), written.code.as_bytes())
    })
}

/// Remove every link. Once a person exists none works anyway, so a file that
/// will not go is only worth a warning.
pub fn end_all(state_dir: &Path) {
    for file in [FIRST_FILE, FRESH_FILE] {
        let path = state_dir.join(file);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                "The setup is finished and its link no longer works, but its file '{}' could not be removed: {error}",
                path.display()
            );
        }
    }
}

/// The command's file is asked first. One that cannot be read holds no link
/// that works, so it does not stand in the way of the other.
fn live(state_dir: &Path, now: SystemTime) -> Option<(PathBuf, Written)> {
    [FRESH_FILE, FIRST_FILE].into_iter().find_map(|file| {
        let path = state_dir.join(file);
        let contents = std::fs::read_to_string(&path)
            .inspect_err(|error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        "Could not read the setup link in '{}': {error}",
                        path.display()
                    );
                }
            })
            .ok()?;
        let written = parse(&contents).filter(|written| now <= written.ends)?;
        Some((path, written))
    })
}

fn parse(contents: &str) -> Option<Written> {
    let ends = contents
        .lines()
        .find_map(|line| line.strip_prefix(ENDS_LINE))
        .and_then(read_time)?;
    let code = contents
        .lines()
        .find(|line| !line.starts_with('#'))?
        .split_once(PAGE)?
        .1
        .trim();
    (!code.is_empty()).then(|| Written {
        code: code.to_string(),
        ends,
    })
}
