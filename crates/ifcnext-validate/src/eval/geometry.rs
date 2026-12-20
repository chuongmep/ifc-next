//! Placement and bounding box of the element checked.

use super::math::finite_number;
use super::{Env, EvalResult};
use crate::compile::Expr;
use crate::value::Value;

/// The element checked, and the axis (0 to 2) the first argument names.
fn element_and_axis(env: &Env, args: &[Expr]) -> Result<(u64, usize), String> {
    let id = env.required_element()?;
    let axis = env.arg_text(args, 0)?.unwrap_or_default().to_ascii_lowercase();
    match axis.as_str() {
        "x" => Ok((id, 0)),
        "y" => Ok((id, 1)),
        "z" => Ok((id, 2)),
        a => Err(format!("axis {a:?}: use 'x', 'y' or 'z'")),
    }
}

pub(crate) fn location(env: &Env, args: &[Expr]) -> EvalResult {
    let (id, axis) = element_and_axis(env, args)?;
    let placement = env.cx.model.args(id).ok().and_then(|a| a.get(5).and_then(|v| v.as_ref()));
    let Some(placement) = placement else { return Ok(Value::Null) };
    let t = env.cx.kernel().object_transform(placement).t;
    finite_number([t.x, t.y, t.z][axis])
}

/// `[min x, y, z, max x, y, z]` of element `id`, from the per-thread cache.
fn bbox(env: &Env, id: u64) -> Result<Option<[f64; 6]>, String> {
    if let Some(b) = env.cache.boxes.borrow().get(&id) {
        return Ok(*b);
    }
    let k = env.cx.kernel();
    let b = k.shape(id).map_err(|e| e.to_string())?.and_then(|s| s.world_mesh(1.0).bbox()).map(|(a, b)| [a.x, a.y, a.z, b.x, b.y, b.z]);
    env.cache.boxes.borrow_mut().insert(id, b);
    Ok(b)
}

/// `of` the minimum and the maximum of the bounding box along the axis.
fn extent(env: &Env, args: &[Expr], of: fn(f64, f64) -> f64) -> EvalResult {
    let (id, axis) = element_and_axis(env, args)?;
    bbox(env, id)?.map_or(Ok(Value::Null), |b| finite_number(of(b[axis], b[axis + 3])))
}

pub(crate) fn bbox_min(env: &Env, args: &[Expr]) -> EvalResult {
    extent(env, args, |min, _| min)
}

pub(crate) fn bbox_max(env: &Env, args: &[Expr]) -> EvalResult {
    extent(env, args, |_, max| max)
}

pub(crate) fn bbox_size(env: &Env, args: &[Expr]) -> EvalResult {
    extent(env, args, |min, max| max - min)
}
