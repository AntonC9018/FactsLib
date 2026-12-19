/// A version of SQLite, packed so that newer ones are greater and each part can be masked out. Bits
/// 20 to 31 are the major version, 10 to 19 the minor one, and 0 to 9 the patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SqliteVersion(u32);

impl SqliteVersion {
    /// Takes the number that SQLite reports: 3055000 is 3.55.0. Every number that fits a C `int`
    /// also fits the packed form.
    #[must_use]
    pub const fn from_number(number: i32) -> Self {
        let number = number.unsigned_abs();
        let major = number / 1_000_000;
        let minor = number / 1_000 % 1_000;
        let patch = number % 1_000;
        Self(major << 20 | minor << 10 | patch)
    }

    #[must_use]
    pub const fn packed(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_do_not_overlap() {
        let parts = |number| {
            let packed = SqliteVersion::from_number(number).packed();
            (packed >> 20, packed >> 10 & 0x3FF, packed & 0x3FF)
        };
        assert_eq!(parts(3_055_004), (3, 55, 4));
        assert_eq!(parts(3_999_999), (3, 999, 999));
        assert_eq!(parts(i32::MAX), (2_147, 483, 647));
    }
}
