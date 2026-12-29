use crate::{Result, config::Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Rows = Vec<Vec<String>>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct StudyConfig {
    pub kind: String,
    pub count: usize,
    pub decimals: u32,
    pub source: Source,
    pub timing: bool,
    pub args: BTreeMap<String, String>,
}
impl Default for StudyConfig {
    fn default() -> Self {
        Self {
            kind: "random_mean".to_string(),
            count: 30,
            decimals: 3,
            source: Source::Local,
            timing: true,
            args: Default::default(),
        }
    }
}
impl StudyConfig {
    pub fn text(&self, key: &str) -> Result<&str> {
        self.args
            .get(key)
            .map(|x| x.trim())
            .ok_or_else(|| format!("Missing argument {key}"))
    }
    pub fn int(&self, key: &str) -> Result<usize> {
        self.text(key)?
            .parse()
            .map_err(|_| format!("{key} must be a nonnegative integer"))
    }
    pub fn float(&self, key: &str) -> Result<f64> {
        self.text(key)?
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("{key} must be a finite number"))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub columns: Vec<String>,
    pub rows: usize,
    pub description: String,
    pub minimum_bits: u64,
    pub estimate_bytes: usize,
}
