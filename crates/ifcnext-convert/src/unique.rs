//! Names that must not repeat: columns, activity codes, WBS short names.

use ifcnext::{FxMap, FxSet};

/// The names given so far. A name already taken gets the first free number from 2 on.
pub(crate) struct UniqueNames {
    ignore_case: bool,
    used: FxSet<String>,
    /// The last number given for each base name, so that many repeats do not start over at 2.
    last_number: FxMap<String, usize>,
}

impl UniqueNames {
    /// `Name` and `name` are two names.
    pub fn case_sensitive() -> UniqueNames {
        UniqueNames { ignore_case: false, used: FxSet::default(), last_number: FxMap::default() }
    }

    /// `Name` and `name` are the same name.
    pub fn ignoring_case() -> UniqueNames {
        UniqueNames { ignore_case: true, ..UniqueNames::case_sensitive() }
    }

    /// `name` when it is free, else the first free `numbered(n)`; taken from now on.
    /// `base` is the part of `name` that `numbered` keeps.
    pub fn claim(&mut self, name: String, base: &str, numbered: impl Fn(usize) -> String) -> String {
        if self.used.insert(self.key(&name)) {
            return name;
        }
        let base = self.key(base);
        let mut n = self.last_number.get(&base).map_or(2, |last| last + 1);
        while !self.used.insert(self.key(&numbered(n))) {
            n += 1;
        }
        self.last_number.insert(base, n);
        numbered(n)
    }

    fn key(&self, name: &str) -> String {
        if self.ignore_case {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim_all(mut names: UniqueNames, wanted: &[&str]) -> Vec<String> {
        wanted.iter().map(|w| names.claim(w.to_string(), w, |n| format!("{w}_{n}"))).collect()
    }

    #[test]
    fn repeats_are_numbered_from_2() {
        let wanted = ["a", "A", "a", "a_2", "a", "b"];
        assert_eq!(claim_all(UniqueNames::ignoring_case(), &wanted), ["a", "A_2", "a_3", "a_2_2", "a_4", "b"]);
        assert_eq!(claim_all(UniqueNames::case_sensitive(), &wanted), ["a", "A", "a_2", "a_2_2", "a_3", "b"]);
    }
}
