use std::fs;
use std::io::Read;
use std::process::Command;

#[test]
fn builds_both_formats_from_the_same_project() {
    let output = std::env::temp_dir().join(format!("latex-compiler-test-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для результатов");
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .args(["build", "examples/report/project.yaml", "--out-dir"])
        .arg(&output)
        .output()
        .expect("запуск компилятора");

    let pdf = fs::read(output.join("project.pdf"));
    let docx = fs::read(output.join("project.docx"));
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );

    let pdf = pdf.expect("собран PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.ends_with(b"%%EOF\n"));

    let docx = docx.expect("собран DOCX");
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(docx)).expect("DOCX является ZIP-пакетом");
    let mut body = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    // Проверяем собственные элементы Word, которые легко случайно заменить обычным текстом.
    for fragment in [
        "<m:f>",
        "<m:sSub>",
        "<w:tbl>",
        "<w:footnoteReference",
        "<w:drawing>",
        "TOC ",
        "REF Target",
        "SEQ ",
        r#"<w:ilvl w:val="1"/>"#,
        "<w:pageBreakBefore/>",
    ] {
        assert!(body.contains(fragment), "пропал элемент DOCX {fragment:?}");
    }
    assert!(archive.by_name("word/footnotes.xml").is_ok());
    assert!(archive.by_name("word/media/image1.png").is_ok());
}
