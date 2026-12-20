//! Общая таблица пользовательских команд и раскрытие исходников перед разбором.
//!
//! Объявления изменяют таблицу по мере чтения, поэтому раскрытие использует
//! определения, доступные в точке вызова. Блочный парсер получает обычную
//! разметку и номер исходной строки, с которой началось раскрытие.

mod syntax;

use super::{command_name, control, group, without_comment};
use crate::{Result, read_text};
use std::collections::{BTreeMap, btree_map::Entry};
use std::path::Path;
use syntax::{Declaration, Definition, arguments, declaration};

/// Максимальное число вложенных вызовов макросов.
const MAX_EXPANSION_DEPTH: usize = 64;
/// Максимальное число вызовов макросов на одну раскрываемую строку.
const MAX_CALLS_PER_LINE: usize = 10_000;
/// Лимит размера одной подстановки и суммарного текста раскрытия, в байтах UTF-8.
pub(super) const MAX_REPLACEMENT_BYTES: usize = 4 * 1024 * 1024;

/// Таблица макросов, общая для файлов определений и всех глав проекта.
#[derive(Default)]
pub struct Definitions {
    commands: BTreeMap<String, Definition>,
}

/// Раскрытая строка и её исходная позиция для диагностики.
pub(super) struct SourceLine {
    pub number: usize,
    pub text: String,
}

impl Definitions {
    /// Загружает файл, в котором допустимы только объявления и комментарии.
    pub fn load(&mut self, path: &Path) -> Result<()> {
        self.prepare(path, true)?;
        Ok(())
    }

    /// Раскрывает исходник, сохраняя встреченные объявления в общей таблице.
    pub(super) fn expand_source(&mut self, path: &Path) -> Result<Vec<SourceLine>> {
        self.prepare(path, false)
    }

    /// Проверяет UTF-8-текст, удаляет BOM и комментарии, затем читает строки.
    ///
    /// Объявление или аргумент вызова могут занять несколько физических строк.
    /// Номера вычисляются по поглощённым переносам в исходнике, поэтому длина
    /// подстановки и пропуск строки с объявлением не сдвигают диагностику.
    /// Содержимое окружения `code` передаётся без удаления комментариев и
    /// раскрытия пользовательских команд.
    fn prepare(&mut self, path: &Path, definitions_only: bool) -> Result<Vec<SourceLine>> {
        let source = read_text(path)?;
        if source
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
        {
            return Err(
                format!("{}: исходник содержит управляющие символы", path.display()).into(),
            );
        }
        let source = source.trim_start_matches('\u{feff}');
        if definitions_only {
            let stripped = source
                .lines()
                .map(without_comment)
                .collect::<Vec<_>>()
                .join("\n");
            return self.process_chunk(&stripped, path, 1, true);
        }
        let raw_lines = source.lines().collect::<Vec<_>>();
        let mut result = Vec::new();
        let mut start = 0usize;
        let mut line_number = 1usize;
        while start < raw_lines.len() {
            let Some(relative) = raw_lines[start..]
                .iter()
                .position(|line| is_code_block_start(line))
            else {
                let chunk = raw_lines[start..].join("\n");
                result.extend(self.process_chunk(&chunk, path, line_number, false)?);
                break;
            };
            let header_index = start + relative;
            if header_index > start {
                let chunk = raw_lines[start..header_index].join("\n");
                result.extend(self.process_chunk(&chunk, path, line_number, false)?);
            }
            let header_number = line_number + (header_index - start);
            result.extend(self.process_chunk(
                raw_lines[header_index],
                path,
                header_number,
                false,
            )?);
            let mut index = header_index + 1;
            while index < raw_lines.len() {
                let text = raw_lines[index];
                result.push(SourceLine {
                    number: header_number + (index - header_index),
                    text: text.to_owned(),
                });
                index += 1;
                if text.trim() == r"\end{code}" {
                    break;
                }
            }
            line_number = header_number + (index - header_index);
            start = index;
        }
        Ok(result)
    }

    /// Обрабатывает фрагмент обычной разметки без содержимого блоков кода.
    fn process_chunk(
        &mut self,
        source: &str,
        path: &Path,
        start_number: usize,
        definitions_only: bool,
    ) -> Result<Vec<SourceLine>> {
        let stripped = source
            .lines()
            .map(without_comment)
            .collect::<Vec<_>>()
            .join("\n");
        let mut lines = Vec::new();
        let mut input = stripped.as_str();
        let mut number = start_number;
        while !input.is_empty() {
            let start = input;
            let parsed = self.source_line(&mut input, definitions_only);
            if let Some(text) =
                parsed.map_err(|error| format!("{}:{number}: {error}", path.display()))?
            {
                lines.push(SourceLine { number, text });
            }
            number += start[..start.len() - input.len()]
                .bytes()
                .filter(|&ch| ch == b'\n')
                .count();
        }
        Ok(lines)
    }

    /// Считывает начальные объявления и решает, получит ли парсер строку.
    ///
    /// Отдельное объявление потребляется без пустого абзаца. Обычная пустая
    /// строка в тексте сохраняется, поскольку она разделяет абзацы.
    fn source_line(&mut self, input: &mut &str, definitions_only: bool) -> Result<Option<String>> {
        let mut declared_here = false;
        while let Some(kind) =
            command_name(input.trim_start_matches([' ', '\t'])).and_then(Declaration::from_name)
        {
            *input = input.trim_start_matches([' ', '\t']);
            control(input)?;
            let (name, definition) = declaration(kind, input)?;
            self.register(kind, name, definition)?;
            declared_here = true;
        }

        let remaining_line = input.split('\n').next().unwrap_or_default();
        let has_text = !remaining_line.trim().is_empty();
        if definitions_only && has_text {
            return Err("в файле definitions ожидается объявление пользовательской команды".into());
        }

        let text = if definitions_only || (declared_here && !has_text) {
            *input = &input[remaining_line.len()..];
            None
        } else {
            let mut output = Expanded::default();
            let mut budget = Budget::default();
            self.expand(input, &mut output, 0, &mut budget)?;
            Some(output.text)
        };
        *input = input.strip_prefix('\n').unwrap_or(input);
        Ok(text)
    }

    /// Проверяет допустимость объявления и записывает его в таблицу.
    ///
    /// Новая команда требует свободного имени, переопределение требует уже
    /// существующей команды, а низкоуровневое объявление допускает оба случая.
    /// Встроенные имена защищены независимо от вида объявления.
    fn register(&mut self, kind: Declaration, name: &str, definition: Definition) -> Result<()> {
        if super::is_builtin_command(name) {
            return Err(format!("имя \\{name} занято встроенной командой").into());
        }
        match (kind, self.commands.entry(name.to_owned())) {
            (Declaration::New, Entry::Occupied(_)) => {
                return Err(format!("команда \\{name} уже определена").into());
            }
            (Declaration::Renew, Entry::Vacant(_)) => {
                return Err(format!("команда \\{name} ещё не определена").into());
            }
            (_, Entry::Occupied(mut entry)) => {
                entry.insert(definition);
            }
            (_, Entry::Vacant(entry)) => {
                entry.insert(definition);
            }
        }
        Ok(())
    }

    /// Раскрывает команды до конца текущей строки или фрагмента подстановки.
    ///
    /// Объявления из исходного текста исполняются на глубине ноль. При вызове
    /// макроса его аргументы подставляются в тело, затем результат раскрывается
    /// рекурсивно с тем же лимитом вызовов и байтов. Встроенные и неизвестные
    /// команды передаются следующему этапу, который проверяет их в контексте.
    fn expand(
        &mut self,
        input: &mut &str,
        output: &mut Expanded,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        while !input.is_empty() && !input.starts_with('\n') {
            let literal_end = input.find(['\\', '\n']).unwrap_or(input.len());
            if literal_end > 0 {
                budget.append(output, &input[..literal_end], depth)?;
                *input = &input[literal_end..];
                continue;
            }

            let before = *input;
            if before.len() == 1 || before.starts_with("\\\n") {
                // На верхнем уровне перенос остаётся границей исходной строки.
                budget.append(output, "\\", depth)?;
                *input = &before[1..];
                continue;
            }
            let name = control(input)?;
            if depth == 0
                && let Some(kind) = Declaration::from_name(name)
            {
                let (name, definition) = declaration(kind, input)?;
                self.register(kind, name, definition)?;
                continue;
            }
            let Some(definition) = self.commands.get(name) else {
                // Встроенные и неизвестные команды передаются обычному парсеру.
                budget.append(output, &before[..before.len() - input.len()], depth)?;
                continue;
            };

            if depth >= MAX_EXPANSION_DEPTH {
                return Err(format!(
                    "слишком глубокое раскрытие \\{name}, возможно рекурсивное определение"
                )
                .into());
            }
            budget.calls += 1;
            if budget.calls > MAX_CALLS_PER_LINE {
                return Err(format!("слишком много подстановок при раскрытии \\{name}").into());
            }
            let values = arguments(definition, input)
                .map_err(|error| format!("при вызове \\{name}: {error}"))?;
            let replacement = definition.render(&values)?;
            self.expand(&mut replacement.as_str(), output, depth + 1, budget)?;
        }
        Ok(())
    }
}

/// Счётчики работы раскрытия, общие для всех вложенных вызовов одной строки.
#[derive(Default)]
struct Budget {
    calls: usize,
    replacement_bytes: usize,
}

impl Budget {
    /// Проверяет лимит подставленных байтов перед добавлением фрагмента.
    fn append(&mut self, output: &mut Expanded, text: &str, depth: usize) -> Result<()> {
        if depth > 0 {
            self.replacement_bytes += text.len();
            if self.replacement_bytes > MAX_REPLACEMENT_BYTES {
                return Err("слишком большой результат раскрытия пользовательских команд".into());
            }
        }
        output.push(text);
        Ok(())
    }
}

/// Буфер, сохраняющий границы управляющих слов между фрагментами.
#[derive(Default)]
pub(super) struct Expanded {
    pub(super) text: String,
    after_control_word: bool,
}

impl Expanded {
    /// Присоединяет фрагмент, отделяя управляющее слово от следующей буквы.
    pub(super) fn push(&mut self, fragment: &str) {
        if fragment.is_empty() {
            return;
        }
        // После подстановки два исходных токена могут оказаться рядом.
        // Разделитель сохраняет, например, \alpha и x как разные токены.
        if self.after_control_word && fragment.as_bytes()[0].is_ascii_alphabetic() {
            self.text.push(' ');
        }
        self.text.push_str(fragment);
        self.after_control_word = ends_control_word(fragment);
    }
}

/// Проверяет, начинается ли строка с открывающего окружения `code`.
fn is_code_block_start(line: &str) -> bool {
    let mut tail = line.trim_start();
    if command_name(tail) != Some("begin") {
        return false;
    }
    if control(&mut tail).is_err() {
        return false;
    }
    matches!(group(&mut tail), Ok("code"))
}

/// Проверяет, заканчивается ли фрагмент латинским управляющим словом.
///
/// Число обратных черт перед начальной чертой слова определяет,
/// экранирована ли она.
fn ends_control_word(fragment: &str) -> bool {
    fragment.rsplit_once('\\').is_some_and(|(prefix, word)| {
        !word.is_empty()
            && word.bytes().all(|ch| ch.is_ascii_alphabetic())
            && (prefix.bytes().rev().take_while(|&ch| ch == b'\\').count() % 2 == 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_definitions_and_recursion() {
        let mut definitions = Definitions::default();
        for (mut line, message) in [
            (r"\renewcommand{\missing}{текст}", "ещё не определена"),
            (r"\newcommand{\textbf}{текст}", "занято встроенной"),
            (r"\def\repeat#2{#2}", "по порядку"),
            (r"\newcommand{\first}[1]{#2}", "параметр #2 не объявлен"),
        ] {
            let error = definitions.source_line(&mut line, false).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }

        let mut initial = r"\newcommand{\first}{\second}";
        assert!(
            definitions
                .source_line(&mut initial, false)
                .unwrap()
                .is_none()
        );
        let mut duplicate = r"\newcommand{\first}{Новое}";
        let error = definitions.source_line(&mut duplicate, false).unwrap_err();
        assert!(error.to_string().contains("уже определена"), "{error}");

        let mut indirect = r"\def\second{\first}";
        definitions.source_line(&mut indirect, false).unwrap();
        let mut call = r"\first";
        let error = definitions.source_line(&mut call, false).unwrap_err();
        assert!(
            error.to_string().contains("рекурсивное определение"),
            "{error}"
        );
    }

    #[test]
    fn supports_delimited_def_arguments_and_preserves_groups() {
        let mut definitions = Definitions::default();
        let mut declaration = r"\def\reverse[#1,#2]{#2; #1}";
        definitions.source_line(&mut declaration, false).unwrap();
        let mut text = r"\reverse[{\textbf{a,b}},c].";
        assert_eq!(
            definitions
                .source_line(&mut text, false)
                .unwrap()
                .as_deref(),
            Some(r"c; \textbf{a,b}."),
        );
    }
}
