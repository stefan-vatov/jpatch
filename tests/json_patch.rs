use jpatch::{Operation, Patch, PatchErrorKind, Pointer, PointerError, apply, diff};
use serde_json::{Value, from_str, json};

#[test]
fn resolves_pointers_with_contextual_tokens() -> Result<(), PointerError> {
    let document = json!({"": null, "a/b": {"~1": [true]}, "-": 3, "01": "key"});
    assert_eq!(Pointer::parse("")?.resolve(&document)?, &document);
    assert_eq!(Pointer::parse("/")?.resolve(&document)?, &Value::Null);
    assert_eq!(
        "/a~1b/~01/0".parse::<Pointer>()?.resolve(&document)?,
        &json!(true)
    );
    assert_eq!(Pointer::parse("/-")?.resolve(&document)?, &json!(3));
    assert_eq!(Pointer::parse("/01")?.resolve(&document)?, &json!("key"));
    for path in ["/a~1b/~01/00", "/a~1b/~01/+0", "/a~1b/~01/-", "/a~1b/~01/٠"] {
        assert_eq!(
            Pointer::parse(path)?.resolve(&document),
            Err(PointerError::InvalidArrayIndex)
        );
    }
    assert_eq!(
        Pointer::parse("/a~1b/~01/1")?.resolve(&document),
        Err(PointerError::ArrayIndexOutOfBounds)
    );
    Ok(())
}

#[test]
fn patch_operations_must_be_objects() -> serde_json::Result<()> {
    for input in [
        r#"[["add","/a",null]]"#,
        r#"[["remove","/a"]]"#,
        r#"[["replace","/a",null]]"#,
        r#"[["move","/a","/b"]]"#,
        r#"[["copy","/a","/b"]]"#,
        r#"[["test","/a",null]]"#,
    ] {
        assert!(from_str::<Patch>(input).is_err(), "accepted {input}");
        let value = from_str::<Value>(input)?;
        assert!(
            serde_json::from_value::<Patch>(value).is_err(),
            "accepted {input}"
        );
    }
    Ok(())
}

#[test]
fn applies_all_operations_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let mut document = json!({"items": ["a", "b", "c"], "n": 1});
    let patch: Patch = from_str(
        r#"[
        {"op":"move", "from":"/items/0", "path":"/items/2"},
        {"op":"copy", "from":"/items/0", "path":"/items/-"},
        {"op":"add", "path":"/items/1", "value":"inserted"},
        {"op":"replace", "path":"/items/2", "value":"replacement"},
        {"op":"remove", "path":"/items/0"},
        {"op":"add", "path":"/n", "value":2, "extension":true},
        {"op":"test", "path":"", "value":{"n":2e0,"items":["inserted","replacement","a","b"]}}
    ]"#,
    )?;
    apply(&mut document, &patch)?;
    assert_eq!(
        document,
        json!({"items": ["inserted", "replacement", "a", "b"], "n": 2})
    );
    Ok(())
}

#[test]
fn handles_root_operations_and_move_to_append() -> Result<(), Box<dyn std::error::Error>> {
    let mut document = json!(null);
    let patch: Patch = from_str(
        r#"[
        {"op":"add", "path":"", "value":[3,4]},
        {"op":"move", "from":"/0", "path":"/-"},
        {"op":"copy", "from":"", "path":"/-"},
        {"op":"move", "from":"/2", "path":""},
        {"op":"test", "path":"", "value":[4,3]},
        {"op":"remove", "path":""},
        {"op":"test", "path":"", "value":null}
    ]"#,
    )?;
    apply(&mut document, &patch)?;
    assert_eq!(document, Value::Null);
    Ok(())
}

#[test]
fn rolls_back_and_reports_the_failed_operation_and_pointer()
-> Result<(), Box<dyn std::error::Error>> {
    use PatchErrorKind::{MoveIntoDescendant, Pointer as AtPointer, TestFailed};
    use PointerError::{ArrayIndexOutOfBounds, InvalidArrayIndex, InvalidEscape, MissingMember};

    let cases = [
        (
            json!({"op":"add", "path":"/missing/child", "value":0}),
            "/missing/child",
            AtPointer(MissingMember),
        ),
        (
            json!({"op":"add", "path":"/items/3", "value":0}),
            "/items/3",
            AtPointer(ArrayIndexOutOfBounds),
        ),
        (
            json!({"op":"move", "from":"/a~1b", "path":"/a~1b/child"}),
            "/a~1b/child",
            MoveIntoDescendant,
        ),
        (
            json!({"op":"move", "from":"/items/0", "path":"/items/2"}),
            "/items/2",
            AtPointer(ArrayIndexOutOfBounds),
        ),
        (
            json!({"op":"remove", "path":"/items/-"}),
            "/items/-",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"replace", "path":"/items/-", "value":0}),
            "/items/-",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"copy", "from":"/items/-", "path":"/copy"}),
            "/items/-",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"move", "from":"/items/01", "path":"/move"}),
            "/items/01",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"add", "path":"/items/-/child", "value":0}),
            "/items/-/child",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"test", "path":"/items/-", "value":0}),
            "/items/-",
            AtPointer(InvalidArrayIndex),
        ),
        (
            json!({"op":"add", "path":"/~2", "value":0}),
            "/~2",
            AtPointer(InvalidEscape),
        ),
        (
            json!({"op":"test", "path":"/counter", "value":"1"}),
            "/counter",
            TestFailed,
        ),
    ];
    let original = json!({"a/b": {}, "items": [0, 1], "counter": 0});
    for (failed, path, kind) in cases {
        let patch: Patch = serde_json::from_value(json!([
            {"op":"replace", "path":"/counter", "value":1},
            failed,
            {"op":"remove", "path":""}
        ]))?;
        let mut document = original.clone();
        let error = apply(&mut document, &patch).expect_err("operation should fail");
        assert_eq!(
            (error.index, error.path.as_str(), error.kind),
            (1, path, kind)
        );
        assert_eq!(document, original);
    }
    Ok(())
}

#[test]
fn emits_sorted_recursive_object_edits_and_escapes_paths() -> Result<(), Box<dyn std::error::Error>>
{
    let source = json!({"z": true, "items": [{"deep": {"a/b~": null}}], "b": 1});
    let target = json!({"b": false, "a": null, "items": [{"deep": {"a/b~": 2}}]});
    let expected = json!([
        {"op":"add", "path":"/a", "value":null},
        {"op":"replace", "path":"/b", "value":false},
        {"op":"replace", "path":"/items/0/deep/a~1b~0", "value":2},
        {"op":"remove", "path":"/z"}
    ]);
    assert_diff(source, target, expected)
}

#[test]
fn round_trips_a_deeply_nested_change() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = json!(false);
    let mut target = json!(true);
    for _ in 0..48 {
        source = json!({"~/": [source]});
        target = json!({"~/": [target]});
    }
    let expected = json!([{"op":"replace", "path":"/~0~1/0".repeat(48), "value":true}]);
    assert_diff(source, target, expected)
}

#[test]
fn replaces_arrays_only_when_cheaper_and_uses_root_for_type_changes()
-> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            json!([0]),
            json!([0, 1]),
            json!([{"op":"add", "path":"/1", "value":1}]),
        ),
        (
            json!([0, 1]),
            json!([0]),
            json!([{"op":"remove", "path":"/1"}]),
        ),
        (
            json!([0]),
            json!([1]),
            json!([{"op":"replace", "path":"/0", "value":1}]),
        ),
        (
            json!([0, 1]),
            json!([2, 3]),
            json!([{"op":"replace", "path":"", "value":[2,3]}]),
        ),
        (
            json!([0, 1, 2]),
            json!([0]),
            json!([{"op":"replace", "path":"", "value":[0]}]),
        ),
        (
            json!({"a": [0]}),
            json!({"a": [1,2]}),
            json!([{"op":"replace", "path":"/a", "value":[1,2]}]),
        ),
        (
            json!([{"x": 0, "y": 0}]),
            json!([{"x": 1, "y": 1}]),
            json!([{"op":"replace", "path":"", "value":[{"x":1,"y":1}]}]),
        ),
        (
            json!(null),
            json!(false),
            json!([{"op":"replace", "path":"", "value":false}]),
        ),
    ];
    for (source, target, expected) in cases {
        assert_diff(source, target, expected)?;
    }
    Ok(())
}

#[test]
fn tests_and_diffs_compare_numbers_exactly() -> Result<(), Box<dyn std::error::Error>> {
    let mut source: Value = from_str(r#"{"n":[9007199254740993,-0.0,12e99999999999999999999]}"#)?;
    let target: Value = from_str(r#"{"n":[9007199254740993.00,0e90,120e99999999999999999998]}"#)?;
    assert!(diff(&source, &target).is_empty());
    apply(
        &mut source,
        &[Operation::Test {
            path: String::new(),
            value: target,
        }],
    )?;
    let unequal: Value = from_str(r#"{"n":[9007199254740992.0,0,12e99999999999999999999]}"#)?;
    let expected = json!([{"op":"replace", "path":"/n/0", "value":9007199254740992.0}]);
    assert_diff(source, unequal, expected)
}

#[test]
fn compares_signed_integer_and_exponent_extremes_across_patch_operations()
-> Result<(), Box<dyn std::error::Error>> {
    let source: Value = from_str(
        r#"{"n":[-9223372036854775808,18446744073709551616,-0.000e-999999999999999999999,12e-999999999999999999999]}"#,
    )?;
    let equivalent: Value = from_str(
        r#"{"n":[-9223372036854775808.0,18446744073709551616.00,0,120e-1000000000000000000000]}"#,
    )?;
    assert_diff(source.clone(), equivalent.clone(), json!([]))?;
    assert_diff(equivalent, source.clone(), json!([]))?;

    let different: Value = from_str(
        r#"{"n":[-9223372036854775808,18446744073709551617,-0.000e-999999999999999999999,12e-999999999999999999999]}"#,
    )?;
    let expected = from_str(r#"[{"op":"replace","path":"/n/1","value":18446744073709551617}]"#)?;
    assert_diff(source.clone(), different, expected)?;

    let mut document = source.clone();
    let rejected = [Operation::Test {
        path: "/n/3".into(),
        value: json!(0),
    }];
    let error = apply(&mut document, &rejected).expect_err("nonzero decimal should fail");
    assert_eq!(error.kind, PatchErrorKind::TestFailed);
    assert_eq!(document, source);
    Ok(())
}

#[test]
fn array_fallback_keeps_surrounding_edits_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let source = json!({"z": 0, "items": [{"a": 0, "b": 0}, 42], "a": 0});
    let target = json!({"z": 1, "items": [{"a": 1, "b": 1}, 42], "a": 1});
    let expected = json!([
        {"op":"replace", "path":"/a", "value":1},
        {"op":"replace", "path":"/items", "value":[{"a":1,"b":1},42]},
        {"op":"replace", "path":"/z", "value":1}
    ]);
    assert_diff(source, target, expected)
}

#[test]
fn retries_after_a_move_fails_during_destination_resolution()
-> Result<(), Box<dyn std::error::Error>> {
    let original = json!({"items":["a","b"],"state":"draft"});
    let mut document = original.clone();
    let mut patch: Patch = from_str(
        r#"[
        {"op":"replace","path":"/state","value":"updated"},
        {"op":"move","from":"/items/0","path":"/items/2"}
    ]"#,
    )?;
    let error = apply(&mut document, &patch).expect_err("destination should be out of bounds");
    assert_eq!(error.index, 1);
    assert_eq!(error.path, "/items/2");
    assert_eq!(
        error.kind,
        PatchErrorKind::Pointer(PointerError::ArrayIndexOutOfBounds)
    );
    assert_eq!(document, original);

    patch[1] = Operation::Move {
        from: "/items/0".into(),
        path: "/items/1".into(),
    };
    apply(&mut document, &patch)?;
    assert_eq!(document, json!({"items":["b","a"],"state":"updated"}));
    Ok(())
}

fn assert_diff(
    mut source: Value,
    target: Value,
    expected: Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let patch = diff(&source, &target);
    let wire = serde_json::to_string(&patch)?;
    assert_eq!(from_str::<Value>(&wire)?, expected);
    apply(&mut source, &from_str::<Patch>(&wire)?)?;
    apply(
        &mut source,
        &[Operation::Test {
            path: String::new(),
            value: target,
        }],
    )?;
    Ok(())
}
