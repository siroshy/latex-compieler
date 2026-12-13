//! Разбор текстовых файлов с сохранением строк для сообщений об ошибках.

mod definitions;
mod lists;

pub use definitions::Definitions;
use definitions::SourceLine;

pub use lists::{BULLET, List, ListKind};

use crate::Result;
use crate::config::valid_key;
use crate::math::{self, Math};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum Inline {
    Text(String),
    LineBreak,
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Reference(String),
    Cite(Vec<String>),
    Math(Math),
    Footnote(Vec<Inline>, usize),
}

pub type Cell = Vec<Inline>;

pub struct Located {
    pub line: usize,
    pub kind: SourceBlock,
}

pub enum SourceBlock {
    Paragraph {
        text: Vec<Inline>,
        style: Option<String>,
    },
    Heading {
        level: u8,
        title: String,
        numbered: bool,
        structural: bool,
        label: Option<String>,
    },
    Equation {
        math: Math,
        label: Option<String>,
    },
    Figure {
        path: PathBuf,
        caption: Vec<Inline>,
        label: String,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        caption: Vec<Inline>,
        label: String,
    },
    List(List),
    Bibliography,
    PageBreak,
}

pub fn parse_file(path: &Path, definitions: &mut Definitions) -> Result<Vec<Located>> {
    let lines = definitions.expand_source(path)?;
    let mut parser = Parser {
        lines: &lines,
        current: 0,
        blocks: Vec::new(),
    };
    while parser.current < parser.lines.len() {
        let line = parser.lines[parser.current].number;
        parser
            .next()
            .map_err(|error| format!("{}:{line}: {error}", path.display()))?;
    }
    Ok(parser.blocks)
}

struct Parser<'a> {
    lines: &'a [SourceLine],
    current: usize,
    blocks: Vec<Located>,
}

impl Parser<'_> {
    fn next(&mut self) -> Result<()> {
        let line = self.lines[self.current].number;
        let text = self.lines[self.current].text.trim();
        self.current += 1;
        if text.is_empty() {
            return Ok(());
        }
        let kind = match command_name(text) {
            Some("section" | "subsection" | "subsubsection" | "paragraph" | "structsection") => {
                let mut tail = text;
                let name = control(&mut tail)?;
                let structural = name == "structsection";
                let level = match name {
                    "subsection" => 2,
                    "subsubsection" => 3,
                    "paragraph" => 4,
                    _ => 1,
                };
                let starred = tail.starts_with('*');
                if starred {
                    tail = &tail[1..];
                }
                let title = plain(group(&mut tail)?.trim())?;
                if title.is_empty() {
                    return Err("у заголовка отсутствует текст".into());
                }
                if tail.trim().is_empty() {
                    // Привычная отдельная строка с меткой тоже относится к заголовку.
                    if let Some(next) = self.lines.get(self.current)
                        && command_name(next.text.trim()) == Some("label")
                    {
                        tail = next.text.trim();
                        self.current += 1;
                    }
                }
                let label = heading_label(tail)?;
                SourceBlock::Heading {
                    level,
                    title,
                    numbered: !starred && !structural,
                    structural,
                    label,
                }
            }
            Some("pagebreak" | "newpage") => {
                let mut tail = text;
                control(&mut tail)?;
                require_empty(tail)?;
                SourceBlock::PageBreak
            }
            Some("printbibliography") => {
                let mut tail = text;
                control(&mut tail)?;
                require_empty(tail)?;
                SourceBlock::Bibliography
            }
            Some("style") => {
                let mut tail = text;
                control(&mut tail)?;
                let style = key(group(&mut tail)?)?.to_owned();
                let text = parse_inline(group(&mut tail)?, true, 0)?;
                require_empty(tail)?;
                SourceBlock::Paragraph {
                    text,
                    style: Some(style),
                }
            }
            Some("figure") => {
                let mut tail = text;
                control(&mut tail)?;
                let path = PathBuf::from(group(&mut tail)?);
                if path.as_os_str().is_empty() {
                    return Err("у рисунка отсутствует путь к файлу".into());
                }
                let caption = parse_inline(group(&mut tail)?, false, 0)?;
                let label = key(group(&mut tail)?)?.to_owned();
                require_empty(tail)?;
                SourceBlock::Figure {
                    path,
                    caption,
                    label,
                }
            }
            Some("begin") => {
                let mut tail = text;
                control(&mut tail)?;
                match group(&mut tail)? {
                    "equation" => self.equation(tail)?,
                    "table" => self.table(tail)?,
                    "itemize" => SourceBlock::List(self.list(ListKind::Itemize, tail)?),
                    "enumerate" => SourceBlock::List(self.list(ListKind::Enumerate, tail)?),
                    name => return Err(format!("неизвестное окружение {name:?}").into()),
                }
            }
            Some("item") => return Err(r"\item вне списка".into()),
            Some("end") => return Err(r"\end вне окружения".into()),
            _ => {
                let mut paragraph = text.to_owned();
                while let Some(next) = self.lines.get(self.current).map(|line| line.text.trim()) {
                    if next.is_empty() || is_block(next) {
                        break;
                    }
                    paragraph.push(' ');
                    paragraph.push_str(next);
                    self.current += 1;
                }
                // Один фрагмент исходника может содержать несколько абзацев,
                // если автор завершил их командами \par в строке с текстом.
                for text in parse_paragraphs(&paragraph)? {
                    self.blocks.push(Located {
                        line,
                        kind: SourceBlock::Paragraph { text, style: None },
                    });
                }
                return Ok(());
            }
        };
        self.blocks.push(Located { line, kind });
        Ok(())
    }

    fn equation(&mut self, tail: &str) -> Result<SourceBlock> {
        let mut expression = tail.to_owned();
        for line in &self.lines[self.current..] {
            self.current += 1;
            expression.push(' ');
            if let Some((before, after)) = line.text.split_once(r"\end{equation}") {
                expression.push_str(before);
                require_empty(after)?;
                return parse_equation(&expression);
            }
            expression.push_str(line.text.trim());
        }
        Err("не закрыто окружение equation".into())
    }

    fn table(&mut self, mut tail: &str) -> Result<SourceBlock> {
        let caption = parse_inline(group(&mut tail)?, false, 0)?;
        let label = key(group(&mut tail)?)?.to_owned();
        require_empty(tail)?;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        for line in &self.lines[self.current..] {
            self.current += 1;
            let row = line.text.trim();
            if row == r"\end{table}" {
                if rows.is_empty() {
                    return Err("у таблицы нет строк".into());
                }
                return Ok(SourceBlock::Table {
                    rows,
                    caption,
                    label,
                });
            }
            if row.is_empty() {
                continue;
            }
            let row = row.strip_suffix(r"\\").unwrap_or(row);
            let cells = split_cells(row)
                .into_iter()
                .map(|cell| parse_inline(cell.trim(), false, 0))
                .collect::<Result<Vec<_>>>()?;
            if rows.first().is_some_and(|first| first.len() != cells.len()) {
                return Err(format!(
                    "строка {}: в строках таблицы разное число ячеек",
                    line.number
                )
                .into());
            }
            rows.push(cells);
        }
        Err("не закрыто окружение table".into())
    }
}

fn parse_equation(expression: &str) -> Result<SourceBlock> {
    let (math, label) = if let Some((before, after)) = expression.split_once(r"\label") {
        let mut after = after;
        let label = key(group(&mut after)?)?.to_owned();
        (format!("{before} {after}"), Some(label))
    } else {
        (expression.to_owned(), None)
    };
    Ok(SourceBlock::Equation {
        math: math::parse(&math)?,
        label,
    })
}

fn heading_label(mut tail: &str) -> Result<Option<String>> {
    tail = tail.trim();
    if tail.is_empty() {
        return Ok(None);
    }
    if tail.starts_with('\\') && control(&mut tail)? == "label" {
        let label = key(group(&mut tail)?)?.to_owned();
        require_empty(tail)?;
        return Ok(Some(label));
    }
    Err("после заголовка допускается только \\label{...}".into())
}

fn split_cells(input: &str) -> Vec<&str> {
    let mut cells = Vec::new();
    let mut start = 0;
    let mut group_depth = 0usize;
    let mut escaped = false;
    let mut math = false;
    for (index, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '$' => math = !math,
            '{' => group_depth += 1,
            '}' => group_depth = group_depth.saturating_sub(1),
            '&' if group_depth == 0 && !math => {
                cells.push(&input[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    cells.push(&input[start..]);
    cells
}

fn is_block(text: &str) -> bool {
    command_name(text).is_some_and(is_block_command)
}

fn is_block_command(name: &str) -> bool {
    matches!(
        name,
        "section"
            | "subsection"
            | "subsubsection"
            | "paragraph"
            | "structsection"
            | "begin"
            | "end"
            | "item"
            | "label"
            | "pagebreak"
            | "newpage"
            | "printbibliography"
            | "figure"
            | "style"
    )
}

fn is_builtin_command(name: &str) -> bool {
    is_block_command(name)
        || matches!(
            name,
            "textbf"
                | "textit"
                | "emph"
                | "ref"
                | "cite"
                | "footnote"
                | "par"
                | "newline"
                | "newcommand"
                | "renewcommand"
                | "def"
        )
        || math::is_builtin_command(name)
}

fn command_name(mut text: &str) -> Option<&str> {
    text.starts_with('\\')
        .then(|| control(&mut text).ok())
        .flatten()
}

fn parse_paragraphs(mut input: &str) -> Result<Vec<Vec<Inline>>> {
    let mut paragraphs = Vec::new();
    loop {
        input = input.trim_start_matches([' ', '\t']);
        if input.is_empty() {
            return Ok(paragraphs);
        }
        let paragraph = parse_span(&mut input, true, 0, true)?;
        if !paragraph.is_empty() {
            paragraphs.push(paragraph);
        }
    }
}

fn parse_inline(mut input: &str, notes: bool, depth: usize) -> Result<Vec<Inline>> {
    parse_span(&mut input, notes, depth, false)
}

// Блочный разбор останавливается на \par только на верхнем уровне текста.
// Аргументы выделения, сноски и формулы разбираются по своим правилам.
fn parse_span(
    input: &mut &str,
    notes: bool,
    depth: usize,
    stop_at_par: bool,
) -> Result<Vec<Inline>> {
    if depth > 64 {
        return Err("слишком глубокая вложенность команд текста".into());
    }
    let mut items = Vec::new();
    let mut text = String::new();
    while !input.is_empty() {
        if input.starts_with('\\') {
            let name = control(input)?;
            if let Some(literal) = escaped_character(name) {
                text.push(literal);
                continue;
            }
            if stop_at_par && name == "par" {
                text.truncate(text.trim_end_matches([' ', '\t']).len());
                break;
            }
            flush_text(&mut text, &mut items);
            let mut argument = || group(input).map_err(|error| format!("после \\{name}: {error}"));
            let node = match name {
                "newline" => {
                    // Пробелы после управляющего слова отделяют его от
                    // следующего текста и не переходят в начало новой строки.
                    *input = input.trim_start_matches([' ', '\t']);
                    Inline::LineBreak
                }
                "textbf" => Inline::Bold(parse_inline(argument()?, notes, depth + 1)?),
                "emph" | "textit" => Inline::Italic(parse_inline(argument()?, notes, depth + 1)?),
                "ref" => Inline::Reference(key(argument()?)?.to_owned()),
                "cite" => Inline::Cite(
                    argument()?
                        .split(',')
                        .map(|item| key(item.trim()).map(str::to_owned))
                        .collect::<Result<_>>()?,
                ),
                "footnote" if notes => {
                    let content = parse_inline(argument()?, false, depth + 1)?;
                    if content.is_empty() {
                        return Err("пустая сноска".into());
                    }
                    Inline::Footnote(content, 0)
                }
                "footnote" => return Err("сноски поддерживаются в основном тексте".into()),
                _ => return Err(format!("неизвестная команда текста \\{name}").into()),
            };
            items.push(node);
        } else if let Some(next) = input.strip_prefix('$') {
            flush_text(&mut text, &mut items);
            let end = unescaped(next, '$').ok_or("не закрыта встроенная формула $...$")?;
            items.push(Inline::Math(math::parse(&next[..end])?));
            *input = &next[end + 1..];
        } else {
            let ch = input.chars().next().expect("непустая строка");
            text.push(if ch == '~' { '\u{a0}' } else { ch });
            *input = &input[ch.len_utf8()..];
        }
    }
    flush_text(&mut text, &mut items);
    Ok(items)
}

fn escaped_character(name: &str) -> Option<char> {
    let mut chars = name.chars();
    let first = chars.next()?;
    (chars.next().is_none() && r"%$&#_{}~\ ".contains(first)).then_some(first)
}

fn plain(mut input: &str) -> Result<String> {
    let mut output = String::new();
    while let Some(ch) = input.chars().next() {
        if ch == '\\' {
            let name = control(&mut input)?;
            output.push(escaped_character(name).ok_or("в заголовке требуется обычный текст")?);
        } else {
            output.push(if ch == '~' { '\u{a0}' } else { ch });
            input = &input[ch.len_utf8()..];
        }
    }
    Ok(output)
}

fn flush_text(text: &mut String, items: &mut Vec<Inline>) {
    if !text.is_empty() {
        items.push(Inline::Text(std::mem::take(text)));
    }
}

pub fn control<'a>(input: &mut &'a str) -> Result<&'a str> {
    let tail = input.strip_prefix('\\').ok_or("ожидалась команда")?;
    let first = tail
        .chars()
        .next()
        .ok_or("незавершённая команда после обратной косой черты")?;
    let end = if first.is_ascii_alphabetic() {
        tail.find(|ch: char| !ch.is_ascii_alphabetic())
            .unwrap_or(tail.len())
    } else {
        first.len_utf8()
    };
    *input = &tail[end..];
    Ok(&tail[..end])
}

pub fn group<'a>(input: &mut &'a str) -> Result<&'a str> {
    let tail = input
        .trim_start()
        .strip_prefix('{')
        .ok_or("ожидался аргумент в фигурных скобках")?;
    let mut depth = 1;
    let mut escaped = false;
    for (index, ch) in tail.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    *input = &tail[index + 1..];
                    return Ok(&tail[..index]);
                }
            }
            _ => {}
        }
    }
    Err("не закрыта фигурная скобка".into())
}

fn unescaped(input: &str, separator: char) -> Option<usize> {
    let mut escaped = false;
    for (index, symbol) in input.char_indices() {
        if escaped {
            escaped = false;
        } else if symbol == '\\' {
            escaped = true;
        } else if symbol == separator {
            return Some(index);
        }
    }
    None
}

fn without_comment(line: &str) -> &str {
    unescaped(line, '%').map_or(line, |index| &line[..index])
}

fn key(value: &str) -> Result<&str> {
    if valid_key(value) {
        Ok(value)
    } else {
        Err(format!("недопустимый ключ {value:?}").into())
    }
}

fn require_empty(tail: &str) -> Result<()> {
    if tail.trim().is_empty() {
        Ok(())
    } else {
        Err(format!("лишний текст после команды: {:?}", tail.trim()).into())
    }
}
