//! Names of files. Pure.

use crate::batch::ValueError;
use crate::relative_path::{RelativePath, RelativePathBuf};
use crate::runs::AttemptId;
use crate::value::{ChangeSetId, FileWriterId};

/// The folder with a folder for each attempt.
pub(super) const ATTEMPTS: &str = "attempts";
/// The folder with a folder for each change set.
pub(super) const CHANGE_SETS: &str = "manual";

/// Checks the name of a new file, which can be inside folders. It must be one that every system can
/// hold (ADR 0020).
pub(super) fn check_new_name(name: &str) -> Result<RelativePath<'_>, ValueError> {
    let path = RelativePath::new(name)?;
    for part in name.split('/') {
        let refuse = |problem: &str| {
            Err(ValueError::new(format!(
                "Windows cannot hold a file named '{}': {problem}",
                name.escape_debug()
            )))
        };
        if let Some(refused) = part
            .chars()
            .find(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return refuse(&format!("it contains '{}'", refused.escape_debug()));
        }
        if part.ends_with(['.', ' ']) {
            return refuse("a name cannot end in a dot or a space");
        }
        if is_reserved(part) {
            return refuse(&format!("'{part}' is reserved"));
        }
    }
    Ok(path)
}

/// Whether Windows takes `part` for a device. An extension does not change that.
fn is_reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    let stem = stem.to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let number = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    let mut number = number.unwrap_or_default().chars();
    matches!(
        (number.next(), number.next()),
        (Some('0'..='9' | '¹' | '²' | '³'), None)
    )
}

/// Returns the path on disk of the file that was written at `index` with this path: `pages/1.png` is
/// at `pages/0_1.png`.
pub(super) fn path_on_disk(path: RelativePath<'_>, index: u32) -> String {
    match path.as_str().rsplit_once('/') {
        Some((folders, name)) => format!("{folders}/{index}_{name}"),
        None => format!("{index}_{path}"),
    }
}

/// Returns the index in the name of a file on disk, and the rest of the name.
pub(super) fn split_name(name: &str) -> Option<(u32, &str)> {
    let (index, name) = name.split_once('_')?;
    Some((parse_number(index)?, name))
}

/// Parses a number that is written exactly like the engine writes it.
pub(super) fn parse_number<T: std::str::FromStr + ToString>(text: &str) -> Option<T> {
    text.parse()
        .ok()
        .filter(|number: &T| number.to_string() == text)
}

pub(super) fn folder_of(writer: FileWriterId) -> (&'static str, i64) {
    match writer {
        FileWriterId::Attempt(attempt) => (ATTEMPTS, attempt.0),
        FileWriterId::ChangeSet(change_set) => (CHANGE_SETS, change_set.0),
    }
}

/// Which written file a path on disk belongs to.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct WrittenPath {
    pub(crate) by: FileWriterId,
    pub(crate) index: u32,
    pub(crate) path: RelativePathBuf,
}

/// Parses the path of a written file, relative to the files folder.
pub(crate) fn parse_written_path(path: &str) -> Option<WrittenPath> {
    let mut parts = path.splitn(3, '/');
    let (folder, id, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let id = parse_number(id)?;
    let by = match folder {
        ATTEMPTS => FileWriterId::Attempt(AttemptId(id)),
        CHANGE_SETS => FileWriterId::ChangeSet(ChangeSetId(id)),
        _ => return None,
    };
    let (index, path) = if let Some((folders, name)) = rest.rsplit_once('/') {
        let (index, name) = split_name(name)?;
        (index, format!("{folders}/{name}"))
    } else {
        let (index, name) = split_name(rest)?;
        (index, name.to_owned())
    };
    let path = RelativePathBuf::new(path).ok()?;
    Some(WrittenPath { by, index, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_some_system_cannot_hold_are_refused() {
        for name in [
            "",
            "/a",
            "a/",
            "a//b",
            "../a",
            "a/./b",
            "a\\b",
            "C:a",
            "a:b",
            "a?",
            "a*",
            "<a",
            "a|b",
            "\"a\"",
            "a\0",
            "a\n",
            "a.",
            "a ",
            "a./b",
            "a /b",
            "con",
            "NUL.txt",
            "nul .txt",
            "a/COM1",
            "lpt¹.png",
        ] {
            assert!(check_new_name(name).is_err(), "{name:?}");
        }
        for name in [
            "1.png",
            "pages/1.png",
            "Popescu Ion.pdf",
            ".hidden",
            "a..b",
            "COM",
            "COM10",
            "console",
            "știință/тест.zip",
        ] {
            assert!(check_new_name(name).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn the_index_is_in_the_name_on_disk_only() {
        assert_eq!(
            path_on_disk(RelativePath::of_checked("1.png"), 0),
            "0_1.png"
        );
        assert_eq!(
            path_on_disk(RelativePath::of_checked("pages/a_1.png"), 12),
            "pages/12_a_1.png"
        );
        assert_eq!(
            parse_written_path("attempts/8123/pages/12_a_1.png"),
            Some(WrittenPath {
                by: FileWriterId::Attempt(AttemptId(8123)),
                index: 12,
                path: RelativePath::of_checked("pages/a_1.png").to_buf(),
            })
        );
        assert_eq!(
            parse_written_path("manual/7/0_a"),
            Some(WrittenPath {
                by: FileWriterId::ChangeSet(ChangeSetId(7)),
                index: 0,
                path: RelativePath::of_checked("a").to_buf(),
            })
        );
        for other in [
            "attempts/8123",
            "attempts/08/0_a",
            "attempts/x/0_a",
            "attempts/8/a",
            "attempts/8/+1_a",
            "locks/8/0_a",
        ] {
            assert_eq!(parse_written_path(other), None, "{other}");
        }
    }
}
