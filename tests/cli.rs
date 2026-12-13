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

#[test]
fn exports_paragraph_breaks_line_breaks_and_editable_lists() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-lists-test-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка\nfiles:\n  - path: text.tex\n  - path: draft.tex\n    level: 2\n",
    )
    .unwrap();
    fs::write(output.join("draft.tex"), "% Пустая глава\n").unwrap();
    fs::write(
        output.join("text.tex"),
        r"\par Начало.\par
Второй абзац.\newline Здесь новая строка.
\begin{itemize}
  \item[-] Пункт со своим маркером.
  \item [-] Ещё один пункт.\footnote{Сноска в списке.}

    Продолжение пункта.
  \item Обычный маркер.
\end{itemize}
\begin{enumerate}
  \item Первый пункт.
  \item[+] Пункт со своим знаком.
  \item Второй пункт.
\end{enumerate}
\begin{enumerate}
  \item Снова первый пункт.
\end{enumerate}
Текст после списка.
",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml"])
        .output()
        .unwrap();

    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));
    fs::write(output.join("text.tex"), r"Текст с \mytheme.").unwrap();
    let unknown = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["check", "project.yaml"])
        .output()
        .unwrap();
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr).contains(r"неизвестная команда текста \mytheme")
    );

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx.unwrap())).unwrap();
    let mut body = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    let mut numbering = String::new();
    archive
        .by_name("word/numbering.xml")
        .unwrap()
        .read_to_string(&mut numbering)
        .unwrap();

    // Разрыв строки остаётся внутри второго абзаца, а продолжение
    // пункта получает отступ списка без повторения маркера.
    assert!(body.contains("Начало.</w:t></w:r></w:p><w:p>"));
    assert!(body.contains("Второй абзац.</w:t></w:r><w:r><w:br/></w:r>"));
    assert_eq!(body.matches("<w:numPr>").count(), 7);
    assert!(body.contains("<w:footnoteReference"));
    assert!(numbering.contains(r#"<w:lvlText w:val="-"/>"#));
    assert!(numbering.contains(r#"<w:lvlText w:val="+"/>"#));
    assert_eq!(numbering.matches(r#"<w:lvlText w:val="%1."/>"#).count(), 2);
}

#[test]
fn expands_custom_commands_from_files_and_document_in_order() {
    let output = std::env::temp_dir().join(format!(
        "latex-compiler-definitions-test-{}",
        std::process::id()
    ));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Команды\n\ndefinitions: [first.tex, second.tex]\nfiles:\n  - path: text.tex\n  - path: ending.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("first.tex"),
        r"% Команды из этого файла доступны следующим файлам.
\newcommand{\mytheme}{Учебные измерения}
\newcommand{\markvalue}[1]{\textbf{#1}}
\newcommand{\trial}[2][основной]{#1 опыт #2}
\def\ratio#1#2{\frac{#1}{#2}}
",
    )
    .unwrap();
    fs::write(
        output.join("second.tex"),
        r"\newcommand{\nested}[1]{\markvalue{#1}}
\newcommand{\greek}{\alpha}
",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r"\section{\mytheme}
Тема: «\mytheme». Встречается \mytheme{} снова.
\nested{Выделенный текст}. \trial{1}, \trial[контрольный]{2}.
Формула $\ratio{a}{b} + \greek x$.
\renewcommand{\markvalue}[1]{
  \emph{#1}}
\nested{Другой текст}.
\def\local#1{Значение #1}
Пример: \newcommand{\inlinevalue}{результат}\inlinevalue.
",
    )
    .unwrap();
    fs::write(output.join("ending.tex"), r"\local{3}.").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml"])
        .output()
        .unwrap();

    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx.unwrap())).unwrap();
    let mut body = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    for fragment in [
        "Тема: «Учебные измерения». Встречается Учебные измерения снова.",
        "основной опыт 1, контрольный опыт 2.",
        "Значение 3.",
        "Пример: результат.",
        "><w:b/></w:rPr><w:t xml:space=\"preserve\">Выделенный текст",
        "><w:i/></w:rPr><w:t xml:space=\"preserve\">Другой текст",
        "<m:f>",
        ">α</m:t>",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
}
