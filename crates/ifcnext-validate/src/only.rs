//! Rule ids asked for (`--only`, `"only"`) that no rule has: a run with none left finds
//! nothing wrong, which looks like a file without mistakes.

use crate::rule::RuleSet;
use crate::{quality, schema};
use ifcnext::Model;
use ifcnext_write::names::{did_you_mean, similar};

/// Where the rules of a run come from.
pub enum Source<'a> {
    /// [`crate::check_schema`] on this model.
    Schema(&'a Model),
    /// [`crate::check_quality`].
    Quality,
    /// [`crate::validate`] with this set.
    Rules(&'a RuleSet),
}

impl Source<'_> {
    fn has(&self, id: &str) -> bool {
        match self {
            Source::Schema(m) => schema::has_rule(m, id),
            Source::Quality => quality::ids().any(|k| k.eq_ignore_ascii_case(id)),
            Source::Rules(set) => set.rules.iter().any(|r| r.id.eq_ignore_ascii_case(id)),
        }
    }

    fn ids(&self) -> Vec<String> {
        match self {
            Source::Schema(m) => schema::rule_ids(m),
            Source::Quality => quality::ids().map(str::to_string).collect(),
            Source::Rules(set) => set.rules.iter().map(|r| r.id.clone()).collect(),
        }
    }
}

/// A sentence for each of the ids in `only` that no rule of `sources` has. An error
/// when that is all of them: nothing would be checked.
pub fn unknown_ids(only: &[String], sources: &[Source]) -> Result<Vec<String>, String> {
    let unknown: Vec<&String> = only.iter().filter(|id| !sources.iter().any(|s| s.has(id))).collect();
    let known: Vec<String> = if unknown.is_empty() { vec![] } else { sources.iter().flat_map(Source::ids).collect() };
    let sentence = |id: &&String| format!("only: no rule has the id {id:?}.{}", did_you_mean(&similar(&id.to_ascii_uppercase(), known.iter().map(String::as_str))));
    let said: Vec<String> = unknown.iter().map(sentence).collect();
    if !said.is_empty() && said.len() == only.len() {
        return Err(format!("{} Nothing would be checked", said.join(" ")));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unknown(only: &[&str], sources: &[Source]) -> Result<Vec<String>, String> {
        unknown_ids(&only.iter().map(|s| s.to_string()).collect::<Vec<_>>(), sources)
    }

    #[test]
    fn ids_of_every_source() {
        let text = "ISO-10303-21;HEADER;FILE_SCHEMA(('IFC4'));ENDSEC;DATA;#1=IFCWALL('0000000000000000000001',$,'W',$,$,$,$,$,$);ENDSEC;END-ISO-10303-21;";
        let m = Model::from_bytes(text.as_bytes().to_vec()).unwrap();
        let set = RuleSet::parse("IfcDoor: true").unwrap();
        // each form an id has in the report of the schema check
        let schema = ["schema.where", "ifcwall.correctpredefinedtype", "IFCROOT.UR1", "IFCWALL.Name", "IFCWALL", "syntax", "Pset_WallCommon.FireRating", "IFCSINGLEPROJECTINSTANCE.WR1", "IFCOBJECT.IsTypedBy"];
        for id in schema {
            assert_eq!(unknown(&[id], &[Source::Schema(&m)]), Ok(vec![]), "{id}");
        }
        assert_eq!(unknown(&["quality.FAR"], &[Source::Quality]), Ok(vec![]));
        assert_eq!(unknown(&["r01", "quality.far"], &[Source::Quality, Source::Rules(&set)]), Ok(vec![]));
        assert_eq!(unknown(&["quality.volum", "quality.far"], &[Source::Quality]).unwrap(), ["only: no rule has the id \"quality.volum\". Did you mean quality.volume?"]);
        for (id, source) in [("quality.volum", Source::Quality), ("schema.wher", Source::Schema(&m)), ("IFCWALL.CorrectPredefinedTyp", Source::Schema(&m)), ("R02", Source::Rules(&set))] {
            let e = unknown(&[id], &[source]).unwrap_err();
            assert!(e.contains("Did you mean") && e.ends_with("Nothing would be checked"), "{e}");
        }
        assert!(unknown(&[], &[Source::Quality]).unwrap().is_empty());
    }
}
