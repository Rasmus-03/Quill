//! Statistics and probability: a shared dataset model with descriptive
//! statistics, common distributions, and inference, computed entirely in
//! Rust so results are instant and verifiable against known reference
//! values. No Maxima on this path; input validation handles empty sets,
//! invalid values and wrong data sizes.

use super::mathcraft::split_top_decimal;
use super::sel_result;
use crate::math::error::MathError;
use crate::{CmdError, CmdResult, CommandSpec, Selection, Session};
use serde_json::{Value, json};
use wordcraft_doc::{Block, Paragraph, Pos, Table, para_block};

/// A labelled data set: one or more series, each a sequence of numbers.
/// Shared model the tables, histograms and inference commands all read
/// from, so a value entered once is the value every statistic uses.
pub struct Dataset {
    pub series: Vec<Series>,
}

pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
}

impl Dataset {
    pub fn single(values: Vec<f64>) -> Self {
        Self { series: vec![Series { name: "data".into(), values }] }
    }
}

/// Descriptive statistics for a single sample: mean, median, quartiles,
/// variance and standard deviation (sample, n-1).
#[derive(Debug)]
pub struct Descriptive {
    pub n: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub median: f64,
    pub q1: f64,
    pub q3: f64,
    pub iqr: f64,
    /// Sample variance (n-1).
    pub variance: f64,
    /// Sample standard deviation (n-1).
    pub std: f64,
}

/// A confidence interval for a population mean, z-based (normal) or
/// t-based (small samples).
#[derive(Debug)]
pub struct ConfidenceInterval {
    pub estimate: f64,
    pub lower: f64,
    pub upper: f64,
    /// Percent, 0..100.
    pub confidence: f64,
}

/// The result of a two-sided hypothesis test: the statistic, the p-value
/// and whether the null is rejected at the given significance.
#[derive(Debug)]
pub struct HypothesisTest {
    pub statistic: f64,
    pub p_value: f64,
    /// Alpha (0..1) the decision was made against.
    pub alpha: f64,
    pub reject_null: bool,
}

/// Regression model families available from the shared statistics module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegressionKind {
    Linear,
    Exponential,
    Power,
    Polynomial,
}

impl RegressionKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "linear" | "lineaer" | "lineær" => Some(Self::Linear),
            "exponential" | "eksponentiel" => Some(Self::Exponential),
            "power" | "potens" => Some(Self::Power),
            "polynomial" | "polynomiel" => Some(Self::Polynomial),
            "poly" | "polynomium" | "polynom" => Some(Self::Polynomial),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Exponential => "exponential",
            Self::Power => "power",
            Self::Polynomial => "polynomial",
        }
    }

    pub fn label_da(self) -> &'static str {
        match self {
            Self::Linear => "Lineær regression",
            Self::Exponential => "Eksponentiel regression",
            Self::Power => "Potensregression",
            Self::Polynomial => "Polynomiel regression",
        }
    }
}

/// A fitted regression model with predictions and residuals for every input
/// point. Coefficients are `[a, b]` for linear (`a*x+b`), exponential
/// (`a*e^(b*x)`) and power (`a*x^b`), and ascending `[c0, c1, ...]` for a
/// polynomial.
#[derive(Debug)]
pub struct Regression {
    pub kind: RegressionKind,
    pub degree: usize,
    pub coefficients: Vec<f64>,
    pub predicted: Vec<f64>,
    pub residuals: Vec<f64>,
    pub r_squared: f64,
}

impl Regression {
    pub fn predict(&self, x: f64) -> f64 {
        predict_value(self.kind, &self.coefficients, x)
    }

    /// Human-readable equation with Danish decimal commas.
    pub fn equation(&self) -> String {
        let c = &self.coefficients;
        match self.kind {
            RegressionKind::Linear => {
                let (a, b) = (c[0], c[1]);
                let sign = if b < 0.0 { " - " } else { " + " };
                format!("y = {}x{}{}", fmt_da(a), sign, fmt_da(b.abs()))
            }
            RegressionKind::Exponential => {
                let (a, b) = (c[0], c[1]);
                format!("y = {}·e^({}x)", fmt_da(a), fmt_da(b))
            }
            RegressionKind::Power => {
                let (a, b) = (c[0], c[1]);
                format!("y = {}·x^{}", fmt_da(a), fmt_da(b))
            }
            RegressionKind::Polynomial => {
                let mut s = format!("y = {}", fmt_da(c[0]));
                for (i, coef) in c.iter().enumerate().skip(1) {
                    let sign = if *coef < 0.0 { " - " } else { " + " };
                    let mag = fmt_da(coef.abs());
                    let var = if i == 1 { "x".to_string() } else { format!("x^{i}") };
                    s.push_str(&format!("{sign}{mag}{var}"));
                }
                s
            }
        }
    }
}

/// Histogram bins: edges (len = bins + 1) and counts per bin.
#[derive(Debug)]
pub struct Histogram {
    pub edges: Vec<f64>,
    pub counts: Vec<usize>,
}

impl Histogram {
    pub fn bins(&self) -> usize {
        self.counts.len()
    }
}

fn predict_value(kind: RegressionKind, coefficients: &[f64], x: f64) -> f64 {
    match kind {
        RegressionKind::Linear => coefficients[0] * x + coefficients[1],
        RegressionKind::Exponential => coefficients[0] * (coefficients[1] * x).exp(),
        RegressionKind::Power => coefficients[0] * x.powf(coefficients[1]),
        RegressionKind::Polynomial => coefficients.iter().enumerate().map(|(i, c)| c * x.powi(i as i32)).sum(),
    }
}

/// Least-squares fit for `points` using the chosen model. Exponential and
/// power models log-transform the data and require positive values; the
/// reported R² and residuals are computed on the original y scale.
pub fn regression(points: &[(f64, f64)], kind: RegressionKind, degree: usize) -> Result<Regression, CmdError> {
    if points.len() < 2 {
        return Err(fail("regression needs at least two points"));
    }
    if points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err(fail("a data point is not a number (NaN or infinity)"));
    }
    if kind == RegressionKind::Polynomial {
        if !(1..=8).contains(&degree) {
            return Err(fail("polynomial degree must be between 1 and 8"));
        }
        if points.len() <= degree {
            return Err(fail(&format!("a polynomial of degree {degree} needs at least {} points", degree + 1)));
        }
    }
    let xs: Vec<f64> = points.iter().map(|(x, _)| *x).collect();
    let ys: Vec<f64> = points.iter().map(|(_, y)| *y).collect();
    let coefficients = match kind {
        RegressionKind::Linear => {
            let (a, b) = linear_fit(&xs, &ys)?;
            vec![a, b]
        }
        RegressionKind::Exponential => {
            let log_y = positive_logs(&ys, "y")?;
            let (slope, intercept) = linear_fit(&xs, &log_y)?;
            vec![intercept.exp(), slope]
        }
        RegressionKind::Power => {
            let log_x = positive_logs(&xs, "x")?;
            let log_y = positive_logs(&ys, "y")?;
            let (exponent, intercept) = linear_fit(&log_x, &log_y)?;
            vec![intercept.exp(), exponent]
        }
        RegressionKind::Polynomial => polynomial_fit(&xs, &ys, degree)?,
    };
    if coefficients.iter().any(|c| !c.is_finite()) {
        return Err(fail("regression produced a non-finite coefficient"));
    }
    let predicted: Vec<f64> = xs.iter().map(|x| predict_value(kind, &coefficients, *x)).collect();
    if predicted.iter().any(|p| !p.is_finite()) {
        return Err(fail("regression predictions are not finite for these data"));
    }
    let residuals: Vec<f64> = ys.iter().zip(&predicted).map(|(y, p)| y - p).collect();
    let sse: f64 = residuals.iter().map(|r| r * r).sum();
    let mean_y = ys.iter().sum::<f64>() / ys.len() as f64;
    let sst: f64 = ys.iter().map(|y| (y - mean_y).powi(2)).sum();
    let r_squared = if sst == 0.0 { if sse == 0.0 { 1.0 } else { 0.0 } } else { 1.0 - sse / sst };
    Ok(Regression { kind, degree: if kind == RegressionKind::Polynomial { degree } else { 1 }, coefficients, predicted, residuals, r_squared })
}

fn positive_logs(values: &[f64], what: &str) -> Result<Vec<f64>, CmdError> {
    if values.iter().any(|v| *v <= 0.0) {
        return Err(fail(&format!("log regression needs positive {what} values")));
    }
    Ok(values.iter().map(|v| v.ln()).collect())
}

fn linear_fit(xs: &[f64], ys: &[f64]) -> Result<(f64, f64), CmdError> {
    let n = xs.len() as f64;
    let sx: f64 = xs.iter().sum();
    let sy: f64 = ys.iter().sum();
    let sxx: f64 = xs.iter().map(|x| x * x).sum();
    let sxy: f64 = xs.iter().zip(ys).map(|(x, y)| x * y).sum();
    let den = n * sxx - sx * sx;
    let scale = (n * sxx).abs().max((sx * sx).abs()).max(f64::MIN_POSITIVE);
    if den.abs() <= 1e-12 * scale {
        return Err(fail("x values must not all be equal"));
    }
    let a = (n * sxy - sx * sy) / den;
    let b = (sy - a * sx) / n;
    Ok((a, b))
}

fn polynomial_fit(xs: &[f64], ys: &[f64], degree: usize) -> Result<Vec<f64>, CmdError> {
    let m = degree + 1;
    let mut a = vec![vec![0.0; m + 1]; m];
    for (j, row) in a.iter_mut().enumerate().take(m) {
        for (k, cell) in row.iter_mut().enumerate().take(m) {
            *cell = xs.iter().map(|x| x.powi((j + k) as i32)).sum();
        }
        row[m] = xs.iter().zip(ys).map(|(x, y)| y * x.powi(j as i32)).sum();
    }
    for col in 0..m {
        let mut pivot = col;
        for row in col + 1..m {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return Err(fail("not enough distinct x values for the requested polynomial degree"));
        }
        a.swap(col, pivot);
        let div = a[col][col];
        for cell in a[col].iter_mut().skip(col) {
            *cell /= div;
        }
        let pivot_row = a[col].clone();
        for (row, cells) in a.iter_mut().enumerate().take(m) {
            if row != col {
                let factor = cells[col];
                for (c, cell) in cells.iter_mut().enumerate().skip(col) {
                    *cell -= factor * pivot_row[c];
                }
            }
        }
    }
    Ok(a.into_iter().map(|row| row[m]).collect())
}

/// Histogram counts with automatic (Sturges) or explicit bin count.
pub fn histogram(values: &[f64], bins: usize) -> Result<Histogram, CmdError> {
    validate(values)?;
    let bins = if bins == 0 {
        ((values.len() as f64).log2().ceil() as usize + 1).clamp(1, 50)
    } else if bins > 100 {
        return Err(fail("histogram supports at most 100 bins"));
    } else {
        bins
    };
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for v in values {
        min = min.min(*v);
        max = max.max(*v);
    }
    if min == max {
        return Ok(Histogram { edges: vec![min - 0.5, max + 0.5], counts: vec![values.len()] });
    }
    let width = (max - min) / bins as f64;
    let mut edges = Vec::with_capacity(bins + 1);
    for i in 0..=bins {
        edges.push(min + width * i as f64);
    }
    if let Some(last) = edges.last_mut() {
        *last = max;
    }
    let mut counts = vec![0usize; bins];
    for v in values {
        let idx = (((*v - min) / width).floor() as usize).min(bins - 1);
        counts[idx] += 1;
    }
    Ok(Histogram { edges, counts })
}

/// Danish decimal text with up to six decimals, trimmed (`3,5`, `0,975`).
pub(crate) fn fmt_da(x: f64) -> String {
    if !x.is_finite() {
        return "-".to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    let abs = x.abs();
    let mut s = if abs >= 1e7 || abs < 1e-4 { format!("{x:.6e}") } else { format!("{x:.6}") };
    if let Some((mantissa, exp)) = s.split_once('e') {
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        s = format!("{mantissa}e{exp}");
    } else if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" { "0".to_string() } else { s.replace('.', ",") }
}

fn fail(msg: &str) -> CmdError {
    MathError::Input(msg.to_string()).into()
}

/// One data point per value; every value must be finite. Empty is refused.
pub fn validate(values: &[f64]) -> Result<(), CmdError> {
    if values.is_empty() {
        return Err(fail("the data set is empty; give at least one value"));
    }
    for v in values {
        if !v.is_finite() {
            return Err(fail("a data value is not a number (NaN or infinity)"));
        }
    }
    Ok(())
}

/// Descriptive statistics; sample variance uses n-1.
pub fn descriptive(values: &[f64]) -> Result<Descriptive, CmdError> {
    validate(values)?;
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let min = sorted[0];
    let max = *sorted.last().unwrap_or(&0.0);
    let median = quantile_sorted(&sorted, 0.5);
    let q1 = quantile_sorted(&sorted, 0.25);
    let q3 = quantile_sorted(&sorted, 0.75);
    let mut variance = 0.0;
    if values.len() > 1 {
        variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    }
    Ok(Descriptive { n: values.len(), min, max, mean, median, q1, q3, iqr: q3 - q1, variance, std: variance.sqrt() })
}

/// Linear-interpolated quantile of a pre-sorted slice (the R type-7
/// method, the one most school calculators use).
fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let n = sorted.len();
    let pos = q * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = lo + 1;
    if hi >= n {
        return *sorted.last().unwrap_or(&0.0);
    }
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

/// Standard normal CDF via the Hastings polynomial approximation (max error ~1.5e-5).
pub fn normal_cdf(z: f64) -> f64 {
    if z >= 0.0 {
        let t = 1.0 / (1.0 + 0.2316419 * z);
        let d = 0.3989422804014327 * (-z * z / 2.0).exp();
        let p = t * (0.319381530 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
        1.0 - d * p
    } else {
        1.0 - normal_cdf(-z)
    }
}

/// Standard normal quantile (inverse CDF), solved by bisection on
/// [`normal_cdf`]. Accurate to ~1e-6 for 0.001 < p < 0.999.
pub fn normal_quantile(p: f64) -> f64 {
    if p <= 0.0 {
        return f64::NEG_INFINITY;
    }
    if p >= 1.0 {
        return f64::INFINITY;
    }
    if p == 0.5 {
        return 0.0;
    }
    let mut lo = -10.0_f64;
    let mut hi = 10.0_f64;
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if normal_cdf(mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// Natural log of the gamma function. Reflection for small arguments,
/// recurrence up to 12, then the Stirling series (error ~1e-14).
pub fn lgamma(x: f64) -> f64 {
    if x <= 0.0 {
        return f64::INFINITY;
    }
    if (x - 0.5).abs() < 1e-12 {
        return std::f64::consts::PI.sqrt().ln();
    }
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - lgamma(1.0 - x);
    }
    let mut z = x;
    let mut shift = 0.0;
    while z < 12.0 {
        shift += z.ln();
        z += 1.0;
    }
    let inv = 1.0 / z;
    let inv2 = inv * inv;
    let series = inv
        * (1.0 / 12.0 + inv2 * (-1.0 / 360.0 + inv2 * (1.0 / 1260.0 + inv2 * (-1.0 / 1680.0 + inv2 * (1.0 / 1188.0 + inv2 * (-691.0 / 360360.0))))));
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z - 0.5) * z.ln() - z + series - shift
}

/// Regularized lower incomplete beta function (Lentz's continued fraction).
pub fn beta_reg(a: f64, b: f64, x: f64) -> f64 {
    if a <= 0.0 || b <= 0.0 || !a.is_finite() || !b.is_finite() {
        return f64::NAN;
    }
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_front = lgamma(a + b) - lgamma(a) - lgamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let front = ln_front.exp();
    if x < (a + 1.0) / (a + b + 2.0) { front * beta_inc(a, b, x) / a } else { 1.0 - front * beta_inc(b, a, 1.0 - x) / b }
}

/// Numerical Recipes' continued fraction for the incomplete beta function.
fn beta_inc(a: f64, b: f64, x: f64) -> f64 {
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < 1e-30 {
        d = 1e-30;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=200 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-30 {
            c = 1e-30;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-30 {
            c = 1e-30;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-12 {
            break;
        }
    }
    h
}

/// Student's t CDF (two-sided central): P(-t < T < t) for dof degrees.
pub fn t_two_sided_cdf(t: f64, dof: f64) -> f64 {
    if dof <= 0.0 {
        return 0.0;
    }
    let x = dof / (dof + t * t);
    1.0 - beta_reg(dof / 2.0, 0.5, x)
}

/// Two-sided p-value for a Student's t statistic with dof degrees.
pub fn t_p_two_sided(t: f64, dof: f64) -> f64 {
    1.0 - t_two_sided_cdf(t.abs(), dof)
}

/// Two-sided critical t value: t such that P(-t < T < t) = confidence,
/// solved by bisection on the exact two-sided CDF (accurate to ~1e-6).
pub fn t_critical_two_sided(confidence: f64, dof: f64) -> f64 {
    if confidence >= 1.0 {
        return f64::INFINITY;
    }
    if confidence <= 0.0 {
        return 0.0;
    }
    let mut lo = 0.0_f64;
    let mut hi = 1000.0_f64;
    for _ in 0..80 {
        let mid = (lo + hi) / 2.0;
        if t_two_sided_cdf(mid, dof) < confidence {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// Pearson's chi-squared statistic: sum((obs-exp)^2/exp).
pub fn chi_squared(observed: &[f64], expected: &[f64]) -> Result<f64, CmdError> {
    if observed.len() != expected.len() {
        return Err(fail("observed and expected counts must have the same size"));
    }
    if observed.is_empty() {
        return Err(fail("no categories to test"));
    }
    let mut stat = 0.0;
    for (o, e) in observed.iter().zip(expected.iter()) {
        if !o.is_finite() || !e.is_finite() {
            return Err(fail("counts must be finite numbers"));
        }
        if *o < 0.0 {
            return Err(fail("an observed count is negative"));
        }
        if *e <= 0.0 {
            return Err(fail("an expected count is zero or negative"));
        }
        stat += (*o - *e).powi(2) / *e;
    }
    Ok(stat)
}

/// Chi-squared p-value: P(X >= stat) with dof degrees (survival function).
pub fn chi_squared_p(stat: f64, dof: f64) -> f64 {
    if dof <= 0.0 || stat.is_nan() || dof.is_nan() {
        return 0.0;
    }
    if stat <= 0.0 {
        return 1.0;
    }
    // P(X >= s) = 1 - gamma_regularized(dof/2, s/2).
    (1.0 - gamma_reg(dof / 2.0, stat / 2.0)).clamp(0.0, 1.0)
}

/// Lower regularized incomplete gamma P(a, x).
fn gamma_reg(a: f64, x: f64) -> f64 {
    if x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return 0.0;
    }
    if x < a + 1.0 { gamma_series(a, x) } else { 1.0 - gamma_comp(a, x) }
}

fn gamma_series(a: f64, x: f64) -> f64 {
    let mut ap = a;
    let mut sum = 1.0 / a;
    let mut del = sum;
    for _ in 0..300 {
        ap += 1.0;
        del *= x / ap;
        sum += del;
        if del.abs() < sum.abs() * 1e-13 {
            break;
        }
    }
    sum * (-x + a * x.ln() - lgamma(a)).exp()
}

fn gamma_comp(a: f64, x: f64) -> f64 {
    let mut b = x + 1.0 - a;
    let mut c: f64 = 1e30;
    let mut d: f64 = 1.0 / b;
    let mut h: f64 = d;
    for i in 1..=300 {
        let i = i as f64;
        let an = -i * (i - a);
        b += 2.0;
        d = an * d + b;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        c = b + an / c;
        if c.abs() < 1e-30 {
            c = 1e-30;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-13 {
            break;
        }
    }
    (-x + a * x.ln() - lgamma(a)).exp() * h
}

/// Binomial CDF P(X <= k) via the regularized incomplete beta function.
pub fn binomial_cdf(n: u64, p: f64, k: u64) -> f64 {
    if k >= n {
        return 1.0;
    }
    if p == 0.0 {
        return if k == 0 { 1.0 } else { 0.0 };
    }
    if p == 1.0 {
        return 0.0;
    }
    // P(X <= k) = 1 - I_p(k+1, n-k).
    1.0 - beta_reg(k as f64 + 1.0, n as f64 - k as f64, p)
}

/// A z-based confidence interval for a mean when the population
/// standard deviation sigma is known.
pub fn confidence_mean(data: &[f64], confidence: f64, sigma: f64) -> Result<ConfidenceInterval, CmdError> {
    let est = descriptive(data)?;
    if !(0.0..1.0).contains(&confidence) {
        return Err(fail("confidence must be between 0 and 1"));
    }
    if sigma <= 0.0 {
        return Err(fail("sigma must be positive"));
    }
    let z = normal_quantile(1.0 - (1.0 - confidence) / 2.0);
    let half = z * sigma / (data.len() as f64).sqrt();
    Ok(ConfidenceInterval { estimate: est.mean, lower: est.mean - half, upper: est.mean + half, confidence: confidence * 100.0 })
}

/// A t-based confidence interval for a mean from a small sample.
pub fn confidence_mean_t(data: &[f64], confidence: f64) -> Result<ConfidenceInterval, CmdError> {
    let est = descriptive(data)?;
    if data.len() < 2 {
        return Err(fail("a t interval needs two or more values"));
    }
    if !(0.0..1.0).contains(&confidence) {
        return Err(fail("confidence must be between 0 and 1"));
    }
    if est.std <= 0.0 || !est.std.is_finite() {
        return Err(fail("the data have zero standard deviation; a t interval cannot be formed"));
    }
    let tcrit = t_critical_two_sided(confidence, (data.len() - 1) as f64);
    let half = tcrit * est.std / (data.len() as f64).sqrt();
    Ok(ConfidenceInterval { estimate: est.mean, lower: est.mean - half, upper: est.mean + half, confidence: confidence * 100.0 })
}

/// A one-sample t-test of the mean against a hypothesized value mu0.
pub fn t_test_one_sample(data: &[f64], mu0: f64, alpha: f64) -> Result<HypothesisTest, CmdError> {
    let est = descriptive(data)?;
    if data.len() < 2 {
        return Err(fail("a t-test needs two or more values"));
    }
    if !(0.0..1.0).contains(&alpha) {
        return Err(fail("alpha must be between 0 and 1"));
    }
    if est.std <= 0.0 || !est.std.is_finite() {
        return Err(fail("the data have zero standard deviation; a t-test needs variation"));
    }
    let t = (est.mean - mu0) / (est.std / (data.len() as f64).sqrt());
    let p = t_p_two_sided(t, (data.len() - 1) as f64);
    Ok(HypothesisTest { statistic: t, p_value: p, alpha, reject_null: p < alpha })
}

// ---------------------------------------------------------------------------
// Document output helpers (formatted paragraphs, tables and PNG plots)
// ---------------------------------------------------------------------------

fn open_form(s: &mut Session, command: &str, title: &str, fields: &[(&str, &str, &str, bool)]) -> CmdResult {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(key, label, default, multiline)| json!({"key": key, "label": label, "default": default, "multiline": multiline}))
        .collect();
    s.ui_requests.push(json!({"open": "mathForm", "command": command, "title": title, "fields": fields}));
    sel_result(s)
}

fn has_param(v: &Value, key: &str) -> bool {
    v.get(key).is_some_and(|raw| {
        !raw.is_null()
            && match raw {
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => true,
            }
    })
}

/// Insert lines after the selection without deleting the selected data. A
/// leading paragraph mark is used when the caret is after existing text, so
/// the answer starts on its own line.
pub(crate) fn insert_lines(s: &mut Session, lines: &[String]) -> Result<(), CmdError> {
    let end = s.sel.ordered().1;
    let before = s.doc.para_at(&end).is_some_and(|p| p.text.get(..end.off.min(p.text.len())).is_some_and(|t| !t.trim().is_empty()));
    s.sel = Selection::caret(end);
    let body = lines.join("\u{2029}");
    let text = if before { format!("\u{2029}{body}") } else { body };
    s.run("text.insert", &json!({"text": text, "raw": true}))?;
    Ok(())
}

/// Insert a grid-styled table at the caret (after the selection) and park
/// the caret in the paragraph after it.
pub(crate) fn insert_table(s: &mut Session, rows: &[Vec<String>], header: bool) -> Result<(), CmdError> {
    let end = s.sel.ordered().1;
    s.sel = Selection::caret(end);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, 63);
    let width = s.doc.sections().first().map(|(_, sp)| sp.text_width()).unwrap_or(468.0);
    let mut table = Table::new(rows.len().max(1), cols, width);
    table.props.style = Some("GridTable4AccentBlue".into());
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            if let Some(cell) = table.rows.get_mut(r).and_then(|row| row.cells.get_mut(c)) {
                cell.blocks = vec![para_block(Paragraph::with_text(text, Default::default()))];
            }
        }
    }
    if header && let Some(row) = table.rows.first_mut() {
        row.props.header = true;
    }
    let story = s.sel.focus.story;
    let path = super::insert::insert_block_at_caret(s, Block::Table(table))?;
    let after = path.with_last(path.last() + 1);
    if s.doc.para(story, &after).is_none() {
        s.doc.insert_block(story, &after, Block::Para(Paragraph::new()))?;
    }
    s.sel = Selection::caret(Pos { story, path: after, off: 0 });
    Ok(())
}

fn png_bytes(img: image::RgbImage) -> Result<Vec<u8>, CmdError> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| CmdError::Failed(format!("could not encode the plot: {e}")))?;
    Ok(out)
}

fn insert_picture(s: &mut Session, png: &[u8], alt: &str) -> Result<(), CmdError> {
    let data = super::insert::base64_encode(png);
    s.run("insert.picture", &json!({"data": data, "width": 450.0, "alt": alt}))?;
    Ok(())
}

const PLOT_GRID: [u8; 3] = [226, 226, 226];
const PLOT_AXIS: [u8; 3] = [110, 110, 110];
const PLOT_INK: [u8; 3] = [40, 40, 40];
const PLOT_BAR: [u8; 3] = [37, 99, 235];
const PLOT_BAR_EDGE: [u8; 3] = [23, 64, 160];
const PLOT_BOX_FILL: [u8; 3] = [219, 234, 254];
const PLOT_RED: [u8; 3] = [220, 38, 38];

/// Render a histogram with frequency bars and Danish tick labels.
fn render_histogram(h: &Histogram) -> image::RgbImage {
    const L: i32 = 76;
    const R: i32 = 20;
    const T: i32 = 24;
    const B: i32 = 52;
    let pw = super::mathgraf::IMG_W as i32 - L - R;
    let ph = super::mathgraf::IMG_H as i32 - T - B;
    let mut cv = super::mathgraf::Canvas::new();
    let xmin = *h.edges.first().unwrap_or(&0.0);
    let xmax = *h.edges.last().unwrap_or(&1.0);
    let max_count = h.counts.iter().copied().max().unwrap_or(1).max(1) as f64;
    let xspan = (xmax - xmin).max(1e-12);
    let mx = |x: f64| L + ((x - xmin) / xspan * pw as f64).round() as i32;
    let my = |y: f64| T + ((max_count - y) / max_count * ph as f64).round() as i32;
    let ystep = super::mathgraf::nice_step(max_count / 6.0).max(1.0);
    let mut k = 0;
    loop {
        let y = k as f64 * ystep;
        if y > max_count + 1e-9 || k > 12 {
            break;
        }
        let py = my(y);
        cv.hline(L, L + pw, py, PLOT_GRID);
        let lab = super::mathgraf::fmt_tick(y, ystep);
        cv.text(L - 10 - super::mathgraf::Canvas::text_w(&lab), py - 7, &lab, PLOT_INK);
        k += 1;
    }
    let xstep = super::mathgraf::nice_step(xspan / 7.0);
    let mut xt = (xmin / xstep).ceil() * xstep;
    let mut n = 0;
    while xt <= xmax + xstep * 1e-9 && n < 12 {
        let px = mx(xt);
        cv.vline(px, T, T + ph, PLOT_GRID);
        let lab = super::mathgraf::fmt_tick(xt, xstep);
        cv.text(px - super::mathgraf::Canvas::text_w(&lab) / 2, T + ph + 10, &lab, PLOT_INK);
        xt += xstep;
        n += 1;
    }
    let base = my(0.0);
    for (i, count) in h.counts.iter().enumerate() {
        if *count == 0 {
            continue;
        }
        let x0 = mx(h.edges[i]);
        let x1 = mx(h.edges[i + 1]) - 1;
        let top = my(*count as f64);
        if x1 <= x0 {
            continue;
        }
        cv.fill_rect(x0 + 1, top, x1, base - 1, PLOT_BAR);
        cv.vline(x0, top, base, PLOT_BAR_EDGE);
        cv.vline(x1, top, base, PLOT_BAR_EDGE);
        cv.hline(x0, x1, top, PLOT_BAR_EDGE);
        cv.hline(x0, x1, base, PLOT_BAR_EDGE);
    }
    cv.hline(L, L + pw, T + ph, PLOT_AXIS);
    cv.vline(L, T, T + ph, PLOT_AXIS);
    cv.vline(L + pw, T, T + ph, PLOT_AXIS);
    cv.hline(L, L + pw, T, PLOT_AXIS);
    cv.img
}

/// Render a horizontal box plot from the shared descriptive model's
/// quartiles and extremes.
fn render_boxplot(d: &Descriptive) -> image::RgbImage {
    const L: i32 = 40;
    const R: i32 = 20;
    const T: i32 = 24;
    const B: i32 = 52;
    let pw = super::mathgraf::IMG_W as i32 - L - R;
    let ph = super::mathgraf::IMG_H as i32 - T - B;
    let mut cv = super::mathgraf::Canvas::new();
    let span = d.max - d.min;
    let pad = if span > 0.0 { span * 0.08 } else { 1.0 };
    let (xmin, xmax) = (d.min - pad, d.max + pad);
    let xspan = (xmax - xmin).max(1e-12);
    let mx = |x: f64| L + ((x - xmin) / xspan * pw as f64).round() as i32;
    let xstep = super::mathgraf::nice_step(xspan / 7.0);
    let mut xt = (xmin / xstep).ceil() * xstep;
    let mut n = 0;
    while xt <= xmax + xstep * 1e-9 && n < 12 {
        let px = mx(xt);
        cv.vline(px, T, T + ph, PLOT_GRID);
        let lab = super::mathgraf::fmt_tick(xt, xstep);
        cv.text(px - super::mathgraf::Canvas::text_w(&lab) / 2, T + ph + 10, &lab, PLOT_INK);
        xt += xstep;
        n += 1;
    }
    let mid = T + ph / 2;
    let half = (ph / 5).max(20);
    let (xminp, q1p, medp, q3p, xmaxp) = (mx(d.min), mx(d.q1), mx(d.median), mx(d.q3), mx(d.max));
    cv.hline(xminp, q1p, mid, PLOT_AXIS);
    cv.hline(q3p, xmaxp, mid, PLOT_AXIS);
    cv.vline(xminp, mid - half / 2, mid + half / 2, PLOT_AXIS);
    cv.vline(xmaxp, mid - half / 2, mid + half / 2, PLOT_AXIS);
    cv.fill_rect(q1p, mid - half, q3p, mid + half, PLOT_BOX_FILL);
    cv.vline(q1p, mid - half, mid + half, PLOT_BAR);
    cv.vline(q3p, mid - half, mid + half, PLOT_BAR);
    cv.hline(q1p, q3p, mid - half, PLOT_BAR);
    cv.hline(q1p, q3p, mid + half, PLOT_BAR);
    cv.vline(medp, mid - half, mid + half, PLOT_RED);
    cv.vline(medp + 1, mid - half, mid + half, PLOT_RED);
    cv.hline(L, L + pw, T + ph, PLOT_AXIS);
    cv.vline(L, T, T + ph, PLOT_AXIS);
    cv.vline(L + pw, T, T + ph, PLOT_AXIS);
    cv.hline(L, L + pw, T, PLOT_AXIS);
    cv.img
}

/// Render data points and a fitted regression curve.
fn render_regression(reg: &Regression, xs: &[f64], ys: &[f64]) -> image::RgbImage {
    const L: i32 = 76;
    const R: i32 = 20;
    const T: i32 = 24;
    const B: i32 = 52;
    let pw = super::mathgraf::IMG_W as i32 - L - R;
    let ph = super::mathgraf::IMG_H as i32 - T - B;
    let mut cv = super::mathgraf::Canvas::new();
    let (xmin0, xmax0) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
    let xpad = if xmax0 > xmin0 { (xmax0 - xmin0) * 0.08 } else { 1.0 };
    let (xmin, xmax) = (xmin0 - xpad, xmax0 + xpad);
    let mut curve: Vec<Option<(f64, f64)>> = Vec::new();
    for i in 0..=240 {
        let x = xmin + (xmax - xmin) * i as f64 / 240.0;
        if reg.kind == RegressionKind::Power && x <= 0.0 {
            curve.push(None);
            continue;
        }
        let y = reg.predict(x);
        curve.push((y.is_finite() && y.abs() < 1e100).then_some((x, y)));
    }
    let mut yvals: Vec<f64> = ys.to_vec();
    yvals.extend(curve.iter().flatten().map(|(_, y)| *y));
    yvals.retain(|y| y.is_finite());
    let (ymin0, ymax0) = yvals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| (a.min(*y), b.max(*y)));
    let ypad = if ymax0 > ymin0 { (ymax0 - ymin0) * 0.08 } else { 1.0 };
    let (ymin, ymax) = (ymin0 - ypad, ymax0 + ypad);
    let xspan = (xmax - xmin).max(1e-12);
    let yspan = (ymax - ymin).max(1e-12);
    let mx = |x: f64| L + ((x - xmin) / xspan * pw as f64).round() as i32;
    let my = |y: f64| T + ((ymax - y) / yspan * ph as f64).round() as i32;
    let xstep = super::mathgraf::nice_step(xspan / 7.0);
    let ystep = super::mathgraf::nice_step(yspan / 6.0);
    let mut xt = (xmin / xstep).ceil() * xstep;
    let mut n = 0;
    while xt <= xmax + xstep * 1e-9 && n < 12 {
        let px = mx(xt);
        cv.vline(px, T, T + ph, PLOT_GRID);
        let lab = super::mathgraf::fmt_tick(xt, xstep);
        cv.text(px - super::mathgraf::Canvas::text_w(&lab) / 2, T + ph + 10, &lab, PLOT_INK);
        xt += xstep;
        n += 1;
    }
    let mut yt = (ymin / ystep).ceil() * ystep;
    let mut n = 0;
    while yt <= ymax + ystep * 1e-9 && n < 12 {
        let py = my(yt);
        cv.hline(L, L + pw, py, PLOT_GRID);
        let lab = super::mathgraf::fmt_tick(yt, ystep);
        cv.text(L - 10 - super::mathgraf::Canvas::text_w(&lab), py - 7, &lab, PLOT_INK);
        yt += ystep;
        n += 1;
    }
    let (zx, zy) = (mx(0.0).clamp(L, L + pw), my(0.0).clamp(T, T + ph));
    cv.vline(zx, T, T + ph, PLOT_AXIS);
    cv.hline(L, L + pw, zy, PLOT_AXIS);
    let mut prev: Option<(i32, i32)> = None;
    for p in &curve {
        let cur = p.map(|(x, y)| (mx(x), my(y)));
        if let (Some((ax, ay)), Some((bx, by))) = (prev, cur) {
            let inside = |x: i32, y: i32| x >= L && x <= L + pw && y >= T && y <= T + ph;
            if (inside(ax, ay) || inside(bx, by)) && (by - ay).abs() <= ph * 2 {
                cv.line(ax.clamp(L, L + pw), ay.clamp(T, T + ph), bx.clamp(L, L + pw), by.clamp(T, T + ph), PLOT_BAR, true);
            }
        }
        prev = cur;
    }
    for (x, y) in xs.iter().zip(ys) {
        let px = mx(*x);
        let py = my(*y);
        if px >= L && px <= L + pw && py >= T && py <= T + ph {
            cv.fill_rect(px - 3, py - 3, px + 3, py + 3, PLOT_RED);
            cv.vline(px, py - 4, py + 4, PLOT_RED);
            cv.hline(px - 4, px + 4, py, PLOT_RED);
        }
    }
    cv.hline(L, L + pw, T, PLOT_AXIS);
    cv.hline(L, L + pw, T + ph, PLOT_AXIS);
    cv.vline(L, T, T + ph, PLOT_AXIS);
    cv.vline(L + pw, T, T + ph, PLOT_AXIS);
    cv.img
}

// ---------------------------------------------------------------------------
// Param and data parsing helpers
// ---------------------------------------------------------------------------

fn parse_da_number(text: &str) -> Result<f64, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("empty number".into());
    }
    let normalized = t.replace(',', ".");
    let n = normalized.parse::<f64>().map_err(|_| format!("\"{t}\" is not a number"))?;
    if !n.is_finite() {
        return Err(format!("\"{t}\" is not a finite number"));
    }
    Ok(n)
}

fn param_text(v: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(raw) = v.get(*key)
            && !raw.is_null()
        {
            match raw {
                Value::String(s) if !s.trim().is_empty() => return Some(s.trim().to_string()),
                Value::Number(n) => return Some(n.to_string()),
                Value::String(_) => {}
                Value::Bool(b) => return Some(b.to_string()),
                _ => {}
            }
        }
    }
    None
}

fn param_number(v: &Value, keys: &[&str]) -> Result<Option<f64>, CmdError> {
    let Some(text) = param_text(v, keys) else { return Ok(None) };
    parse_da_number(&text).map(Some).map_err(CmdError::Params)
}

fn param_bool(v: &Value, key: &str, default: bool) -> Result<bool, CmdError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(default),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "ja" | "yes" | "on" => Ok(true),
            "false" | "0" | "nej" | "no" | "off" => Ok(false),
            _ => Err(CmdError::Params(format!("`{key}` must be true or false"))),
        },
        Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or(0.0) != 0.0),
        _ => Err(CmdError::Params(format!("`{key}` must be true or false"))),
    }
}

/// Parse a comma/semicolon/space separated number list; Danish decimal commas
/// are accepted (e.g. `1,5; 2,5; 3`).
fn parse_numbers_text(text: &str) -> Result<Vec<f64>, CmdError> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(Vec::new());
    }
    let mut tokens: Vec<String> = Vec::new();
    if t.contains(';') || t.contains('\n') || t.contains('\r') {
        for part in t.split([';', '\n', '\r']) {
            for token in part.split_whitespace() {
                tokens.push(token.trim_matches(',').to_string());
            }
        }
    } else {
        for part in split_top_decimal(t) {
            for token in part.split_whitespace() {
                let token = token.trim_matches(',');
                if !token.is_empty() {
                    tokens.push(token.to_string());
                }
            }
        }
    }
    let mut values = Vec::with_capacity(tokens.len());
    for token in tokens {
        values.push(parse_da_number(&token).map_err(CmdError::Params)?);
    }
    Ok(values)
}

fn numbers_from_value(raw: &Value) -> Result<Vec<f64>, CmdError> {
    if let Some(arr) = raw.as_array() {
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let n = if let Some(x) = item.as_f64() {
                x
            } else if let Some(s) = item.as_str() {
                parse_da_number(s).map_err(CmdError::Params)?
            } else {
                return Err(CmdError::Params("data values must be numbers".into()));
            };
            if !n.is_finite() {
                return Err(CmdError::Params("data values must be finite".into()));
            }
            out.push(n);
        }
        return Ok(out);
    }
    if let Some(s) = raw.as_str() {
        return parse_numbers_text(s);
    }
    Err(CmdError::Params("data must be a list of numbers or a text list".into()))
}

fn values_input(s: &Session, v: &Value) -> Result<Option<Vec<f64>>, CmdError> {
    for key in ["values", "data"] {
        if let Some(raw) = v.get(key)
            && !raw.is_null()
            && !(raw.as_str().is_some_and(|x| x.trim().is_empty()))
        {
            return numbers_from_value(raw).map(Some);
        }
    }
    let selection = s.selected_text();
    if selection.trim().is_empty() { Ok(None) } else { parse_numbers_text(&selection).map(Some) }
}

fn parse_pairs_text(text: &str) -> Result<Vec<(f64, f64)>, CmdError> {
    let mut points = Vec::new();
    for record in text.split([';', '\n', '\r']).map(str::trim).filter(|r| !r.is_empty()) {
        // Whitespace separates x and y (so `1,5 2,5` works with Danish
        // decimal commas); comma/tab fallback handles `1,2` as two integers.
        let mut parts: Vec<&str> =
            record.split(|c: char| c == '\t' || c.is_whitespace()).map(|p| p.trim_matches(',')).filter(|p| !p.is_empty()).collect();
        if parts.len() == 1 {
            parts = record.split([',', '\t']).map(str::trim).filter(|p| !p.is_empty()).collect();
        }
        if parts.len() != 2 {
            return Err(CmdError::Params("each point must have two numbers x and y, e.g. \"1 2; 2 4; 3 5\"".into()));
        }
        let x = parse_da_number(parts[0]).map_err(CmdError::Params)?;
        let y = parse_da_number(parts[1]).map_err(CmdError::Params)?;
        points.push((x, y));
    }
    Ok(points)
}

fn pairs_input(s: &Session, v: &Value) -> Result<Option<Vec<(f64, f64)>>, CmdError> {
    if let (Some(xs), Some(ys)) = (v.get("x").and_then(Value::as_array), v.get("y").and_then(Value::as_array)) {
        if xs.len() != ys.len() {
            return Err(CmdError::Params("`x` and `y` must have the same length".into()));
        }
        let xs = numbers_from_value(&Value::Array(xs.clone()))?;
        let ys = numbers_from_value(&Value::Array(ys.clone()))?;
        return Ok(Some(xs.into_iter().zip(ys).collect()));
    }
    if let Some(raw) = v.get("data").or_else(|| v.get("points"))
        && !raw.is_null()
        && !raw.as_str().is_some_and(|x| x.trim().is_empty())
    {
        if let Some(text) = raw.as_str() {
            return parse_pairs_text(text).map(Some);
        }
        if let Some(arr) = raw.as_array() {
            let mut points = Vec::with_capacity(arr.len());
            for item in arr {
                if let Some(pair) = item.as_array()
                    && pair.len() >= 2
                {
                    let x = pair[0].as_f64().or_else(|| pair[0].as_str().and_then(|t| parse_da_number(t).ok()));
                    let y = pair[1].as_f64().or_else(|| pair[1].as_str().and_then(|t| parse_da_number(t).ok()));
                    if let (Some(x), Some(y)) = (x, y)
                        && x.is_finite()
                        && y.is_finite()
                    {
                        points.push((x, y));
                        continue;
                    }
                }
                if let Some(obj) = item.as_object() {
                    let x = obj.get("x").and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|t| parse_da_number(t).ok())));
                    let y = obj.get("y").and_then(|y| y.as_f64().or_else(|| y.as_str().and_then(|t| parse_da_number(t).ok())));
                    if let (Some(x), Some(y)) = (x, y) {
                        points.push((x, y));
                        continue;
                    }
                }
                return Err(CmdError::Params("each regression point must be [x, y]".into()));
            }
            return Ok(Some(points));
        }
    }
    let selection = s.selected_text();
    if selection.trim().is_empty() { Ok(None) } else { parse_pairs_text(&selection).map(Some) }
}

fn scalar_input(s: &Session, v: &Value, keys: &[&str]) -> Result<Option<f64>, CmdError> {
    if let Some(n) = param_number(v, keys)? {
        return Ok(Some(n));
    }
    let selection = s.selected_text();
    if selection.trim().is_empty() {
        return Ok(None);
    }
    match parse_da_number(&selection) {
        Ok(n) => Ok(Some(n)),
        Err(_) => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Descriptive statistics: inserts a formatted statistics table and also
/// returns the values as JSON for scripts.
pub(crate) fn describe(s: &mut Session, v: &Value) -> CmdResult {
    let Some(values) = values_input(s, v)? else {
        return open_form(s, "math.deskriptiv", "Descriptive statistics", &[("values", "Data (comma, semicolon or space separated)", "", true)]);
    };
    let d = descriptive(&values)?;
    let rows = vec![
        vec!["Statistik".to_string(), "Værdi".to_string()],
        vec!["Antal (n)".to_string(), d.n.to_string()],
        vec!["Middelværdi".to_string(), fmt_da(d.mean)],
        vec!["Median".to_string(), fmt_da(d.median)],
        vec!["Minimum".to_string(), fmt_da(d.min)],
        vec!["Q1".to_string(), fmt_da(d.q1)],
        vec!["Q3".to_string(), fmt_da(d.q3)],
        vec!["Maksimum".to_string(), fmt_da(d.max)],
        vec!["IQR".to_string(), fmt_da(d.iqr)],
        vec!["Varians".to_string(), fmt_da(d.variance)],
        vec!["Standardafvigelse".to_string(), fmt_da(d.std)],
    ];
    insert_table(s, &rows, true)?;
    s.status = "Descriptive statistics inserted".to_string();
    Ok(json!({
        "n": d.n,
        "mean": d.mean,
        "median": d.median,
        "min": d.min,
        "max": d.max,
        "q1": d.q1,
        "q3": d.q3,
        "iqr": d.iqr,
        "variance": d.variance,
        "std": d.std,
    }))
}

fn normal_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(x) = scalar_input(s, v, &["x", "value", "z"])? else {
        return open_form(
            s,
            "math.normalfordeling",
            "Normal distribution",
            &[("x", "x", "", false), ("mu", "Mean (μ)", "0", false), ("sigma", "Standard deviation (σ)", "1", false)],
        );
    };
    let mu = param_number(v, &["mu", "mean"])?.unwrap_or(0.0);
    let sigma = param_number(v, &["sigma", "std"])?.unwrap_or(1.0);
    if sigma <= 0.0 {
        return Err(fail("sigma must be positive"));
    }
    let z = (x - mu) / sigma;
    let p = normal_cdf(z);
    let lines = vec![
        format!("Normalfordeling med μ = {} og σ = {}", fmt_da(mu), fmt_da(sigma)),
        format!("P(X ≤ {}) = {}", fmt_da(x), fmt_da(p)),
        format!("P(X ≥ {}) = {}", fmt_da(x), fmt_da(1.0 - p)),
        format!("z = {}", fmt_da(z)),
    ];
    insert_lines(s, &lines)?;
    s.status = "Normal distribution inserted".to_string();
    Ok(json!({"x": x, "mu": mu, "sigma": sigma, "z": z, "p": p, "tail": 1.0 - p}))
}

fn normal_quantile_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(p) = scalar_input(s, v, &["p", "probability"])? else {
        return open_form(
            s,
            "math.normalkvantil",
            "Normal quantile",
            &[("p", "Probability p (0..1)", "0,975", false), ("mu", "Mean (μ)", "0", false), ("sigma", "Standard deviation (σ)", "1", false)],
        );
    };
    let mu = param_number(v, &["mu", "mean"])?.unwrap_or(0.0);
    let sigma = param_number(v, &["sigma", "std"])?.unwrap_or(1.0);
    if sigma <= 0.0 {
        return Err(fail("sigma must be positive"));
    }
    if !(0.0..1.0).contains(&p) {
        return Err(fail("p must be between 0 and 1"));
    }
    let z = normal_quantile(p);
    let x = mu + sigma * z;
    let lines = vec![
        format!("Normalfordeling med μ = {} og σ = {}", fmt_da(mu), fmt_da(sigma)),
        format!("Kvantil for p = {}: z = {}, x = {}", fmt_da(p), fmt_da(z), fmt_da(x)),
    ];
    insert_lines(s, &lines)?;
    s.status = "Normal quantile inserted".to_string();
    Ok(json!({"p": p, "mu": mu, "sigma": sigma, "z": z, "x": x}))
}

fn binomial_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let n = param_number(v, &["n", "trials"])?;
    let p = param_number(v, &["p", "probability"])?;
    let k = param_number(v, &["k", "successes"])?;
    let (Some(n), Some(p), Some(k)) = (n, p, k) else {
        return open_form(
            s,
            "math.binomial",
            "Binomial distribution",
            &[("n", "Number of trials n", "10", false), ("p", "Probability p", "0,5", false), ("k", "Successes k", "3", false)],
        );
    };
    if n < 0.0 || n.fract() != 0.0 || n > 1_000_000.0 {
        return Err(fail("n must be a whole number between 0 and 1000000"));
    }
    if k < 0.0 || k.fract() != 0.0 {
        return Err(fail("k must be a whole number >= 0"));
    }
    if !(0.0..=1.0).contains(&p) {
        return Err(fail("p must be between 0 and 1"));
    }
    let (n, k) = (n as u64, k as u64);
    let cdf = binomial_cdf(n, p, k);
    let pmf = if k > n {
        0.0
    } else if p == 0.0 {
        if k == 0 { 1.0 } else { 0.0 }
    } else if p == 1.0 {
        if k == n { 1.0 } else { 0.0 }
    } else if k == 0 {
        binomial_cdf(n, p, 0)
    } else {
        (binomial_cdf(n, p, k) - binomial_cdf(n, p, k - 1)).clamp(0.0, 1.0)
    };
    let lines = vec![
        format!("Binomialfordeling med n = {n} og p = {}", fmt_da(p)),
        format!("P(X ≤ {k}) = {}", fmt_da(cdf)),
        format!("P(X = {k}) = {}", fmt_da(pmf)),
    ];
    insert_lines(s, &lines)?;
    s.status = "Binomial probability inserted".to_string();
    Ok(json!({"n": n, "p": p, "k": k, "cdf": cdf, "pmf": pmf}))
}

fn confidence_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(values) = values_input(s, v)? else {
        return open_form(
            s,
            "math.konfidens",
            "Confidence interval",
            &[
                ("values", "Data (comma, semicolon or space separated)", "", true),
                ("confidence", "Confidence (0.95 or 95%)", "0,95", false),
                ("sigma", "Known σ (optional, for z interval)", "", false),
            ],
        );
    };
    let mut confidence = param_number(v, &["confidence", "level"])?.unwrap_or(0.95);
    if confidence > 1.0 && confidence <= 100.0 {
        confidence /= 100.0;
    }
    if !(0.0..1.0).contains(&confidence) {
        return Err(fail("confidence must be between 0 and 1 (or 0 and 100 %)"));
    }
    let sigma = param_number(v, &["sigma", "std"])?;
    let ci = if let Some(sigma) = sigma { confidence_mean(&values, confidence, sigma)? } else { confidence_mean_t(&values, confidence)? };
    let method = if sigma.is_some() { "z (kendt σ)" } else { "t" };
    let lines = vec![
        format!("{} % konfidensinterval for middelværdien: [{}, {}]", fmt_da(ci.confidence), fmt_da(ci.lower), fmt_da(ci.upper)),
        format!("Middelværdi = {}, n = {}, metode = {method}", fmt_da(ci.estimate), values.len()),
    ];
    insert_lines(s, &lines)?;
    s.status = "Confidence interval inserted".to_string();
    Ok(json!({
        "estimate": ci.estimate,
        "lower": ci.lower,
        "upper": ci.upper,
        "confidence": ci.confidence / 100.0,
        "method": if sigma.is_some() { "z" } else { "t" },
        "n": values.len(),
    }))
}

fn ttest_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(values) = values_input(s, v)? else {
        return open_form(
            s,
            "math.ttest",
            "One-sample t-test",
            &[
                ("values", "Data (comma, semicolon or space separated)", "", true),
                ("mu", "Hypothesized mean μ₀", "0", false),
                ("alpha", "Significance level α", "0,05", false),
            ],
        );
    };
    let mu0 = param_number(v, &["mu", "mu0", "mean"])?.unwrap_or(0.0);
    let alpha = param_number(v, &["alpha"])?.unwrap_or(0.05);
    let ht = t_test_one_sample(&values, mu0, alpha)?;
    let decision = if ht.reject_null { "Forkast H0" } else { "Forkast ikke H0" };
    let lines = vec![
        format!("Et-udvalgs t-test: H0: μ = {}", fmt_da(mu0)),
        format!("t = {}, p = {}, df = {}, α = {}", fmt_da(ht.statistic), fmt_da(ht.p_value), values.len() - 1, fmt_da(ht.alpha)),
        decision.to_string(),
    ];
    insert_lines(s, &lines)?;
    s.status = "t-test inserted".to_string();
    Ok(json!({"statistic": ht.statistic, "p": ht.p_value, "alpha": ht.alpha, "reject": ht.reject_null, "decision": decision, "df": values.len() - 1}))
}

fn chisquared_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let has_obs = has_param(v, "observed");
    let has_exp = has_param(v, "expected");
    let (observed, expected) = if has_obs || has_exp {
        let obs = v.get("observed").map(numbers_from_value).transpose()?.unwrap_or_default();
        let exp = v.get("expected").map(numbers_from_value).transpose()?.unwrap_or_default();
        if !has_obs || !has_exp {
            return Err(CmdError::Params("give both `observed` and `expected` counts".into()));
        }
        (obs, exp)
    } else {
        let selection = s.selected_text();
        if selection.trim().is_empty() {
            return open_form(
                s,
                "math.chikvadrat",
                "Chi-squared test",
                &[
                    ("observed", "Observed counts (semicolon separated or list)", "", true),
                    ("expected", "Expected counts", "", true),
                    ("alpha", "Significance level α", "0,05", false),
                ],
            );
        }
        let parts: Vec<&str> = selection.split(';').collect();
        if parts.len() != 2 {
            return Err(fail("select observed and expected counts separated by ';'"));
        }
        (parse_numbers_text(parts[0])?, parse_numbers_text(parts[1])?)
    };
    let stat = chi_squared(&observed, &expected)?;
    let dof = match param_number(v, &["df", "dof"])? {
        Some(d) if d >= 1.0 && d.fract() == 0.0 => d as usize,
        Some(_) => return Err(fail("df must be a positive whole number")),
        None => observed.len().saturating_sub(1),
    };
    if dof == 0 {
        return Err(fail("a chi-squared test needs at least two categories"));
    }
    let alpha = param_number(v, &["alpha"])?.unwrap_or(0.05);
    if !(0.0..1.0).contains(&alpha) {
        return Err(fail("alpha must be between 0 and 1"));
    }
    let p = chi_squared_p(stat, dof as f64);
    let reject = p < alpha;
    let decision = if reject { "Forkast H0" } else { "Forkast ikke H0" };
    let lines =
        vec![format!("Chi-i-anden test: χ² = {}, p = {}, df = {}, α = {}", fmt_da(stat), fmt_da(p), dof, fmt_da(alpha)), decision.to_string()];
    insert_lines(s, &lines)?;
    s.status = "Chi-squared test inserted".to_string();
    Ok(json!({"statistic": stat, "p": p, "df": dof, "alpha": alpha, "reject": reject, "decision": decision}))
}

fn regression_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(points) = pairs_input(s, v)? else {
        return open_form(
            s,
            "math.regression",
            "Regression",
            &[
                ("data", "Points: x y; x y; … (one pair per ; or line)", "", true),
                ("model", "linear | exponential | power | polynomial", "linear", false),
                ("degree", "Polynomial degree (1..8)", "2", false),
                ("plot", "Plot (true/false)", "true", false),
            ],
        );
    };
    let kind = match param_text(v, &["model", "type", "kind"]) {
        None => RegressionKind::Linear,
        Some(name) => RegressionKind::parse(&name)
            .ok_or_else(|| CmdError::Params(format!("unknown regression model `{name}`; use linear, exponential, power or polynomial")))?,
    };
    let degree = match param_number(v, &["degree", "order"])? {
        None => 2,
        Some(d) if d >= 1.0 && d.fract() == 0.0 && d <= 8.0 => d as usize,
        Some(_) => return Err(fail("polynomial degree must be a whole number between 1 and 8")),
    };
    let plot = param_bool(v, "plot", true)?;
    let req = regression(&points, kind, degree)?;
    let xs: Vec<f64> = points.iter().map(|(x, _)| *x).collect();
    let ys: Vec<f64> = points.iter().map(|(_, y)| *y).collect();
    let mut lines =
        vec![format!("{}: {}", kind.label_da(), req.equation()), format!("R² = {}", fmt_da(req.r_squared)), format!("n = {}", points.len())];
    if kind == RegressionKind::Polynomial {
        lines.push(format!("Grad = {}", req.degree));
    }
    insert_lines(s, &lines)?;
    let mut rows = vec![vec!["x".to_string(), "y".to_string(), "Forventet y".to_string(), "Residual".to_string()]];
    for (i, (x, y)) in points.iter().enumerate() {
        rows.push(vec![fmt_da(*x), fmt_da(*y), fmt_da(req.predicted[i]), fmt_da(req.residuals[i])]);
    }
    insert_table(s, &rows, true)?;
    if plot {
        let img = render_regression(&req, &xs, &ys);
        let png = png_bytes(img)?;
        let alt = format!("{}: {} (R² = {})", kind.label_da(), req.equation(), fmt_da(req.r_squared));
        insert_picture(s, &png, &alt)?;
    }
    s.status = "Regression inserted".to_string();
    Ok(json!({
        "kind": kind.id(),
        "degree": req.degree,
        "equation": req.equation(),
        "coefficients": req.coefficients,
        "rSquared": req.r_squared,
        "predicted": req.predicted,
        "residuals": req.residuals,
        "n": points.len(),
    }))
}

fn histogram_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(values) = values_input(s, v)? else {
        return open_form(
            s,
            "math.histogram",
            "Histogram",
            &[("values", "Data (comma, semicolon or space separated)", "", true), ("bins", "Bins (empty = automatic)", "", false)],
        );
    };
    let bins = match param_number(v, &["bins", "binCount"])? {
        None => 0,
        Some(b) if b >= 0.0 && b.fract() == 0.0 && b <= 100.0 => b as usize,
        Some(_) => return Err(fail("bins must be a whole number between 0 and 100")),
    };
    let h = histogram(&values, bins)?;
    let d = descriptive(&values)?;
    let lines = vec![format!("Histogram: n = {}, bins = {}, middelværdi = {}, standardafvigelse = {}", d.n, h.bins(), fmt_da(d.mean), fmt_da(d.std))];
    insert_lines(s, &lines)?;
    let mut rows = vec![vec!["Interval".to_string(), "Frekvens".to_string()]];
    for i in 0..h.bins() {
        rows.push(vec![format!("{} – {}", fmt_da(h.edges[i]), fmt_da(h.edges[i + 1])), h.counts[i].to_string()]);
    }
    insert_table(s, &rows, true)?;
    let img = render_histogram(&h);
    let png = png_bytes(img)?;
    let alt = format!("Histogram med {} bins og {} værdier", h.bins(), values.len());
    insert_picture(s, &png, &alt)?;
    s.status = "Histogram inserted".to_string();
    Ok(json!({"bins": h.bins(), "edges": h.edges, "counts": h.counts, "n": d.n, "mean": d.mean, "std": d.std}))
}

fn boxplot_cmd(s: &mut Session, v: &Value) -> CmdResult {
    let Some(values) = values_input(s, v)? else {
        return open_form(s, "math.boksplot", "Box plot", &[("values", "Data (comma, semicolon or space separated)", "", true)]);
    };
    let d = descriptive(&values)?;
    let lines = vec![
        format!("Boksplot: n = {}", d.n),
        format!("Min = {}, Q1 = {}, Median = {}, Q3 = {}, Maks = {}", fmt_da(d.min), fmt_da(d.q1), fmt_da(d.median), fmt_da(d.q3), fmt_da(d.max)),
        format!("IQR = {}, middelværdi = {}", fmt_da(d.iqr), fmt_da(d.mean)),
    ];
    insert_lines(s, &lines)?;
    let img = render_boxplot(&d);
    let png = png_bytes(img)?;
    let alt =
        format!("Boksplot: min {}, Q1 {}, median {}, Q3 {}, maks {}", fmt_da(d.min), fmt_da(d.q1), fmt_da(d.median), fmt_da(d.q3), fmt_da(d.max));
    insert_picture(s, &png, &alt)?;
    s.status = "Box plot inserted".to_string();
    Ok(json!({
        "n": d.n,
        "min": d.min,
        "q1": d.q1,
        "median": d.median,
        "q3": d.q3,
        "max": d.max,
        "iqr": d.iqr,
        "mean": d.mean,
        "std": d.std,
    }))
}

/// The statistics and probability command group. All commands compute
/// locally in Rust, insert formatted text/tables/pictures into the document,
/// and open a math form when clicked without data.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.deskriptiv", "Descriptive statistics", "Math › Statistics", describe)
            .params(r#"{"values"?: [number, …] or \"1, 2, 3\"} (or select numbers)"#),
        CommandSpec::new("math.binomial", "Binomial distribution", "Math › Statistics", binomial_cmd)
            .params(r#"{"n": whole, "p": 0..1, "k": whole}"#),
        CommandSpec::new("math.normalfordeling", "Normal distribution", "Math › Statistics", normal_cmd)
            .params(r#"{"x": number, "mu"?: mean, "sigma"?: std > 0}"#),
        CommandSpec::new("math.normalkvantil", "Normal quantile", "Math › Statistics", normal_quantile_cmd)
            .params(r#"{"p": 0..1, "mu"?: mean, "sigma"?: std > 0}"#),
        CommandSpec::new("math.konfidens", "Confidence interval", "Math › Statistics", confidence_cmd)
            .params(r#"{"values"?: [number], "confidence"?: 0.95, "sigma"?: known std (z interval)}"#),
        CommandSpec::new("math.ttest", "One-sample t-test", "Math › Statistics", ttest_cmd)
            .params(r#"{"values"?: [number], "mu"?: hypothesized mean, "alpha"?: 0.05}"#),
        CommandSpec::new("math.chikvadrat", "Chi-squared test", "Math › Statistics", chisquared_cmd)
            .params(r#"{"observed": [number], "expected": [number], "alpha"?: 0.05, "df"?: integer}"#),
        CommandSpec::new("math.regression", "Regression", "Math › Statistics", regression_cmd)
            .params(r#"{"data"?: [[x, y], …] or \"1 2; 2 4\", "model"?: linear|exponential|power|polynomial, "degree"?: 2, "plot"?: true}"#),
        CommandSpec::new("math.histogram", "Histogram", "Math › Statistics", histogram_cmd)
            .params(r#"{"values"?: [number], "bins"?: whole (empty = automatic)}"#),
        CommandSpec::new("math.boksplot", "Box plot", "Math › Statistics", boxplot_cmd).params(r#"{"values"?: [number]}"#),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_dataset_is_refused() {
        assert_eq!(descriptive(&[]).unwrap_err().math_kind(), Some(crate::MathErrorKind::Input));
        assert_eq!(validate(&[]).unwrap_err().math_kind(), Some(crate::MathErrorKind::Input));
        assert_eq!(confidence_mean(&[], 0.95, 1.0).unwrap_err().math_kind(), Some(crate::MathErrorKind::Input));
        assert_eq!(chi_squared(&[], &[]).unwrap_err().math_kind(), Some(crate::MathErrorKind::Input));
    }

    #[test]
    fn descriptive_command_exposes_input_kind() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        let err = s.run("math.deskriptiv", &json!({"values": []})).unwrap_err();
        assert_eq!(err.math_kind(), Some(crate::MathErrorKind::Input));
        assert!(err.to_string().contains("empty"), "{err}");
    }

    #[test]
    fn nan_value_is_refused() {
        assert!(validate(&[1.0, f64::NAN]).is_err());
        assert!(descriptive(&[1.0, f64::INFINITY]).is_err());
    }

    #[test]
    fn size_mismatch_is_refused() {
        assert!(chi_squared(&[1.0, 2.0], &[1.0]).is_err());
    }

    #[test]
    fn descriptive_matches_known_values() {
        let d = descriptive(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap();
        assert_eq!(d.n, 6);
        assert!((d.mean - 3.5).abs() < 1e-9);
        assert!((d.median - 3.5).abs() < 1e-9);
        assert!((d.q1 - 2.25).abs() < 1e-9);
        assert!((d.q3 - 4.75).abs() < 1e-9);
        assert!((d.iqr - 2.5).abs() < 1e-9);
        // Sample variance (n-1): SS=17.5, var=17.5/5=3.5, std=sqrt(3.5)~1.8708.
        assert!((d.variance - 3.5).abs() < 1e-9);
        assert!((d.std - 3.5_f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn special_functions_match_known_reference_values() {
        assert!((lgamma(5.0) - 24.0_f64.ln()).abs() < 1e-12, "{}", lgamma(5.0));
        assert!((lgamma(0.5) - std::f64::consts::PI.sqrt().ln()).abs() < 1e-12, "{}", lgamma(0.5));
        assert!((beta_reg(4.0, 7.0, 0.5) - 0.828125).abs() < 1e-8, "{}", beta_reg(4.0, 7.0, 0.5));
        assert!((binomial_cdf(10, 0.5, 3) - 0.171875).abs() < 1e-6, "{}", binomial_cdf(10, 0.5, 3));
        assert!((binomial_cdf(10, 0.5, 10) - 1.0).abs() < 1e-12);
        assert!((chi_squared_p(20.0, 3.0) - 0.00017).abs() < 2e-5, "{}", chi_squared_p(20.0, 3.0));
        assert!((t_critical_two_sided(0.95, 10.0) - 2.228).abs() < 1e-3, "{}", t_critical_two_sided(0.95, 10.0));
        assert!((t_p_two_sided(2.228, 10.0) - 0.05).abs() < 1e-3, "{}", t_p_two_sided(2.228, 10.0));
    }

    #[test]
    fn normal_cdf_known_values() {
        let c0 = normal_cdf(0.0);
        let c196 = normal_cdf(1.96);
        let c2 = normal_cdf(2.0);
        assert!((c0 - 0.5).abs() < 1e-9, "cdf(0)={c0}");
        assert!((c196 - 0.975).abs() < 5e-4, "cdf(1.96)={c196}");
        assert!((c2 - 0.97725).abs() < 5e-4, "cdf(2.0)={c2}");
    }

    #[test]
    fn normal_quantile_known_values() {
        assert!((normal_quantile(0.975) - 1.959964).abs() < 1e-3, "{}", normal_quantile(0.975));
        assert!((normal_quantile(0.995) - 2.575829).abs() < 1e-3, "{}", normal_quantile(0.995));
        assert!((normal_quantile(0.5) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn chi_squared_statistic_is_correct() {
        // The Pearson statistic itself is a simple sum: no special functions needed.
        let stat = chi_squared(&[10.0, 20.0, 30.0, 40.0], &[20.0; 4]).unwrap();
        let expect: f64 = [10.0_f64, 20.0, 30.0, 40.0].iter().map(|o| (o - 20.0_f64).powi(2) / 20.0).sum();
        assert!((stat - expect).abs() < 1e-9, "{stat} vs {expect}");
        // Expected counts must be positive and match observed size.
        assert!(chi_squared(&[1.0], &[0.0]).is_err());
    }

    #[test]
    fn confidence_interval_known_values() {
        // z-based CI: data mean 3.5, sigma = sqrt(3.5) ~ 1.8708, n=6, 95% -> z=1.96.
        let sigma = 3.5_f64.sqrt();
        let ci = confidence_mean(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 0.95, sigma).unwrap();
        let z = normal_quantile(0.975);
        let half = z * sigma / 6.0_f64.sqrt();
        assert!((ci.estimate - 3.5).abs() < 1e-9);
        assert!((ci.lower - (3.5 - half)).abs() < 1e-3, "lower={} half={}", ci.lower, half);
        assert!((ci.upper - (3.5 + half)).abs() < 1e-3);
    }

    #[test]
    fn t_test_statistic_is_correct() {
        // The t statistic itself: (mean - mu0) / (std / sqrt(n)).
        // For [3,4,5,6,7]: mean=5, std~1.581, n=5, mu0=4.5 -> t = 0.5/(1.581/2.236) = 0.707.
        let ht = t_test_one_sample(&[3.0, 4.0, 5.0, 6.0, 7.0], 4.5, 0.05).unwrap();
        assert!((ht.statistic - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{ht:?}");
        // The p-value and reject_null depend on the t CDF; the statistic is exact.
        assert!(ht.statistic.is_finite());
    }

    fn doc_text(s: &Session) -> String {
        let story = wordcraft_doc::StoryRef::Body;
        s.doc.para_paths(story).into_iter().filter_map(|p| s.doc.para(story, &p).map(|p| p.plain_text())).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn regression_models_fit_exact_data() {
        let linear = regression(&[(1.0, 3.0), (2.0, 5.0), (3.0, 7.0)], RegressionKind::Linear, 1).unwrap();
        assert!((linear.coefficients[0] - 2.0).abs() < 1e-9 && (linear.coefficients[1] - 1.0).abs() < 1e-9, "{linear:?}");
        assert!((linear.r_squared - 1.0).abs() < 1e-9);
        assert!(linear.residuals.iter().all(|r| r.abs() < 1e-9));
        assert_eq!(linear.equation(), "y = 2x + 1");

        let exp_points: Vec<(f64, f64)> = [0.0_f64, 1.0, 2.0, 3.0].iter().map(|x| (*x, 2.0 * (0.5 * x).exp())).collect();
        let exp = regression(&exp_points, RegressionKind::Exponential, 1).unwrap();
        assert!((exp.coefficients[0] - 2.0).abs() < 1e-8 && (exp.coefficients[1] - 0.5).abs() < 1e-8, "{exp:?}");
        assert!((exp.r_squared - 1.0).abs() < 1e-9);

        let pow_points: Vec<(f64, f64)> = [1.0_f64, 2.0, 3.0, 4.0].iter().map(|x| (*x, 3.0 * x.powi(2))).collect();
        let pow = regression(&pow_points, RegressionKind::Power, 1).unwrap();
        assert!((pow.coefficients[0] - 3.0).abs() < 1e-8 && (pow.coefficients[1] - 2.0).abs() < 1e-8, "{pow:?}");
        assert!((pow.r_squared - 1.0).abs() < 1e-9);

        let poly_points: Vec<(f64, f64)> = [-2.0_f64, -1.0, 0.0, 1.0, 2.0, 3.0].iter().map(|x| (*x, x * x + 2.0 * x + 1.0)).collect();
        let poly = regression(&poly_points, RegressionKind::Polynomial, 2).unwrap();
        for (got, want) in poly.coefficients.iter().zip([1.0, 2.0, 1.0]) {
            assert!((got - want).abs() < 1e-8, "{poly:?}");
        }
        assert!((poly.r_squared - 1.0).abs() < 1e-9);
    }

    #[test]
    fn regression_rejects_invalid_data() {
        assert!(regression(&[(1.0, 2.0)], RegressionKind::Linear, 1).is_err());
        assert!(regression(&[(1.0, 0.0), (2.0, 3.0)], RegressionKind::Exponential, 1).is_err());
        assert!(regression(&[(0.0, 1.0), (1.0, 2.0)], RegressionKind::Power, 1).is_err());
        assert!(regression(&[(1.0, 2.0), (1.0, 3.0)], RegressionKind::Linear, 1).is_err());
        assert!(regression(&[(1.0, 2.0), (2.0, 3.0)], RegressionKind::Polynomial, 2).is_err());
    }

    #[test]
    fn small_x_scale_linear_fit_works_and_danish_pairs_parse() {
        let tiny = regression(&[(1e-8, 1.0), (2e-8, 2.0)], RegressionKind::Linear, 1).unwrap();
        assert!((tiny.coefficients[0] - 1e8).abs() < 1e-2, "{tiny:?}");
        assert!(tiny.coefficients[1].abs() < 1e-6, "{tiny:?}");
        assert!((tiny.r_squared - 1.0).abs() < 1e-9);

        let parsed = parse_pairs_text("1,5 2,5; 2,5 4,5").unwrap();
        assert_eq!(parsed, vec![(1.5, 2.5), (2.5, 4.5)]);
        let fit = regression(&parsed, RegressionKind::Linear, 1).unwrap();
        assert!((fit.coefficients[0] - 2.0).abs() < 1e-9 && (fit.coefficients[1] + 0.5).abs() < 1e-9, "{fit:?}");
    }

    #[test]
    fn zero_variance_t_tests_and_intervals_are_refused() {
        let err = t_test_one_sample(&[2.0, 2.0, 2.0], 1.0, 0.05).unwrap_err();
        assert!(err.to_string().contains("zero standard deviation"), "{err}");
        let err = confidence_mean_t(&[2.0, 2.0, 2.0], 0.95).unwrap_err();
        assert!(err.to_string().contains("zero standard deviation"), "{err}");
        assert!(chi_squared(&[-1.0, 5.0], &[2.0, 2.0]).is_err());
    }

    #[test]
    fn binomial_point_probability_handles_p_zero_and_one() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        let zero = s.run("math.binomial", &json!({"n": 10, "p": 0, "k": 10})).unwrap();
        assert_eq!(zero["cdf"].as_f64().unwrap(), 1.0);
        assert_eq!(zero["pmf"].as_f64().unwrap(), 0.0);
        let zero0 = s.run("math.binomial", &json!({"n": 10, "p": 0, "k": 0})).unwrap();
        assert_eq!(zero0["cdf"].as_f64().unwrap(), 1.0);
        assert_eq!(zero0["pmf"].as_f64().unwrap(), 1.0);
        let one = s.run("math.binomial", &json!({"n": 10, "p": 1, "k": 10})).unwrap();
        assert_eq!(one["cdf"].as_f64().unwrap(), 1.0);
        assert_eq!(one["pmf"].as_f64().unwrap(), 1.0);
        let one9 = s.run("math.binomial", &json!({"n": 10, "p": 1, "k": 9})).unwrap();
        assert_eq!(one9["cdf"].as_f64().unwrap(), 0.0);
        assert_eq!(one9["pmf"].as_f64().unwrap(), 0.0);
    }

    #[test]
    fn histogram_counts_all_values() {
        let h = histogram(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0], 2).unwrap();
        assert_eq!(h.bins(), 2);
        assert_eq!(h.counts.iter().sum::<usize>(), 10);
        assert_eq!(h.counts, vec![5, 5]);
        assert_eq!(h.edges.first(), Some(&1.0));
        assert_eq!(h.edges.last(), Some(&10.0));
        let auto = histogram(&[1.0, 2.0, 3.0, 4.0, 5.0], 0).unwrap();
        assert_eq!(auto.counts.iter().sum::<usize>(), 5);
        let constant = histogram(&[2.0, 2.0, 2.0], 3).unwrap();
        assert_eq!(constant.counts, vec![3]);
    }

    #[test]
    fn commands_insert_formatted_document_content() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        let r = s.run("math.deskriptiv", &json!({"values": [1, 2, 3, 4, 5, 6]})).unwrap();
        assert_eq!(r["n"], 6);
        let text = doc_text(&s);
        assert!(text.contains("Middelværdi") && text.contains("3,5"), "{text}");
        assert!(s.doc.body.iter().any(|b| matches!(&**b, Block::Table(_))), "descriptive table missing");

        let r = s.run("math.normalfordeling", &json!({"x": "1,96"})).unwrap();
        assert!((r["p"].as_f64().unwrap() - 0.975).abs() < 5e-4);
        let r = s.run("math.normalkvantil", &json!({"p": 0.975})).unwrap();
        assert!((r["x"].as_f64().unwrap() - 1.959964).abs() < 2e-3);
        let r = s.run("math.binomial", &json!({"n": 10, "p": 0.5, "k": 3})).unwrap();
        assert!((r["cdf"].as_f64().unwrap() - 0.171875).abs() < 1e-4, "{r}");
        assert!((r["pmf"].as_f64().unwrap() - 0.1171875).abs() < 1e-4, "{r}");

        let r = s.run("math.konfidens", &json!({"values": [1, 2, 3, 4, 5, 6], "confidence": 0.95})).unwrap();
        assert!(r["lower"].as_f64().unwrap() < 3.5 && r["upper"].as_f64().unwrap() > 3.5, "{r}");
        let r = s.run("math.ttest", &json!({"values": [3, 4, 5, 6, 7], "mu": 4.5})).unwrap();
        assert!(r["statistic"].as_f64().unwrap() > 0.0, "{r}");
        let r = s.run("math.chikvadrat", &json!({"observed": [10, 20, 30, 40], "expected": [20, 20, 20, 20]})).unwrap();
        assert!((r["statistic"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{r}");
        assert_eq!(r["df"], 3);

        let text = doc_text(&s);
        for needle in ["Normalfordeling", "Kvantil for p", "Binomialfordeling", "konfidensinterval", "t-test", "Chi-i-anden"] {
            assert!(text.contains(needle), "missing {needle} in {text}");
        }
        assert!(!text.contains("{\"n\""), "raw JSON was inserted: {text}");
    }

    #[test]
    fn regression_histogram_boxplot_insert_tables_and_pictures() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        let media_before = s.doc.media.len();
        let r = s.run("math.regression", &json!({"data": [[1, 3], [2, 5], [3, 7]], "model": "linear"})).unwrap();
        assert!((r["rSquared"].as_f64().unwrap() - 1.0).abs() < 1e-9, "{r}");
        assert_eq!(r["equation"], "y = 2x + 1");
        assert!(doc_text(&s).contains("Lineær regression"), "{}", doc_text(&s));
        assert!(s.doc.media.len() > media_before, "regression plot missing");
        let tables_after_regression = s.doc.body.iter().filter(|b| matches!(&***b, Block::Table(_))).count();
        assert!(tables_after_regression >= 1, "residual table missing");

        let r = s.run("math.regression", &json!({"data": "1 2; 2 4; 3 8", "model": "exponential"})).unwrap();
        assert_eq!(r["kind"], "exponential");
        assert!(r["rSquared"].as_f64().unwrap() > 0.5, "{r}");
        let r = s.run("math.regression", &json!({"data": "1 3; 2 12; 3 27", "model": "power"})).unwrap();
        assert!((r["rSquared"].as_f64().unwrap() - 1.0).abs() < 1e-8, "{r}");
        let r = s.run("math.regression", &json!({"data": "1,5 2,5; 2,5 4,5", "model": "linear"})).unwrap();
        assert!((r["coefficients"][0].as_f64().unwrap() - 2.0).abs() < 1e-9, "{r}");

        let r = s.run("math.histogram", &json!({"values": [1, 2, 2, 3, 4, 5, 5, 5, 6, 7], "bins": 3})).unwrap();
        assert_eq!(r["bins"], 3);
        assert_eq!(r["counts"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).sum::<u64>(), 10);
        let r = s.run("math.boksplot", &json!({"values": [1, 2, 3, 4, 5, 6]})).unwrap();
        assert!((r["q1"].as_f64().unwrap() - 2.25).abs() < 1e-9, "{r}");
        assert!((r["q3"].as_f64().unwrap() - 4.75).abs() < 1e-9, "{r}");
        let text = doc_text(&s);
        assert!(text.contains("Histogram"), "{text}");
        assert!(text.contains("Boksplot"), "{text}");
        assert!(s.doc.media.len() >= media_before + 4, "plots missing: {} -> {}", media_before, s.doc.media.len());
    }

    #[test]
    fn missing_input_opens_math_form_request() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        s.run("math.binomial", &json!({})).unwrap();
        let req = s.ui_requests.last().expect("form request");
        assert_eq!(req.get("open").and_then(Value::as_str), Some("mathForm"));
        assert_eq!(req.get("command").and_then(Value::as_str), Some("math.binomial"));
        assert_eq!(req.get("fields").and_then(Value::as_array).map(Vec::len), Some(3));
    }

    #[test]
    fn statistics_commands_validate_ranges() {
        let mut s = Session::new(wordcraft_doc::Document::new());
        assert!(s.run("math.binomial", &json!({"n": 10, "p": 1.5, "k": 3})).is_err());
        assert!(s.run("math.normalfordeling", &json!({"x": 1, "sigma": 0})).is_err());
        assert!(s.run("math.normalkvantil", &json!({"p": 1.2})).is_err());
        assert!(s.run("math.konfidens", &json!({"values": [1], "confidence": 0.95})).is_err());
        assert!(s.run("math.chikvadrat", &json!({"observed": [10, 20], "expected": [20, 20], "df": 0})).is_err());
    }
}
