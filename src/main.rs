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

mod code;
mod config;
mod docx;
mod markup;
mod math;
mod model;
mod pdf;
mod title_page;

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
                "Использование:\n  latex-compiler check [project.yaml]\n  latex-compiler build [project.yaml] [--out-dir ПУТЬ] [--format pdf|docx|both]\n  latex-compiler --version"
            );
            return Ok(());
        }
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
