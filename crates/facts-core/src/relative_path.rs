//! Paths of files inside a folder.

use std::fmt;

use crate::batch::ValueError;

/// A path inside a folder. It has `/` between its parts on every system, and cannot leave the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelativePath<'a>(&'a str);

/// A [`RelativePath`] that owns its text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelativePathBuf(String);

impl<'a> RelativePath<'a> {
    /// Fails if `path` is not a path inside a folder.
    pub fn new(path: &'a str) -> Result<Self, ValueError> {
        check(path)?;
        Ok(Self(path))
    }

    /// `path` must be the text of a [`RelativePath`].
    pub(crate) const fn of_checked(path: &'a str) -> Self {
        Self(path)
    }

    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }

    #[must_use]
    pub fn to_buf(self) -> RelativePathBuf {
        RelativePathBuf(self.0.to_owned())
    }
}

impl RelativePathBuf {
    /// Fails if `path` is not a path inside a folder.
    pub fn new(path: String) -> Result<Self, ValueError> {
        check(&path)?;
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> RelativePath<'_> {
        RelativePath(&self.0)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Returns the same for names that differ only in case.
pub(crate) fn without_case(name: &str) -> String {
    // The lower case of a whole text ends a Greek word with `ς`, but file systems take it for `σ`.
    name.chars()
        .flat_map(char::to_lowercase)
        .map(|character| if character == 'ς' { 'σ' } else { character })
        .collect()
}

impl fmt::Display for RelativePath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl fmt::Display for RelativePathBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_path().fmt(f)
    }
}

fn check(path: &str) -> Result<(), ValueError> {
    let refuse = |problem| Err(ValueError::new(format!("the path '{path}' {problem}")));
    if path.is_empty() {
        return Err(ValueError::new("the path of a file must not be empty"));
    }
    if path.contains('\0') {
        return Err(ValueError::new(
            "the path of a file must not contain NUL bytes",
        ));
    }
    if path.contains('\\') {
        return refuse("must have '/' between its parts, not a backslash");
    }
    if let [first, b':', ..] = path.as_bytes()
        && first.is_ascii_alphabetic()
    {
        return refuse("must not start with a drive");
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return refuse("must be relative, without '.', '..' or empty parts");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_inside_a_folder_are_accepted() {
        for bad in [
            "", "a\0b", "a\\b", "a\\..\\b", "/", "/a", "a/", "a//b", ".", "..", "a/./b", "a/../b",
            "C:foo", "C:/foo", "c:\\bar",
        ] {
            assert!(RelativePath::new(bad).is_err(), "{bad:?}");
            assert!(RelativePathBuf::new(bad.to_owned()).is_err(), "{bad:?}");
        }
        for ok in ["a.txt", "sub/a.txt", "a/.hidden", "a/b..c/d"] {
            assert_eq!(RelativePath::new(ok).unwrap().as_str(), ok);
            assert_eq!(RelativePathBuf::new(ok.to_owned()).unwrap().as_str(), ok);
        }
    }
}
