use std::{path::PathBuf, str::FromStr};

use crate::options::{self, Options};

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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Share;

    #[test]
    fn parses_readonly() {
        let share = "path=/a,tag=t,readonly".parse::<Share>().unwrap();
        assert_eq!(share.path, Path::new("/a"));
        assert!(share.readonly);
        assert_eq!(share.tag, "t");
    }

    #[test]
    fn parses_without_readonly() {
        let share = "path=/a,tag=t".parse::<Share>().unwrap();
        assert!(!share.readonly);
    }

    #[test]
    fn rejects_invalid() {
        for (input, error) in [
            ("tag=t", "missing option `path`"),
            ("path=/a,readonly=x", "option `readonly` takes no value"),
            ("path=/a", "missing option `tag`"),
            ("path=/a,tag=t,x", "unknown option `x`"),
            ("path=", "empty value in `path=`"),
        ] {
            let actual = input.parse::<Share>().unwrap_err().to_string();
            assert_eq!(actual, error, "input: {input}");
        }
    }
}
