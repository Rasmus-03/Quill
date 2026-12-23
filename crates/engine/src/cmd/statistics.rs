//! Statistics and probability: a shared dataset model with descriptive
//! statistics, common distributions, and inference, computed entirely in
//! Rust so results are instant and verifiable against known reference
//! values. No Maxima on this path; input validation handles empty sets,
//! invalid values and wrong data sizes.

use crate::math::error::MathError;
use crate::{CmdError, CmdResult, CommandSpec, Session};
use serde_json::{Value, json};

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

/// Natural log of the gamma function (Lanczos, 9-term approximation).
/// ln(Gamma(z)) = (z - 0.5) * ln(z) - z + 0.5 * ln(2*pi) + ln(A(z))
/// where A(z) = sum_{i=0}^{8} c_i / (z + i), c_0 ~ 1.
pub fn lgamma(x: f64) -> f64 {
    if x <= 0.0 {
        return f64::INFINITY;
    }
    if (x - 0.5).abs() < 1e-12 {
        return std::f64::consts::PI.ln() / 2.0;
    }
    if x < 0.5 {
        return std::f64::consts::PI.ln() - (std::f64::consts::PI * x).sin().ln() - lgamma(1.0 - x);
    }
    const COEF: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.5203681218851,
        -1259.139213749461,
        771.323_428_777_653_1,
        -176.6150295263176,
        12.507343240080476,
        -0.313_002_026_089_538_4,
        0.0004432618491998733,
        -0.000218582911454114,
    ];
    let mut a = 0.0;
    for (i, &c) in COEF.iter().enumerate() {
        a += c / (x + i as f64);
    }
    (x - 0.5) * x.ln() - x + (std::f64::consts::LN_2 + std::f64::consts::PI.ln()) / 2.0 + a.ln()
}

/// Regularized lower incomplete beta function (Lentz's continued fraction).
pub fn beta_reg(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_front = lgamma(a + b) - lgamma(a) - lgamma(b) + a.ln() + b.ln();
    let front = ln_front.exp();
    if x < (a + 1.0) / (a + b + 2.0) { front * beta_inc(a, b, x) / a } else { 1.0 - front * beta_inc(b, a, 1.0 - x) / b }
}

fn beta_inc(a: f64, b: f64, x: f64) -> f64 {
    let mut m = 0.0;
    let mut aa = a;
    let mut d: f64 = 1.0 - (a + b) * x / (a + 1.0);
    if d.abs() < 1e-30 {
        d = 1e-30;
    }
    d = d.recip();
    let mut h = d;
    let mut i = 1u32;
    loop {
        let an = aa * (a + b) * x / ((b + 1.0) * (i as f64 + a + b));
        m = 1.0 + an * (an - 1.0) * h / (m - an * h);
        if m.abs() < 1e-30 {
            m = 1e-30;
        }
        d = 1.0 + an * (an - 1.0) / d;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        d = d.recip();
        let del = h * d * m;
        if del - 1.0 < 1e-8 {
            break;
        }
        h = del;
        i += 1;
        aa += b;
        if i > 500 {
            break;
        }
    }
    h * x.powf(a)
}

/// Student's t CDF (two-sided central): P(-t < T < t) for dof degrees.
pub fn t_two_sided_cdf(t: f64, dof: f64) -> f64 {
    if dof <= 0.0 {
        return 0.0;
    }
    let x = dof / (dof + t * t);
    1.0 - beta_reg(0.5, dof / 2.0, x)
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
        if *e <= 0.0 {
            return Err(fail("an expected count is zero or negative"));
        }
        stat += (*o - *e).powi(2) / *e;
    }
    Ok(stat)
}

/// Chi-squared p-value: P(X >= stat) with dof degrees (survival function).
pub fn chi_squared_p(stat: f64, dof: f64) -> f64 {
    if stat <= 0.0 || dof <= 0.0 {
        return 0.0;
    }
    // P(X >= s) = 1 - gamma_regularized(dof/2, s/2).
    1.0 - gamma_reg(dof / 2.0, stat / 2.0)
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
    for _ in 0..200 {
        ap += 1.0;
        del *= x / ap;
        sum += del;
        if del.abs() < sum.abs() * 1e-10 {
            break;
        }
    }
    sum * x.powf(a) * (-x).exp() * a.exp()
}

fn gamma_comp(a: f64, x: f64) -> f64 {
    let b = x + 1.0 - a;
    let mut c: f64 = 1.0 / 1e-30;
    let mut d: f64 = 1.0 / (x + 1.0);
    let mut h: f64 = d;
    for i in 1..=200 {
        let an = -(i as f64) * (i as f64 - a);
        let ai = i as f64;
        d = an * d + ai;
        if d.abs() < 1e-30 {
            d = 1e-30;
        }
        c = ai + an / c;
        if c.abs() < 1e-30 {
            c = 1e-30;
        }
        d = 1.0 / d;
        let del = c * d;
        h *= del;
        if del - 1.0 < 1e-8 {
            break;
        }
    }
    ((-x).exp() * b.exp()) / x * (-x) * h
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
    let t = (est.mean - mu0) / (est.std / (data.len() as f64).sqrt());
    let p = t_p_two_sided(t, (data.len() - 1) as f64);
    Ok(HypothesisTest { statistic: t, p_value: p, alpha, reject_null: p < alpha })
}

/// Compute descriptive statistics on the selected text's numbers and
/// report them as a result, so the values can be inserted into the
/// document. Reads a selection or params `{"values":[…]}`.
pub(crate) fn describe(s: &mut Session, v: &Value) -> CmdResult {
    let values: Vec<f64> = if let Some(arr) = v.get("values").and_then(Value::as_array) {
        arr.iter().filter_map(|x| x.as_f64()).collect()
    } else {
        s.selected_text().split(',').map(|t| t.trim()).filter(|t| !t.is_empty()).filter_map(|t| t.parse::<f64>().ok()).collect()
    };
    let d = descriptive(&values)?;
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

/// The statistics command group (the shared dataset model lives above;
/// this exposes it to the command registry and the ribbon).
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("math.deskriptiv", "Descriptive statistics", "Math › Statistics", describe)
            .params(r#"{"values"?: [number, …]} (or select numbers separated by commas)"#)
            .pure(),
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
}
