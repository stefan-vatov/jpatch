use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use jpatch::{
    Operation, Patch, PatchErrorKind, PointerError, apply, diff, merge_diff, merge_patch,
};
use serde_json::{Value, from_slice, from_str, json};

const DOC: &str = r#"{"n":1,"old":true}"#;
const PATCH: &str = r#"[
    {"op":"replace","path":"/n","value":2},
    {"op":"test","path":"/n","value":2.0}
]"#;
const MERGE: &str = r#"{"n":2,"old":null}"#;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "jpatch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let fixture = Self(dir);
        for (name, input) in [
            ("doc.json", DOC),
            ("patch.json", PATCH),
            ("merge.json", MERGE),
        ] {
            fs::write(fixture.0.join(name), input)?;
        }
        Ok(fixture)
    }

    fn run(&self, args: &[&str], input: &str) -> io::Result<Output> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jpatch"))
            .current_dir(&self.0)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input.as_bytes())?;
        }
        child.wait_with_output()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_output(output: Output, expected: Value, pretty: bool) -> serde_json::Result<()> {
    assert_eq!(output.status.code(), Some(0), "{:?}", output);
    assert!(output.stderr.is_empty(), "{:?}", output);
    assert_eq!(from_slice::<Value>(&output.stdout)?, expected);
    let compact = serde_json::to_string(&expected)? + "\n";
    assert_eq!(output.stdout == compact.as_bytes(), !pretty);
    if pretty {
        assert!(output.stdout.windows(3).any(|window| window == b"\n  "));
    }
    Ok(())
}

fn assert_error(output: Output, code: i32, kind: &str) -> serde_json::Result<Value> {
    assert_eq!(output.status.code(), Some(code), "{:?}", output);
    assert!(output.stdout.is_empty(), "{:?}", output);
    let error: Value = from_slice(&output.stderr)?;
    assert_eq!(error["kind"], kind);
    assert!(error["message"].as_str().is_some_and(|s| !s.is_empty()));
    Ok(error)
}

#[test]
fn commands_support_files_stdin_and_pretty_output() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    assert_output(
        fixture.run(&["apply", "--patch", "patch.json", "doc.json"], "")?,
        json!({"n": 2, "old": true}),
        false,
    )?;
    assert_output(
        fixture.run(&["apply", "--patch", "patch.json", "--pretty"], DOC)?,
        json!({"n": 2, "old": true}),
        true,
    )?;
    assert_output(
        fixture.run(&["--pretty", "diff", "doc.json", "-"], r#"{"n":2}"#)?,
        json!([
            {"op": "replace", "path": "/n", "value": 2},
            {"op": "remove", "path": "/old"}
        ]),
        true,
    )?;
    assert_output(
        fixture.run(&["merge", "--patch", "-", "doc.json", "--pretty"], MERGE)?,
        json!({"n": 2}),
        true,
    )?;
    assert_output(
        fixture.run(&["merge", "--patch", "merge.json", "-"], DOC)?,
        json!({"n": 2}),
        false,
    )?;
    Ok(())
}

#[test]
fn check_is_silent_and_runs_operations_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    for command in ["apply", "merge"] {
        let patch = if command == "apply" { PATCH } else { MERGE };
        let output = fixture.run(
            &[command, "--patch", "-", "doc.json", "--check", "--pretty"],
            patch,
        )?;
        assert_eq!(output.status.code(), Some(0), "{:?}", output);
        assert!(output.stdout.is_empty());
        assert!(output.stderr.is_empty());
        assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, DOC);
    }

    let failing_test = r#"[
        {"op":"replace","path":"/n","value":"EXAMPLE_ACTUAL_VALUE"},
        {"op":"test","path":"/n","value":"EXAMPLE_EXPECTED_VALUE"}
    ]"#;
    let output = fixture.run(
        &[
            "apply",
            "--patch",
            "-",
            "doc.json",
            "--check",
            "--json-errors",
        ],
        failing_test,
    )?;
    let error = assert_error(output, 1, "patch_failed")?;
    assert_eq!(error["index"], 1);
    assert_eq!(error["path"], "/n");
    let text_output = fixture.run(
        &["apply", "--patch", "-", "doc.json", "--check"],
        failing_test,
    )?;
    assert_eq!(text_output.status.code(), Some(1), "{text_output:?}");
    assert!(text_output.stdout.is_empty());
    let text = String::from_utf8(text_output.stderr)?;
    let structured = error.to_string();
    for diagnostic in [&text, &structured] {
        assert!(!diagnostic.contains("EXAMPLE_ACTUAL_VALUE"));
        assert!(!diagnostic.contains("EXAMPLE_EXPECTED_VALUE"));
    }
    assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, DOC);

    let output = fixture.run(
        &["apply", "--patch", "-", "doc.json"],
        r#"[{"op":"remove","path":"/missing"}]"#,
    )?;
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr)?.contains("/missing"));
    Ok(())
}

#[test]
fn apply_rejects_duplicate_members_in_documents() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let source = r#"{"a":1,"a":2}"#;
    fs::write(fixture.0.join("doc.json"), source)?;
    fs::write(
        fixture.0.join("patch.json"),
        r#"[{"op":"test","path":"/a","value":2}]"#,
    )?;

    let output = fixture.run(
        &[
            "apply",
            "--check",
            "--patch",
            "patch.json",
            "doc.json",
            "--json-errors",
        ],
        "",
    )?;
    let error = assert_error(output, 2, "invalid_json")?;
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("doc.json: duplicate object member \"a\""))
    );
    assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, source);

    fs::write(
        fixture.0.join("patch.json"),
        r#"[{"op":"copy","from":"/items/0/$a~1b","path":"/copy"}]"#,
    )?;
    let output = fixture.run(
        &["apply", "--patch", "patch.json", "--json-errors"],
        r#"{"items":[{"$a/b":1,"\u0024a\/b":2}]}"#,
    )?;
    let error = assert_error(output, 2, "invalid_json")?;
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains("-: duplicate object member \"$a/b\""))
    );
    Ok(())
}

#[test]
fn apply_rejects_duplicate_members_introduced_by_patches() -> Result<(), Box<dyn std::error::Error>>
{
    let fixture = Fixture::new()?;
    let patch = r#"[
        {"op":"add","path":"/new","value":{"a":1,"a":2}},
        {"op":"test","path":"/new/a","value":2}
    ]"#;
    let output = fixture.run(
        &["apply", "--patch", "-", "doc.json", "--json-errors"],
        patch,
    )?;
    assert_error(output, 2, "invalid_json")?;

    assert_output(
        fixture.run(
            &["apply", "--patch", "-", "doc.json"],
            r#"[{"op":"add","path":"/items","value":[{"a":1},{"a":2}]}]"#,
        )?,
        json!({"items": [{"a": 1}, {"a": 2}], "n": 1, "old": true}),
        false,
    )?;
    Ok(())
}

#[test]
fn invalid_invocations_have_structured_errors_and_exit_two()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    for (args, input, kind) in [
        (&["apply", "--json-errors"][..], "", "usage"),
        (
            &["--json-errors", "diff", "doc.json", "doc.json", "--check"],
            "",
            "usage",
        ),
        (&["diff", "-", "-", "--json-errors"], "", "usage"),
        (&["merge", "--patch", "-", "--json-errors"], "", "usage"),
        (
            &["apply", "--patch", "-", "doc.json", "--json-errors"],
            "{}",
            "invalid_json",
        ),
        (
            &["apply", "--patch", "-", "doc.json", "--json-errors"],
            r#"[["remove","/n"]]"#,
            "invalid_json",
        ),
        (
            &["diff", "-", "doc.json", "--json-errors"],
            "{} {}",
            "invalid_json",
        ),
        (
            &[
                "merge",
                "--patch",
                "-",
                "doc.json",
                "--check",
                "--json-errors",
            ],
            "{",
            "invalid_json",
        ),
        (
            &[
                "merge",
                "--patch",
                "absent.json",
                "doc.json",
                "--json-errors",
            ],
            "",
            "input_io",
        ),
    ] {
        assert_error(fixture.run(args, input)?, 2, kind)?;
    }
    Ok(())
}

#[test]
fn cli_diff_and_apply_preserve_exact_numbers_and_structural_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let source = r#"{"z":true,"a/b~":18446744073709551616,"items":[-0,12e-999999999999999999999]}"#;
    let target = r#"{"a/b~":18446744073709551617,"items":[0.0,120e-1000000000000000000000,3]}"#;
    fs::write(fixture.0.join("doc.json"), source)?;
    let original: Value = from_str(source)?;
    let expected: Value = from_str(target)?;
    let output = fixture.run(&["diff", "doc.json", "-"], target)?;
    let expected_patch = from_str(
        r#"[
            {"op":"replace","path":"/a~1b~0","value":18446744073709551617},
            {"op":"add","path":"/items/2","value":3},
            {"op":"remove","path":"/z"}
        ]"#,
    )?;
    let mut cli_patch: Patch = from_slice(&output.stdout)?;
    assert_output(output, expected_patch, false)?;
    assert_eq!(cli_patch, diff(&original, &expected));

    cli_patch.push(Operation::Test {
        path: String::new(),
        value: expected,
    });
    let wire = serde_json::to_string(&cli_patch)?;
    let mut applied = original;
    apply(&mut applied, &cli_patch)?;
    assert_output(
        fixture.run(&["apply", "--patch", "-", "doc.json"], &wire)?,
        applied,
        false,
    )?;
    let checked = fixture.run(&["apply", "--patch", "-", "doc.json", "--check"], &wire)?;
    assert_eq!(checked.status.code(), Some(0), "{checked:?}");
    assert!(checked.stdout.is_empty());
    assert!(checked.stderr.is_empty());
    assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, source);
    Ok(())
}

#[test]
fn cli_preserves_objects_with_serde_number_marker_keys() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let object = r#"{"$serde_json::private::Number":"1"}"#;
    fs::write(fixture.0.join("object.json"), object)?;
    fs::write(fixture.0.join("number.json"), "1")?;

    assert_output(
        fixture.run(&["diff", "object.json", "number.json"], "")?,
        json!([{"op": "replace", "path": "", "value": 1}]),
        false,
    )?;

    let diff = fixture.run(&["diff", "number.json", "object.json"], "")?;
    assert_eq!(diff.status.code(), Some(0), "{diff:?}");
    assert_eq!(
        diff.stdout,
        br#"[{"op":"replace","path":"","value":{"$serde_json::private::Number":"1"}}]
"#,
    );
    let applied = fixture.run(
        &["apply", "--patch", "-", "number.json"],
        std::str::from_utf8(&diff.stdout)?,
    )?;
    assert_eq!(applied.status.code(), Some(0), "{applied:?}");
    assert_eq!(applied.stdout, format!("{object}\n").as_bytes());

    let merged = fixture.run(
        &["merge", "--patch", "-", "number.json"],
        r#"{"items":[{"\u0024serde_json::private::Number":true,"$$serde_json::private::Number":false,"large":18446744073709551617}],"message":"$text \"quoted\": \\ end"}"#,
    )?;
    assert_eq!(merged.status.code(), Some(0), "{merged:?}");
    assert_eq!(
        merged.stdout,
        br#"{"items":[{"$$serde_json::private::Number":false,"$serde_json::private::Number":true,"large":18446744073709551617}],"message":"$text \"quoted\": \\ end"}
"#,
    );
    Ok(())
}

#[test]
fn cli_merge_applies_generated_patches_in_both_modes() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let source = r#"{"items":[0],"obsolete":true,"nested":{"old":1},"empty":1}"#;
    fs::write(fixture.0.join("doc.json"), source)?;
    let original: Value = from_str(source)?;
    for target in [
        r#"{"items":[null,{"literal":null},18446744073709551617],"nested":{"new":12e999999999999999999999},"empty":{}}"#,
        "null",
    ] {
        let target: Value = from_str(target)?;
        let patch = merge_diff(&original, &target)?;
        let wire = serde_json::to_string(&patch)?;
        assert_eq!(merge_patch(&original, &patch), target);
        assert_output(
            fixture.run(&["merge", "--patch", "-", "doc.json"], &wire)?,
            target,
            false,
        )?;
        let checked = fixture.run(&["merge", "--patch", "-", "doc.json", "--check"], &wire)?;
        assert_eq!(checked.status.code(), Some(0), "{checked:?}");
        assert!(checked.stdout.is_empty());
        assert!(checked.stderr.is_empty());
        assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, source);
    }
    Ok(())
}

#[test]
fn cli_apply_can_retry_after_a_late_move_failure() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let source = r#"{"items":["a","b"],"state":"draft"}"#;
    fs::write(fixture.0.join("doc.json"), source)?;
    let original: Value = from_str(source)?;
    let wire = r#"[
        {"op":"replace","path":"/state","value":"updated"},
        {"op":"move","from":"/items/0","path":"/items/2"}
    ]"#;
    let mut patch: Patch = from_str(wire)?;
    let mut document = original.clone();
    let Err(error) = apply(&mut document, &patch) else {
        return Err("move should fail after removing its source".into());
    };
    assert_eq!(document, original);
    assert_eq!(
        error.kind,
        PatchErrorKind::Pointer(PointerError::ArrayIndexOutOfBounds)
    );

    let mut args = vec!["apply", "--patch", "-", "doc.json", "--json-errors"];
    for check in [false, true] {
        if check {
            args.push("--check");
        }
        let diagnostic = assert_error(fixture.run(&args, wire)?, 1, "patch_failed")?;
        assert_eq!(diagnostic["index"], error.index);
        assert_eq!(diagnostic["path"], error.path);
        assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, source);
    }

    patch[1] = Operation::Move {
        from: "/items/0".into(),
        path: "/items/1".into(),
    };
    args.pop();
    assert_output(
        fixture.run(&args, &serde_json::to_string(&patch)?)?,
        json!({"items":["b","a"],"state":"updated"}),
        false,
    )?;
    assert_eq!(fs::read_to_string(fixture.0.join("doc.json"))?, source);
    Ok(())
}
