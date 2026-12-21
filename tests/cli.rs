use std::fs;
use std::io::{Read, Write};
use std::process::Stdio;
use std::process::Command;

#[test]
fn prints_compiler_version() {
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .arg("--version")
        .output()
        .expect("запуск компилятора");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        format!("latex-compiler {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn lists_templates_and_initializes_default_project() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-init-default-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("временная папка теста");
    let templates = root.join("user-templates");
    let project = root.join("project");
    fs::create_dir(&project).expect("каталог проекта");
    let binary = env!("CARGO_BIN_EXE_latex-compiler");

    let list = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["init", "--list-templates"])
        .output()
        .expect("запуск списка шаблонов");
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let list_output = String::from_utf8_lossy(&list.stdout);
    for id in ["project", "report", "coursework", "thesis", "article"] {
        assert!(list_output.contains(id), "в списке нет шаблона {id}");
    }
    assert!(list_output.contains("(по умолчанию)"));

    let init = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .arg("init")
        .output()
        .expect("запуск init");
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(project.join("project.yaml").is_file());
    assert!(project.join("main.tex").is_file());
    // Служебный файл метаданных не должен попадать в создаваемый проект.
    assert!(!project.join("template.yaml").exists());
    // Встроенные шаблоны скопированы в пользовательский каталог.
    assert!(templates.join("project").join("project.yaml").is_file());

    let check = Command::new(binary)
        .current_dir(&project)
        .arg("check")
        .output()
        .expect("проверка проекта");
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let repeated = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .arg("init")
        .output()
        .expect("повторный init");
    assert!(!repeated.status.success());
    fs::remove_dir_all(&root).expect("удаление временной папки");
}

#[test]
fn initializes_all_builtin_templates() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-init-all-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("временная папка теста");
    let templates = root.join("user-templates");
    let binary = env!("CARGO_BIN_EXE_latex-compiler");
    for id in ["project", "report", "coursework", "thesis", "article"] {
        let project = root.join(id);
        fs::create_dir(&project).expect("каталог проекта");
        let init = Command::new(binary)
            .current_dir(&project)
            .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
            .args(["init", "--template", id])
            .output()
            .expect("запуск init");
        assert!(
            init.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        let check = Command::new(binary)
            .current_dir(&project)
            .arg("check")
            .output()
            .expect("проверка проекта");
        assert!(
            check.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    fs::remove_dir_all(&root).expect("удаление временной папки");
}

#[test]
fn loads_custom_user_templates() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-init-custom-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("временная папка теста");
    let templates = root.join("user-templates");
    let custom = templates.join("custom-source");
    fs::create_dir_all(&custom).expect("каталог пользовательского шаблона");
    fs::write(
        custom.join("template.yaml"),
        "name: custom\ntitle: Свой шаблон\ndescription: Пользовательский шаблон.\n",
    )
    .unwrap();
    fs::write(
        custom.join("project.yaml"),
        "title: Свой проект\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        custom.join("text.tex"),
        "Текст пользовательского проекта.\n",
    )
    .unwrap();
    let project = root.join("project");
    fs::create_dir(&project).expect("каталог проекта");
    let binary = env!("CARGO_BIN_EXE_latex-compiler");

    let list = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates"])
        .output()
        .expect("запуск списка шаблонов");
    assert!(list.status.success());
    let list_output = String::from_utf8_lossy(&list.stdout);
    assert!(list_output.contains("custom — Свой шаблон"));

    let init = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["init", "--template=custom"])
        .output()
        .expect("запуск init");
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(project.join("project.yaml").is_file());
    assert!(project.join("text.tex").is_file());
    assert!(!project.join("template.yaml").exists());
    fs::remove_dir_all(&root).expect("удаление временной папки");
}

#[test]
fn installs_current_project_as_user_template() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-install-template-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("временная папка теста");
    let templates = root.join("user-templates");
    let source = root.join("source-project");
    fs::create_dir_all(source.join("build")).unwrap();
    fs::create_dir_all(source.join(".git")).unwrap();
    fs::write(
        source.join("template.yaml"),
        "name: my-template\ntitle: Мой шаблон\ndescription: Пользовательский шаблон.\n",
    )
    .unwrap();
    fs::write(
        source.join("project.yaml"),
        "title: Мой проект\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    fs::write(source.join("main.tex"), "Текст шаблона.\n").unwrap();
    fs::write(source.join("build/old.pdf"), "old").unwrap();
    fs::write(source.join(".git/HEAD"), "ref").unwrap();
    fs::write(source.join("draft.tmp"), "temp").unwrap();
    let binary = env!("CARGO_BIN_EXE_latex-compiler");

    let install = Command::new(binary)
        .current_dir(&source)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("запуск install template");
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let installed = templates.join("my-template");
    assert!(installed.join("project.yaml").is_file());
    assert!(installed.join("template.yaml").is_file());
    assert!(installed.join("main.tex").is_file());
    assert!(!installed.join("build").exists());
    assert!(!installed.join(".git").exists());
    assert!(!installed.join("draft.tmp").exists());

    let list = Command::new(binary)
        .current_dir(&root)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["init", "--list-templates"])
        .output()
        .expect("список шаблонов");
    assert!(list.status.success());
    assert!(String::from_utf8_lossy(&list.stdout).contains("my-template — Мой шаблон"));

    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    let init = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["init", "--template", "my-template"])
        .output()
        .expect("init из пользовательского шаблона");
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let check = Command::new(binary)
        .current_dir(&project)
        .arg("check")
        .output()
        .expect("проверка проекта");
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let repeated = Command::new(binary)
        .current_dir(&source)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("повторная установка шаблона");
    assert!(!repeated.status.success());
    fs::remove_dir_all(&root).expect("удаление временной папки");
}

#[test]
fn rejects_invalid_template_structure_on_install() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-install-invalid-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("временная папка теста");
    let templates = root.join("user-templates");
    let binary = env!("CARGO_BIN_EXE_latex-compiler");

    let without_metadata = root.join("without-metadata");
    fs::create_dir(&without_metadata).unwrap();
    fs::write(
        without_metadata.join("project.yaml"),
        "title: Проект без метаданных\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    fs::write(without_metadata.join("main.tex"), "Текст.\n").unwrap();
    let missing = Command::new(binary)
        .current_dir(&without_metadata)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("запуск install template");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("template.yaml"));
    assert!(!templates.join("without-metadata").exists());

    let without_name = root.join("without-name");
    fs::create_dir(&without_name).unwrap();
    fs::write(without_name.join("template.yaml"), "title: Без имени\n").unwrap();
    fs::write(
        without_name.join("project.yaml"),
        "title: Проект\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    fs::write(without_name.join("main.tex"), "Текст.\n").unwrap();
    let invalid_metadata = Command::new(binary)
        .current_dir(&without_name)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("запуск install template");
    assert!(!invalid_metadata.status.success());
    assert!(!templates.join("without-name").exists());

    let with_space = root.join("with-space");
    fs::create_dir(&with_space).unwrap();
    fs::write(
        with_space.join("template.yaml"),
        "name: my template\ntitle: С пробелом\n",
    )
    .unwrap();
    fs::write(
        with_space.join("project.yaml"),
        "title: Проект\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    fs::write(with_space.join("main.tex"), "Текст.\n").unwrap();
    let invalid_name = Command::new(binary)
        .current_dir(&with_space)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("запуск install template");
    assert!(!invalid_name.status.success());
    assert!(!templates.join("my template").exists());

    let broken = root.join("broken-template");
    fs::create_dir(&broken).unwrap();
    fs::write(
        broken.join("template.yaml"),
        "name: broken-template\ntitle: Сломанный шаблон\n",
    )
    .unwrap();
    fs::write(
        broken.join("project.yaml"),
        "title: Сломанный проект\nfiles:\n  - path: missing.tex\n",
    )
    .unwrap();
    let invalid = Command::new(binary)
        .current_dir(&broken)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .expect("запуск install template");
    assert!(!invalid.status.success());
    assert!(!templates.join("broken-template").exists());
    fs::remove_dir_all(&root).expect("удаление временной папки");
}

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

#[test]
fn prints_yaml_bibliography_in_source_with_the_same_citation_numbers() {
    let output = std::env::temp_dir().join(format!(
        "latex-compiler-bibliography-{}",
        std::process::id()
    ));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Библиография\nbibliography: references.yaml\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("references.yaml"),
        "sources:\n  zulu: Первая работа без цитаты\n  base: Первая цитата\n  later: Вторая цитата\n  alpha: Вторая работа без цитаты\n",
    )
    .unwrap();
    let text = r"\section{До списка}
Ссылка \cite{base}.
\structsection{Литература}
\printbibliography
\section{После списка}
Ещё ссылка \cite{later}.
";
    fs::write(output.join("text.tex"), text).unwrap();
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(args)
            .output()
            .unwrap()
    };
    let explicit = command(&["build", "--out-dir", "explicit"]);
    let explicit_docx = fs::read(output.join("explicit/project.docx"));
    let explicit_pdf = fs::read(output.join("explicit/project.pdf"));
    fs::write(
        output.join("text.tex"),
        text.replace(r"\printbibliography", ""),
    )
    .unwrap();
    let automatic = command(&["build", "--format", "docx", "--out-dir", "automatic"]);
    let automatic_docx = fs::read(output.join("automatic/project.docx"));
    fs::write(
        output.join("text.tex"),
        format!("{text}\\printbibliography\n"),
    )
    .unwrap();
    let duplicate = command(&["check"]);
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    for build in [explicit, automatic] {
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    assert!(explicit_pdf.unwrap().starts_with(b"%PDF-"));

    let body = document_xml(&explicit_docx.unwrap());
    let mut previous = body.find(r#"w:name="Target2""#).unwrap();
    for (number, description) in [
        (1, "Первая цитата"),
        (2, "Вторая цитата"),
        (3, "Первая работа без цитаты"),
        (4, "Вторая работа без цитаты"),
    ] {
        let entry = format!(">{number} {description}</w:t>");
        let position = body.find(&entry).unwrap();
        assert!(position > previous, "нарушен порядок записей {entry}");
        assert_eq!(body.matches(&entry).count(), 1);
        assert!(body.contains(&format!(r#"w:name="Source{number}""#)));
        previous = position;
    }
    assert!(previous < body.find(">Ещё ссылка ").unwrap());
    assert!(body.contains(r#"w:anchor="Source1"><w:r><w:t xml:space="preserve">1</w:t>"#));
    assert!(body.contains(r#"w:anchor="Source2"><w:r><w:t xml:space="preserve">2</w:t>"#));
    assert!(!body.contains("СПИСОК ИСПОЛЬЗОВАННЫХ ИСТОЧНИКОВ"));

    let body = document_xml(&automatic_docx.unwrap());
    assert!(body.contains("СПИСОК ИСПОЛЬЗОВАННЫХ ИСТОЧНИКОВ"));
    assert!(body.contains(">1 Первая цитата</w:t>"));
    assert!(body.contains(">2 Вторая цитата</w:t>"));
    assert!(!body.contains("работа без цитаты"));

    assert!(!duplicate.status.success());
    assert!(
        String::from_utf8_lossy(&duplicate.stderr)
            .contains(r"text.tex:7: \printbibliography допускается один раз")
    );
}

#[test]
fn builds_title_page_from_external_yaml_file() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-title-page-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка титульника\ntitle_page: title_page.yaml\nstyle_files: [styles.yaml]\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("styles.yaml"),
        "title_theme:\n  line_spacing: 1\n  first_line_mm: 0\n  align: center\ntitle_author:\n  line_spacing: 1\n  first_line_mm: 0\n  align: right\ntitle_year:\n  line_spacing: 1\n  first_line_mm: 0\n  align: center\n",
    )
    .unwrap();
    fs::write(
        output.join("title_page.yaml"),
        "enabled: true\nblocks:\n  - style: title_theme\n    text: |\n      Тема проекта\n      Вторая строка\n  - spacer_mm: 90\n  - style: title_author\n    text: |\n      Выполнила:\n      Иванова И. И.\n  - spacer_mm: 40\n  - style: title_year\n    text: 2027 год.\n",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\structsection{Введение}\nТекст.\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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

    let body = document_xml(&docx.unwrap());
    for fragment in [
        "<w:titlePg/>",
        r#"<w:pStyle w:val="Named_title_theme"/>"#,
        r#"<w:pStyle w:val="Named_title_author"/>"#,
        r#"<w:pStyle w:val="Named_title_year"/>"#,
        "Тема проекта",
        "Вторая строка",
        "Выполнила:",
        "Иванова И. И.",
        "2027 год.",
        "<w:br/>",
    ] {
        assert!(body.contains(fragment), "пропал элемент DOCX {fragment:?}");
    }
    assert_eq!(body.matches(r#"w:lineRule="exact""#).count(), 2);
    let theme = body.find("Тема проекта").unwrap();
    let author = body.find("Выполнила:").unwrap();
    let year = body.find("2027 год.").unwrap();
    let intro = body.find("ВВЕДЕНИЕ").unwrap();
    assert!(theme < author && author < year && year < intro);
}

#[test]
fn rejects_unknown_style_on_title_page() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-title-style-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка титульника\ntitle_page: title_page.yaml\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("title_page.yaml"),
        "enabled: true\nblocks:\n  - style: missing_style\n    text: Текст\n",
    )
    .unwrap();
    fs::write(output.join("text.tex"), "Текст.\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["check", "project.yaml"])
        .output()
        .unwrap();
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains(r#"стиль "missing_style" для титульной страницы не объявлен"#)
    );
}

#[test]
fn builds_gost_title_page_with_rows_rules_signatures_and_approval() {
    let output = std::env::temp_dir().join(format!(
        "latex-compiler-gost-title-page-{}",
        std::process::id()
    ));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка титульника по ГОСТ\ntitle_page: title_page.yaml\nstyle_files: [styles.yaml]\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("styles.yaml"),
        "title_org:\n  line_spacing: 1\n  first_line_mm: 0\n  align: center\ntitle_approval:\n  size_pt: 13\n  line_spacing: 1\n  first_line_mm: 0\n  align: left\ntitle_approval_heading:\n  size_pt: 13\n  line_spacing: 1\n  first_line_mm: 0\n  align: center\n  bold: true\ntitle_signature:\n  size_pt: 13\n  line_spacing: 1\n  first_line_mm: 0\n  align: left\ntitle_cell:\n  line_spacing: 1\n  first_line_mm: 0\n  align: left\n",
    )
    .unwrap();
    fs::write(
        output.join("title_page.yaml"),
        r#"enabled: true
blocks:
  - style: title_org
    text: |
      МИНОБРНАУКИ РОССИИ
      «Государственный университет»
  - spacer_mm: 10
  - rule:
      width_mm: 60
      thickness_mm: 0.4
      align: center
  - row:
      width_mm: 150
      align: center
      gap_mm: 5
      columns:
        - width: 1
          blocks:
            - style: title_cell
              text: Левая колонка
        - width: 2
          blocks:
            - approval:
                style: title_approval
                heading_style: title_approval_heading
                role: Заведующий кафедрой
                name: И. И. Иванов
                date: «___» ____________ 20__ г.
                width_mm: 80
                align: left
  - signature:
      style: title_signature
      role: Руководитель НИР
      name: И. И. Иванов
      date: «___» ____________ 20__ г.
      widths: [3, 2, 3]
  - signature:
      style: title_signature
      name: П. П. Петров
"#,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\structsection{Введение}\nТекст.\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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

    let body = document_xml(&docx.unwrap());
    for fragment in [
        "МИНОБРНАУКИ РОССИИ",
        "Государственный университет",
        "Левая колонка",
        "УТВЕРЖДАЮ",
        "Заведующий кафедрой",
        "И. И. Иванов",
        "Руководитель НИР",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    assert!(body.contains("<w:tbl>"));
    assert!(body.contains(r#"<w:bottom w:val="single""#));
    assert!(body.contains(r#"<w:gridSpan w:val="2"/>"#));
    assert_eq!(body.matches("П. П. Петров").count(), 1);
    assert!(body.contains("«___» ____________ 20__ г."));
}

#[test]
fn validates_extended_title_page_blocks() {
    let output = std::env::temp_dir().join(format!(
        "latex-compiler-title-validation-{}",
        std::process::id()
    ));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка ошибок титульника\ntitle_page: title_page.yaml\nstyle_files: [styles.yaml]\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(output.join("styles.yaml"), "base:\n  first_line_mm: 0\n").unwrap();
    fs::write(output.join("text.tex"), "Текст.\n").unwrap();
    let cases = [
        (
            "enabled: true\nblocks:\n  - row:\n      columns: []\n",
            "row должен содержать хотя бы одну колонку",
        ),
        (
            "enabled: true\nblocks:\n  - signature:\n      style: base\n      name: И. И. Иванов\n      widths: [1, 2, 3]\n",
            "signature.widths должен содержать 2 значения",
        ),
        (
            "enabled: true\nblocks:\n  - rule:\n      align: justify\n",
            "rule.align допускает left, center или right",
        ),
        (
            "enabled: true\nblocks:\n  - row:\n      columns:\n        - blocks:\n            - style: missing\n              text: Текст\n",
            r#"стиль "missing" для титульной страницы не объявлен"#,
        ),
    ];
    for (title_page, expected) in cases {
        fs::write(output.join("title_page.yaml"), title_page).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(
            !result.status.success(),
            "случай {expected:?} должен быть ошибкой"
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::remove_dir_all(&output).expect("удаление результатов теста");
}

#[test]
fn builds_colored_code_block_and_literal_contents() {
    let output = std::env::temp_dir().join(format!("latex-compiler-code-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка блока кода\ntitle_page: false\ncode_style: code_style.yaml\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("code_style.yaml"),
        "font: DejaVu Sans Mono\nsize_pt: 10\nline_spacing: 1.1\ntab_width: 4\npadding_mm: 1\nbackground: \"#f6f8fa\"\nborder_color: \"#d0d7de\"\nline_numbers:\n  enabled: true\n  color: \"#57606a\"\n  start: 1\n  format: \"{n}\"\n  separator: \"  \"\ntokens:\n  plain: { color: \"#24292f\" }\n  keyword: { color: \"#cf222e\", bold: true }\n  function: { color: \"#8250df\" }\n  string: { color: \"#0a3069\" }\n  comment: { color: \"#6e7781\", italic: true }\n",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r#"Смотри листинг~\ref{lst:demo}.

\begin{code}{python}{Функция приветствия}{lst:demo}
def hello():
    \uncertain_command % literal
    print("100% \mytheme")  # комментарий
\end{code}
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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
    let body = document_xml(&docx.unwrap());
    for fragment in [
        "<w:pStyle w:val=\"Code\"/>",
        "<w:color w:val=\"CF222E\"/>",
        "<w:color w:val=\"8250DF\"/>",
        "<w:color w:val=\"0A3069\"/>",
        "<w:color w:val=\"6E7781\"/>",
        "<w:i/>",
        "<w:b/>",
        "<w:shd ",
        "<w:tblBorders>",
        "<w:gridCol ",
        "Листинг ",
        "Функция приветствия",
        "uncertain_command",
        "literal",
        r#"%</w:t>"#,
        r#"100% \mytheme"#,
        "SEQ Листинг",
        "REF Target1",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
}

#[test]
fn validates_code_style_and_code_language() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-code-errors-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Ошибки кода\ncode_style: code_style.yaml\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(output.join("text.tex"), "Текст.\n").unwrap();
    let cases = [
        (
            "font: DejaVu Sans Mono\ntokens:\n  keyword: { color: \"bad\" }\n",
            "tokens.keyword.color",
        ),
        (
            "font: DejaVu Sans Mono\ntokens:\n  unknown: { color: \"#000000\" }\n",
            "неизвестная группа токенов",
        ),
        (
            "font: DejaVu Sans Mono\nline_numbers:\n  format: \"no-number\"\n",
            "line_numbers.format должен содержать {n}",
        ),
        ("font: DejaVu Sans Mono\n", ""),
    ];
    for (style, expected) in cases {
        fs::write(output.join("code_style.yaml"), style).unwrap();
        fs::write(
            output.join("text.tex"),
            if expected.is_empty() {
                "\\begin{code}{unknown}{Подпись}{lst:bad}\nx\n\\end{code}\n"
            } else {
                "Текст.\n"
            },
        )
        .unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        if !expected.is_empty() {
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                stderr.contains(expected),
                "в ошибке {stderr:?} нет {expected:?}"
            );
        }
    }
    fs::write(output.join("code_style.yaml"), "font: DejaVu Sans Mono\n").unwrap();
    fs::remove_file(output.join("code_style.yaml")).unwrap();
    fs::write(
        output.join("project.yaml"),
        "title: Ошибки кода\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\begin{code}{python}{Подпись}{lst:bad}\nx\n\\end{code}\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["check", "project.yaml"])
        .output()
        .unwrap();
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("укажите code_style"));
}

#[test]
fn stores_cached_page_numbers_in_docx_contents() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-toc-pages-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Проверка оглавления\ntitle_page: true\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\structsection{Введение}\nТекст введения.\n\n\\section{Методы}\nТекст методов.\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
        .output()
        .unwrap();
    let docx = fs::read(output.join("build/project.docx"));
    fs::remove_dir_all(&output).expect("удаление результатов теста");

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let docx = docx.unwrap();
    let body = document_xml(&docx);
    for (bookmark, page) in [("Target1", "1"), ("Target2", "2")] {
        let link = format!(r#"<w:hyperlink w:anchor="{bookmark}">"#);
        let anchor = body.find(&link).unwrap();
        let start = body[..anchor].rfind("<w:p>").unwrap();
        let end = anchor + body[anchor..].find("</w:p>").unwrap();
        let entry = &body[start..end];
        assert!(
            entry.contains(r#"w:leader="dot""#),
            "нет табулятора: {entry}"
        );
        assert!(entry.contains("<w:tab/>"), "нет перехода к номеру: {entry}");
        assert!(
            entry.contains(&format!(">{page}</w:t>")),
            "неверный номер страницы: {entry}"
        );
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut settings = String::new();
    archive
        .by_name("word/settings.xml")
        .unwrap()
        .read_to_string(&mut settings)
        .unwrap();
    assert!(settings.contains(r#"<w:updateFields w:val="true"/>"#));
}

#[test]
fn exports_nested_lists_with_separate_markers_and_indents() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-nested-lists-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Вложенные списки\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r"\begin{enumerate}
  \item Первый уровень.
  \begin{itemize}
    \item[-] Вложенный маркер.
    \item Вложенный пункт с продолжением.

      Второй абзац вложенного пункта.
      \begin{enumerate}
        \item Третий уровень.
      \end{enumerate}
  \end{itemize}
  \item Второй пункт верхнего уровня.
\end{enumerate}
",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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

    let docx = docx.unwrap();
    let body = document_xml(&docx);
    for fragment in [
        "Первый уровень.",
        "Вложенный маркер.",
        "Вложенный пункт с\u{a0}продолжением.",
        "Второй абзац вложенного пункта.",
        "Третий уровень.",
        "Второй пункт верхнего уровня.",
        r#"<w:ilvl w:val="1"/>"#,
        r#"<w:ilvl w:val="2"/>"#,
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    assert!(body.contains(r#"<w:ind w:left="1134" w:hanging="567"/>"#));
    assert!(body.contains(r#"<w:ind w:left="1701" w:hanging="567"/>"#));

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut numbering = String::new();
    archive
        .by_name("word/numbering.xml")
        .unwrap()
        .read_to_string(&mut numbering)
        .unwrap();
    assert!(numbering.contains(r#"<w:lvlText w:val="%2."/>"#));
    assert!(numbering.contains(r#"<w:lvlText w:val="%3."/>"#));
    assert!(numbering.contains(r#"<w:lvlText w:val="-"/>"#));
}

#[test]
fn applies_typography_only_to_text_nodes_and_honors_manifest_rules() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-typography-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("code_style.yaml"),
        "font: DejaVu Sans Mono\n",
    )
    .unwrap();
    let manifest = |typography: &str| {
        format!(
            "title: Типографика\ncode_style: code_style.yaml\n{typography}files:\n  - path: text.tex\n"
        )
    };
    fs::write(
        output.join("project.yaml"),
        manifest(""),
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r#"\section{Заголовок --- "раздела"}
Текст --- с "кавычками" в 5 кг и \"литерал\", формула $a--b$.

\begin{code}{python}{"Подпись --- кода"}{lst:demo}
line = "---"
value = "в 5 кг"
\end{code}
"#,
    )
    .unwrap();
    let enabled = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "enabled"])
        .output()
        .unwrap();
    let enabled_docx = fs::read(output.join("enabled/project.docx"));

    fs::write(
        output.join("project.yaml"),
        manifest("typography:\n  dashes: false\n  quotes: false\n  non_breaking_spaces: false\n"),
    )
    .unwrap();
    let disabled = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "disabled"])
        .output()
        .unwrap();
    let disabled_docx = fs::read(output.join("disabled/project.docx"));
    fs::remove_dir_all(&output).expect("удаление результатов теста");

    assert!(
        enabled.status.success(),
        "{}",
        String::from_utf8_lossy(&enabled.stderr)
    );
    assert!(
        disabled.status.success(),
        "{}",
        String::from_utf8_lossy(&disabled.stderr)
    );

    let body = document_xml(&enabled_docx.unwrap());
    for fragment in [
        "Заголовок — «раздела»",
        "Текст — с\u{a0}«кавычками» в\u{a0}5\u{a0}кг и\u{a0}&quot;литерал&quot;",
        "«Подпись — кода»",
        "&quot;---&quot;",
        "&quot;в 5 кг&quot;",
        ">−</m:t>",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }

    let body = document_xml(&disabled_docx.unwrap());
    for fragment in [
        "Заголовок --- &quot;раздела&quot;",
        "Текст --- с &quot;кавычками&quot; в 5 кг и &quot;литерал&quot;",
        "&quot;Подпись --- кода&quot;",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
}

#[test]
fn writes_document_metadata_to_pdf_and_docx_properties() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-metadata-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Проверка метаданных
metadata:
  author: Иван Петров
  keywords: [отчёты, метрология]
  subject: Измерения
  date: 2026-05-17
  language: en-US
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(output.join("text.tex"), "Текст.\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
        .output()
        .unwrap();
    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));

    let docx = docx.unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap();
    let mut core = String::new();
    archive
        .by_name("docProps/core.xml")
        .unwrap()
        .read_to_string(&mut core)
        .unwrap();
    let mut styles = String::new();
    archive
        .by_name("word/styles.xml")
        .unwrap()
        .read_to_string(&mut styles)
        .unwrap();
    for fragment in [
        "<dc:title>Проверка метаданных</dc:title>",
        "<dc:creator>Иван Петров</dc:creator>",
        "<dc:subject>Измерения</dc:subject>",
        "<cp:keywords>отчёты, метрология</cp:keywords>",
        "<dc:language>en-US</dc:language>",
        r#"<dcterms:created xsi:type="dcterms:W3CDTF">2026-05-17T00:00:00Z</dcterms:created>"#,
        r#"<dcterms:modified xsi:type="dcterms:W3CDTF">2026-05-17T00:00:00Z</dcterms:modified>"#,
    ] {
        assert!(core.contains(fragment), "в core.xml нет {fragment:?}: {core}");
    }
    assert!(styles.contains(r#"<w:lang w:val="en-US"/>"#));
    assert!(!styles.contains(r#"<w:lang w:val="ru-RU"/>"#));

    for (metadata, expected) in [
        ("date: 17.05.2026", "metadata.date"),
        ("language: en US", "metadata.language"),
        ("unknown: value", "unknown field"),
    ] {
        fs::write(
            output.join("project.yaml"),
            format!("title: Ошибка\nmetadata:\n  {metadata}\nfiles:\n  - path: text.tex\n"),
        )
        .unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::remove_dir_all(&output).expect("удаление результатов теста");
}

#[test]
fn substitutes_title_page_variables_and_shares_them_with_metadata() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-title-vars-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Отчёт об измерениях
title_page: title_page.yaml
variables:
  author: И. И. Иванов
  supervisor: П. П. Петров
  group: ИТ-21
  city: Москва
  year: 2026
  motto: "{{ missing }}"
style_files: [styles.yaml]
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(
        output.join("styles.yaml"),
        "base:\n  line_spacing: 1\n  first_line_mm: 0\n  align: center\n",
    )
    .unwrap();
    fs::write(
        output.join("title_page.yaml"),
        r#"enabled: true
blocks:
  - style: base
    text: |
      {{ title }}
      {{ author }}, группа {{ group }}
      {{ city }}, {{ year }}
      {{ motto }}
  - signature:
      style: base
      role: Руководитель группы {{ group }}
      name: "{{ supervisor }}"
      date: "{{ year }} г."
  - row:
      columns:
        - blocks:
            - approval:
                style: base
                heading: УТВЕРЖДАЮ
                role: Заведующий {{ city }}
                name: "{{ supervisor }}"
                date: "{{ year }}"
"#,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\structsection{Введение}\nТекст.\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
        .output()
        .unwrap();
    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));

    let docx = docx.unwrap();
    let body = document_xml(&docx);
    for fragment in [
        "Отчёт об измерениях",
        "И. И. Иванов, группа ИТ-21",
        "Москва, 2026",
        "{{ missing }}",
        "Руководитель группы ИТ-21",
        "П. П. Петров",
        "Заведующий Москва",
        "2026 г.",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    assert!(!body.contains("{{ author }}"));
    assert!(!body.contains("{{ supervisor }}"));

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap();
    let mut core = String::new();
    archive
        .by_name("docProps/core.xml")
        .unwrap()
        .read_to_string(&mut core)
        .unwrap();
    assert!(core.contains("<dc:creator>И. И. Иванов</dc:creator>"));
    assert!(core.contains(">2026-01-01T00:00:00Z</dcterms:created>"));

    let error_cases = [
        (
            "enabled: true\nblocks:\n  - style: base\n    text: \"{{ missing }}\"\n",
            "блок титульной страницы №1: поле text: неизвестная переменная \"missing\"",
        ),
        (
            "enabled: true\nblocks:\n  - style: base\n    text: \"{{ bad-name }}\"\n",
            "блок титульной страницы №1: поле text: некорректное имя переменной \"bad-name\"",
        ),
        (
            "enabled: true\nblocks:\n  - style: base\n    text: \"{{ author\"\n",
            "блок титульной страницы №1: поле text: незакрытая подстановка переменной",
        ),
        (
            "enabled: true\nblocks:\n  - row:\n      columns:\n        - blocks:\n            - signature:\n                style: base\n                role: \"{{ missing }}\"\n                name: И. И. Иванов\n",
            "блок титульной страницы №1, колонка 1, блок 1: поле role: неизвестная переменная \"missing\"",
        ),
    ];
    for (title_page, expected) in error_cases {
        fs::write(output.join("title_page.yaml"), title_page).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::write(
        output.join("title_page.yaml"),
        "enabled: true\nblocks:\n  - style: base\n    text: Текст\n",
    )
    .unwrap();
    for (project, expected) in [
        (
            "title: Проверка\nvariables:\n  title: Другое\nfiles:\n  - path: text.tex\n",
            "переменная title задаётся полем title",
        ),
        (
            "title: Проверка\nvariables:\n  bad-name: значение\nfiles:\n  - path: text.tex\n",
            "некорректное имя переменной",
        ),
    ] {
        fs::write(output.join("project.yaml"), project).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::remove_dir_all(&output).expect("удаление результатов теста");
}

#[test]
fn exports_matrices_delimiters_align_and_section_equation_numbers() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-formulas-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Проверка формул
numbering:
  equations: section
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r"\section{Первая}
Первая формула~\ref{eq:first}, строка~\ref{eq:row1} и~\ref{eq:row2}.

\begin{equation}
  A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}\label{eq:first}
\end{equation}

Ограничители $\left( \frac{a}{b} \right)$ и случаи
$\begin{cases} x & x > 0 \\ -x & x \le 0 \end{cases}$.

\begin{align}
  x &= y + 1 \label{eq:row1} \\
  z &= \begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix} \label{eq:row2}
\end{align}

\section{Вторая}
После нового раздела~\ref{eq:second}.

\begin{equation}
  \begin{aligned} a &= b \\ c &= d \end{aligned}\label{eq:second}
\end{equation}
",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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

    let body = document_xml(&docx.unwrap());
    for fragment in [
        "<m:m>",
        "<m:d>",
        "<m:eqArr>",
        "SEQ Уравнение",
        "REF Target",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    // Номера строк align и формулы следующего раздела ссылки получают из модели.
    for number in ["1.1", "1.2", "1.3", "2.1"] {
        let tag = format!(">{number}</w:t>");
        assert!(
            body.matches(&tag).count() >= 2,
            "номер {number} должен быть и у формулы, и у ссылки"
        );
    }
}

#[test]
fn exports_sized_svg_figure_and_reports_invalid_options() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-svg-figure-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        "title: Рисунки\nfiles:\n  - path: text.tex\n",
    )
    .unwrap();
    fs::write(
        output.join("diagram.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#336699"/></svg>"##,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        "\\figure{diagram.svg}{Схема}{fig:diagram}[width=80mm]\n",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
        .output()
        .unwrap();
    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));

    for (text, expected) in [
        (
            "\\figure{diagram.svg}{Схема}{fig:diagram}[unknown=1]\n",
            "неизвестный параметр рисунка",
        ),
        (
            "\\figure{diagram.svg}{Схема}{fig:diagram}[width=10mm, scale=2]\n",
            "scale нельзя сочетать",
        ),
    ] {
        fs::write(output.join("text.tex"), text).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::remove_dir_all(&output).expect("удаление результатов теста");

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));
    let docx = docx.unwrap();
    let body = document_xml(&docx);
    assert!(body.contains("Схема"));
    // 80 × 40 мм в единицах DrawingML: 1 мм = 36000 EMU.
    assert!(body.contains(r#"<wp:extent cx="2880000" cy="1440000"/>"#));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    assert!(archive.by_name("word/media/image1.png").is_ok());
}

#[test]
fn exports_tables_with_widths_alignment_merged_cells_and_source() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-tables-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Таблицы
page:
  format: a4
files:
  - path: text.tex
"#,
    )
    .unwrap();
    let mut long_table = String::from("\\begin{table}{Длинная таблица}{tab:long}\n");
    for index in 0..60 {
        long_table.push_str(&format!("Строка {index} & Значение {index} \\\\\n"));
    }
    long_table.push_str("\\end{table}\n");
    fs::write(
        output.join("text.tex"),
        format!(
            r"\section{{Таблицы}}
Ссылка на таблицу~\ref{{tab:merged}}.

\begin{{table}}{{Объединённая\label{{tab:merged}}}}[widths=30mm,1,2; align=left,center,right]
\multicolumn{{2}}{{c}}{{Заголовок}} & Правая \\
\multirow{{2}}{{*}}{{Левая}} & A & B \\
 & C & D \\
\end{{table}}
\source{{Данные измерений}}

{long_table}"
        ),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
        .output()
        .unwrap();
    let pdf = fs::read(output.join("build/project.pdf"));
    let docx = fs::read(output.join("build/project.docx"));

    for (text, expected) in [
        (
            "\\begin{table}{Таблица}{tab:bad}[widths=1,2,3]\nA & B \\\\\n\\end{table}\n",
            "число ширин столбцов",
        ),
        (
            "\\begin{table}{Таблица}{tab:bad}[align=left,center,right]\nA & B \\\\\n\\end{table}\n",
            "число выравниваний столбцов",
        ),
        (
            "\\begin{table}{Таблица}{tab:bad}\nA & B \\\\\nC \\\\\n\\end{table}\n",
            "не заполняют все столбцы",
        ),
    ] {
        fs::write(output.join("text.tex"), text).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
            .current_dir(&output)
            .args(["check", "project.yaml"])
            .output()
            .unwrap();
        assert!(!result.status.success(), "ожидалась ошибка {expected:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(expected),
            "в ошибке {stderr:?} нет {expected:?}"
        );
    }
    fs::remove_dir_all(&output).expect("удаление результатов теста");

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(pdf.unwrap().starts_with(b"%PDF-"));

    let body = document_xml(&docx.unwrap());
    for fragment in [
        "Объединённая",
        "Заголовок",
        "Правая",
        "Левая",
        "Источник: ",
        "Данные измерений",
        r#"<w:gridSpan w:val="2"/>"#,
        r#"<w:vMerge w:val="restart"/>"#,
        "<w:vMerge/>",
        r#"<w:gridCol w:w="1701"/>"#,
        r#"<w:gridCol w:w="5102"/>"#,
        r#"<w:jc w:val="center"/>"#,
        r#"<w:jc w:val="right"/>"#,
        "REF Target",
        "Строка 59",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
}

#[test]
fn exports_landscape_sections_appendices_and_first_page_furniture() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-sections-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Секции и приложения
title_page: true
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r"\structsection{Введение}
Текст введения.

\section{Методы}\label{sec:methods}
Описание методов.

\begin{landscape}
\section{Альбомный раздел}\label{sec:wide}
Широкая таблица.
\end{landscape}

Обратно в портрет.

\appendix
\section{Дополнительные данные}\label{app:data}
Текст приложения.
\subsection{Подробности}\label{app:details}
Текст подраздела.

\section{Ещё приложение}\label{app:more}
Ссылки: \ref{app:data}, \ref{app:details}, \ref{app:more}.
",
    )
    .unwrap();
    let first = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "first"])
        .output()
        .unwrap();
    let first_pdf = fs::read(output.join("first/project.pdf"));
    let first_docx = fs::read(output.join("first/project.docx"));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(first_pdf.unwrap().starts_with(b"%PDF-"));
    let body = document_xml(&first_docx.unwrap());
    for fragment in [
        r#"<w:pgNumType w:fmt="upperRoman" w:start="1"/>"#,
        r#"<w:pgNumType w:fmt="decimal" w:start="1"/>"#,
        r#"<w:pgNumType w:fmt="decimal"/>"#,
        r#"<w:pgSz w:w="16838" w:h="11906"/>"#,
        r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
        r#"<w:titlePg/>"#,
        "А Дополнительные данные",
        "А.1 Подробности",
        "Б Ещё приложение",
        "Ссылки: ",
        ">А</w:t>",
        ">А.1</w:t>",
        ">Б</w:t>",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    assert!(body.matches("<w:sectPr>").count() >= 4);
    assert!(!body.contains(r"REF Target4 \w"));

    fs::write(
        output.join("project.yaml"),
        r#"title: Первая страница
page:
  header: Основной верхний
  footer: Основной нижний
  number_pages: true
  first_page:
    header: Первый верхний
    footer: Первый нижний
    number_pages: false
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(output.join("text.tex"), "\\section{Раздел}\nТекст.\n").unwrap();
    let second = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "second"])
        .output()
        .unwrap();
    let second_pdf = fs::read(output.join("second/project.pdf"));
    let second_docx = fs::read(output.join("second/project.docx"));
    fs::remove_dir_all(&output).expect("удаление результатов теста");

    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(second_pdf.unwrap().starts_with(b"%PDF-"));
    let docx = second_docx.unwrap();
    let body = document_xml(&docx);
    for fragment in [
        r#"<w:headerReference w:type="first" r:id="HeaderFirst"/>"#,
        r#"<w:footerReference w:type="first" r:id="FooterFirst"/>"#,
        r#"<w:titlePg/>"#,
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
    let mut header = String::new();
    archive
        .by_name("word/headerFirst.xml")
        .unwrap()
        .read_to_string(&mut header)
        .unwrap();
    let mut footer = String::new();
    archive
        .by_name("word/footerFirst.xml")
        .unwrap()
        .read_to_string(&mut footer)
        .unwrap();
    assert!(header.contains("Первый верхний"));
    assert!(footer.contains("Первый нижний"));
    assert!(!footer.contains("PAGE"));
}

#[test]
fn exports_pageref_autoref_object_lists_and_citation_ranges() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-refs-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(
        output.join("project.yaml"),
        r#"title: Ссылки и списки
code_style: code_style.yaml
bibliography: refs.yaml
files:
  - path: text.tex
"#,
    )
    .unwrap();
    fs::write(output.join("code_style.yaml"), "font: DejaVu Sans Mono\n").unwrap();
    fs::write(
        output.join("refs.yaml"),
        "sources:\n  a: Источник A\n  b: Источник B\n  c: Источник C\n  d: Источник D\n  e: Источник E\n",
    )
    .unwrap();
    fs::write(
        output.join("plot.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();
    fs::write(
        output.join("text.tex"),
        r#"\structsection{Введение}
См. \autoref{sec:second} и страницу \pageref{sec:second}.
Цитаты: \cite{a,b,c}, \cite{a,b}, \cite[2-3]{c,d,e}.

\pagebreak
\section{Второй}\label{sec:second}
На странице~\pageref{eq:one}. \autoref{eq:one}, \autoref{fig:one}, \autoref{tab:one}, \autoref{lst:one}.

\begin{equation}
  x = 1\label{eq:one}
\end{equation}

\begin{table}{Таблица один}{tab:one}
A & B \\
\end{table}

\begin{code}{python}{Код}{lst:one}
x = 1
\end{code}

\figure{plot.svg}{График}{fig:one}[width=20mm]

\listoffigures
\listoftables
\listoflistings
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--out-dir", "build"])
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

    let body = document_xml(&docx.unwrap());
    for fragment in [
        "PAGEREF Target",
        "рисунок 1",
        "таблица 1",
        "формула 1",
        "листинг 1",
        "раздел 1",
        ">1–3</w:t>",
        "с. 2-3",
        "СПИСОК РИСУНКОВ",
        "СПИСОК ТАБЛИЦ",
        "СПИСОК ЛИСТИНГОВ",
        "Рисунок 1 — График",
        "Таблица 1 — Таблица один",
        "Листинг 1 — Код",
    ] {
        assert!(body.contains(fragment), "пропал фрагмент {fragment:?}");
    }
    assert!(body.contains(r#"<w:instrText xml:space="preserve"> PAGEREF Target"#));
    // У списка объектов должна быть сохранена страница из вёрстки PDF.
    let list = body.find("СПИСОК РИСУНКОВ").unwrap();
    let entry = body[list..].find("Рисунок 1 — График").unwrap() + list;
    let paragraph_start = body[..entry].rfind("<w:p>").unwrap();
    let paragraph_end = entry + body[entry..].find("</w:p>").unwrap();
    assert!(body[paragraph_start..paragraph_end].contains(">2</w:t>"));
}

#[test]
fn applies_docx_overrides_and_warns_about_unpredictable_layout() {
    let output =
        std::env::temp_dir().join(format!("latex-compiler-docx-settings-{}", std::process::id()));
    fs::create_dir(&output).expect("временная папка для проекта");
    fs::write(output.join("text.tex"), "Текст.\n").unwrap();
    fs::write(
        output.join("project.yaml"),
        r#"title: Настройки DOCX
docx:
  page:
    format: a3
    margins_mm: { top: 10, right: 10, bottom: 10, left: 10 }
  styles:
    body:
      font: Arial
      size_pt: 12
      line_spacing: 1
      first_line_mm: 0
    headings:
      1:
        size_pt: 16
files:
  - path: text.tex
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--format", "docx", "--out-dir", "build"])
        .output()
        .unwrap();
    let docx = fs::read(output.join("build/project.docx")).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!String::from_utf8_lossy(&result.stderr).contains("Предупреждение"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap();
    let mut styles = String::new();
    archive
        .by_name("word/styles.xml")
        .unwrap()
        .read_to_string(&mut styles)
        .unwrap();
    let normal = styles
        .find(r#"w:styleId="Normal""#)
        .map(|start| &styles[start..styles[start..].find("</w:style>").unwrap() + start])
        .unwrap();
    assert!(normal.contains(r#"w:ascii="Arial""#));
    assert!(normal.contains(r#"<w:sz w:val="24"/>"#));
    let body = document_xml(&docx);
    assert!(body.contains(r#"<w:pgSz w:w="16838" w:h="23811"/>"#));
    assert!(body.contains(
        r#"<w:pgMar w:top="567" w:right="567" w:bottom="567" w:left="567""#
    ));

    fs::write(
        output.join("project.yaml"),
        r#"title: Предупреждение DOCX
styles:
  body:
    font: Liberation Serif
    size_pt: 13.3
files:
  - path: text.tex
"#,
    )
    .unwrap();
    let warned = Command::new(env!("CARGO_BIN_EXE_latex-compiler"))
        .current_dir(&output)
        .args(["build", "project.yaml", "--format", "docx", "--out-dir", "warn"])
        .output()
        .unwrap();
    fs::remove_dir_all(&output).expect("удаление результатов теста");
    assert!(
        warned.status.success(),
        "{}",
        String::from_utf8_lossy(&warned.stderr)
    );
    let stderr = String::from_utf8_lossy(&warned.stderr);
    assert!(stderr.contains("Предупреждение"), "{stderr}");
    assert!(stderr.contains("обновите поля"), "{stderr}");
}

#[test]
fn removes_and_updates_templates_with_confirmation_and_protection() {
    let root = std::env::temp_dir().join(format!(
        "latex-compiler-template-manage-test-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();
    let templates = root.join("user-templates");
    let binary = env!("CARGO_BIN_EXE_latex-compiler");
    let project = root.join("project");
    fs::create_dir(&project).unwrap();

    let list = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates"])
        .output()
        .unwrap();
    assert!(list.status.success());
    assert!(templates.join("report/project.yaml").is_file());

    let protected = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates", "remove", "report", "--yes"])
        .output()
        .unwrap();
    assert!(!protected.status.success());
    assert!(
        String::from_utf8_lossy(&protected.stderr).contains("защищён от удаления"),
        "{}",
        String::from_utf8_lossy(&protected.stderr)
    );
    assert!(templates.join("report/project.yaml").is_file());

    let source = root.join("custom-source");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("template.yaml"),
        "name: my-template\ntitle: Мой шаблон\n",
    )
    .unwrap();
    fs::write(
        source.join("project.yaml"),
        "title: Мой проект\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    fs::write(source.join("main.tex"), "Текст.\n").unwrap();
    let install = Command::new(binary)
        .current_dir(&source)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["install", "template"])
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let installed = templates.join("my-template");
    assert!(installed.is_dir());

    let mut cancelled = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates", "remove", "my-template"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    cancelled
        .stdin
        .take()
        .unwrap()
        .write_all(b"n\n")
        .unwrap();
    let cancelled = cancelled.wait_with_output().unwrap();
    assert!(!cancelled.status.success());
    assert!(installed.is_dir());
    assert!(String::from_utf8_lossy(&cancelled.stderr).contains("отменено"));

    let removed = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates", "remove", "my-template", "--yes"])
        .output()
        .unwrap();
    assert!(
        removed.status.success(),
        "{}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert!(!installed.exists());

    fs::write(
        templates.join("report/project.yaml"),
        "title: Испорчено\nfiles:\n  - path: main.tex\n",
    )
    .unwrap();
    let custom_dir = templates.join("custom-kept");
    fs::create_dir_all(&custom_dir).unwrap();
    fs::write(
        custom_dir.join("template.yaml"),
        "name: custom-kept\ntitle: Свой\n",
    )
    .unwrap();
    let update = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates", "update"])
        .output()
        .unwrap();
    assert!(
        update.status.success(),
        "{}",
        String::from_utf8_lossy(&update.stderr)
    );
    let updated = fs::read_to_string(templates.join("report/project.yaml")).unwrap();
    assert!(!updated.contains("Испорчено"));
    assert!(custom_dir.join("template.yaml").is_file());

    let missing = Command::new(binary)
        .current_dir(&project)
        .env("LATEX_COMPILER_TEMPLATES_DIR", &templates)
        .args(["templates", "update", "missing"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("не найден"));
    fs::remove_dir_all(&root).expect("удаление результатов теста");
}

fn document_xml(bytes: &[u8]) -> String {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut body = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    body
}
