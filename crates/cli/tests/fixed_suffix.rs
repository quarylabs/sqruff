use std::fs;

use assert_cmd::Command;
use tempfile::tempdir;

mod common;

const SQL: &str = "SELECT  a FROM t;\n";
const FIXED: &str = "SELECT a FROM t;\n";

#[test]
fn fix_suffix_precedence() {
    for (configured, flag, expected) in [
        (Some("_fixed"), None, "_fixed"),
        (Some("0"), None, "0"),
        (Some("123"), None, "123"),
        (Some("_fixed"), Some("_cli"), "_cli"),
        (Some("_fixed"), Some(""), ""),
        (Some("None"), None, ""),
        (None, None, ""),
    ] {
        let dir = tempdir().unwrap();
        let file = dir.path().join("my.query.sql");
        fs::write(&file, SQL).unwrap();
        let mut config = "[sqruff]\ndialect = ansi\nrules = LT01\n".to_string();
        if let Some(suffix) = configured {
            config.push_str(&format!("fixed_suffix = {suffix}\n"));
        }
        fs::write(dir.path().join(".sqruff"), config).unwrap();
        let mut cmd = Command::new(common::sqruff_path());
        cmd.current_dir(dir.path())
            .env("HOME", dir.path())
            .arg("fix");
        if let Some(suffix) = flag {
            cmd.args(["--fixed-suffix", suffix]);
        }
        cmd.arg("my.query.sql").assert().success();
        let output = dir.path().join(format!("my.query{expected}.sql"));
        assert_eq!(fs::read_to_string(output).unwrap(), FIXED);
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            if expected.is_empty() { FIXED } else { SQL }
        );
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            if expected.is_empty() { 2 } else { 3 }
        );
    }
}

#[test]
fn fix_suffix_keeps_stdin_on_stdout() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join(".sqruff"),
        "[sqruff]\ndialect = ansi\nfixed_suffix = _fixed\n",
    )
    .unwrap();
    Command::new(common::sqruff_path())
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .args(["fix", "-"])
        .write_stdin(SQL)
        .assert()
        .success()
        .stdout(FIXED);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
