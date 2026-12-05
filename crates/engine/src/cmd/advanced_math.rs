use serde_json::Value;

use super::mathcraft::{base_prelude, batch, check_maxima_safe_with, def_names, defs, err, math_input};
use crate::{CmdError, CmdResult, CommandSpec, Session};

fn linear_algebra_prelude() -> Vec<String> {
    let mut prelude = base_prelude();
    prelude.push("load(linearalgebra)".to_string());
    prelude
}

fn calculate(s: &mut Session, build: impl FnOnce(&str) -> String, what: &str) -> CmdResult {
    let (input, target) = math_input(s)?;
    let expr = input.trim().replace(',', ".");
    check_maxima_safe_with(&expr, &def_names(s))?;
    let result = batch(&linear_algebra_prelude(), &defs(s), &build(&expr)).map_err(|e| err(format!("Could not {what}: {e}")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_dot(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let expr = input.trim().replace(',', ".");
    check_maxima_safe_with(&expr, &def_names(s))?;
    let command = format!("sum({}[i]*{}[i],i,1,length({}))", expr, expr, expr);
    let result = batch(&linear_algebra_prelude(), &defs(s), &command).map_err(|e| err(format!("Could not calculate the vector dot product: {e}")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_cross(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let expr = input.trim().replace(',', ".");
    check_maxima_safe_with(&expr, &def_names(s))?;
    let command = format!("cross_product({expr})");
    let result =
        batch(&linear_algebra_prelude(), &defs(s), &command).map_err(|e| err(format!("Could not calculate the vector cross product: {e}")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn vector_norm(s: &mut Session, _: &Value) -> CmdResult {
    let (input, target) = math_input(s)?;
    let expr = input.trim().replace(',', ".");
    check_maxima_safe_with(&expr, &def_names(s))?;
    let command = format!("sqrt(sum({}[i]^2,i,1,length({})))", expr, expr);
    let result = batch(&linear_algebra_prelude(), &defs(s), &command).map_err(|e| err(format!("Could not calculate the vector norm: {e}")))?;
    super::mathcraft::apply_result(s, target, input.trim(), &result)
}

fn matrix_transpose(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| format!("transpose({expr})"), "transpose the matrix")
}

fn matrix_rank(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| format!("rank({expr})"), "calculate the matrix rank")
}

fn matrix_eigenvectors(s: &mut Session, _: &Value) -> CmdResult {
    calculate(s, |expr| format!("eigenvectors({expr})"), "calculate the matrix eigenvectors")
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
    let vector = input.trim().replace(',', ".");
    check_maxima_safe_with(&vector, &def_names(s))?;
    let (axis, angle) = rotation_params(v)?;
    let radians = format!("({angle}*%pi/180)");
    let c = format!("cos({radians})");
    let sn = format!("sin({radians})");
    let rotation = match axis.as_str() {
        "x" => format!("matrix([1,0,0],[0,{c},-{sn}],[0,{sn},{c}])"),
        "y" => format!("matrix([{c},0,{sn}],[0,1,0],[-{sn},0,{c}])"),
        _ => format!("matrix([{c},-{sn},0],[{sn},{c},0],[0,0,1])"),
    };
    let command = format!("{rotation}.matrix([{}]).transpose()", vector.trim_matches(['[', ']']));
    let result = batch(&linear_algebra_prelude(), &defs(s), &command).map_err(|e| err(format!("Could not rotate the 3D vector: {e}")))?;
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
