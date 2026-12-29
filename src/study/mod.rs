//! Table-oriented simulations and randomized study designs.
mod design;
mod extra;
mod means;
mod multivariate;
pub mod types;

use self::{
    design::DesignPlan, extra::ExtraPlan, means::MeanPlan, multivariate::MultiPlan, types::*,
};
use crate::{
    Result,
    batch::valid_receipt,
    config::{Config, Source},
    physical,
    record::Receipt,
    source::Feed,
    stream::Reader,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
struct Choice {
    key: String,
    label: String,
}
#[derive(Serialize, Deserialize)]
struct Field {
    key: String,
    label: String,
    style: String,
    initial: String,
    hint: String,
    choices: Vec<Choice>,
    when_key: String,
    when_value: String,
}
#[derive(Serialize, Deserialize)]
pub struct Entry {
    kind: String,
    category: String,
    title: String,
    about: String,
    count_label: String,
    default_count: usize,
    default_decimals: u32,
    precision: bool,
    fields: Vec<Field>,
}
pub fn catalog() -> Result<Vec<Entry>> {
    serde_json::from_str(include_str!("catalog.json"))
        .map_err(|e| format!("Invalid task catalog: {e}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    kind: String,
    count: Option<usize>,
    decimals: Option<u32>,
    source: Option<Source>,
    timing: Option<bool>,
    #[serde(default)]
    args: BTreeMap<String, String>,
}
impl From<StudyConfig> for Request {
    fn from(c: StudyConfig) -> Self {
        Self {
            kind: c.kind,
            count: Some(c.count),
            decimals: Some(c.decimals),
            source: Some(c.source),
            timing: Some(c.timing),
            args: c.args,
        }
    }
}
impl Request {
    fn resolve(self) -> Result<(Entry, StudyConfig)> {
        let e = catalog()?
            .into_iter()
            .find(|x| x.kind == self.kind)
            .ok_or("Unknown task. Run trng catalog to see the available tasks.")?;
        let mut c = StudyConfig {
            kind: e.kind.clone(),
            count: self.count.unwrap_or(e.default_count),
            decimals: self.decimals.unwrap_or(e.default_decimals),
            source: self.source.unwrap_or_default(),
            timing: self.timing.unwrap_or(true),
            args: self.args,
        };
        if !(1..=100_000).contains(&c.count)
            || c.decimals > 9
            || (!e.precision && c.decimals != e.default_decimals)
        {
            return Err("Use 1 to 100,000 samples and 0 to 9 decimals. Integer and design tasks require 0 decimals.".into());
        }
        for f in &e.fields {
            c.args
                .entry(f.key.clone())
                .or_insert_with(|| f.initial.clone());
        }
        if c.args.len() != e.fields.len() {
            return Err("Unknown argument for this task. Check trng catalog.".into());
        }
        for f in &e.fields {
            let v = &c.args[&f.key];
            if f.style != "lines" && v.len() > 4096 {
                return Err(format!("{} is too long", f.label));
            }
            if !f.when_key.is_empty()
                && c.args.get(&f.when_key) != Some(&f.when_value)
                && v != &f.initial
            {
                return Err(format!(
                    "{} is inactive with the current settings. Remove that argument.",
                    f.label
                ));
            }
            if (f.style == "choice" && !f.choices.iter().any(|p| &p.key == v))
                || (f.style == "toggle" && !matches!(v.as_str(), "true" | "false"))
            {
                return Err(format!("Invalid choice for {}", f.label));
            }
        }
        Ok((e, c))
    }
}

enum Recipe {
    Means(Box<MeanPlan>),
    Extra(Box<ExtraPlan>),
    Design(Box<DesignPlan>),
    Multi(Box<MultiPlan>),
}

pub struct Study {
    pub config: StudyConfig,
    pub layout: Layout,
    recipe: Recipe,
    title: String,
}
impl Study {
    pub fn new(req: Request) -> Result<Self> {
        let (entry, c) = req.resolve()?;
        let (recipe, mut layout) = match entry.category.as_str() {
            "Random means" => {
                let p = MeanPlan::new(&c)?;
                let lay = p.preview();
                (Recipe::Means(Box::new(p)), lay)
            }
            "Distributions" => {
                let p = ExtraPlan::new(&c)?;
                let lay = p.preview();
                (Recipe::Extra(Box::new(p)), lay)
            }
            "Experimental design" => {
                let p = DesignPlan::new(&c)?;
                let lay = p.preview();
                (Recipe::Design(Box::new(p)), lay)
            }
            "Multivariate" => {
                let p = MultiPlan::new(&c)?;
                let lay = p.preview();
                (Recipe::Multi(Box::new(p)), lay)
            }
            _ => return Err("Unknown task family".into()),
        };
        let max = if c.source == Source::Microphone {
            physical::MIC_BUDGET
        } else {
            physical::MAX_CAPTURE
        };
        if layout.minimum_bits == 0 || layout.minimum_bits > max as u64 * 8 {
            return Err("This plan exceeds the source budget. Reduce the size or select another physical source.".into());
        }
        if layout.rows > 100_000 || layout.rows * layout.columns.len() > 500_000 {
            return Err("Reduce the table size".into());
        }
        layout.estimate_bytes = layout.estimate_bytes.clamp(2048, 524288.min(max));
        Ok(Self {
            config: c,
            layout,
            recipe,
            title: entry.title,
        })
    }
    fn source_config(&self) -> Config {
        Config {
            source: self.config.source,
            timing: self.config.timing,
            ..Default::default()
        }
    }
    fn validate(&self, rows: &Rows) -> Result<()> {
        if rows.len() != self.layout.rows
            || rows.iter().any(|r| {
                r.len() != self.layout.columns.len()
                    || r.iter()
                        .any(|s| s.len() > 512 || s.chars().any(char::is_control))
            })
        {
            return Err("Inconsistent row count, columns or field content".into());
        }
        match &self.recipe {
            Recipe::Means(p) => p.validate(rows),
            Recipe::Extra(p) => p.validate(rows),
            Recipe::Design(p) => p.validate(rows),
            Recipe::Multi(p) => p.validate(rows),
        }
    }
    fn summarize(&self, rows: &Rows) -> Vec<Metric> {
        let mut result = Vec::new();
        let mut push = |k: &str, v: String| {
            result.push(Metric {
                label: k.into(),
                value: v,
            })
        };
        push("Task", self.title.clone());
        push("Rows", rows.len().to_string());
        if matches!(self.recipe, Recipe::Means(_)) {
            let group = self.config.args["scope"] == "group";
            push(
                "Mean draws",
                if group {
                    self.config.args["groups"].clone()
                } else {
                    rows.len().to_string()
                },
            );
            push(
                "Scope",
                if group {
                    "Per group"
                } else {
                    "Per observation"
                }
                .into(),
            );
        } else if matches!(self.recipe, Recipe::Extra(_)) {
            let v = rows
                .iter()
                .map(|r| r[0].parse::<f64>().expect("validated number"));
            let (mut lo, mut hi) = (0usize, 0usize);
            let mut mean = 0.0;
            for (i, x) in v.enumerate() {
                mean += (x - mean) / (i + 1) as f64;
                if x < rows[lo][0].parse::<f64>().unwrap() {
                    lo = i;
                }
                if x > rows[hi][0].parse::<f64>().unwrap() {
                    hi = i;
                }
            }
            push("Minimum", rows[lo][0].clone());
            push("Maximum", rows[hi][0].clone());
            if mean.is_finite() {
                push("Sample mean", format!("{mean:.8}"));
            }
        } else {
            push("Columns", self.layout.columns.len().to_string());
            if let Some(key) = self
                .layout
                .columns
                .iter()
                .position(|k| k == "group" || k == "category")
            {
                let mut counts = BTreeMap::<&str, usize>::new();
                for row in rows {
                    *counts.entry(row[key].as_str()).or_default() += 1;
                }
                if counts.len() <= 8 {
                    for (label, n) in counts {
                        push(label, n.to_string())
                    }
                }
            }
        }
        result
    }
    pub fn generate(self) -> Result<StudyBatch> {
        let mut rng = Reader::new(Feed::new(
            &self.source_config(),
            self.layout.estimate_bytes,
        )?);
        let rows = match &self.recipe {
            Recipe::Means(p) => p.draw(&mut rng),
            Recipe::Extra(p) => p.draw(&mut rng),
            Recipe::Design(p) => p.draw(&mut rng),
            Recipe::Multi(p) => p.draw(&mut rng),
        }?;
        self.validate(&rows)?;
        let receipt = rng.provider.receipt(rng.used);
        let summary = self.summarize(&rows);
        let purpose = if matches!(self.recipe, Recipe::Design(_)) {
            "randomization"
        } else {
            "simulation"
        };
        let mut b = StudyBatch {
            version: 2,
            purpose: purpose.into(),
            created: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "Invalid clock")?
                .as_secs(),
            config: self.config,
            layout: self.layout,
            rows,
            summary,
            receipt,
            checksum: String::new(),
        };
        b.checksum = b.digest()?;
        b.verify()?;
        if serde_json::to_vec(&b).map_err(|e| e.to_string())?.len() >= 33_554_432 {
            return Err("The batch would exceed 32 MiB. Reduce the row count.".into());
        }
        Ok(b)
    }
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Metric {
    pub label: String,
    pub value: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyBatch {
    pub version: u32,
    pub purpose: String,
    pub created: u64,
    pub config: StudyConfig,
    pub layout: Layout,
    pub rows: Rows,
    pub summary: Vec<Metric>,
    pub receipt: Receipt,
    pub checksum: String,
}
impl StudyBatch {
    fn digest(&self) -> Result<String> {
        let fields = (
            self.version,
            &self.purpose,
            self.created,
            &self.config,
            &self.layout,
            &self.rows,
            &self.summary,
            &self.receipt,
        );
        let mut h = Sha256::new();
        h.update(b"TRNG/study/v2");
        h.update(serde_json::to_vec(&fields).map_err(|e| e.to_string())?);
        Ok(hex::encode(h.finalize()))
    }
    pub fn verify(&self) -> Result<()> {
        if self.version != 2 || self.checksum != self.digest()? {
            return Err("Incorrect file version or checksum".into());
        }
        let p = Study::new(self.config.clone().into())?;
        if p.config != self.config
            || p.layout != self.layout
            || self.receipt.used_bits < self.layout.minimum_bits
            || !valid_receipt(&p.source_config(), &self.receipt)
            || self.purpose
                != if matches!(p.recipe, Recipe::Design(_)) {
                    "randomization"
                } else {
                    "simulation"
                }
        {
            return Err("The source, layout or parameters are inconsistent".into());
        }
        p.validate(&self.rows)?;
        if p.summarize(&self.rows) != self.summary {
            return Err("The summary does not match the table".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    fn plan(value: Value) -> Result<Study> {
        Study::new(serde_json::from_value(value).unwrap())
    }
    #[test]
    fn every_catalog_default_is_plannable_without_a_device() {
        let mut seen = std::collections::BTreeSet::new();
        for e in catalog().unwrap() {
            assert!(seen.insert(e.kind.clone()));
            let x = plan(json!({"kind":e.kind})).unwrap();
            assert!(x.layout.rows > 0 && !x.layout.columns.is_empty());
            assert!(x.layout.minimum_bits > 0);
            assert_eq!(x.config.source, Source::Local);
        }
        assert_eq!(seen.len(), 32);
    }
    #[test]
    fn conditional_bernoulli_respects_finite_grid_and_microphone_budget() {
        let mut q = json!({"kind":"random_mean","count":3,"decimals":0,
           "args":{"response":"bernoulli","mean_decimals":"1","mean_low":"0.2",
           "mean_high":"0.4","groups":"1","tolerance":"0.14"}});
        assert!(plan(q.clone()).is_ok());
        q["args"]["mean_high"] = json!("0.5");
        assert!(plan(q.clone()).is_err());
        q["args"]["mean_high"] = json!("0.4");
        q["args"]["tolerance"] = json!("0");
        q["count"] = json!(100000);
        assert!(plan(q.clone()).unwrap().layout.minimum_bits > 1_000_000);
        q["source"] = json!("microphone");
        assert!(plan(q).is_err());
    }
    #[test]
    fn row_means_and_degenerate_intermediate_responses_are_guarded() {
        let mut q = json!({"kind":"random_mean","count":20,"decimals":0,"args":{
          "scope":"row","response":"uniform","mean_decimals":"1","mean_low":"-0.5",
          "mean_high":"0.5","radius":"0.52"}});
        assert!(plan(q.clone()).is_err());
        q["args"]["radius"] = json!("1");
        assert!(plan(q.clone()).is_ok());
        q["args"]["tolerance"] = json!("0.1");
        assert!(plan(q).is_err());
    }
}
