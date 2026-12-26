//! Misspelt names: what somebody probably meant, for warnings and errors.

/// Up to three of `names` that `asked` (upper case) is probably meant to be, the closest first.
pub fn similar<'a>(asked: &str, names: impl Iterator<Item = &'a str>) -> String {
    let plain = asked.trim_start_matches("IFC").trim_matches('*');
    let score = |name: &str| {
        let name = name.to_ascii_uppercase();
        let rest = name.trim_start_matches("IFC");
        let d = distance(plain, rest);
        // a slip or two, or a longer name that starts the same
        if d <= 1 + plain.len() / 5 {
            Some(d)
        } else {
            (plain.len() >= 3 && rest.starts_with(plain)).then_some(10 + rest.len())
        }
    };
    let mut found: Vec<(usize, &str)> = names.filter_map(|n| Some((score(n)?, n))).collect();
    found.sort_unstable();
    found.iter().take(3).map(|x| x.1).collect::<Vec<_>>().join(", ")
}

/// ` Did you mean X?` for what [`similar`] found; nothing when it found nothing.
pub fn did_you_mean(like: &str) -> String {
    if like.is_empty() { String::new() } else { format!(" Did you mean {like}?") }
}

/// How many letters to change, add or leave out to get from `a` to `b`.
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let changed = corner + (x != *y) as usize;
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// A warning for each of the `keys` of a request that is not among the `known` ones: it
/// has no effect. `place` says where they are (`wall`, `test 2`). A key that starts
/// with `_` is a note of whoever wrote the request, and is left alone.
pub fn unknown_keys<'a>(place: &str, keys: impl Iterator<Item = &'a str>, known: &[&str]) -> Vec<String> {
    let unknown = keys.filter(|k| !k.starts_with('_') && !known.contains(k));
    unknown.map(|k| format!("{place}: {k:?} is not known and was ignored.{}", did_you_mean(&similar(&k.to_ascii_uppercase(), known.iter().copied())))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_keys_name_what_was_meant() {
        let of = |keys: &[&'static str]| unknown_keys("wall", keys.iter().copied(), &["op", "thickness", "sill", "height"]);
        assert!(of(&["op", "sill", "_note"]).is_empty());
        assert_eq!(of(&["thicknes"]), ["wall: \"thicknes\" is not known and was ignored. Did you mean thickness?"]);
        assert_eq!(of(&["sil", "colour"]), ["wall: \"sil\" is not known and was ignored. Did you mean sill?", "wall: \"colour\" is not known and was ignored."]);
    }
}
