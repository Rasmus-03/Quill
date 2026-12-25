use serde_json::Value;

use super::mathcraft::{ValidatedDefinitions, base_prelude, batch, math_input, split_top_decimal, validated_defs};
use crate::math::ast::Expr;
use crate::math::codegen::{MaximaCommand, RotationAxis};
use crate::math::error::MathError;
use crate::math::pipeline::parse_checked;
use crate::{CmdError, CmdResult, CommandSpec, Session};

fn linear_algebra_prelude() -> Vec<String> {
    let mut prelude = base_prelude();
    prelude.push("load(linearalgebra)".to_string());
    // `express(u ~ v)` from vect is the cross product of two 3D vectors.
    prelude.push("load(vect)".to_string());
    prelude
}

/// Split two vectors like `[1,2], [3,4]` into their parsed expressions.
fn two_vectors(input: &str, allowed: &[String], what: &str) -> Result<(Expr, Expr), CmdError> {
    let parts = split_top_decimal(input.trim());
    if parts.len() != 2 {
        return Err(MathError::input(format!("Select two vectors like \"[1,2], [3,4]\" for {what}")).into());
    }
    let u = parse_checked(parts[0].trim(), allowed)?;
    let v = parse_checked(parts[1].trim(), allowed)?;
    Ok((u, v))
}

fn calculate(s: &mut Session, build: impl FnOnce(Expr) -> MaximaCommand, what: &str) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let command = build(expr);
    let result =
        batch(s, &linear_algebra_prelude(), &d, &command.to_maxima()).map_err(|e| MathError::Maxima(e.with_context(format!("Could not {what}"))))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_dot(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let (u, v) = two_vectors(input.trim(), &allowed, "the vector dot product")?;
    let command = MaximaCommand::vector_dot(u, v);
    let result = batch(s, &linear_algebra_prelude(), &d, &command.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the vector dot product")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_cross(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let (u, v) = two_vectors(input.trim(), &allowed, "the vector cross product")?;
    let command = MaximaCommand::vector_cross(u, v);
    let result = batch(s, &linear_algebra_prelude(), &d, &command.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the vector cross product")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_norm(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let expr = parse_checked(input.trim(), &allowed)?;
    let command = MaximaCommand::vector_norm(expr);
    let result = batch(s, &linear_algebra_prelude(), &d, &command.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not calculate the vector norm")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn matrix_transpose(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| MaximaCommand::call("transpose", vec![expr]), "transpose the matrix")
}

fn matrix_rank(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| MaximaCommand::call("rank", vec![expr]), "calculate the matrix rank")
}

fn matrix_eigenvectors(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| MaximaCommand::call("eigenvectors", vec![expr]), "calculate the matrix eigenvectors")
}

fn rotation_params(v: &Value) -> Result<(String, f64), CmdError> {
    let axis = v.get("axis").and_then(Value::as_str).unwrap_or("z").to_ascii_lowercase();
    if !matches!(axis.as_str(), "x" | "y" | "z") {
        return Err(CmdError::Params("axis must be x, y, or z".to_string()));
    }
    let angle = v.get("degrees").and_then(Value::as_f64).ok_or_else(|| CmdError::Params("degrees must be a finite number".to_string()))?;
    if !angle.is_finite() || angle.abs() > 360_000.0 {
        return Err(CmdError::Params("degrees must be finite and between -360000 and 360000".to_string()));
    }
    Ok((axis, angle))
}

fn rotate_3d(s: &mut Session, v: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let ValidatedDefinitions { defs: d, names: allowed } = validated_defs(s);
    let vector = parse_checked(input.trim(), &allowed)?;
    let (axis, angle) = rotation_params(v)?;
    let axis = match axis.as_str() {
        "x" => RotationAxis::X,
        "y" => RotationAxis::Y,
        _ => RotationAxis::Z,
    };
    let command = MaximaCommand::rotate_3d(vector, axis, angle);
    let result = batch(s, &linear_algebra_prelude(), &d, &command.to_maxima())
        .map_err(|e| MathError::Maxima(e.with_context("Could not rotate the 3D vector")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.vectorDot", "Vector dot product", "Math › Vectors", vector_dot).params("{}"),
        CommandSpec::new("math.vectorCross", "Vector cross product", "Math › Vectors", vector_cross).params("{}"),
        CommandSpec::new("math.vectorNorm", "Vector norm", "Math › Vectors", vector_norm).params("{}"),
        CommandSpec::new("math.matrixTranspose", "Transpose matrix", "Math › Matrices", matrix_transpose).params("{}"),
        CommandSpec::new("math.matrixRank", "Matrix rank", "Math › Matrices", matrix_rank).params("{}"),
        CommandSpec::new("math.matrixEigenvectors", "Eigenvectors", "Math › Matrices", matrix_eigenvectors).params("{}"),
        CommandSpec::new("math.rotate3d", "Rotate 3D vector", "Math › 3D", rotate_3d).params(r#"{"axis"?: "x|y|z", "degrees": number}"#),
    ]
}

#[cfg(test)]
mod tests {
    use super::rotation_params;

    #[test]
    fn rotation_rejects_bad_axis_and_angle() {
        assert!(rotation_params(&serde_json::json!({"axis": "q", "degrees": 90})).is_err());
        assert!(rotation_params(&serde_json::json!({"axis": "z", "degrees": "NaN"})).is_err());
        assert!(rotation_params(&serde_json::json!({"axis": "x", "degrees": 90})).is_ok());
    }
}
