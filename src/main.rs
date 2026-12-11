mod config;
mod markup;
mod math;
mod model;

use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    match command.to_str() {
        Some("--help" | "-h") => {
            println!("Использование: latex-compiler check [путь к project.yaml]");
            return Ok(());
        }
        Some("check") => {}
        _ => return Err(format!("неизвестная команда {:?}", command).into()),
    }
    let project = args
        .next()
        .map_or_else(|| PathBuf::from("project.yaml"), PathBuf::from);
    if args.next().is_some() {
        return Err("лишний аргумент командной строки".into());
    }
    let document = model::Document::load(&project)?;
    println!("Проект «{}» проверен.", document.project.title);
    Ok(())
}

fn main() -> std::process::ExitCode {
    if let Err(error) = run() {
        eprintln!("Ошибка: {error}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
