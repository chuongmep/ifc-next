//! Argument lists of the entities that both the writer and `ifcnext-edit`
//! write, so that new files and edited files lay them out alike. Each
//! function returns the parenthesised arguments (`('Name',$,...)`); the
//! caller puts the entity name in front and gives the entity its id.
//!
//! `owner_history` arguments are STEP references as text: `#5`, or `$` for
//! none (IFC4 files may have no owner history).

use crate::schema::is_integer_in;
use crate::{step, Id, Result, Schema};

/// `IfcPropertySingleValue`: Name, Description (`$`), NominalValue (STEP
/// text such as `IFCLABEL('x')`), Unit (`$`).
pub fn property_single_value(name: &str, value: &str) -> String {
    format!("({},$,{value},$)", step::string(name))
}

/// `IfcQuantityLength` / `Area` / ...: Name, Description, Unit (`$`), the
/// value (from [`quantity_value`]), and since IFC4 Formula (`$`).
pub fn quantity(name: &str, value: &str, schema: Schema) -> String {
    let formula = if schema == Schema::Ifc2x3 { "" } else { ",$" };
    format!("({},$,$,{value}{formula})", step::string(name))
}

/// The value of a quantity `entity` (`IFCQUANTITYCOUNT`) as STEP text. IFC4X3
/// counts in whole numbers: a count with a fraction is refused there.
pub fn quantity_value(entity: &str, value: f64, schema: Schema) -> Result<String> {
    if entity != "IFCQUANTITYCOUNT" || !is_integer_in("IFCCOUNTMEASURE", schema) {
        return Ok(step::real(value));
    }
    if value.fract() != 0.0 {
        bail!("a count is a whole number in {}, not {value}", schema.name());
    }
    Ok(format!("{value:.0}"))
}

/// `IfcPropertySet`: GlobalId, OwnerHistory, Name, Description (`$`) and
/// HasProperties (`members`, e.g. `(#1,#2)`).
pub fn property_set(guid: &str, owner_history: &str, name: &str, members: &str) -> String {
    format!("('{guid}',{owner_history},{},$,{members})", step::string(name))
}

/// `IfcElementQuantity`: as [`property_set`], with MethodOfMeasurement
/// (`$`) before the quantities.
pub fn element_quantity(guid: &str, owner_history: &str, name: &str, members: &str) -> String {
    format!("('{guid}',{owner_history},{},$,$,{members})", step::string(name))
}

/// A relationship (`IfcRelAggregates`, `IfcRelDefinesByProperties`, ...):
/// GlobalId, OwnerHistory, Name and Description (`$`), then its two
/// relating / related arguments as STEP text.
pub fn relationship(guid: &str, owner_history: &str, a: &str, b: &str) -> String {
    format!("('{guid}',{owner_history},$,$,{a},{b})")
}

/// What an owner history records ([`owner_history`]).
#[derive(Clone, Copy, Debug)]
pub struct Owner<'a> {
    /// `IfcPerson` family name.
    pub person: &'a str,
    /// `IfcOrganization` name.
    pub organization: &'a str,
    /// `IfcApplication` version.
    pub version: &'a str,
    /// `IfcApplication` full name.
    pub application: &'a str,
    /// `IfcApplication` identifier.
    pub identifier: &'a str,
    /// ChangeAction, e.g. `ADDED` or `MODIFIED`.
    pub change: &'a str,
    /// Creation (and last modified) time, seconds since the Unix epoch.
    pub time: i64,
}

/// Write the `IfcOwnerHistory` chain (person, organization, the two joined,
/// application, owner history) with `add(entity, arguments)`, which writes
/// one entity and returns its id. Returns the owner history id.
pub fn owner_history<E>(o: &Owner, mut add: impl FnMut(&'static str, String) -> std::result::Result<Id, E>) -> std::result::Result<Id, E> {
    let person = add("IFCPERSON", format!("($,{},$,$,$,$,$,$)", step::string(o.person)))?;
    let org = add("IFCORGANIZATION", format!("($,{},$,$,$)", step::string(o.organization)))?;
    let pao = add("IFCPERSONANDORGANIZATION", format!("(#{person},#{org},$)"))?;
    let app = add("IFCAPPLICATION", format!("(#{org},{},{},{})", step::string(o.version), step::string(o.application), step::string(o.identifier)))?;
    let (ts, change) = (o.time, o.change);
    add("IFCOWNERHISTORY", format!("(#{pao},#{app},$,.{change}.,{ts},#{pao},#{app},{ts})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        assert_eq!(property_single_value("A'", "IFCLABEL('x')"), "('A''',$,IFCLABEL('x'),$)");
        assert_eq!(quantity("Length", "2.", Schema::Ifc4), "('Length',$,$,2.,$)");
        assert_eq!(quantity("Length", "2.5", Schema::Ifc2x3), "('Length',$,$,2.5)");
        let count = |v: f64, s: Schema| quantity_value("IFCQUANTITYCOUNT", v, s).ok();
        assert_eq!(count(3.0, Schema::Ifc4).as_deref(), Some("3."));
        assert_eq!(count(3.0, Schema::Ifc4x3).as_deref(), Some("3"));
        assert_eq!(count(2.5, Schema::Ifc4x3), None);
        assert_eq!(quantity_value("IFCQUANTITYAREA", 3.0, Schema::Ifc4x3).unwrap(), "3.");
        assert_eq!(property_set("g", "#5", "P", "(#1)"), "('g',#5,'P',$,(#1))");
        assert_eq!(element_quantity("g", "$", "Q", "()"), "('g',$,'Q',$,$,())");
        assert_eq!(relationship("g", "#5", "#1", "(#2)"), "('g',#5,$,$,#1,(#2))");
        let mut out = vec![];
        let o = Owner { person: "P", organization: "O", version: "1", application: "App X", identifier: "AppX", change: "ADDED", time: 7 };
        let oh = owner_history(&o, |t, a| -> std::result::Result<Id, ()> {
            out.push(format!("#{}={t}{a}", out.len() + 1));
            Ok(out.len() as Id)
        })
        .unwrap();
        assert_eq!(oh, 5);
        assert_eq!(
            out,
            [
                "#1=IFCPERSON($,'P',$,$,$,$,$,$)",
                "#2=IFCORGANIZATION($,'O',$,$,$)",
                "#3=IFCPERSONANDORGANIZATION(#1,#2,$)",
                "#4=IFCAPPLICATION(#2,'1','App X','AppX')",
                "#5=IFCOWNERHISTORY(#3,#4,$,.ADDED.,7,#3,#4,7)",
            ]
        );
    }
}
