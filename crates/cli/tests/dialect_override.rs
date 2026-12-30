use std::fs;

use assert_cmd::Command;

mod common;
use common::{manifest_dir, sqruff_path};

/// Tests that the dialect override works.
///
/// It tests the same file that is invalid ANSI but valid Postgres in the cases:
/// 1. with no config file to ensure it defaults to ANSI and fails
/// 2. with no config file but with a dialect override to ensure it succeeds
/// 3. with a config file set to ANSI to ensure it fails
/// 4. with a config file set to ANSI but with a dialect override to ensure it succeeds
#[test]
fn dialect_override() {
    let cargo_folder = manifest_dir();
    let sqruff_path = sqruff_path();

    // Temporary directory and SQL file used in all test cases
    let tmp_dir = tempfile::tempdir().unwrap();
    let sql_path = tmp_dir.path().join("example.sql");
    fs::write(&sql_path, STATEMENT).unwrap();

    // 1. No config file - defaults to ANSI and fails
    let mut cmd = Command::new(&sqruff_path);
    cmd.arg("lint").arg("-f").arg("human").arg(&sql_path);
    cmd.env("HOME", &cargo_folder);
    cmd.current_dir(tmp_dir.path());
    let output = cmd.assert();
    assert_eq!(output.get_output().status.code().unwrap(), 1);

    // 2. No config but override dialect to Postgres - succeeds
    let mut cmd = Command::new(&sqruff_path);
    cmd.arg("lint")
        .arg("-f")
        .arg("human")
        .arg("--dialect")
        .arg("postgres")
        .arg(&sql_path);
    cmd.env("HOME", &cargo_folder);
    cmd.current_dir(tmp_dir.path());
    let output = cmd.assert();
    assert_eq!(output.get_output().status.code().unwrap(), 0);

    // Prepare config file set to ANSI
    let cfg_path = tmp_dir.path().join("sqruff.cfg");
    fs::write(&cfg_path, "[sqruff]\ndialect = ansi\n").unwrap();

    // 3. Config file set to ANSI - fails
    let mut cmd = Command::new(&sqruff_path);
    cmd.arg("lint")
        .arg("-f")
        .arg("human")
        .arg("--config")
        .arg(&cfg_path)
        .arg(&sql_path);
    cmd.env("HOME", &cargo_folder);
    cmd.current_dir(tmp_dir.path());
    let output = cmd.assert();
    assert_eq!(output.get_output().status.code().unwrap(), 1);

    // 4. Config file set to ANSI with dialect override - succeeds
    let mut cmd = Command::new(&sqruff_path);
    cmd.arg("lint")
        .arg("-f")
        .arg("human")
        .arg("--config")
        .arg(&cfg_path)
        .arg("--dialect")
        .arg("postgres")
        .arg(&sql_path);
    cmd.env("HOME", &cargo_folder);
    cmd.current_dir(tmp_dir.path());
    let output = cmd.assert();
    assert_eq!(output.get_output().status.code().unwrap(), 0);
}

const STATEMENT: &str = "SELECT DISTINCT ON (customer_id)\n    customer_id, total, created_at\nFROM orders\nORDER BY customer_id, created_at DESC;\n";

#[test]
fn stdin_filename_inline_configuration() {
    for command in ["lint", "fix"] {
        let temp = tempfile::TempDir::new().unwrap();
        let sql = "-- sqlfluff:dialect:ansi\nSELECT 1\n";
        let mut cmd = Command::new(sqruff_path());
        cmd.current_dir(temp.path())
            .args([command, "--stdin-filename", "test.sql", "-"])
            .write_stdin(sql)
            .assert()
            .success();
        assert!(!temp.path().join("test.sql").exists());
    }
}

#[test]
fn stdin_filename_nested_config_and_inline_override() {
    let temp = tempfile::TempDir::new().unwrap();
    let nested = temp.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(
        nested.join(".sqruff"),
        "[sqruff]\ndialect = postgres\nrules = LT12\n",
    )
    .unwrap();
    for sql in [
        "SELECT 1::int\n",
        "-- sqlfluff:dialect:bigquery\nSELECT * FROM `project.dataset.table`\n",
    ] {
        Command::new(sqruff_path())
            .current_dir(temp.path())
            .args([
                "lint",
                "--stdin-filename",
                "nested/test.sql",
                "--parsing-errors",
                "-",
            ])
            .write_stdin(sql)
            .assert()
            .success();
    }
    Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["fix", "--stdin-filename", "nested/test.sql", "-"])
        .write_stdin("SELECT 1::int")
        .assert()
        .success()
        .stdout("SELECT 1::int\n");
    assert!(!nested.join("test.sql").exists());
}

#[test]
fn stdin_filename_respects_sqlfluffignore() {
    let temp = tempfile::TempDir::new().unwrap();
    fs::write(
        temp.path().join(".sqruff"),
        "[sqruff]\ndialect = ansi\nrules = LT12\n",
    )
    .unwrap();
    fs::write(temp.path().join(".sqlfluffignore"), "ignored.sql\n").unwrap();

    for command in ["lint", "fix"] {
        let mut cmd = Command::new(sqruff_path());
        cmd.current_dir(temp.path())
            .args([command, "--stdin-filename", "ignored.sql", "-"])
            .write_stdin("SELECT 1");
        let assertion = cmd.assert().success();
        assert!(
            String::from_utf8_lossy(&assertion.get_output().stderr)
                .contains("re-run with `--disregard-sqlfluffignores`")
        );
        if command == "fix" {
            assert_eq!(assertion.get_output().stdout, b"SELECT 1");
        }
    }

    let mut lint = Command::new(sqruff_path());
    lint.current_dir(temp.path())
        .args([
            "lint",
            "--stdin-filename",
            "ignored.sql",
            "--disregard-sqlfluffignores",
            "-",
        ])
        .write_stdin("SELECT 1");
    let lint_assertion = lint.assert().failure();
    assert!(String::from_utf8_lossy(&lint_assertion.get_output().stderr).contains("LT12"));

    Command::new(sqruff_path())
        .current_dir(temp.path())
        .args([
            "fix",
            "--stdin-filename",
            "ignored.sql",
            "--disregard-sqlfluffignores",
            "-",
        ])
        .write_stdin("SELECT 1")
        .assert()
        .success()
        .stdout("SELECT 1\n");

    assert!(!temp.path().join("ignored.sql").exists());
}

/// An inline dialect directive inside an on-disk file must be honored when the
/// file is loaded (not just for stdin). Without the directive the file falls
/// back to the default ansi dialect.
///
/// Ported from SQLFluff PR #8664, which deferred dialect validation until after
/// inline config directives are processed so files can supply their own dialect.
#[cfg(feature = "parser")]
#[test]
fn file_inline_dialect() {
    let temp = tempfile::TempDir::new().unwrap();

    // With the inline tsql directive, `TOP` parses as a keyword.
    let with_directive = temp.path().join("with_directive.sql");
    fs::write(
        &with_directive,
        "-- sqlfluff:dialect:tsql\nSELECT TOP 1 name FROM users\n",
    )
    .unwrap();
    let assertion = Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["parse", "--ignore-local-config", "with_directive.sql"])
        .assert()
        .success();
    assert!(
        String::from_utf8_lossy(&assertion.get_output().stdout).contains("keyword: TOP"),
        "inline dialect directive should select the tsql dialect"
    );

    // Without the directive the default ansi dialect is used, so `TOP` is not a
    // keyword.
    let without_directive = temp.path().join("without_directive.sql");
    fs::write(&without_directive, "SELECT TOP 1 name FROM users\n").unwrap();
    let assertion = Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["parse", "--ignore-local-config", "without_directive.sql"])
        .assert()
        .success();
    assert!(
        !String::from_utf8_lossy(&assertion.get_output().stdout).contains("keyword: TOP"),
        "without an inline directive the default ansi dialect should be used"
    );
}

/// `lint` and `fix` must honor the inline directives of on-disk files, and only
/// in the file that contains them.
#[test]
fn file_inline_dialect_lint_and_fix() {
    let tsql = "-- sqlfluff:dialect:tsql\nSELECT TOP (1) [name] FROM [users];\n";
    let postgres = "-- sqruff:dialect:postgres\nSELECT DISTINCT ON (id) id FROM items;\n";
    // Only valid with the default ansi dialect: `TOP` is a column here.
    let ansi = "SELECT top FROM users;\n";

    let temp = tempfile::TempDir::new().unwrap();
    let files = [
        ("tsql.sql", tsql),
        ("ansi.sql", ansi),
        ("postgres.sql", postgres),
    ];
    for (name, sql) in files {
        fs::write(temp.path().join(name), sql).unwrap();
    }
    for command in ["lint", "fix"] {
        Command::new(sqruff_path())
            .current_dir(temp.path())
            .args([command, "--ignore-local-config", "--parsing-errors", "."])
            .assert()
            .success();
    }
    for (name, sql) in files {
        assert_eq!(fs::read_to_string(temp.path().join(name)).unwrap(), sql);
    }
}

#[test]
fn file_inline_rules_only_apply_to_their_file() {
    let temp = tempfile::TempDir::new().unwrap();
    let with_directive = temp.path().join("with_directive.sql");
    let without_directive = temp.path().join("without_directive.sql");
    fs::write(&with_directive, "-- sqlfluff:rules:LT12\nSELECT 1 from t").unwrap();
    fs::write(&without_directive, "SELECT 1 from t").unwrap();

    Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["fix", "--ignore-local-config", "."])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(&with_directive).unwrap(),
        "-- sqlfluff:rules:LT12\nSELECT 1 from t\n"
    );
    assert_eq!(
        fs::read_to_string(&without_directive).unwrap(),
        "SELECT 1 FROM t\n"
    );
}

/// An invalid directive must name the file it is in, as several files can be
/// linted at once.
#[test]
fn file_invalid_inline_dialect_names_the_file() {
    let temp = tempfile::TempDir::new().unwrap();
    fs::write(temp.path().join("valid.sql"), "SELECT 1\n").unwrap();
    fs::write(
        temp.path().join("invalid.sql"),
        "-- sqlfluff:dialect:unknown\nSELECT 1\n",
    )
    .unwrap();
    let assertion = Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["lint", "--ignore-local-config", "."])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&assertion.get_output().stderr).into_owned();
    assert!(stderr.contains("invalid.sql"), "{stderr}");
}

#[cfg(feature = "parser")]
#[test]
fn parse_stdin_filename_inline_configuration() {
    let temp = tempfile::TempDir::new().unwrap();
    Command::new(sqruff_path())
        .current_dir(temp.path())
        .args(["parse", "--stdin-filename", "test.sql", "-"])
        .write_stdin("-- sqlfluff:dialect:ansi\nSELECT 1\n")
        .assert()
        .success();
}

#[test]
fn inline_rules_preserve_cli_dialect() {
    let temp = tempfile::TempDir::new().unwrap();
    Command::new(sqruff_path())
        .current_dir(temp.path())
        .args([
            "fix",
            "--dialect",
            "postgres",
            "--stdin-filename",
            "test.sql",
            "-",
        ])
        .write_stdin("-- sqlfluff:rules:LT12\nSELECT 1::int")
        .assert()
        .success()
        .stdout("-- sqlfluff:rules:LT12\nSELECT 1::int\n");
}
