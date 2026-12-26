//! The model's units and schema, and the type, property sets and attributes
//! of an element.

use super::math::finite_number;
use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::units;
use crate::value::{parse_num, Value};
use ifcnext::query::wildcard;

/// The SI unit of a kind, when the model gives none.
fn si_symbol(d: units::Dim) -> &'static str {
    match d {
        units::Dim::Length => "m",
        units::Dim::Area => "m2",
        units::Dim::Volume => "m3",
        units::Dim::Angle => "rad",
        units::Dim::Mass => "kg",
        units::Dim::Time => "s",
    }
}

pub(crate) fn convert(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(x) = env.eval_num(&args[0], "convert()")? else { return Ok(Value::Null) };
    let unit = env.arg_text(args, 1)?.unwrap_or_default();
    if args.len() == 3 {
        return finite_number(units::convert(x, &unit, &env.arg_text(args, 2)?.unwrap_or_default())?);
    }
    // from the project's unit, as the file defines it
    let (dim, _) = units::unit(&unit).ok_or_else(|| format!("unknown unit {unit:?}"))?;
    let symbol = env.cx.units.symbol(dim.ifc_unit_type()).unwrap_or(si_symbol(dim));
    match env.cx.units.si_scale(dim.ifc_unit_type()) {
        Some(scale) if !units::by_name(symbol, dim, scale.factor) => finite_number(units::convert(scale.to_si(x), si_symbol(dim), &unit)?),
        _ => finite_number(units::convert(x, symbol, &unit)?),
    }
}

pub(crate) fn unit(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(k) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let ty = k.trim().to_ascii_uppercase();
    let ty = if ty.ends_with("UNIT") { ty } else { format!("{ty}UNIT") };
    Ok(env.cx.units.symbol(&ty).map_or(Value::Null, Value::str))
}

pub(crate) fn schema(env: &Env, _args: &[Expr]) -> EvalResult {
    Ok(Value::str(env.cx.schema.as_str()))
}

pub(crate) fn is_a(env: &Env, args: &[Expr]) -> EvalResult {
    let (id, pat) = if args.len() == 2 { (env.arg_elem(args, 0)?, env.arg_text(args, 1)?) } else { (Some(env.required_element()?), env.arg_text(args, 0)?) };
    let (Some(id), Some(pat)) = (id, pat) else { return Ok(Value::Null) };
    let ty = env.cx.model.type_of(id).unwrap_or("");
    // in IFC2X3 also the IFC4 class an occurrence stands for (IfcDuctSegment for an IfcFlowSegment typed so)
    let class = env.cx.stand_ins().class_of(id);
    Ok(Value::Bool(pat.split(',').any(|p| {
        let p = p.trim().to_ascii_uppercase();
        wildcard(ty, &p) || class.is_some_and(|c| wildcard(c, &p))
    })))
}

pub(crate) fn has_pset(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(id) = env.arg_elem(args, 1)? else { return Ok(Value::Null) };
    let r = env.record(id)?;
    let Some(name) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    Ok(Value::Bool(r.props.iter().any(|p| p.0.eq_ignore_ascii_case(&name) || wildcard(&p.0.to_lowercase(), &name.to_lowercase()))))
}

pub(crate) fn psets(env: &Env, args: &[Expr]) -> EvalResult {
    let Some(id) = env.arg_elem(args, 0)? else { return Ok(Value::Null) };
    let r = env.record(id)?;
    let mut names: Vec<&str> = Vec::new();
    for p in &r.props {
        if !names.contains(&p.0.as_str()) {
            names.push(&p.0);
        }
    }
    Ok(Value::list(names.into_iter().map(Value::str).collect()))
}

pub(crate) fn attr(env: &Env, args: &[Expr]) -> EvalResult {
    // attr('OverallHeight'): an attribute by name, never a property
    if let Value::Str(s) = env.eval(&args[0])? {
        if parse_num(&s).is_none() {
            let Some(id) = env.arg_elem(args, 1)? else { return Ok(Value::Null) };
            return env.attr_by_name(id, &s.to_ascii_lowercase());
        }
    }
    let Some(i) = env.arg_int(args, 0, "attr() position")? else { return Ok(Value::Null) };
    let Some(id) = env.arg_elem(args, 1)? else { return Ok(Value::Null) };
    if i < 0 {
        return Err("attr(): positions start at 0".into());
    }
    env.raw(id, i as usize)
}

pub(crate) fn ids_facet(env: &Env, args: &[Expr]) -> EvalResult {
    let id = env.required_element()?;
    let Some(src) = env.arg_text(args, 0)? else { return Ok(Value::Null) };
    let check = crate::ids::check::parsed(&src)?;
    crate::ids::check::evaluate(env.cx, id, &check).map(Value::Bool)
}
