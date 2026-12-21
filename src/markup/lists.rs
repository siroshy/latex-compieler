//! Разбор окружений списков и общая модель пунктов для обоих форматов.
//!
//! Парсер сохраняет абзацы, вложенные списки и явные метки пунктов. Номер
//! пункта по порядку назначается экспортёром с учётом вида списка, уровня
//! вложенности и наличия явной метки.

use super::{Inline, Parser, command_name, control, group, parse_paragraphs, plain, require_empty};
use crate::Result;
use crate::typography::{Typography, transform_inlines};

/// Вид маркера по умолчанию для пунктов списка.
#[derive(Clone, Copy)]
pub enum ListKind {
    Itemize,
    Enumerate,
}

impl ListKind {
    /// Возвращает имя окружения для проверки закрывающей команды.
    fn environment(self) -> &'static str {
        match self {
            Self::Itemize => "itemize",
            Self::Enumerate => "enumerate",
        }
    }
}

/// Символ маркированного пункта по умолчанию.
pub const BULLET: &str = "•";

/// Список с пунктами в порядке исходника.
pub struct List {
    pub kind: ListKind,
    pub items: Vec<ListItem>,
}

/// Содержимое пункта списка в порядке исходника.
///
/// Вложенный список сохраняется между абзацами в той же позиции, поэтому
/// экспортёры выводят пункт и его подсписки без переупорядочивания.
pub enum ListEntry {
    Paragraph(Vec<Inline>),
    List(List),
}

/// Пункт с необязательной меткой, заменяющей маркер по умолчанию.
pub struct ListItem {
    pub label: Option<String>,
    pub entries: Vec<ListEntry>,
}

impl Parser<'_> {
    /// Считывает окружение до совпадающей закрывающей команды.
    ///
    /// Пустая строка закрывает только абзац пункта. Следующий пункт и конец
    /// окружения дополнительно сохраняют завершённый пункт. Вложенные
    /// окружения `itemize` и `enumerate` разбираются рекурсивно и попадают
    /// в текущий пункт отдельным элементом. Текст до первого пункта, пустые
    /// пункты и неизвестные окружения считаются ошибками.
    pub(super) fn list(&mut self, kind: ListKind, tail: &str) -> Result<List> {
        require_empty(tail)?;
        let name = kind.environment();
        let mut items = Vec::new();
        let mut label = None;
        let mut started = false;
        let mut entries = Vec::new();
        let mut text = String::new();

        while let Some(line) = self.lines.get(self.current) {
            self.current += 1;
            let mut line = line.text.trim();
            match command_name(line) {
                Some("item" | "end") => {
                    // Следующий пункт и закрывающая команда завершают текущий
                    // абзац так же, как пустая строка внутри пункта.
                    flush(&mut text, &mut entries, self.typography)?;
                    if started {
                        if entries.is_empty() {
                            return Err("у пункта списка отсутствует текст".into());
                        }
                        items.push(ListItem {
                            label: label.take(),
                            entries: std::mem::take(&mut entries),
                        });
                    }

                    if control(&mut line)? == "end" {
                        let closing = group(&mut line)?;
                        require_empty(line)?;
                        if closing != name {
                            return Err(
                                format!("ожидалось закрытие {name}, получено {closing}").into()
                            );
                        }
                        if items.is_empty() {
                            return Err(format!("в окружении {name} нет пунктов").into());
                        }
                        return Ok(List { kind, items });
                    }

                    started = true;
                    line = line.trim_start();
                    // LaTeX допускает пробел между \item и необязательной меткой.
                    if let Some(tail) = line.strip_prefix('[') {
                        let (value, rest) = tail
                            .split_once(']')
                            .ok_or("не закрыта метка пункта списка")?;
                        label = Some(self.transform_text(&plain(value.trim())?));
                        line = rest.trim_start();
                    }
                }
                Some("begin") => {
                    if !started {
                        return Err(format!("в окружении {name} ожидалась команда \\item").into());
                    }
                    let mut nested = line;
                    control(&mut nested)?;
                    let nested_kind = match group(&mut nested)? {
                        "itemize" => ListKind::Itemize,
                        "enumerate" => ListKind::Enumerate,
                        other => {
                            return Err(format!(
                                "неизвестное окружение {other:?} внутри списка"
                            )
                            .into());
                        }
                    };
                    require_empty(nested)?;
                    flush(&mut text, &mut entries, self.typography)?;
                    let nested = self.list(nested_kind, "")?;
                    entries.push(ListEntry::List(nested));
                    continue;
                }
                _ => {}
            }
            if line.is_empty() {
                flush(&mut text, &mut entries, self.typography)?;
            } else if started {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(line);
            } else {
                return Err(format!("в окружении {name} ожидалась команда \\item").into());
            }
        }

        Err(format!("не закрыто окружение {name}").into())
    }
}

/// Превращает накопленные строки в абзацы и очищает буфер текущего текста.
fn flush(
    text: &mut String,
    entries: &mut Vec<ListEntry>,
    typography: &Typography,
) -> Result<()> {
    for mut paragraph in parse_paragraphs(text)? {
        transform_inlines(typography, &mut paragraph);
        entries.push(ListEntry::Paragraph(paragraph));
    }
    text.clear();
    Ok(())
}
