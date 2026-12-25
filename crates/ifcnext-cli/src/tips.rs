//! Tips for people, on stderr after a mistake that is often made. Only with
//! `--format text`. (Names the model does not have are warnings in every
//! format: see `ifcnext_ops::ops::model::name_hints`.)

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
