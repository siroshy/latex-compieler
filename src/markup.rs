//! Разбор текстовых файлов с сохранением строк для сообщений об ошибках.
//!
//! Файл сначала проходит раскрытие пользовательских команд. Затем построчный
//! разбор различает заголовки, окружения и склеиваемые строки абзацев. Текст
//! внутри абзацев, подписей и ячеек представлен деревом встроенных элементов.
//! Нумерацию и разрешение меток выполняет [модель документа](crate::model).

mod definitions;
mod lists;

pub use definitions::Definitions;
use definitions::SourceLine;

pub use lists::{BULLET, List, ListEntry, ListKind};

use crate::Result;
use crate::config::{Align, valid_key};
use crate::math::{self, Math};
use crate::typography::{self, PROTECTED, Typography};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Узел внутри абзаца, подписи, ячейки или текста сноски.
///
/// Ключи ссылок и цитат сохраняются до проверки документа. Номер сноски
/// при разборе равен нулю и заменяется во втором проходе сборки.
#[derive(Debug)]
pub enum Inline {
    Text(String),
    LineBreak,
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Reference(String),
    PageReference(String),
    AutoReference(String),
    Cite {
        keys: Vec<String>,
        pages: Option<String>,
    },
    Math(Math),
    Footnote(Vec<Inline>, usize),
}

/// Ячейка таблицы с содержимым и объединением по горизонтали и вертикали.
pub struct Cell {
    pub content: Vec<Inline>,
    pub colspan: usize,
    pub rowspan: usize,
}

/// Заданная ширина столбца таблицы до распределения по ширине текста.
pub enum ColumnWidth {
    FixedMm(f64),
    Weight(f64),
}

/// Параметры оформления таблицы из необязательного аргумента в квадратных скобках.
#[derive(Default)]
pub struct TableOptions {
    pub widths: Option<Vec<ColumnWidth>>,
    pub align: Option<Vec<Align>>,
}

impl TableOptions {
    /// Разрешает ширины и выравнивание столбцов для готовой таблицы.
    ///
    /// Фиксированные ширины в миллиметрах вычитаются из ширины текста,
    /// оставшееся место делится пропорционально весам. Если заданы только
    /// фиксированные ширины, разница добавляется последнему столбцу, чтобы
    /// таблица занимала всю доступную ширину.
    pub fn resolve(
        &self,
        columns: usize,
        text_width_mm: f64,
        default_align: Align,
    ) -> Result<(Vec<f64>, Vec<Align>)> {
        let widths = match &self.widths {
            None => vec![text_width_mm / columns as f64; columns],
            Some(items) => {
                if items.len() != columns {
                    return Err(format!(
                        "число ширин столбцов ({}) не совпадает с числом столбцов таблицы ({columns})",
                        items.len()
                    )
                    .into());
                }
                let mut fixed_total = 0.0;
                let mut weight_total = 0.0;
                for item in items {
                    match item {
                        ColumnWidth::FixedMm(width) => fixed_total += width,
                        ColumnWidth::Weight(weight) => weight_total += weight,
                    }
                }
                if fixed_total > text_width_mm + 0.001 {
                    return Err(
                        "сумма фиксированных ширин столбцов больше ширины области текста".into(),
                    );
                }
                let remaining = text_width_mm - fixed_total;
                let mut result = Vec::with_capacity(columns);
                for item in items {
                    result.push(match item {
                        ColumnWidth::FixedMm(width) => *width,
                        ColumnWidth::Weight(weight) if weight_total > 0.0 => {
                            remaining * weight / weight_total
                        }
                        ColumnWidth::Weight(_) => 0.0,
                    });
                }
                if weight_total == 0.0
                    && let Some(last) = result.last_mut()
                {
                    *last += remaining;
                }
                result
            }
        };
        let align = match &self.align {
            None => {
                let align = if default_align == Align::Justify {
                    Align::Left
                } else {
                    default_align
                };
                vec![align; columns]
            }
            Some(items) => {
                if items.len() != columns {
                    return Err(format!(
                        "число выравниваний столбцов ({}) не совпадает с числом столбцов таблицы ({columns})",
                        items.len()
                    )
                    .into());
                }
                items.clone()
            }
        };
        Ok((widths, align))
    }
}

/// Разобранный блок и номер первой строки исходника, начиная с единицы.
pub struct Located {
    pub line: usize,
    pub kind: SourceBlock,
}

/// Блок исходника до назначения номеров и загрузки связанных файлов.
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
        labels: Vec<Option<String>>,
    },
    Figure {
        path: PathBuf,
        caption: Vec<Inline>,
        label: String,
        options: FigureOptions,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        caption: Vec<Inline>,
        label: String,
        options: TableOptions,
    },
    Code {
        language: String,
        code: String,
        caption: Vec<Inline>,
        label: String,
    },
    List(List),
    Source {
        text: Vec<Inline>,
    },
    Section {
        landscape: bool,
    },
    ListOf {
        kind: FloatKind,
    },
    Appendix,
    Bibliography,
    PageBreak,
}

/// Вид списка объектов документа.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FloatKind {
    Figures,
    Tables,
    Listings,
}

/// Параметры размера рисунка из необязательного аргумента `[width=80mm]`.
#[derive(Default)]
pub struct FigureOptions {
    pub width_mm: Option<f64>,
    pub height_mm: Option<f64>,
    pub scale: Option<f64>,
}

impl FigureOptions {
    /// Масштабирует естественный размер с сохранением пропорций и ограничений.
    ///
    /// Явные ширина и высота вместе задают область, в которую вписывается
    /// рисунок; недостающая сторона вычисляется пропорционально. Затем
    /// результат дополнительно уменьшается до максимальных размеров области.
    pub fn resolve(
        &self,
        natural_width_mm: f64,
        natural_height_mm: f64,
        max_width_mm: f64,
        max_height_mm: f64,
    ) -> (f64, f64) {
        let mut width = natural_width_mm;
        let mut height = natural_height_mm;
        if let Some(scale) = self.scale {
            width *= scale;
            height *= scale;
        }
        let target = match (self.width_mm, self.height_mm) {
            (Some(target_width), Some(target_height)) => {
                (target_width / width).min(target_height / height)
            }
            (Some(target_width), None) => target_width / width,
            (None, Some(target_height)) => target_height / height,
            (None, None) => 1.0,
        };
        width *= target;
        height *= target;
        let fit = (max_width_mm / width)
            .min(max_height_mm / height)
            .min(1.0);
        (width * fit, height * fit)
    }
}

/// Раскрывает и разбирает источник с общей для проекта таблицей команд.
///
/// Новые объявления остаются в таблице для последующих файлов. Ошибки
/// блочного разбора привязываются к началу соответствующего блока.
pub fn parse_file(
    path: &Path,
    definitions: &mut Definitions,
    typography: &Typography,
) -> Result<Vec<Located>> {
    let lines = definitions.expand_source(path)?;
    let mut parser = Parser {
        lines: &lines,
        current: 0,
        blocks: Vec::new(),
        typography,
    };
    while parser.current < parser.lines.len() {
        let line = parser.lines[parser.current].number;
        parser
            .next()
            .map_err(|error| format!("{}:{line}: {error}", path.display()))?;
    }
    Ok(parser.blocks)
}

/// Курсор для совместного чтения одиночных строк и многострочных окружений.
struct Parser<'a> {
    lines: &'a [SourceLine],
    current: usize,
    blocks: Vec<Located>,
    typography: &'a Typography,
}

impl Parser<'_> {
    /// Применяет типографские правила к встроенным узлам одного абзаца.
    pub(super) fn transform_inlines(&self, nodes: &mut [Inline]) {
        typography::transform_inlines(self.typography, nodes);
    }

    /// Применяет типографские правила к простой строке заголовка или метки.
    pub(super) fn transform_text(&self, text: &str) -> String {
        typography::transform_text(self.typography, text)
    }

    /// Продвигает курсор на следующий блок или через пустую строку.
    ///
    /// Блочная команда распознаётся по началу строки. В остальных случаях
    /// строки склеиваются до пустой строки или следующей блочной команды.
    /// Разбор встроенного текста может разделить этот фрагмент на несколько
    /// абзацев по командам завершения абзаца.
    fn next(&mut self) -> Result<()> {
        let line = self.lines[self.current].number;
        let text = self.lines[self.current].text.trim();
        self.current += 1;
        if text.is_empty() {
            return Ok(());
        }
        let kind = match command_name(text) {
            Some("section" | "subsection" | "subsubsection" | "paragraph" | "structsection") => {
                self.heading(text)?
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
            Some("appendix") => {
                let mut tail = text;
                control(&mut tail)?;
                require_empty(tail)?;
                SourceBlock::Appendix
            }
            Some("listoffigures" | "listoftables" | "listoflistings") => {
                let kind = match command_name(text) {
                    Some("listoffigures") => FloatKind::Figures,
                    Some("listoftables") => FloatKind::Tables,
                    _ => FloatKind::Listings,
                };
                let mut tail = text;
                control(&mut tail)?;
                require_empty(tail)?;
                SourceBlock::ListOf { kind }
            }
            Some("style") => {
                let mut tail = text;
                control(&mut tail)?;
                let style = key(group(&mut tail)?)?.to_owned();
                let mut text = parse_inline(group(&mut tail)?, true, 0)?;
                self.transform_inlines(&mut text);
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
                let (caption, caption_label) = self.caption(group(&mut tail)?)?;
                let raw_label = optional_group(&mut tail)?;
                let label = resolve_label(caption_label, raw_label, "рисунка")?;
                let raw_options = optional_bracket(&mut tail)?;
                require_empty(tail)?;
                let options = parse_figure_options(raw_options)?;
                SourceBlock::Figure {
                    path,
                    caption,
                    label,
                    options,
                }
            }
            Some("source") => {
                let mut tail = text;
                control(&mut tail)?;
                let mut content = parse_inline(group(&mut tail)?, false, 0)?;
                self.transform_inlines(&mut content);
                if content.is_empty() {
                    return Err("у источника отсутствует текст".into());
                }
                require_empty(tail)?;
                SourceBlock::Source { text: content }
            }
            Some("begin") => {
                let mut tail = text;
                control(&mut tail)?;
                match group(&mut tail)? {
                    "equation" => self.equation(tail)?,
                    "align" => self.align(tail)?,
                    "landscape" => {
                        require_empty(tail)?;
                        SourceBlock::Section { landscape: true }
                    }
                    "table" => self.table(tail)?,
                    "code" => self.code(tail)?,
                    "itemize" => SourceBlock::List(self.list(ListKind::Itemize, tail)?),
                    "enumerate" => SourceBlock::List(self.list(ListKind::Enumerate, tail)?),
                    name => return Err(format!("неизвестное окружение {name:?}").into()),
                }
            }
            Some("item") => return Err(r"\item вне списка".into()),
            Some("end") => {
                let mut tail = text;
                control(&mut tail)?;
                let environment = group(&mut tail)?;
                require_empty(tail)?;
                if environment == "landscape" {
                    SourceBlock::Section { landscape: false }
                } else {
                    return Err(r"\end вне окружения".into());
                }
            }
            _ => return self.paragraphs(text, line),
        };
        self.blocks.push(Located { line, kind });
        Ok(())
    }

    /// Разбирает заголовок и при необходимости считывает строку с его меткой.
    ///
    /// Метка на следующей строке относится к заголовку, если после заголовка
    /// в его собственной строке остались только пробелы.
    fn heading(&mut self, mut tail: &str) -> Result<SourceBlock> {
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
        let title = self.transform_text(&plain(group(&mut tail)?.trim())?);
        if title.is_empty() {
            return Err("у заголовка отсутствует текст".into());
        }
        let label_tail = if tail.trim().is_empty()
            && let Some(next_line) = self.lines.get(self.current)
            && command_name(next_line.text.trim()) == Some("label")
        {
            self.current += 1;
            next_line.text.trim()
        } else {
            tail
        };
        let label = heading_label(label_tail)?;
        Ok(SourceBlock::Heading {
            level,
            title,
            numbered: !starred && !structural,
            structural,
            label,
        })
    }

    /// Собирает непрерывный фрагмент текста и сохраняет все его абзацы.
    ///
    /// Курсор остаётся перед пустой строкой или следующей блочной командой.
    /// Абзацы из одного фрагмента получают его начальный номер строки.
    fn paragraphs(&mut self, first_line: &str, line_number: usize) -> Result<()> {
        let mut fragment = first_line.to_owned();
        while let Some(next_line) = self.lines.get(self.current).map(|line| line.text.trim()) {
            if next_line.is_empty() || is_block(next_line) {
                break;
            }
            fragment.push(' ');
            fragment.push_str(next_line);
            self.current += 1;
        }
        for mut text in parse_paragraphs(&fragment)? {
            self.transform_inlines(&mut text);
            self.blocks.push(Located {
                line: line_number,
                kind: SourceBlock::Paragraph { text, style: None },
            });
        }
        Ok(())
    }

    /// Читает блок кода между открывающей и закрывающей строками окружения.
    ///
    /// Содержимое сохраняется дословно: пробелы, табуляция и символы
    /// разметки внутри кода не интерпретируются. Открывающая строка задаёт
    /// язык, подпись и обязательную метку, как у таблицы.
    fn code(&mut self, mut tail: &str) -> Result<SourceBlock> {
        let language = group(&mut tail)?.trim().to_owned();
        if language.is_empty() {
            return Err("у блока кода не указан язык".into());
        }
        if language.chars().any(char::is_control) {
            return Err("язык блока кода содержит управляющие символы".into());
        }
        let (caption, caption_label) = self.caption(group(&mut tail)?)?;
        let raw_label = optional_group(&mut tail)?;
        let label = resolve_label(caption_label, raw_label, "блока кода")?;
        require_empty(tail)?;
        let mut code_lines = Vec::new();
        for line in &self.lines[self.current..] {
            self.current += 1;
            if line.text.trim() == r"\end{code}" {
                if code_lines.is_empty() {
                    return Err("у блока кода нет текста".into());
                }
                return Ok(SourceBlock::Code {
                    language,
                    code: code_lines.join("\n"),
                    caption,
                    label,
                });
            }
            code_lines.push(line.text.clone());
        }
        Err("не закрыто окружение code".into())
    }

    /// Собирает выражение из остатка открывающей строки и последующих строк.
    ///
    /// Курсор останавливается после закрывающей строки; текст после
    /// закрывающей команды считается ошибкой.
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

    /// Собирает многострочное окружение `align` и метки его строк.
    ///
    /// Строки соединяются пробелами, а разделители `\\` и `&` сохраняются
    /// для математического парсера. Метки извлекаются по строкам в том же
    /// порядке, чтобы модель назначила каждой строке отдельный номер.
    fn align(&mut self, tail: &str) -> Result<SourceBlock> {
        let mut expression = tail.trim().to_owned();
        for line in &self.lines[self.current..] {
            self.current += 1;
            if !expression.is_empty() && !line.text.trim().is_empty() {
                expression.push(' ');
            }
            if let Some((before, after)) = line.text.split_once(r"\end{align}") {
                if !expression.is_empty() && !before.trim().is_empty() {
                    expression.push(' ');
                }
                expression.push_str(before);
                require_empty(after)?;
                let (math, labels) = math::parse_align_environment(&expression)?;
                return Ok(SourceBlock::Equation { math, labels });
            }
            expression.push_str(line.text.trim());
        }
        Err("не закрыто окружение align".into())
    }

    /// Читает подпись, метку и прямоугольную таблицу, по одной строке на ряд.
    ///
    /// Первая непустая строка задаёт число ячеек. Пустые строки пропускаются,
    /// а конечная команда переноса ряда снимается до разбора ячеек.
    fn table(&mut self, mut tail: &str) -> Result<SourceBlock> {
        let (caption, caption_label) = self.caption(group(&mut tail)?)?;
        let raw_label = optional_group(&mut tail)?;
        let label = resolve_label(caption_label, raw_label, "таблицы")?;
        let raw_options = optional_bracket(&mut tail)?;
        require_empty(tail)?;
        let options = parse_table_options(raw_options)?;
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let mut row_lines = Vec::new();
        for line in &self.lines[self.current..] {
            self.current += 1;
            let row = line.text.trim();
            if row == r"\end{table}" {
                if rows.is_empty() {
                    return Err("у таблицы нет строк".into());
                }
                validate_table_grid(&rows).map_err(|error| {
                    format!("строка {}: {error}", row_lines.last().copied().unwrap_or(line.number))
                })?;
                return Ok(SourceBlock::Table {
                    rows,
                    caption,
                    label,
                    options,
                });
            }
            if row.is_empty() {
                continue;
            }
            let row = row.strip_suffix(r"\\").unwrap_or(row);
            let cells = split_cells(row)
                .into_iter()
                .map(|cell| self.parse_table_cell(cell.trim()))
                .collect::<Result<Vec<_>>>()?;
            rows.push(cells);
            row_lines.push(line.number);
        }
        Err("не закрыто окружение table".into())
    }

    /// Разбирает подпись с возможной меткой `\label{...}` внутри текста.
    fn caption(&self, raw: &str) -> Result<(Vec<Inline>, Option<String>)> {
        let (cleaned, label) = split_caption_label(raw)?;
        let mut nodes = parse_inline(&cleaned, false, 0)?;
        self.transform_inlines(&mut nodes);
        Ok((nodes, label))
    }

    /// Разбирает ячейку таблицы с необязательными объединениями.
    fn parse_table_cell(&self, raw: &str) -> Result<Cell> {
        let (colspan, rowspan, content) = cell_span_spec(raw)?;
        let mut nodes = parse_inline(content.trim(), false, 0)?;
        self.transform_inlines(&mut nodes);
        Ok(Cell {
            content: nodes,
            colspan,
            rowspan,
        })
    }
}

/// Извлекает метку блока перед передачей выражения математическому парсеру.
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
        labels: vec![label],
    })
}

/// Удаляет `\label{...}` из подписи и возвращает метку.
fn split_caption_label(raw: &str) -> Result<(String, Option<String>)> {
    let mut cleaned = String::new();
    let mut rest = raw;
    let mut label = None;
    while let Some(position) = rest.find("\\label") {
        let after_word = &rest[position + "\\label".len()..];
        if after_word
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            cleaned.push_str(&rest[..position + "\\label".len()]);
            rest = after_word;
            continue;
        }
        cleaned.push_str(&rest[..position]);
        let mut tail = after_word;
        let value = key(group(&mut tail).map_err(|error| format!("после \\label: {error}"))?)?;
        if label.replace(value.to_owned()).is_some() {
            return Err("в подписи допускается только одна метка".into());
        }
        rest = tail;
    }
    cleaned.push_str(rest);
    Ok((cleaned, label))
}

/// Объединяет метку из подписи и отдельного аргумента, проверяя требования.
fn resolve_label(
    caption_label: Option<String>,
    argument: Option<&str>,
    kind: &str,
) -> Result<String> {
    let argument = argument.map(str::trim).filter(|value| !value.is_empty());
    match (caption_label, argument) {
        (Some(_), Some(_)) => {
            Err(format!("у {kind} метка указана и в подписи, и отдельным аргументом").into())
        }
        (Some(label), None) => Ok(label),
        (None, Some(label)) => Ok(key(label)?.to_owned()),
        (None, None) => Err(format!("у {kind} отсутствует обязательная метка").into()),
    }
}

/// Разбирает параметры объединения ячейки `\multicolumn` и `\multirow`.
fn cell_span_spec(input: &str) -> Result<(usize, usize, &str)> {
    let mut input = input.trim();
    let mut colspan = 1;
    let mut rowspan = 1;
    loop {
        if !input.starts_with('\\') {
            break;
        }
        let mut cursor = input;
        let name = control(&mut cursor)?;
        let target = match name {
            "multicolumn" => Some(&mut colspan),
            "multirow" => Some(&mut rowspan),
            _ => None,
        };
        let Some(target) = target else {
            break;
        };
        if *target != 1 {
            return Err(format!("команда \\{name} указана в ячейке повторно").into());
        }
        let span = group(&mut cursor)?.trim();
        let span = span
            .parse::<usize>()
            .map_err(|_| format!("некорректное число объединяемых ячеек {span:?}"))?;
        if span == 0 {
            return Err("число объединяемых ячеек должно быть положительным".into());
        }
        let first = group(&mut cursor)?;
        // Поддерживаются и краткая запись `{содержимое}`, и форма LaTeX с
        // дополнительным аргументом выравнивания/ширины перед содержимым.
        let content = if cursor.trim_start().starts_with('{') {
            group(&mut cursor)?
        } else {
            first
        };
        require_empty(cursor)?;
        *target = span;
        input = content.trim();
    }
    Ok((colspan, rowspan, input))
}

/// Проверяет правильность сетки таблицы с учётом объединённых ячеек.
///
/// Возвращает общее число столбцов и для каждой строки начальный столбец
/// каждой исходной ячейки. Пустая ячейка на месте вертикального объединения
/// считается заполнителем и получает `None`: она допустима в записи LaTeX,
/// но отдельной ячейкой таблицы не является.
pub fn table_cell_positions(
    rows: &[Vec<Cell>],
) -> Result<(usize, Vec<Vec<Option<usize>>>)> {
    let mut occupied = BTreeSet::new();
    let mut positions = Vec::with_capacity(rows.len());
    let mut columns = 0usize;
    for (row_index, row) in rows.iter().enumerate() {
        let mut starts = vec![None; row.len()];
        let mut cell_index = 0usize;
        let mut column = 0usize;
        loop {
            while occupied.contains(&(row_index, column)) {
                if row.get(cell_index).is_some_and(is_table_placeholder) {
                    cell_index += 1;
                }
                column += 1;
            }
            let Some(cell) = row.get(cell_index) else {
                break;
            };
            let end_column = column + cell.colspan;
            let end_row = row_index + cell.rowspan;
            if end_row > rows.len() {
                return Err("объединённая ячейка выходит за пределы таблицы".into());
            }
            for rr in row_index..end_row {
                for cc in column..end_column {
                    if occupied.contains(&(rr, cc)) {
                        return Err("объединённые ячейки пересекаются".into());
                    }
                }
            }
            for rr in row_index..end_row {
                for cc in column..end_column {
                    occupied.insert((rr, cc));
                }
            }
            starts[cell_index] = Some(column);
            cell_index += 1;
            columns = columns.max(end_column);
            column = end_column;
        }
        positions.push(starts);
    }
    for row in 0..rows.len() {
        for column in 0..columns {
            if !occupied.contains(&(row, column)) {
                return Err("ячейки не заполняют все столбцы таблицы".into());
            }
        }
    }
    Ok((columns, positions))
}

/// Проверяет, является ли ячейка пустым заполнителем места объединения.
fn is_table_placeholder(cell: &Cell) -> bool {
    cell.content.is_empty() && cell.colspan == 1 && cell.rowspan == 1
}

/// Проверяет корректность сетки таблицы и возвращает число столбцов.
fn validate_table_grid(rows: &[Vec<Cell>]) -> Result<usize> {
    table_cell_positions(rows).map(|(columns, _)| columns)
}

/// Разбирает параметры таблицы `widths=...` и `align=...`.
fn parse_table_options(raw: Option<&str>) -> Result<TableOptions> {
    let Some(raw) = raw else {
        return Ok(TableOptions::default());
    };
    if raw.trim().is_empty() {
        return Err("пустые параметры таблицы".into());
    }
    let mut options = TableOptions::default();
    for item in raw.split(';') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (name, value) = item
            .split_once('=')
            .ok_or_else(|| format!("параметр таблицы {item:?} должен иметь вид имя=значение"))?;
        match name.trim() {
            "widths" => {
                if options.widths.is_some() {
                    return Err("параметр таблицы widths указан повторно".into());
                }
                let mut widths = Vec::new();
                for part in value.split(',') {
                    let part = part.trim();
                    if part.is_empty() {
                        return Err("пустая ширина столбца таблицы".into());
                    }
                    if part.eq_ignore_ascii_case("auto") {
                        widths.push(ColumnWidth::Weight(1.0));
                    } else if ["mm", "cm", "pt", "in"]
                        .iter()
                        .any(|suffix| part.to_ascii_lowercase().ends_with(suffix))
                    {
                        let width = parse_length_mm(part, "столбца")?;
                        widths.push(ColumnWidth::FixedMm(width));
                    } else {
                        let weight = part
                            .parse::<f64>()
                            .map_err(|_| format!("некорректная ширина столбца {part:?}"))?;
                        if !weight.is_finite() || weight <= 0.0 {
                            return Err(
                                "вес ширины столбца должен быть положительным конечным числом"
                                    .into(),
                            );
                        }
                        widths.push(ColumnWidth::Weight(weight));
                    }
                }
                options.widths = Some(widths);
            }
            "align" => {
                if options.align.is_some() {
                    return Err("параметр таблицы align указан повторно".into());
                }
                let mut align = Vec::new();
                for part in value.split(',') {
                    align.push(match part.trim() {
                        "left" => Align::Left,
                        "center" => Align::Center,
                        "right" => Align::Right,
                        other => {
                            return Err(format!(
                                "выравнивание столбца таблицы {other:?} должно быть left, center или right"
                            )
                            .into());
                        }
                    });
                }
                options.align = Some(align);
            }
            other => return Err(format!("неизвестный параметр таблицы {other:?}").into()),
        }
    }
    Ok(options)
}

/// Считывает необязательный аргумент в фигурных скобках из остатка строки.
fn optional_group<'a>(input: &mut &'a str) -> Result<Option<&'a str>> {
    if input.trim_start().starts_with('{') {
        group(input).map(Some)
    } else {
        Ok(None)
    }
}

/// Считывает необязательный аргумент в квадратных скобках из остатка строки.
fn optional_bracket<'a>(input: &mut &'a str) -> Result<Option<&'a str>> {
    let trimmed = input.trim_start();
    if !trimmed.starts_with('[') {
        return Ok(None);
    }
    let tail = &trimmed[1..];
    let end = tail.find(']').ok_or("не закрыта квадратная скобка")?;
    let content = &tail[..end];
    *input = &tail[end + 1..];
    Ok(Some(content))
}

/// Разбирает параметры рисунка `width`, `height` и `scale`.
fn parse_figure_options(raw: Option<&str>) -> Result<FigureOptions> {
    let Some(raw) = raw else {
        return Ok(FigureOptions::default());
    };
    if raw.trim().is_empty() {
        return Err("пустые параметры рисунка".into());
    }
    let mut options = FigureOptions::default();
    for item in raw.split(';').flat_map(|part| part.split(',')) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (name, value) = item
            .split_once('=')
            .ok_or_else(|| format!("параметр рисунка {item:?} должен иметь вид имя=значение"))?;
        let name = name.trim();
        let value = value.trim();
        match name {
            "width" => {
                if options.width_mm.replace(parse_length_mm(value, "width")?).is_some() {
                    return Err("параметр рисунка width указан повторно".into());
                }
            }
            "height" => {
                if options
                    .height_mm
                    .replace(parse_length_mm(value, "height")?)
                    .is_some()
                {
                    return Err("параметр рисунка height указан повторно".into());
                }
            }
            "scale" => {
                let scale = value
                    .parse::<f64>()
                    .map_err(|_| format!("некорректный масштаб рисунка {value:?}"))?;
                if !scale.is_finite() || scale <= 0.0 {
                    return Err("scale рисунка должен быть положительным конечным числом".into());
                }
                if options.scale.replace(scale).is_some() {
                    return Err("параметр рисунка scale указан повторно".into());
                }
            }
            other => return Err(format!("неизвестный параметр рисунка {other:?}").into()),
        }
    }
    if options.scale.is_some() && (options.width_mm.is_some() || options.height_mm.is_some()) {
        return Err("параметр scale нельзя сочетать с width или height".into());
    }
    Ok(options)
}

/// Переводит размер в миллиметры, поддерживая суффиксы mm, cm, pt и in.
fn parse_length_mm(value: &str, name: &str) -> Result<f64> {
    let lower = value.trim().to_ascii_lowercase();
    let (number, factor) = if let Some(number) = lower.strip_suffix("mm") {
        (number, 1.0)
    } else if let Some(number) = lower.strip_suffix("cm") {
        (number, 10.0)
    } else if let Some(number) = lower.strip_suffix("pt") {
        (number, 25.4 / 72.0)
    } else if let Some(number) = lower.strip_suffix("in") {
        (number, 25.4)
    } else {
        (lower.as_str(), 1.0)
    };
    let number = number
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("некорректный размер {name} рисунка {value:?}"))?;
    let result = number * factor;
    if !result.is_finite() || result <= 0.0 {
        return Err(format!("размер {name} рисунка должен быть положительным").into());
    }
    Ok(result)
}

/// Проверяет, что после заголовка находится только необязательная метка.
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

/// Разделяет строку таблицы по амперсандам верхнего уровня.
///
/// Экранированный амперсанд и амперсанд внутри группы или формулы
/// остаются в ячейке. Проверку содержимого выполняет разбор встроенных узлов.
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

/// Проверяет, должна ли строка завершить накопление текущего абзаца.
fn is_block(text: &str) -> bool {
    command_name(text).is_some_and(is_block_command)
}

/// Перечисляет команды, значимые на уровне целых строк.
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
            | "source"
            | "appendix"
            | "listoffigures"
            | "listoftables"
            | "listoflistings"
            | "style"
    )
}

/// Проверяет, зарезервировано ли имя разметкой, формулами или препроцессором.
fn is_builtin_command(name: &str) -> bool {
    is_block_command(name)
        || matches!(
            name,
            "textbf"
                | "textit"
                | "emph"
                | "ref"
                | "pageref"
                | "autoref"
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

/// Заглядывает в начало строки без продвижения курсора вызывающего кода.
fn command_name(mut text: &str) -> Option<&str> {
    text.starts_with('\\')
        .then(|| control(&mut text).ok())
        .flatten()
}

/// Разбирает один склеенный фрагмент текста в непустые абзацы.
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

/// Разбирает текст одного аргумента команды, подписи или ячейки целиком.
fn parse_inline(mut input: &str, notes: bool, depth: usize) -> Result<Vec<Inline>> {
    parse_span(&mut input, notes, depth, false)
}

/// Считывает встроенные узлы, продвигая указатель на остаток текста.
///
/// При включённом `stop_at_par` разбор останавливается после `\par`
/// верхнего уровня. Вложенное выделение наследует допуск сносок, а содержимое
/// сноски разбирается с `notes = false`. Параметр `depth` ограничивает
/// глубину рекурсивных вызовов для вложенных текстовых команд.
///
/// Последовательности обычных символов собираются в один текстовый узел.
/// Команды, формулы и разрывы выводятся отдельными узлами в порядке чтения.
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
                text.push(PROTECTED);
                text.push(literal);
                continue;
            }
            if stop_at_par && name == "par" {
                text.truncate(text.trim_end_matches([' ', '\t']).len());
                break;
            }
            flush_text(&mut text, &mut items);
            if name == "cite" {
                let pages = match optional_bracket(input)? {
                    Some(value) => {
                        let value = value.trim();
                        if value.is_empty() {
                            return Err("пустой аргумент страниц в \\cite".into());
                        }
                        Some(value.to_owned())
                    }
                    None => None,
                };
                let keys = group(input)
                    .map_err(|error| format!("после \\cite: {error}"))?
                    .split(',')
                    .map(|item| key(item.trim()).map(str::to_owned))
                    .collect::<Result<_>>()?;
                items.push(Inline::Cite { keys, pages });
                continue;
            }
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
                "pageref" => Inline::PageReference(key(argument()?)?.to_owned()),
                "autoref" => Inline::AutoReference(key(argument()?)?.to_owned()),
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

/// Возвращает буквальный символ для поддерживаемой команды экранирования.
fn escaped_character(name: &str) -> Option<char> {
    let mut chars = name.chars();
    let first = chars.next()?;
    (chars.next().is_none() && "%$&#_{}~\\ -\"".contains(first)).then_some(first)
}

/// Разбирает заголовок или метку пункта как текст с экранированием.
fn plain(mut input: &str) -> Result<String> {
    let mut output = String::new();
    while let Some(ch) = input.chars().next() {
        if ch == '\\' {
            let name = control(&mut input)?;
            let literal = escaped_character(name).ok_or("в заголовке требуется обычный текст")?;
            output.push(PROTECTED);
            output.push(literal);
        } else {
            output.push(if ch == '~' { '\u{a0}' } else { ch });
            input = &input[ch.len_utf8()..];
        }
    }
    Ok(output)
}

/// Переносит накопленный текст в дерево без копирования строки.
fn flush_text(text: &mut String, items: &mut Vec<Inline>) {
    if !text.is_empty() {
        items.push(Inline::Text(std::mem::take(text)));
    }
}

/// Считывает управляющее слово или одиночный управляющий символ.
///
/// Слово состоит из последовательности латинских букв, а управляющий символ
/// занимает один символ Unicode. Возвращаемый срез не включает обратную черту.
/// Курсор после успеха указывает на первый символ после команды.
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

/// Считывает аргумент в фигурных скобках с учётом вложенности.
///
/// Пробелы перед открывающей скобкой пропускаются, экранированные скобки
/// считаются частью текста. Возвращает внутренний срез и продвигает
/// курсор за закрывающую скобку только при успешном чтении группы.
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

/// Находит байтовую позицию первого разделителя вне экранированных пар.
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

/// Возвращает часть исходной строки до первого неэкранированного процента.
fn without_comment(line: &str) -> &str {
    unescaped(line, '%').map_or(line, |index| &line[..index])
}

/// Проверяет ключ и формирует диагностическое сообщение для парсера.
fn key(value: &str) -> Result<&str> {
    if valid_key(value) {
        Ok(value)
    } else {
        Err(format!("недопустимый ключ {value:?}").into())
    }
}

/// Проверяет, что после команды остались только пробельные символы.
fn require_empty(tail: &str) -> Result<()> {
    if tail.trim().is_empty() {
        Ok(())
    } else {
        Err(format!("лишний текст после команды: {:?}", tail.trim()).into())
    }
}
