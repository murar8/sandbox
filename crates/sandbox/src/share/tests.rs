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
