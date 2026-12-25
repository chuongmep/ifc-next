//! The arguments of a tool call against the tool's own schema. A name the
//! tool does not have is refused: left alone, `type` for `types` would count
//! every element of the model and look like an answer.

use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{Map, Value as Json};

/// Refuse the arguments `args` has and `tool` (an entry of `tools/list`) does not,
/// also inside the objects its schema describes in full.
pub fn check(tool: &Json, args: &Map<String, Json>) -> OpResult<()> {
    check_object(&tool["inputSchema"], args, "")
}

/// `at`: where `object` is in the arguments (`tests[0].a`), empty for the arguments themselves.
fn check_object(schema: &Json, object: &Map<String, Json>, at: &str) -> OpResult<()> {
    let Some(known) = schema["properties"].as_object() else { return Ok(()) };
    let closed = schema["additionalProperties"] == false;
    for (name, value) in object {
        let place = if at.is_empty() { name.clone() } else { format!("{at}.{name}") };
        match known.get(name) {
            Some(s) => check_value(s, value, &place)?,
            None if closed => return Err(unknown(name, at, known)),
            None => {}
        }
    }
    Ok(())
}

fn check_value(schema: &Json, value: &Json, at: &str) -> OpResult<()> {
    match value {
        Json::Object(o) => check_object(schema, o, at),
        Json::Array(list) => list.iter().enumerate().try_for_each(|(i, v)| check_value(&schema["items"], v, &format!("{at}[{i}]"))),
        _ => Ok(()),
    }
}

fn unknown(name: &str, at: &str, known: &Map<String, Json>) -> OpError {
    let place = if at.is_empty() { String::new() } else { format!(" in {at}") };
    let like = ifcnext_ops::ops::model::similar(&name.to_ascii_uppercase(), known.keys().map(String::as_str));
    let hint = if like.is_empty() { String::new() } else { format!(" Did you mean {like}?") };
    let names: Vec<&str> = known.keys().map(String::as_str).collect();
    let all = if names.is_empty() { "It takes none.".to_string() } else { format!("Known: {}.", names.join(", ")) };
    OpError::new(ErrorCode::BadRequest, format!("unknown argument {name:?}{place}.{hint} {all}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refused(tool: &str, args: Json) -> Option<String> {
        let tools = crate::mcp::tools(crate::mcp::Writes::Yes);
        let tool = tools.as_array().unwrap().iter().find(|t| t["name"] == tool).unwrap();
        check(tool, args.as_object().unwrap()).err().map(|e| e.message)
    }

    #[test]
    fn unknown_names_are_refused_with_the_right_one() {
        let e = refused("ifc_count", json!({"model": "m.ifc", "type": "IfcWall"})).unwrap();
        assert!(e.contains("unknown argument \"type\". Did you mean types?") && e.contains("Known: model, types, where."), "{e}");
        assert!(refused("ifc_list_models", json!({"x": 1})).unwrap().contains("takes none"));
        let e = refused("ifc_clash", json!({"model": "m.ifc", "tests": [{"kind": "hard"}, {"a": {"type": ["IfcWall"]}}]})).unwrap();
        assert!(e.contains("\"type\" in tests[1].a. Did you mean types?"), "{e}");
    }

    #[test]
    fn what_the_tools_take_passes() {
        for (tool, args) in [
            ("ifc_count", json!({"model": "m.ifc", "types": "IfcWall", "where": null})),
            ("ifc_clash", json!({"models": ["a.ifc", {"path": "b.ifc", "name": "b"}], "limit": 5, "tests": [{"name": "t", "kind": "hard", "tolerance": 0.01, "a": {"models": ["b"], "types": ["IfcWall"], "where": []}, "b": null, "ignore": {"same": ["storey"], "related": true, "same_model": false}, "limit": 1}]})),
            ("ifc_validate", json!({"model": "m.ifc", "rules": [{"types": ["IfcDoor"], "check": "true", "severity": "info"}]})),
            // what an operation holds is for the operation to check
            ("ifc_edit", json!({"model": "m.ifc", "dry_run": true, "ops": [{"op": "set_property", "element": 1}]})),
        ] {
            assert_eq!(refused(tool, args.clone()), None, "{tool} {args}");
        }
    }
}
