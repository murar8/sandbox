use std::{path::PathBuf, str::FromStr};

use crate::options::{self, Options};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub struct Share {
    pub path: PathBuf,
    pub readonly: bool,
    pub tag: String,
}

impl FromStr for Share {
    type Err = options::Error;

    /// Parses `path=<dir>,tag=<tag>[,readonly]`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut options = s.parse::<Options>()?;
        let share = Self {
            path: options.required("path")?.into(),
            readonly: options.flag("readonly")?,
            tag: options.required("tag")?,
        };
        options.finish()?;
        Ok(share)
    }
}
