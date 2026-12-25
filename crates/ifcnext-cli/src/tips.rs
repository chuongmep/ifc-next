//! Tips for people, on stderr after a mistake that is often made. Only with
//! `--format text`: programs get what they always got.

use ifcnext::query::{wildcard, FIELDS};
use ifcnext::Model;

/// What to try after the error `message`.
pub fn for_error(message: &str) -> Option<&'static str> {
    if message.contains("expected FIELD OP VALUE") {
        Some("write it like this, in quotes: -w \"storey=Level 1\"")
    } else if message.contains("not a STEP file") {
        Some("this is not an IFC file. Export it again from the program it came from, as .ifc")
    } else {
        None
    }
}

/// For `ifcnext house.ifc`: what could be done with the file.
pub fn for_no_command(args: &[String]) -> Option<String> {
    let file = args.get(1).filter(|a| a.to_ascii_lowercase().ends_with(".ifc"))?;
    let shown = if file.contains(' ') { format!("\"{file}\"") } else { file.clone() };
    Some(format!("say what to do with {file}, for example:\n  ifcnext info {shown}\n  ifcnext convert {shown} model.xlsx"))
}

/// Say which of the types asked for `m` has none of.
pub fn for_types(m: &Model, asked: &[String]) {
    let all: Vec<&str> = m.type_counts().into_iter().map(|t| t.0).collect();
    for a in asked {
        let pattern = a.to_ascii_uppercase();
        if !all.iter().any(|t| wildcard(t, &pattern)) {
            let like = similar(&pattern, all.iter().copied());
            eprintln!("tip: this file has no {a}{}", if like.is_empty() { ". `ifcnext info FILE` shows what it has".to_string() } else { format!(". Did you mean {like}?") });
        }
    }
}

/// Say which of `fields` no element can have: the name of a property comes after that of its set.
pub fn for_fields<'a>(fields: impl Iterator<Item = &'a str>) {
    for f in fields.filter(|f| !f.contains('.') && !FIELDS.iter().chain(&["props"]).any(|k| k.eq_ignore_ascii_case(f))) {
        let like = similar(&f.to_ascii_uppercase(), FIELDS.iter().copied());
        let like = if like.is_empty() { "A property is written SET.NAME, e.g. Pset_WallCommon.FireRating".to_string() } else { format!("Did you mean {like}?") };
        eprintln!("tip: there is no field {f}. {like}");
    }
}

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

/// How many letters to change, add or leave out to get from `a` to `b`.
fn distance(a: &str, b: &str) -> usize {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_meant() {
        let types = ["IFCWALL", "IFCWALLTYPE", "IFCDOOR", "IFCDOORTYPE", "IFCSLAB", "IFCCARTESIANPOINT"];
        for (asked, first) in [("WALL", "IFCWALL"), ("IFCWAL", "IFCWALL"), ("IFCWALLS", "IFCWALL"), ("DOR", "IFCDOOR"), ("IFCSLAP", "IFCSLAB")] {
            assert!(similar(asked, types.into_iter()).starts_with(first), "{asked}");
        }
        assert_eq!(similar("IFCROOF", types.into_iter()), "");
        assert_eq!(similar("NAM", FIELDS.iter().copied()), "name");
        assert_eq!((distance("", "AB"), distance("AB", "AB"), distance("ABC", "AC")), (2, 0, 1));
    }
}
