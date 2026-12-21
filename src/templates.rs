//! Поиск, установка и применение шаблонов проектов.
//!
//! Пользовательские шаблоны хранятся в каталоге данных пользователя. При
//! первом обращении встроенные шаблоны копируются туда из каталога рядом с
//! исполняемым файлом или из исходников, чтобы пользователь мог добавлять
//! собственные шаблоны в то же место. Шаблон — это каталог с файлами проекта
//! и обязательным `template.yaml` с именем, названием и описанием.

use crate::Result;
use crate::config::read_yaml;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Идентификатор шаблона, который используется командой `init` без параметров.
pub const DEFAULT_TEMPLATE: &str = "project";

/// Переменная окружения для явного указания каталога шаблонов.
pub const TEMPLATES_DIR_ENV: &str = "LATEX_COMPILER_TEMPLATES_DIR";

/// Метаданные шаблона из обязательного файла `template.yaml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateMetadata {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

/// Описание доступного шаблона проекта.
#[derive(Clone)]
pub struct TemplateInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub path: PathBuf,
}

impl TemplateInfo {
    /// Проверяет, является ли шаблон используемым по умолчанию.
    pub fn is_default(&self) -> bool {
        self.id == DEFAULT_TEMPLATE
    }
}

/// Возвращает каталог шаблонов пользователя.
///
/// Переменная [`TEMPLATES_DIR_ENV`] переопределяет расположение целиком.
/// В остальных случаях используется каталог данных текущего пользователя:
/// `%LOCALAPPDATA%\latex-compiler\templates` в Windows,
/// `~/Library/Application Support/latex-compiler/templates` в macOS и
/// `$XDG_DATA_HOME/latex-compiler/templates` или
/// `~/.local/share/latex-compiler/templates` в Linux и других Unix-системах.
pub fn user_templates_dir() -> Result<PathBuf> {
    if let Some(value) = env::var_os(TEMPLATES_DIR_ENV)
        && !value.is_empty()
    {
        return Ok(PathBuf::from(value));
    }
    if cfg!(target_os = "windows") {
        let base = env::var_os("LOCALAPPDATA")
            .or_else(|| {
                env::var_os("USERPROFILE").map(|home| {
                    let mut path = PathBuf::from(home);
                    path.push("AppData");
                    path.push("Local");
                    path.into_os_string()
                })
            })
            .ok_or("не удалось определить каталог данных пользователя LOCALAPPDATA")?;
        return Ok(PathBuf::from(base).join("latex-compiler").join("templates"));
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .ok_or("не удалось определить домашний каталог пользователя HOME")?;
    let home = PathBuf::from(home);
    if cfg!(target_os = "macos") {
        return Ok(home
            .join("Library")
            .join("Application Support")
            .join("latex-compiler")
            .join("templates"));
    }
    if let Some(data_home) = env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(data_home)
            .join("latex-compiler")
            .join("templates"));
    }
    Ok(home
        .join(".local")
        .join("share")
        .join("latex-compiler")
        .join("templates"))
}

/// Каталоги со встроенными шаблонами в порядке поиска.
fn bundled_template_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(executable) = env::current_exe()
        && let Some(binary_dir) = executable.parent()
    {
        if cfg!(target_os = "macos") {
            dirs.push(binary_dir.join("..").join("Resources").join("templates"));
        } else if cfg!(unix) {
            dirs.push(
                binary_dir
                    .join("..")
                    .join("share")
                    .join("latex-compiler")
                    .join("templates"),
            );
        }
        dirs.push(binary_dir.join("templates"));
    }
    // Запуск через `cargo run` и тесты должны находить шаблоны исходного дерева.
    dirs.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("templates"));
    dirs
}

/// Собирает встроенные шаблоны из каталогов пакета по их идентификаторам.
fn bundled_templates() -> Result<BTreeMap<String, TemplateInfo>> {
    let mut result = BTreeMap::new();
    for root in bundled_template_dirs() {
        if !root.is_dir() {
            continue;
        }
        let mut entries = fs::read_dir(&root)
            .map_err(|error| format!("{}: {error}", root.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|error| format!("{}: {error}", root.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let file_type = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", entry.path().display()))?;
            if !file_type.is_dir() || !entry.path().join("template.yaml").is_file() {
                continue;
            }
            let info = load_template_info(&entry.path())?;
            result.entry(info.id.clone()).or_insert(info);
        }
    }
    Ok(result)
}

/// Проверяет, относится ли идентификатор к встроенному шаблону.
pub fn is_builtin_template(id: &str) -> Result<bool> {
    Ok(bundled_templates()?.contains_key(id))
}

/// Удаляет пользовательский шаблон по имени из `template.yaml`.
///
/// Встроенные шаблоны защищены от удаления, даже если их копия лежит в
/// каталоге пользователя. Возвращает описание удалённого шаблона.
pub fn remove_template(id: &str) -> Result<TemplateInfo> {
    if !valid_template_id(id) {
        return Err(format!("недопустимое имя шаблона {id:?}").into());
    }
    if is_builtin_template(id)? {
        return Err(format!(
            "встроенный шаблон {id:?} защищён от удаления"
        )
        .into());
    }
    let user_root = user_templates_dir()?;
    if !user_root.is_dir() {
        return Err(format!("шаблон {id:?} не найден").into());
    }
    let mut entries = fs::read_dir(&user_root)
        .map_err(|error| format!("{}: {error}", user_root.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("{}: {error}", user_root.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if !file_type.is_dir() || !entry.path().join("template.yaml").is_file() {
            continue;
        }
        let info = load_template_info(&entry.path())?;
        if info.id != id {
            continue;
        }
        fs::remove_dir_all(&info.path)
            .map_err(|error| format!("{}: {error}", info.path.display()))?;
        return Ok(info);
    }
    Err(format!("шаблон {id:?} не найден в пользовательском каталоге").into())
}

/// Обновляет встроенные шаблоны в пользовательском каталоге из комплекта.
///
/// Без имени обновляются все встроенные шаблоны; существующие
/// пользовательские шаблоны с другими идентификаторами сохраняются.
pub fn update_templates(only: Option<&str>) -> Result<Vec<TemplateInfo>> {
    let bundled = bundled_templates()?;
    let selected = match only {
        Some(id) => {
            let info = bundled
                .get(id)
                .ok_or_else(|| format!("встроенный шаблон {id:?} не найден"))?;
            vec![info.clone()]
        }
        None => bundled.into_values().collect(),
    };
    let user_root = user_templates_dir()?;
    fs::create_dir_all(&user_root).map_err(|error| format!("{}: {error}", user_root.display()))?;
    let user_canonical = user_root.canonicalize().ok();
    let mut updated = Vec::new();
    for info in selected {
        let source_root = info
            .path
            .parent()
            .unwrap_or_else(|| Path::new("."));
        if source_root
            .canonicalize()
            .ok()
            .zip(user_canonical.as_ref())
            .is_some_and(|(source, user)| &source == user)
        {
            continue;
        }
        let temporary = create_template_temp_dir(&user_root, &info.id)?;
        if let Err(error) = copy_tree(&info.path, &temporary) {
            let _ = fs::remove_dir_all(&temporary);
            return Err(error);
        }
        let destination = user_root.join(&info.id);
        let backup = if destination.exists() {
            let backup = user_root.join(format!(
                ".{}.{}.old.tmp",
                info.id,
                std::process::id()
            ));
            if backup.exists() {
                let _ = fs::remove_dir_all(&backup);
            }
            if let Err(error) = fs::rename(&destination, &backup) {
                let _ = fs::remove_dir_all(&temporary);
                return Err(format!("{}: {error}", destination.display()).into());
            }
            Some(backup)
        } else {
            None
        };
        if let Err(error) = fs::rename(&temporary, &destination) {
            let _ = fs::remove_dir_all(&temporary);
            if let Some(backup) = &backup {
                let _ = fs::rename(backup, &destination);
            }
            return Err(format!("{}: {error}", destination.display()).into());
        }
        if let Some(backup) = backup {
            let _ = fs::remove_dir_all(backup);
        }
        updated.push(TemplateInfo {
            path: destination,
            ..info
        });
    }
    Ok(updated)
}

/// Создаёт свободный временный каталог внутри каталога шаблонов.
fn create_template_temp_dir(user_root: &Path, id: &str) -> Result<PathBuf> {
    for attempt in 0..1000u32 {
        let candidate = user_root.join(format!(".{id}.{}.{attempt}.tmp", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{}: {error}", candidate.display()).into()),
        }
    }
    Err("не удалось создать временный каталог для обновления шаблона".into())
}

/// Копирует недостающие встроенные шаблоны в каталог пользователя.
///
/// Существующие каталоги шаблонов не перезаписываются, поэтому пользователь
/// может изменять встроенные шаблоны и добавлять свои. Ошибка копирования не
/// прерывает поиск: команды смогут использовать шаблоны из встроенного каталога.
fn seed_user_templates(user_root: &Path) -> Result<()> {
    for source_root in bundled_template_dirs() {
        if !source_root.is_dir() {
            continue;
        }
        // Каталог шаблонов может уже совпадать с исходным, например при
        // явном указании пути к templates репозитория.
        if source_root
            .canonicalize()
            .ok()
            .zip(user_root.canonicalize().ok())
            .is_some_and(|(source, user)| source == user)
        {
            continue;
        }
        let mut entries = fs::read_dir(&source_root)
            .map_err(|error| format!("{}: {error}", source_root.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|error| format!("{}: {error}", source_root.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let file_type = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", entry.path().display()))?;
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let destination = user_root.join(&name);
            if destination.exists() {
                continue;
            }
            copy_tree(&entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// Рекурсивно копирует каталог шаблона.
fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    let mut entries = fs::read_dir(source)
        .map_err(|error| format!("{}: {error}", source.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("{}: {error}", source.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", source_path.display()))?;
        if file_type.is_dir() {
            copy_tree(&source_path, &destination_path)?;
        } else if file_type.is_file() {
            fs::copy(&source_path, &destination_path)
                .map_err(|error| format!("{}: {error}", destination_path.display()))?;
        }
    }
    Ok(())
}

/// Читает обязательные метаданные шаблона и проверяет имя.
fn load_template_info(path: &Path) -> Result<TemplateInfo> {
    let metadata_path = path.join("template.yaml");
    if !metadata_path.is_file() {
        return Err(format!("{}: отсутствует обязательный template.yaml", path.display()).into());
    }
    let metadata: TemplateMetadata = read_yaml(&metadata_path)?;
    let name = metadata.name.trim();
    if name.is_empty() || name != metadata.name || !valid_template_id(name) {
        return Err(format!(
            "{}: поле name должно быть непустым именем шаблона без пробелов и разделителей пути",
            metadata_path.display()
        )
        .into());
    }
    let title = if metadata.title.trim().is_empty() {
        name.to_owned()
    } else {
        metadata.title.trim().to_owned()
    };
    Ok(TemplateInfo {
        id: name.to_owned(),
        title,
        description: metadata.description.trim().to_owned(),
        path: path.to_path_buf(),
    })
}

/// Возвращает объединённый список шаблонов пользователя и встроенных шаблонов.
///
/// Шаблон из каталога пользователя имеет приоритет при совпадении идентификатора.
/// Шаблоны по умолчанию идут первыми, остальные сортируются по идентификатору.
pub fn list_templates() -> Result<Vec<TemplateInfo>> {
    let user_root = user_templates_dir()?;
    let _ = seed_user_templates(&user_root);

    let mut roots = vec![user_root];
    roots.extend(bundled_template_dirs());
    let mut templates = BTreeMap::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let mut entries = fs::read_dir(&root)
            .map_err(|error| format!("{}: {error}", root.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|error| format!("{}: {error}", root.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let file_type = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", entry.path().display()))?;
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(folder_name) = name.to_str() else {
                continue;
            };
            if folder_name.starts_with('.') {
                continue;
            }
            // Каталоги без обязательного template.yaml не считаются шаблонами.
            if !entry.path().join("template.yaml").is_file() {
                continue;
            }
            let info = load_template_info(&entry.path())?;
            if !templates.contains_key(&info.id) {
                templates.insert(info.id.clone(), info);
            }
        }
    }

    let mut result = templates.into_values().collect::<Vec<_>>();
    result
        .sort_by(|left, right| (left.is_default(), &left.id).cmp(&(right.is_default(), &right.id)));
    Ok(result)
}

/// Собирает относительные пути файлов шаблона, исключая его метаданные.
fn collect_template_files(
    current: &Path,
    relative: &mut PathBuf,
    files: &mut Vec<PathBuf>,
) -> Result<()> {
    let mut entries = fs::read_dir(current)
        .map_err(|error| format!("{}: {error}", current.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("{}: {error}", current.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if relative.as_os_str().is_empty() && name == "template.yaml" {
            continue;
        }
        relative.push(&name);
        if file_type.is_dir() {
            collect_template_files(&entry.path(), relative, files)?;
        } else if file_type.is_file() {
            files.push(relative.clone());
        }
        relative.pop();
    }
    Ok(())
}

/// Проверяет, что имя шаблона пригодно для использования в командной строке.
///
/// Пробельные символы запрещены, чтобы имя можно было передавать в `--template`
/// без разбиения на несколько аргументов оболочки.
fn valid_template_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '/' || ch == '\\')
}

/// Проверяет и копирует проект из `source_dir` в хранилище шаблонов.
///
/// Имя шаблона берётся из обязательного `template.yaml` в поле `name`.
/// В исходном каталоге должны быть `project.yaml` и проходящий проверку
/// проект; `template.yaml` также задаёт название и описание для списка.
/// Служебные каталоги сборки, `.git` и временные файлы не копируются.
/// Существующий шаблон с тем же именем не перезаписывается.
pub fn install_template(source_dir: &Path) -> Result<TemplateInfo> {
    let metadata = load_template_info(source_dir)?;
    let id = metadata.id.clone();
    let manifest = source_dir.join("project.yaml");
    if !manifest.is_file() {
        return Err(format!(
            "{}: в каталоге шаблона нет project.yaml",
            source_dir.display()
        )
        .into());
    }
    crate::model::Document::load(&manifest).map_err(|error| {
        format!(
            "{}: некорректный проект шаблона: {error}",
            source_dir.display()
        )
    })?;

    let user_root = user_templates_dir()?;
    fs::create_dir_all(&user_root).map_err(|error| format!("{}: {error}", user_root.display()))?;
    let destination = user_root.join(&id);
    if destination.exists() {
        return Err(format!(
            "{}: шаблон {id:?} уже установлен; удалите или переименуйте его перед повторной установкой",
            destination.display()
        )
        .into());
    }

    // Копирование идёт во временный каталог рядом с целевым, чтобы ошибка
    // не оставляла в хранилище частично установленный шаблон.
    let temporary = create_template_temp_dir(&user_root, &id)?;
    if let Err(error) = copy_template_source(source_dir, &temporary) {
        let _ = fs::remove_dir_all(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, &destination) {
        let _ = fs::remove_dir_all(&temporary);
        return Err(format!("{}: {error}", destination.display()).into());
    }
    Ok(TemplateInfo {
        path: destination,
        ..metadata
    })
}

/// Проверяет, нужно ли пропустить служебный файл при установке шаблона.
fn is_temporary_template_file(name: &str) -> bool {
    name == "Thumbs.db"
        || name == ".DS_Store"
        || name.ends_with(".tmp")
        || name.contains(".tmp.")
        || name.ends_with('~')
}

/// Копирует файлы проекта шаблона без результатов сборки и служебных файлов.
fn copy_template_source(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("{}: {error}", destination.display()))?;
    copy_template_entries(source, destination, true)
}

/// Рекурсивно копирует содержимое каталога шаблона.
fn copy_template_entries(source: &Path, destination: &Path, is_root: bool) -> Result<()> {
    let mut entries = fs::read_dir(source)
        .map_err(|error| format!("{}: {error}", source.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|error| format!("{}: {error}", source.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if file_type.is_dir() {
            if name == ".git"
                || (is_root
                    && matches!(
                        name.as_ref(),
                        "build" | "dist" | ".idea" | ".vscode" | ".svn"
                    ))
            {
                continue;
            }
            let destination_path = destination.join(entry.file_name());
            fs::create_dir_all(&destination_path)
                .map_err(|error| format!("{}: {error}", destination_path.display()))?;
            copy_template_entries(&entry.path(), &destination_path, false)?;
        } else if file_type.is_file() {
            if is_temporary_template_file(&name) {
                continue;
            }
            let destination_path = destination.join(entry.file_name());
            fs::copy(entry.path(), &destination_path)
                .map_err(|error| format!("{}: {error}", destination_path.display()))?;
        }
    }
    Ok(())
}

/// Создаёт файлы шаблона в каталоге `target`.
///
/// Сначала проверяются конфликты со всеми целевыми файлами, чтобы ошибка не
/// оставляла частично инициализированный проект. Существующие файлы не
/// перезаписываются. При ошибке копирования созданные файлы удаляются.
pub fn initialize(target: &Path, template_id: Option<&str>) -> Result<TemplateInfo> {
    let templates = list_templates()?;
    let id = template_id.unwrap_or(DEFAULT_TEMPLATE);
    let template = templates
        .into_iter()
        .find(|template| template.id == id)
        .ok_or_else(|| format!("неизвестный шаблон {id:?}; список доступных шаблонов выводит `init --list-templates`"))?;
    if !target.is_dir() {
        return Err(format!("{}: каталог инициализации не найден", target.display()).into());
    }

    let mut files = Vec::new();
    collect_template_files(&template.path, &mut PathBuf::new(), &mut files)?;
    for relative in &files {
        let destination = target.join(relative);
        if destination.exists() {
            return Err(format!(
                "{}: файл уже существует, инициализация отменена",
                destination.display()
            )
            .into());
        }
        let mut parent = destination.parent();
        while let Some(path) = parent {
            if path == target {
                break;
            }
            if path.exists() && !path.is_dir() {
                return Err(format!(
                    "{}: путь существует и не является каталогом, инициализация отменена",
                    path.display()
                )
                .into());
            }
            parent = path.parent();
        }
    }

    let mut created_files = Vec::new();
    let mut created_dirs = Vec::new();
    let copy_result = (|| -> Result<()> {
        for relative in &files {
            let destination = target.join(relative);
            if let Some(parent) = destination.parent() {
                create_dirs_tracking(target, parent, &mut created_dirs)?;
            }
            fs::copy(template.path.join(relative), &destination).map_err(|error| {
                format!(
                    "{}: не удалось скопировать файл шаблона: {error}",
                    destination.display()
                )
            })?;
            created_files.push(destination);
        }
        Ok(())
    })();
    if let Err(error) = copy_result {
        for path in created_files.iter().rev() {
            let _ = fs::remove_file(path);
        }
        for path in created_dirs.iter().rev() {
            let _ = fs::remove_dir(path);
        }
        return Err(error);
    }
    Ok(template)
}

/// Создаёт отсутствующие каталоги по пути и запоминает их для отката.
fn create_dirs_tracking(
    root: &Path,
    directory: &Path,
    created_dirs: &mut Vec<PathBuf>,
) -> Result<()> {
    if directory == root || directory.exists() {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut current = directory;
    while current != root && !current.exists() {
        missing.push(current.to_path_buf());
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent;
    }
    for path in missing.into_iter().rev() {
        fs::create_dir(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        created_dirs.push(path);
    }
    Ok(())
}
