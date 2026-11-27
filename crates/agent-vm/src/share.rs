use std::{collections::BTreeMap, path::PathBuf, str::FromStr};

#[derive(Debug, thiserror::Error)]
pub enum ParseShareError {
    #[error("duplicate option `{0}`")]
    DuplicateOption(String),
    #[error("empty value in `{0}`")]
    EmptyValue(String),
    #[error("missing option `{0}`")]
    MissingOption(&'static str),
    #[error("option `{0}` requires a value")]
    MissingValue(&'static str),
    #[error("option `{0}` takes no value")]
    UnexpectedValue(&'static str),
    #[error("unknown option `{0}`")]
    UnknownOption(String),
}

#[derive(Clone, Debug)]
pub struct Share {
    pub path: PathBuf,
    pub readonly: bool,
    pub tag: String,
}

impl FromStr for Share {
    type Err = ParseShareError;

    /// Parses `path=<dir>,tag=<tag>[,readonly]`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut options = parse_options(s)?;
        let path = required("path", options.remove("path"))?;
        let readonly = flag("readonly", options.remove("readonly").as_ref())?;
        let tag = required("tag", options.remove("tag"))?;
        if let Some(key) = options.into_keys().next() {
            return Err(ParseShareError::UnknownOption(key));
        }
        Ok(Self {
            path: path.into(),
            readonly,
            tag,
        })
    }
}

/// Value of a parsed option.
enum OptionValue {
    /// Bare `flag`.
    Flag,
    /// `key=value` pair.
    Value(String),
}

/// Whether an optional `flag` option is set.
fn flag(key: &'static str, option: Option<&OptionValue>) -> Result<bool, ParseShareError> {
    match option {
        None => Ok(false),
        Some(OptionValue::Flag) => Ok(true),
        Some(OptionValue::Value(_)) => Err(ParseShareError::UnexpectedValue(key)),
    }
}

/// Unwraps the value of a required `key=value` option.
fn required(key: &'static str, option: Option<OptionValue>) -> Result<String, ParseShareError> {
    match option {
        None => Err(ParseShareError::MissingOption(key)),
        Some(OptionValue::Flag) => Err(ParseShareError::MissingValue(key)),
        Some(OptionValue::Value(value)) => Ok(value),
    }
}

/// Parses comma-separated `key=value` and `flag` options into a map of key to value, unescaping
/// `,,` to `,`.
fn parse_options(s: &str) -> Result<BTreeMap<String, OptionValue>, ParseShareError> {
    // NUL cannot occur in command-line arguments.
    s.replace(",,", "\0")
        .split(',')
        .map(|option| option.replace('\0', ","))
        .try_fold(BTreeMap::new(), |mut options, option| {
            let (key, value) = match option.split_once('=') {
                None => (option.clone(), OptionValue::Flag),
                Some((_, "")) => return Err(ParseShareError::EmptyValue(option)),
                Some((key, value)) => (key.to_owned(), OptionValue::Value(value.into())),
            };
            match options.insert(key.clone(), value) {
                None => Ok(options),
                Some(_) => Err(ParseShareError::DuplicateOption(key)),
            }
        })
}
