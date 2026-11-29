use sandbox_vmm::{Disk, Format};

use super::parse;

#[test]
fn parses() {
    assert_eq!(
        parse("path=/a,format=qcow2,id=x,readonly").unwrap(),
        Disk {
            format: Format::Qcow2,
            id: Some("x".into()),
            path: "/a".into(),
            readonly: true,
        }
    );
}

#[test]
fn parses_defaults() {
    assert_eq!(
        parse("path=/a,format=raw").unwrap(),
        Disk {
            format: Format::Raw,
            id: None,
            path: "/a".into(),
            readonly: false,
        }
    );
}

fn parse_err(input: &str) -> String {
    parse(input).unwrap_err().to_string()
}

#[test]
fn rejects_empty_value() {
    assert_eq!(parse_err("format="), "empty value in `format=`");
}

#[test]
fn rejects_missing_format() {
    assert_eq!(parse_err("path=/a"), "missing option `format`");
}

#[test]
fn rejects_id_without_value() {
    assert_eq!(
        parse_err("path=/a,format=raw,id"),
        "option `id` requires a value"
    );
}

#[test]
fn rejects_invalid_format() {
    assert_eq!(
        parse_err("path=/a,format=vmdk"),
        "invalid value `vmdk` for option `format`"
    );
}

#[test]
fn rejects_missing_path() {
    assert_eq!(parse_err("format=raw"), "missing option `path`");
}

#[test]
fn rejects_readonly_with_value() {
    assert_eq!(
        parse_err("path=/a,format=raw,readonly=x"),
        "option `readonly` takes no value"
    );
}

#[test]
fn rejects_unknown_option() {
    assert_eq!(parse_err("path=/a,format=raw,x"), "unknown option `x`");
}
