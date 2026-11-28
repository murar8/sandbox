use std::{
    collections::{BTreeMap, btree_map::Entry},
    str::FromStr,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("duplicate option `{0}`")]
    DuplicateOption(String),
    #[error("empty key in `{0}`")]
    EmptyKey(String),
    #[error("empty option")]
    EmptyOption,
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

/// Comma-separated `key=value` and `flag` options, with `,,` for a literal comma. Accessors take
/// options out, so that [`Options::finish`] can reject the rest.
#[derive(Debug)]
pub struct Options(BTreeMap<String, Option<String>>);

impl Options {
    /// Fails on any option not taken.
    pub fn finish(self) -> Result<(), Error> {
        match self.0.into_keys().next() {
            None => Ok(()),
            Some(key) => Err(Error::UnknownOption(key)),
        }
    }

    /// Takes whether an optional `flag` option is set.
    pub fn flag(&mut self, key: &'static str) -> Result<bool, Error> {
        match self.0.remove(key) {
            None => Ok(false),
            Some(None) => Ok(true),
            Some(Some(_)) => Err(Error::UnexpectedValue(key)),
        }
    }

    /// Takes the value of a required `key=value` option.
    pub fn required(&mut self, key: &'static str) -> Result<String, Error> {
        match self.0.remove(key) {
            None => Err(Error::MissingOption(key)),
            Some(None) => Err(Error::MissingValue(key)),
            Some(Some(value)) => Ok(value),
        }
    }
}

impl FromStr for Options {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse(s).map(Self)
    }
}

fn parse(s: &str) -> Result<BTreeMap<String, Option<String>>, Error> {
    // NUL cannot occur in command-line arguments.
    s.replace(",,", "\0")
        .split(',')
        .map(|option| option.replace('\0', ","))
        .try_fold(BTreeMap::new(), |mut options, option| {
            let (key, value) = match option.split_once('=') {
                None if option.is_empty() => return Err(Error::EmptyOption),
                None => (option, None),
                Some(("", _)) => return Err(Error::EmptyKey(option)),
                Some((_, "")) => return Err(Error::EmptyValue(option)),
                Some((key, value)) => (key.to_owned(), Some(value.into())),
            };
            match options.entry(key) {
                Entry::Occupied(entry) => Err(Error::DuplicateOption(entry.key().clone())),
                Entry::Vacant(entry) => {
                    entry.insert(value);
                    Ok(options)
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::Options;

    #[test]
    fn parses_with_escaped_comma_and_equals() {
        let mut options = "a=/x=,,y,b".parse::<Options>().unwrap();
        assert_eq!(options.required("a").unwrap(), "/x=,y");
        assert!(options.flag("b").unwrap());
        assert!(!options.flag("c").unwrap());
        options.finish().unwrap();
    }

    #[test]
    fn rejects_invalid() {
        for (input, error) in [
            ("a=x,a=y", "duplicate option `a`"),
            ("a=x,=y", "empty key in `=y`"),
            ("a=x,", "empty option"),
            ("a=", "empty value in `a=`"),
        ] {
            let actual = input.parse::<Options>().unwrap_err().to_string();
            assert_eq!(actual, error, "input: {input}");
        }
    }

    #[test]
    fn rejects_invalid_access() {
        let mut options = "a,b=x,c".parse::<Options>().unwrap();
        let errors = [
            options.required("a").unwrap_err(),
            options.flag("b").unwrap_err(),
            options.required("z").unwrap_err(),
            options.finish().unwrap_err(),
        ];
        let actual = errors.map(|e| e.to_string());
        assert_eq!(
            actual,
            [
                "option `a` requires a value",
                "option `b` takes no value",
                "missing option `z`",
                "unknown option `c`",
            ]
        );
    }
}
