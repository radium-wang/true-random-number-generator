//! Univariate distributions driven exclusively by the caller's bit stream.
//! Rounding is a final display operation. No observation is selected for
//! agreement with a target statistic or for being different from another one.
use super::types::{Layout, Rows, StudyConfig};
use crate::{Result, stream::Bits};
use std::f64::consts::{PI, SQRT_2};

const EDGE: f64 = f64::EPSILON / 2.0;
const ATTEMPTS: usize = 1024;

fn checked(x: f64) -> Result<f64> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err("The sampled value exceeds the finite numeric range".into())
    }
}

fn standard_quantile(u: f64) -> f64 {
    // erfc avoids subtraction in the tails, erf avoids it at the center.
    // All 2^52 midpoint inputs are within nine standard deviations.
    let tail = u.min(1.0 - u);
    let center = (u - 0.5).abs();
    let mut low = 0.0;
    let mut high = 9.0;
    for _ in 0..60 {
        let z = (low + high) * 0.5;
        if z == low || z == high {
            break;
        }
        let below = if tail < 0.25 {
            libm::erfc(z / SQRT_2) > 2.0 * tail
        } else {
            libm::erf(z / SQRT_2) < 2.0 * center
        };
        if below {
            low = z;
        } else {
            high = z;
        }
    }
    ((low + high) * 0.5).copysign(u - 0.5)
}

/// Standard normal using exactly one open 52-bit midpoint.
pub fn normal(r: &mut impl Bits) -> Result<f64> {
    Ok(standard_quantile(r.open()?))
}

fn gamma_bits(a: f64) -> u64 {
    if a == 1.0 {
        52
    } else if a < 1.0 {
        156
    } else {
        104
    }
}

fn gamma_at_least_one(a: f64, r: &mut impl Bits) -> Result<f64> {
    // Marsaglia and Tsang (2000), unit scale. The log acceptance formula
    // uses log1p near the mode, and log(t) near the positive support edge.
    let d = a - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    for _ in 0..ATTEMPTS {
        let x = normal(r)?;
        let t = c.mul_add(x, 1.0);
        if t <= 0.0 {
            continue;
        }
        let v = t * t * t;
        let log_v = if t < 0.5 {
            3.0 * libm::log(t)
        } else {
            libm::log1p(v - 1.0)
        };
        if libm::log(r.open()?) < 0.5 * x * x + d * (log_v - (v - 1.0)) {
            return Ok(d * v);
        }
    }
    Err("Gamma proposal limit reached. No batch was produced".into())
}

/// Gamma variate with unit scale. A rejection always consumes fresh bits.
pub fn gamma(shape: f64, r: &mut impl Bits) -> Result<f64> {
    if !(0.1..=1_000_000.0).contains(&shape) {
        return Err("Gamma shape must be in [0.1, 1000000]".into());
    }
    let x = if shape == 1.0 {
        -libm::log(r.open()?)
    } else if shape < 1.0 {
        let g = gamma_at_least_one(shape + 1.0, r)?;
        libm::exp(libm::log(g) + libm::log(r.open()?) / shape)
    } else {
        gamma_at_least_one(shape, r)?
    };
    if !(x.is_finite() && x > 0.0) {
        return Err("Gamma sampling exceeded the positive numeric range".into());
    }
    Ok(x)
}

fn geometric(p: f64, u: f64) -> f64 {
    (libm::log(u) / libm::log1p(-p)).floor()
}

fn log_poisson_mass(k: f64, lambda: f64) -> f64 {
    if k < 16.0 {
        return -lambda + k * libm::log(lambda) - libm::lgamma(k + 1.0);
    }
    // Stirling correction through k^-9 and a centered deviance avoid
    // cancelling large factorial terms around a high Poisson rate.
    let inv = 1.0 / k;
    let w = inv * inv;
    let correction = inv
        * (1.0 / 12.0 + w * (-1.0 / 360.0 + w * (1.0 / 1260.0 + w * (-1.0 / 1680.0 + w / 1188.0))));
    let z = (lambda - k) / k;
    k * (libm::log1p(z) - z) - 0.5 * libm::log(2.0 * PI * k) - correction
}

fn poisson(lambda: f64, r: &mut impl Bits) -> Result<f64> {
    if !(lambda > 0.0 && lambda.is_finite()) {
        return Err("Invalid Poisson mixing rate".into());
    }
    if lambda < 10.0 {
        // Count arrivals before time lambda via unit exponential spacings.
        let mut elapsed = 0.0;
        for k in 0..ATTEMPTS {
            elapsed -= libm::log(r.open()?);
            if elapsed >= lambda {
                return Ok(k as f64);
            }
        }
    } else {
        // Hörmann's PTRS transformed rejection method for large rates.
        let b = 0.931 + 2.53 * lambda.sqrt();
        let a = -0.059 + 0.02483 * b;
        let inverse_alpha = 1.1239 + 1.1328 / (b - 3.4);
        let quick = 0.9277 - 3.6224 / (b - 2.0);
        for _ in 0..ATTEMPTS {
            let u = r.open()? - 0.5;
            let v = r.open()?;
            let s = 0.5 - u.abs();
            let k = ((2.0 * a / s + b) * u + lambda + 0.43).floor();
            if k < 0.0 || (s < 0.013 && v > s) {
                continue;
            }
            if (s >= 0.07 && v <= quick)
                || libm::log(v * inverse_alpha / (a / (s * s) + b)) <= log_poisson_mass(k, lambda)
            {
                return Ok(k);
            }
        }
    }
    Err("Poisson proposal limit reached. No batch was produced".into())
}

struct Hypergeometric {
    first: usize,
    cdf: Vec<f64>,
}

impl Hypergeometric {
    fn new(population: usize, successes: usize, draws: usize) -> Result<Self> {
        if !(2..=1_000_000).contains(&population)
            || !(1..population).contains(&successes)
            || !(1..population).contains(&draws)
        {
            return Err("Use a population of 2 to 1000000 and positive successes and draws below the population".into());
        }
        let first = draws.saturating_sub(population - successes);
        let last = successes.min(draws);
        let mode = (((draws + 1) as u64 * (successes + 1) as u64 / (population + 2) as u64)
            as usize)
            .clamp(first, last);
        let mut cdf = vec![0.0; last - first + 1];
        let ratio = |k: usize| {
            (successes - k) as f64 * (draws - k) as f64
                / ((k + 1) as f64 * (population - successes + k + 1 - draws) as f64)
        };
        cdf[mode - first] = 1.0;
        for k in mode..last {
            cdf[k + 1 - first] = cdf[k - first] * ratio(k);
        }
        for k in (first..mode).rev() {
            cdf[k - first] = cdf[k + 1 - first] / ratio(k);
        }
        let mut total = 0.0;
        let mut compensation = 0.0;
        for v in &mut cdf {
            if *v > 0.0 {
                let y = *v - compensation;
                let next = total + y;
                compensation = (next - total) - y;
                total = next;
            }
            *v = total;
        }
        if !total.is_finite() || total <= 1.0 + 1e-14 {
            return Err("Hypergeometric probabilities collapse at this precision".into());
        }
        let mut previous = 0.0_f64;
        for v in &mut cdf {
            *v = (*v / total).clamp(previous, 1.0);
            previous = *v;
        }
        Ok(Self { first, cdf })
    }

    fn quantile(&self, u: f64) -> f64 {
        (self.first + self.cdf.partition_point(|&p| p <= u)) as f64
    }
}

enum Law {
    Lognormal(f64, f64),
    Gamma(f64, f64),
    Beta(f64, f64),
    Weibull(f64, f64),
    ChiSquare(f64),
    StudentT(f64),
    F(f64, f64),
    Cauchy(f64, f64),
    Laplace(f64, f64),
    Logistic(f64, f64),
    Gumbel(f64, f64),
    Pareto(f64, f64),
    Rayleigh(f64),
    Triangular(f64, f64, f64),
    Bernoulli(f64),
    Geometric(f64),
    NegativeBinomial(usize, f64),
    Hypergeometric(Hypergeometric),
}

fn parameter(c: &StudyConfig, key: &str, low: f64, high: f64) -> Result<f64> {
    c.float(key)
        .ok()
        .filter(|v| (low..=high).contains(v))
        .ok_or_else(|| format!("{key} must be a finite number in [{low}, {high}]"))
}

fn integer(c: &StudyConfig, key: &str) -> Result<usize> {
    c.int(key)
        .ok()
        .filter(|v| (1..=1_000_000).contains(v))
        .ok_or_else(|| format!("{key} must be an integer in [1, 1000000]"))
}

impl Law {
    fn parse(c: &StudyConfig) -> Result<Self> {
        use Law::*;
        let shape = |key| parameter(c, key, 0.1, 1e6);
        let scale = || parameter(c, "scale", 1e-12, 1e12);
        let location = |key| parameter(c, key, -1e12, 1e12);
        let df = |key| parameter(c, key, 0.2, 1e6);
        let p = || parameter(c, "p", 1e-12, 1.0 - 1e-12);
        let (law, arg_count) = match c.kind.as_str() {
            "lognormal" => (
                Lognormal(
                    parameter(c, "meanlog", -100.0, 100.0)?,
                    parameter(c, "sdlog", 1e-12, 25.0)?,
                ),
                2,
            ),
            "gamma" => (Gamma(shape("shape")?, scale()?), 2),
            "beta" => (Beta(shape("alpha")?, shape("beta")?), 2),
            "weibull" => (Weibull(shape("shape")?, scale()?), 2),
            "chisquare" => (ChiSquare(df("df")?), 1),
            "student_t" => (StudentT(df("df")?), 1),
            "f" => (F(df("df1")?, df("df2")?), 2),
            "cauchy" => (Cauchy(location("location")?, scale()?), 2),
            "laplace" => (Laplace(location("location")?, scale()?), 2),
            "logistic" => (Logistic(location("location")?, scale()?), 2),
            "gumbel" => (Gumbel(location("location")?, scale()?), 2),
            "pareto" => (Pareto(shape("shape")?, scale()?), 2),
            "rayleigh" => (Rayleigh(scale()?), 1),
            "triangular" => {
                let (a, m, b) = (location("low")?, location("mode")?, location("high")?);
                if !(a < b && a <= m && m <= b) {
                    return Err(
                        "Triangular parameters require low < high and low <= mode <= high".into(),
                    );
                }
                (Triangular(a, m, b), 3)
            }
            "bernoulli" => (Bernoulli(p()?), 1),
            "geometric" => (Geometric(p()?), 1),
            "negative_binomial" => {
                let (k, p) = (integer(c, "successes")?, p()?);
                if k as f64 * (1.0 - p) / p > 1e8 {
                    return Err("The expected number of failures must not exceed 100000000".into());
                }
                (NegativeBinomial(k, p), 2)
            }
            "hypergeometric" => (
                Hypergeometric(self::Hypergeometric::new(
                    integer(c, "population")?,
                    integer(c, "successes")?,
                    integer(c, "draws")?,
                )?),
                3,
            ),
            _ => return Err(format!("Unknown univariate distribution: {}", c.kind)),
        };
        if c.args.len() != arg_count {
            return Err("Unexpected distribution parameters".into());
        }
        Ok(law)
    }

    fn discrete(&self) -> bool {
        matches!(
            self,
            Self::Bernoulli(_)
                | Self::Geometric(_)
                | Self::NegativeBinomial(..)
                | Self::Hypergeometric(_)
        )
    }

    fn description(&self) -> &'static str {
        use Law::*;
        match self {
            Lognormal(..) => {
                "Lognormal using the mean and standard deviation of the natural logarithm."
            }
            Gamma(..) => "Gamma with shape and scale.",
            Beta(..) => "Beta with two positive shape parameters.",
            Weibull(..) => "Weibull with shape and scale.",
            ChiSquare(_) => "Chi-square with the specified degrees of freedom.",
            StudentT(_) => "Standard Student t with the specified degrees of freedom.",
            F(..) => "F ratio with numerator and denominator degrees of freedom.",
            Cauchy(..) => "Cauchy with location and scale. Its mean and variance are undefined.",
            Laplace(..) => "Laplace with location and scale.",
            Logistic(..) => "Logistic with location and scale.",
            Gumbel(..) => "Gumbel for maxima with location and scale.",
            Pareto(..) => "Pareto type I. Scale is the minimum before rounding.",
            Rayleigh(_) => "Rayleigh with the specified scale.",
            Triangular(..) => "Triangular with lower endpoint, mode and upper endpoint.",
            Bernoulli(_) => "Bernoulli indicator. One denotes a success.",
            Geometric(_) => "Failures before the first success, starting at zero.",
            NegativeBinomial(..) => {
                "Failures before the specified number of successes, starting at zero."
            }
            Hypergeometric(_) => {
                "Successes in a sample without replacement. The population resets for each row."
            }
        }
    }

    fn transform(&self, u: f64) -> f64 {
        use Law::*;
        match *self {
            Lognormal(m, s) => libm::exp(s.mul_add(standard_quantile(u), m)),
            Weibull(k, s) => s * libm::pow(-libm::log1p(-u), 1.0 / k),
            Cauchy(m, s) => {
                let x = u - 0.5;
                let z = if x.abs() <= 0.25 {
                    libm::tan(PI * x)
                } else {
                    (1.0 / libm::tan(PI * u.min(1.0 - u))).copysign(x)
                };
                s.mul_add(z, m)
            }
            Laplace(m, s) => {
                let z = if u < 0.5 {
                    libm::log(2.0 * u)
                } else {
                    -libm::log(2.0 * (1.0 - u))
                };
                s.mul_add(z, m)
            }
            Logistic(m, s) => s.mul_add(libm::log(u) - libm::log1p(-u), m),
            Gumbel(m, s) => (-s).mul_add(libm::log(-libm::log(u)), m),
            Pareto(k, s) => s * libm::exp(-libm::log1p(-u) / k),
            Rayleigh(s) => s * (-2.0 * libm::log1p(-u)).sqrt(),
            Triangular(a, m, b) => {
                let width = b - a;
                if u < (m - a) / width {
                    a + (u * width * (m - a)).sqrt()
                } else {
                    b - ((1.0 - u) * width * (b - m)).sqrt()
                }
            }
            Bernoulli(p) => {
                if u < p {
                    1.0
                } else {
                    0.0
                }
            }
            Geometric(p) => geometric(p, u),
            Hypergeometric(ref h) => h.quantile(u),
            _ => unreachable!("this law needs multiple draws"),
        }
    }

    fn draw(&self, r: &mut impl Bits) -> Result<f64> {
        use Law::*;
        let x = match *self {
            Gamma(a, s) => gamma(a, r)? * s,
            Beta(a, b) => {
                let (x, y) = (gamma(a, r)?, gamma(b, r)?);
                x / (x + y)
            }
            ChiSquare(df) => 2.0 * gamma(df / 2.0, r)?,
            StudentT(df) => normal(r)? / (gamma(df / 2.0, r)? / (df / 2.0)).sqrt(),
            F(d1, d2) => (gamma(d1 / 2.0, r)? / (d1 / 2.0)) / (gamma(d2 / 2.0, r)? / (d2 / 2.0)),
            NegativeBinomial(k, p) if k <= 4 => {
                let mut failures = 0.0;
                for _ in 0..k {
                    failures += geometric(p, r.open()?);
                }
                failures
            }
            NegativeBinomial(k, p) => poisson(gamma(k as f64, r)? * ((1.0 - p) / p), r)?,
            _ => self.transform(r.open()?),
        };
        checked(x)
    }

    // Minimum counts only one successful proposal. The estimate includes
    // typical rejection cost and is used solely to size the initial read.
    fn bits(&self) -> (u64, f64) {
        use Law::*;
        let minimum = match *self {
            Gamma(a, _) => gamma_bits(a),
            Beta(a, b) => gamma_bits(a) + gamma_bits(b),
            ChiSquare(df) => gamma_bits(df / 2.0),
            StudentT(df) => 52 + gamma_bits(df / 2.0),
            F(a, b) => gamma_bits(a / 2.0) + gamma_bits(b / 2.0),
            NegativeBinomial(k, _) if k <= 4 => k as u64 * 52,
            NegativeBinomial(..) => return (156, 350.0),
            _ => 52,
        };
        (minimum, minimum as f64 * 1.12)
    }

    fn support(&self) -> (f64, f64) {
        use Law::*;
        match *self {
            Beta(..) | Bernoulli(_) => (0.0, 1.0),
            Triangular(a, _, b) => (a, b),
            Pareto(_, s) => (s, f64::MAX),
            Geometric(p) => (0.0, geometric(p, EDGE)),
            NegativeBinomial(..) => (0.0, 9_007_199_254_740_991.0),
            Hypergeometric(ref h) => (h.first as f64, (h.first + h.cdf.len() - 1) as f64),
            StudentT(_) | Cauchy(..) | Laplace(..) | Logistic(..) | Gumbel(..) => {
                (-f64::MAX, f64::MAX)
            }
            _ => (0.0, f64::MAX),
        }
    }

    fn resolution(&self) -> (f64, f64) {
        // A conservative gamma envelope follows from the bounded normal
        // midpoint transform and the positive cube in the rejection step.
        let gamma_range = |a: f64| {
            if a == 1.0 {
                return (-libm::log(1.0 - EDGE), -libm::log(EDGE));
            }
            let d = if a < 1.0 { a + 1.0 } else { a } - 1.0 / 3.0;
            let t = standard_quantile(1.0 - EDGE) / (9.0 * d).sqrt();
            let low = if a < 1.0 {
                0.0
            } else {
                d * (1.0 - t).max(0.0).powi(3)
            };
            (low, d * (1.0 + t).powi(3))
        };
        use Law::*;
        match *self {
            Gamma(a, s) => {
                let (l, h) = gamma_range(a);
                (l * s, h * s)
            }
            ChiSquare(df) => {
                let (l, h) = gamma_range(df / 2.0);
                (2.0 * l, 2.0 * h)
            }
            Beta(a, b) => {
                let (al, ah) = gamma_range(a);
                let (bl, bh) = gamma_range(b);
                (al / (al + bh), ah / (ah + bl))
            }
            F(df1, df2) => {
                let (nl, nh) = gamma_range(df1 / 2.0);
                let (dl, dh) = gamma_range(df2 / 2.0);
                let low = (nl / df1) / (dh / df2);
                let high = if dl == 0.0 {
                    f64::MAX
                } else {
                    (nh / df1) / (dl / df2)
                };
                (low, high)
            }
            StudentT(_) | NegativeBinomial(..) => self.support(),
            _ => (self.transform(EDGE), self.transform(1.0 - EDGE)),
        }
    }
}

fn decimal(x: f64, precision: usize) -> String {
    let mut s = format!("{x:.precision$}");
    if s.starts_with('-') && s[1..].bytes().all(|b| b == b'0' || b == b'.') {
        s.remove(0);
    }
    s
}

pub struct ExtraPlan {
    law: Law,
    count: usize,
    decimals: usize,
    bounds: (f64, f64),
}

impl ExtraPlan {
    pub fn new(c: &StudyConfig) -> Result<Self> {
        if !(1..=100_000).contains(&c.count) || c.decimals > 9 {
            return Err("Count must be 1 to 100000 and decimals must be 0 to 9".into());
        }
        let law = Law::parse(c)?;
        if law.discrete() && c.decimals != 0 {
            return Err("Count distributions require zero decimal places".into());
        }
        let decimals = c.decimals as usize;
        let (a, b) = law.resolution();
        if decimal(checked(a)?, decimals) == decimal(checked(b)?, decimals) {
            return Err("Only one rounded value is distinguishable. Increase precision or adjust parameters".into());
        }
        let (lo, hi) = law.support();
        let rounded = |x: f64| {
            decimal(x, decimals)
                .parse::<f64>()
                .map_err(|_| "Could not round a support endpoint".to_string())
        };
        Ok(Self {
            law,
            count: c.count,
            decimals,
            bounds: (rounded(lo)?, rounded(hi)?),
        })
    }
    pub fn preview(&self) -> Layout {
        let (minimum, estimate) = self.law.bits();
        Layout {
            columns: vec!["value".into()],
            rows: self.count,
            description: self.law.description().into(),
            minimum_bits: minimum * self.count as u64,
            estimate_bytes: ((estimate * self.count as f64 / 8.0).ceil() as usize + 512)
                .clamp(2048, 524288),
        }
    }
    pub fn draw(&self, r: &mut impl Bits) -> Result<Rows> {
        let mut rows = Vec::with_capacity(self.count);
        for _ in 0..self.count {
            let x = self.law.draw(r)?;
            if self.law.discrete() && (x.fract() != 0.0 || x.abs() > 9_007_199_254_740_991.0) {
                return Err("Count exceeds exact integer precision".into());
            }
            rows.push(vec![decimal(x, self.decimals)]);
        }
        self.validate(&rows)?;
        Ok(rows)
    }
    pub fn validate(&self, rows: &[Vec<String>]) -> Result<()> {
        if rows.len() != self.count {
            return Err("Unexpected row count".into());
        }
        for row in rows {
            let [s] = row.as_slice() else {
                return Err("Expected one value per row".into());
            };
            let x = s
                .parse::<f64>()
                .map_err(|_| "Invalid decimal value".to_string())?;
            if !x.is_finite()
                || x < self.bounds.0
                || x > self.bounds.1
                || decimal(x, self.decimals) != *s
            {
                return Err(
                    "Value outside the rounded support or inconsistent decimal precision".into(),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixed codes exercise exact transform boundaries and source exhaustion.
    /// No sample path can obtain more words than the test supplies.
    struct Codes(Vec<u64>);
    impl Bits for Codes {
        fn bits(&mut self, width: u32) -> Result<u64> {
            assert_eq!(width, 52);
            self.0.pop().ok_or_else(|| "Source exhausted".into())
        }
    }
    fn config(kind: &str, args: &[(&str, &str)], decimals: u32) -> StudyConfig {
        StudyConfig {
            kind: kind.into(),
            count: 1,
            decimals,
            args: args
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..StudyConfig::default()
        }
    }

    #[test]
    fn normal_endpoints_are_finite_and_source_errors_propagate() {
        let mut tape = Codes(vec![(1_u64 << 52) - 1, 0]);
        assert!((normal(&mut tape).unwrap() + 8.209536151601387).abs() < 2e-14);
        assert!((normal(&mut tape).unwrap() - 8.209536151601387).abs() < 2e-14);
        assert!(normal(&mut tape).is_err());
        assert!(gamma(1.0, &mut tape).is_err());
        assert!(gamma(0.0, &mut tape).is_err());
    }

    #[test]
    fn invalid_or_indistinguishable_settings_are_rejected_before_sampling() {
        for c in [
            config("f", &[("df1", "1000000"), ("df2", "1000000")], 0),
            config("gamma", &[("shape", "1"), ("scale", "0.000000000001")], 0),
            config("beta", &[("alpha", "1000000"), ("beta", "0.2")], 0),
            config("laplace", &[("location", "NaN"), ("scale", "1")], 2),
            config("bernoulli", &[("p", "1")], 0),
            config("geometric", &[("p", "0.5")], 1),
            config(
                "hypergeometric",
                &[("population", "10"), ("successes", "4"), ("draws", "10")],
                0,
            ),
        ] {
            assert!(ExtraPlan::new(&c).is_err(), "{}", c.kind);
        }
    }

    #[test]
    fn exact_small_hypergeometric_probabilities_and_canonical_rows() {
        let h = Hypergeometric::new(5, 2, 3).unwrap();
        assert_eq!(
            [0.09, 0.11, 0.69, 0.71].map(|p| h.quantile(p)),
            [0.0, 1.0, 1.0, 2.0]
        );
        let plan = ExtraPlan::new(&config("beta", &[("alpha", "2"), ("beta", "2")], 3)).unwrap();
        assert!(plan.validate(&[vec!["0.500".into()]]).is_ok());
        for s in ["-0.000", "0.5", "0.5000", "1.001", "NaN", "1e-1"] {
            assert!(plan.validate(&[vec![s.into()]]).is_err());
        }
        assert_eq!(decimal(-0.0001, 3), "0.000");
    }
}
