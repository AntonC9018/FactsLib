/// A version of SQLite. Newer ones are greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SqliteVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SqliteVersion {
    /// Takes the number that SQLite reports: 3055000 is 3.55.0.
    #[must_use]
    pub const fn from_number(number: i32) -> Self {
        let number = number.unsigned_abs();
        Self {
            major: number / 1_000_000,
            minor: number / 1_000 % 1_000,
            patch: number % 1_000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_split_into_parts() {
        let parts = |number| {
            let version = SqliteVersion::from_number(number);
            (version.major, version.minor, version.patch)
        };
        assert_eq!(parts(3_055_004), (3, 55, 4));
        assert_eq!(parts(3_999_999), (3, 999, 999));
        assert_eq!(parts(i32::MAX), (2_147, 483, 647));
    }
}
