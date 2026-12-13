//! Разбор окружений списков и общая модель пунктов для обоих форматов.
//!
//! Парсер сохраняет абзацы и явные метки пунктов. Номер пункта по порядку
//! назначается экспортёром с учётом вида списка и наличия явной метки.

use super::{Inline, Parser, command_name, control, group, parse_paragraphs, plain, require_empty};
use crate::Result;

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

/// Пункт с необязательной меткой, заменяющей маркер по умолчанию.
pub struct ListItem {
    pub label: Option<String>,
    pub paragraphs: Vec<Vec<Inline>>,
}

impl Parser<'_> {
    /// Считывает окружение до совпадающей закрывающей команды.
    ///
    /// Пустая строка закрывает только абзац пункта. Следующий пункт и конец
    /// окружения дополнительно сохраняют завершённый пункт. Текст до первого
    /// пункта, пустые пункты и вложенные окружения считаются ошибками.
    pub(super) fn list(&mut self, kind: ListKind, tail: &str) -> Result<List> {
        require_empty(tail)?;
        let name = kind.environment();
        let mut items = Vec::new();
        let mut label = None;
        let mut started = false;
        let mut paragraphs = Vec::new();
        let mut text = String::new();

        while let Some(line) = self.lines.get(self.current) {
            self.current += 1;
            let mut line = line.text.trim();
            match command_name(line) {
                Some("item" | "end") => {
                    // Следующий пункт и закрывающая команда завершают текущий
                    // абзац так же, как пустая строка внутри пункта.
                    flush(&mut text, &mut paragraphs)?;
                    if started {
                        if paragraphs.is_empty() {
                            return Err("у пункта списка отсутствует текст".into());
                        }
                        items.push(ListItem {
                            label: label.take(),
                            paragraphs: std::mem::take(&mut paragraphs),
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
                        label = Some(plain(value.trim())?);
                        line = rest.trim_start();
                    }
                }
                Some("begin") => return Err("внутри пункта ожидается текст".into()),
                _ => {}
            }
            if line.is_empty() {
                flush(&mut text, &mut paragraphs)?;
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
fn flush(text: &mut String, paragraphs: &mut Vec<Vec<Inline>>) -> Result<()> {
    paragraphs.extend(parse_paragraphs(text)?);
    text.clear();
    Ok(())
}
