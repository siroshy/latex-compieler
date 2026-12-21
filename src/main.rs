//! Компилятор научных документов из YAML-манифеста и текстовых исходников.
//!
//! 1. [`config`] читает манифест и рассчитывает наследуемые стили.
//! 2. [`markup`] раскрывает пользовательские команды и разбирает текст в блоки.
//!    Модуль [`math`] строит деревья формул для обоих форматов.
//! 3. [`model`] назначает номера блокам, проверяет ссылки и собирает библиографию.
//! 4. [`pdf`] рассчитывает страницы и рисует их, а [`docx`] записывает структуру
//!    документа и поля Word. Оба модуля получают одну и ту же модель.
//!
//! Команда `check` останавливается после сборки модели. Команда `build`
//! формирует выбранные файлы и записывает их в каталог результатов.
//! Команда `init` создаёт стандартный проект в текущем каталоге по шаблону.
//! Команда `install template` добавляет текущий проект в хранилище шаблонов.

mod code;
mod config;
mod docx;
mod markup;
mod math;
mod model;
mod pdf;
mod templates;
mod title_page;
mod typography;

use std::io::Write;
use std::path::{Path, PathBuf};

/// Общий тип результата для ошибок чтения, разбора и экспорта.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Читает UTF-8 и добавляет путь к сообщению об ошибке ввода-вывода.
fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

/// Разбирает аргументы и выполняет проверку или сборку проекта.
///
/// Аргументы читаются как системные строки, чтобы пути могли содержать
/// допустимые в ОС имена вне UTF-8. Все выбранные форматы сначала формируются
/// в памяти. Если один из экспортёров вернёт ошибку, запись файлов не начнётся.
fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    let build = match command.to_str() {
        Some("--version" | "-V") => {
            println!("latex-compiler {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!(
                "Использование:\n  latex-compiler check [project.yaml]\n  latex-compiler build [project.yaml] [--out-dir ПУТЬ] [--format pdf|docx|both]\n  latex-compiler init [--template ШАБЛОН]\n  latex-compiler init --list-templates\n  latex-compiler install template\n  latex-compiler --version"
            );
            return Ok(());
        }
        Some("init") => return run_init(args),
        Some("install") => return run_install(args),
        Some("templates" | "list-templates") => return print_templates(),
        Some("check") => false,
        Some("build") => true,
        _ => return Err(format!("неизвестная команда {:?}", command).into()),
    };
    let mut project = None;
    let mut output = PathBuf::from("build");
    let mut formats = vec!["pdf", "docx"];
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--out-dir") if build => {
                output = args.next().ok_or("после --out-dir ожидается путь")?.into();
            }
            Some("--format") if build => {
                formats = match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
                    Some("pdf") => vec!["pdf"],
                    Some("docx") => vec!["docx"],
                    Some("both") => vec!["pdf", "docx"],
                    _ => return Err("после --format ожидается pdf, docx или both".into()),
                };
            }
            Some(value) if value.starts_with('-') => {
                return Err(format!("неизвестный параметр {value:?}").into());
            }
            _ if project.is_none() => project = Some(PathBuf::from(arg)),
            _ => return Err("лишний аргумент командной строки".into()),
        }
    }
    let project = project.unwrap_or_else(|| PathBuf::from("project.yaml"));
    let document = model::Document::load(&project)?;
    if build {
        if formats.contains(&"docx") {
            for warning in docx::layout_warnings(&document) {
                eprintln!("Предупреждение: {warning}");
            }
        }
        let stem = project
            .file_stem()
            .ok_or("у файла проекта отсутствует имя")?;
        let artifacts = formats
            .into_iter()
            .map(|extension| {
                let mut name = stem.to_os_string();
                name.push(".");
                name.push(extension);
                let render = if extension == "pdf" {
                    pdf::render
                } else {
                    docx::render
                };
                Ok((output.join(name), render(&document)?))
            })
            .collect::<Result<Vec<_>>>()?;
        std::fs::create_dir_all(&output)?;
        for (path, bytes) in artifacts {
            write_output(&path, &bytes)?;
            println!("{}", path.display());
        }
    } else {
        println!("Проект «{}» проверен.", document.project.title);
    }
    Ok(())
}

/// Выполняет команду `init`: инициализирует проект в текущем каталоге.
///
/// Без `--template` используется универсальный шаблон по умолчанию.
/// `--list-templates` выводит доступные шаблоны, включая пользовательские.
fn run_init(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut template = None;
    let mut list = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--list-templates" | "--list" | "-l") => list = true,
            Some("--help" | "-h") => {
                println!(
                    "Использование:\n  latex-compiler init [--template ШАБЛОН]\n  latex-compiler init --list-templates"
                );
                return Ok(());
            }
            Some("--template" | "-t") => {
                let value = args
                    .next()
                    .ok_or("после --template ожидается имя шаблона")?;
                template = Some(
                    value
                        .into_string()
                        .map_err(|_| "имя шаблона должно быть в кодировке UTF-8")?,
                );
            }
            Some(value) if let Some(name) = value.strip_prefix("--template=") => {
                if name.is_empty() {
                    return Err("после --template= ожидается имя шаблона".into());
                }
                template = Some(name.to_owned());
            }
            Some(value) if value.starts_with('-') => {
                return Err(format!("неизвестный параметр {value:?}").into());
            }
            _ => return Err("лишний аргумент командной строки".into()),
        }
    }
    if list {
        return print_templates();
    }
    let target = std::env::current_dir()
        .map_err(|error| format!("не удалось определить текущий каталог: {error}"))?;
    let template = templates::initialize(&target, template.as_deref())?;
    println!(
        "Инициализирован проект из шаблона «{}» ({}).",
        template.id, template.title
    );
    println!("Каталог проекта: {}", target.display());
    Ok(())
}

/// Выполняет команду `install template`: устанавливает текущий проект как шаблон.
///
/// Каталог вызова должен содержать корректный проект с `project.yaml`.
/// Необязательный `template.yaml` задаёт название и описание шаблона.
fn run_install(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let action = args
        .next()
        .ok_or("ожидается `install template` или `install --help`")?;
    match action.to_str() {
        Some("--help" | "-h") => {
            println!("Использование:\n  latex-compiler install template");
            return Ok(());
        }
        Some("template") => {}
        _ => {
            return Err(format!(
                "неизвестный объект установки {:?}; поддерживается только `template`",
                action
            )
            .into());
        }
    }
    if let Some(argument) = args.next() {
        match argument.to_str() {
            Some("--help" | "-h") => {
                println!("Использование:\n  latex-compiler install template");
                return Ok(());
            }
            _ => return Err("лишний аргумент командной строки".into()),
        }
    }
    let source = std::env::current_dir()
        .map_err(|error| format!("не удалось определить текущий каталог: {error}"))?;
    let template = templates::install_template(&source)?;
    println!(
        "Шаблон «{}» ({}) установлен в {}.",
        template.id,
        template.title,
        template.path.display()
    );
    Ok(())
}

/// Печатает доступные шаблоны проектов и путь к пользовательскому каталогу.
fn print_templates() -> Result<()> {
    let templates = templates::list_templates()?;
    if templates.is_empty() {
        println!("Шаблоны проектов не найдены.");
        return Ok(());
    }
    println!("Доступные шаблоны проектов:");
    for template in &templates {
        let default = if template.is_default() {
            " (по умолчанию)"
        } else {
            ""
        };
        println!("  {}{} — {}", template.id, default, template.title);
        if !template.description.is_empty() {
            println!("      {}", template.description);
        }
    }
    println!(
        "\nКаталог шаблонов пользователя: {}",
        templates::user_templates_dir()?.display()
    );
    Ok(())
}

/// Записывает один результат через временный файл рядом с целевым.
///
/// Временный файл создаётся с именем, включающим PID, и без перезаписи
/// существующего временного файла. При ошибке записи или переименования
/// он удаляется, если это возможно. Переименование выполняется отдельно
/// для каждого формата.
fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let result = file.write_all(bytes).and_then(|_| {
        drop(file);
        std::fs::rename(&temporary, path)
    });
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("{}: {error}", path.display()).into());
    }
    Ok(())
}

/// Преобразует результат команды в код завершения процесса.
fn main() -> std::process::ExitCode {
    if let Err(error) = run() {
        eprintln!("Ошибка: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
