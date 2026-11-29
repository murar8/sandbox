use sandbox_vmm::{Disk, Format};

use crate::options::{Error, Options};

#[cfg(test)]
mod tests;

/// Parses `path=<file>,format=<raw|qcow2>[,id=<id>][,readonly]`.
pub fn parse(s: &str) -> Result<Disk, Error> {
    let mut options = s.parse::<Options>()?;
    let disk = Disk {
        format: parse_format(options.required("format")?)?,
        id: options.optional("id")?,
        path: options.required("path")?.into(),
        readonly: options.flag("readonly")?,
    };
    options.finish()?;
    Ok(disk)
}

/// Parses a `format` option value.
fn parse_format(value: String) -> Result<Format, Error> {
    match value.as_str() {
        "qcow2" => Ok(Format::Qcow2),
        "raw" => Ok(Format::Raw),
        _ => Err(Error::InvalidValue {
            key: "format",
            value,
        }),
    }
}
