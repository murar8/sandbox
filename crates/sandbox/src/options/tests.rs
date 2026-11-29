use super::Options;

#[test]
fn parses_with_escaped_comma_and_equals() {
    let mut options = "a=/x=,,y,b,d=z".parse::<Options>().unwrap();
    assert_eq!(options.required("a").unwrap(), "/x=,y");
    assert!(options.flag("b").unwrap());
    assert!(!options.flag("c").unwrap());
    assert_eq!(options.optional("d").unwrap().as_deref(), Some("z"));
    assert_eq!(options.optional("e").unwrap(), None);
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
