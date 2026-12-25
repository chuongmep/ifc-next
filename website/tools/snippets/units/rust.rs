use ifcnext::query::{Query, FieldValue};

let fields = vec!["Qto_WallBaseQuantities.Length".to_string(), "Pset_WallCommon.FireRating".to_string()];
let units = ifcnext::units::Units::of(&m);
// {"Qto_WallBaseQuantities.Length": "mm"}: text has no unit
let unit: std::collections::HashMap<String, String> = ifcnext::meta::field_units(&m, &units, &fields).into_iter().collect();
let mut select = vec!["name".to_string()];
select.extend(fields.iter().cloned());
let q = Query { types: vec!["IfcWall".into()], select: Some(select), ..Default::default() };
q.run(&m, |w| {
    let name = w.get("name").map(FieldValue::to_text).unwrap_or_default();
    for f in &fields {
        let value = w.get(f).map(FieldValue::to_text).unwrap_or_default();
        let u = unit.get(f).map(String::as_str).unwrap_or("");
        println!("{name} {f} = {value}");                                   // without unit
        println!("{}", format!("{name} {f} = {value} {u}").trim_end());     // with unit
    }
    true
})?;

println!("length unit: {}", units.symbol("LENGTHUNIT").unwrap_or(""));
