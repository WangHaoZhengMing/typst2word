#![cfg(all(feature = "standalone", not(target_arch = "wasm32")))]

use std::{fs, process::Command};

#[test]
fn collisions_fail_before_writing_either_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("input.typ");
    let out = root.join("output.docx");
    fs::write(&src, "Untouched source").unwrap();
    fs::write(&out, "Previous export").unwrap();
    fs::hard_link(&src, root.join("hard.docx")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("input.typ", root.join("link.docx")).unwrap();
    for args in [
        &["input.typ", "./input.typ"][..],
        &["input.typ", "hard.docx"],
        #[cfg(unix)]
        &["input.typ", "link.docx"],
        &["input.typ", "output.docx", "--dump-ir", "input.typ"],
        &["input.typ", "output.docx", "--dump-ir", "./output.docx"],
        &["input.typ", "new/out.docx", "--dump-ir", "new/./out.docx"],
    ] {
        let run = Command::new(env!("CARGO_BIN_EXE_typst2word"))
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(!run.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&run.stderr).contains("same file"));
        assert_eq!(fs::read_to_string(&src).unwrap(), "Untouched source");
        assert_eq!(fs::read_to_string(&out).unwrap(), "Previous export");
        assert!(!root.join("new/out.docx").exists());
    }
}

#[cfg(unix)]
#[test]
fn read_only_previous_export_survives_a_failed_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.docx");
    fs::write(&out, "Previous export").unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(typst2word::docx_writer::write_atomic(&out, b"New export").is_err());
    assert_eq!(fs::read_to_string(&out).unwrap(), "Previous export");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn library_protects_source_and_can_replace_a_previous_export() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.typ");
    let out = dir.path().join("out.docx");
    fs::write(&src, "Hello").unwrap();
    assert!(typst2word::convert_typst_file_to_docx(&src, &src).is_err());
    assert_eq!(fs::read_to_string(&src).unwrap(), "Hello");
    fs::write(&out, "old").unwrap();
    typst2word::convert_typst_file_to_docx_with_options(
        &src,
        &out,
        std::iter::empty::<(&str, &str)>(),
        typst2word::ir::FontEmbedMode::None,
    )
    .unwrap();
    assert!(fs::read(&out).unwrap().starts_with(b"PK"));
}

#[test]
fn cli_and_ir_distinguish_output_tables_from_source_statistics() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("main.typ"),
        "#block(stroke: 1pt)[A]\n#block(stroke: 1pt)[B]",
    )
    .unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_typst2word"))
        .args([
            "main.typ",
            "out.docx",
            "--no-embed-fonts",
            "--dump-ir",
            "ir.json",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(run.status.success(), "{:?}", run.stderr);
    let stdout = String::from_utf8(run.stdout).unwrap();
    assert!(stdout.contains("Source tables: 0"));
    assert!(stdout.contains("Word Tables: 2"));
    let ir: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join("ir.json")).unwrap()).unwrap();
    assert_eq!(ir["report"]["tables_count"], 0);
    assert_eq!(ir["report"]["output"]["tables_count"], 2);
    assert_eq!(ir["report"]["output"]["quality"], "approximate");
}
