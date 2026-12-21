//! Формирование строк Pango и размещение формул внутри текста.
//!
//! Текст, атрибуты и встроенные объекты сначала привязываются к байтовым
//! позициям в абзаце. После переноса строк Pango эти позиции преобразуются
//! в координаты внутри строк. Вёрстка страниц получает измеренные строки
//! вместе с формулами, областями ссылок и абзацами сносок.

use crate::Result;
use crate::code::Color;
use crate::config::{Align, Style, pt};
use crate::markup::Inline;
use crate::math::{Math, MatrixKind};
use crate::model::Document;
use cairo::Context;
use pangocairo::{functions, pango};
use std::collections::BTreeMap;
use std::ops::Range;

/// Разделитель строки Unicode, сохраняющий абзац для Pango.
const LINE_SEPARATOR: &str = "\u{2028}";

/// Переводит типографские пункты в целочисленные единицы Pango.
pub fn units(points: f64) -> i32 {
    (points * f64::from(pango::SCALE)).round() as i32
}

/// Переводит единицы Pango обратно в типографские пункты.
fn points(units: i32) -> f64 {
    f64::from(units) / f64::from(pango::SCALE)
}

/// Подготовленный текст абзаца с диапазонами и позициями встроенных объектов.
///
/// Все диапазоны измеряются в байтах UTF-8 по правилам Pango.
#[derive(Default)]
pub struct Text<'a> {
    text: String,
    attributes: pango::AttrList,
    math: Vec<(i32, Formula)>,
    links: Vec<(Range<i32>, String)>,
    notes: Vec<(i32, usize, &'a [Inline])>,
}

impl Text<'_> {
    /// Создаёт абзац из обычного текста без дополнительных атрибутов.
    pub fn plain(text: &str) -> Self {
        let mut result = Self::default();
        result.push(text);
        result
    }

    /// Создаёт абзац из текста с явными переводами строк.
    ///
    /// Pango разбивает такой абзац на строки, сохраняя общее выравнивание
    /// и межабзацные интервалы, как у команды `\newline` в разметке.
    pub fn multiline(text: &str) -> Self {
        Self::plain(&text.replace('\n', LINE_SEPARATOR))
    }

    /// Дописывает видимый текст к абзацу.
    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Дописывает видимый текст и связывает его байтовый диапазон с целью PDF.
    pub fn link(&mut self, text: &str, destination: String) {
        let start = self.index();
        self.push(text);
        self.links.push((start..self.index(), destination));
    }

    /// Дописывает фрагмент с цветом и начертанием из стиля кода.
    pub fn styled(&mut self, text: &str, color: Color, bold: bool, italic: bool) {
        if text.is_empty() {
            return;
        }
        let start = self.index();
        self.push(text);
        let red = u16::from(color.red) * 257;
        let green = u16::from(color.green) * 257;
        let blue = u16::from(color.blue) * 257;
        self.attribute(
            pango::AttrColor::new_foreground(red, green, blue).into(),
            start,
        );
        if bold {
            self.attribute(
                pango::AttrInt::new_weight(pango::Weight::Bold).into(),
                start,
            );
        }
        if italic {
            self.attribute(
                pango::AttrInt::new_style(pango::Style::Italic).into(),
                start,
            );
        }
    }

    /// Возвращает байтовую позицию конца накопленного текста.
    fn index(&self) -> i32 {
        self.text.len() as i32
    }

    /// Применяет атрибут от указанной позиции до текущего конца текста.
    fn attribute(&self, mut attribute: pango::Attribute, start: i32) {
        attribute.set_start_index(start as u32);
        attribute.set_end_index(self.index() as u32);
        self.attributes.insert(attribute);
    }
}

/// Измеряет и формирует текстовые строки и формулы для контекста Cairo.
pub struct Typesetter<'a> {
    pub context: &'a Context,
    pub document: &'a Document,
    pub pages: &'a BTreeMap<String, usize>,
}

impl Typesetter<'_> {
    /// Переносит текст на заданной ширине и строит модель измеренного абзаца.
    ///
    /// После получения диапазона строки формулы переводятся в горизонтальные
    /// координаты, диапазоны ссылок обрезаются по границам строки, а сноски
    /// привязываются к строке с их номером. Строки перед явным переносом
    /// при выключке по ширине берутся из параллельной раскладки без выключки.
    pub fn layout(&self, input: Text<'_>, style: &Style, width: f64) -> Result<Paragraph> {
        let layout = self.basic(&input.text, style, style.size_pt);
        layout.set_attributes(Some(&input.attributes));
        layout.set_width(units(width));
        layout.set_indent(units(pt(style.first_line_mm)));
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_alignment(match style.align {
            Align::Left | Align::Justify => pango::Alignment::Left,
            Align::Center => pango::Alignment::Center,
            Align::Right => pango::Alignment::Right,
        });
        layout.set_justify(style.align == Align::Justify);

        // Pango сохраняет отступ только у первой строки абзаца с U+2028,
        // но растягивает строку перед этим символом при выключке по ширине.
        // Для таких строк берём те же переносы из раскладки без выключки.
        let ragged_layout = (style.align == Align::Justify && input.text.contains(LINE_SEPARATOR))
            .then(|| {
                let ragged = layout.copy();
                ragged.set_justify(false);
                ragged
            });
        let mut ragged_iter = ragged_layout.as_ref().map(pango::Layout::iter);
        let mut lines = Vec::new();
        let mut iter = layout.iter();
        loop {
            let item = iter
                .line_readonly()
                .expect("Pango возвращает строку для любого текста");
            let start = item.start_index();
            let end = start + item.length();
            let (item, logical, baseline, line_layout) =
                match ragged_layout.as_ref().zip(ragged_iter.as_mut()) {
                    Some((ragged_layout, ragged))
                        if input.text[start as usize..end as usize].ends_with(LINE_SEPARATOR)
                            || input.text[end as usize..].starts_with(LINE_SEPARATOR) =>
                    {
                        (
                            ragged.line_readonly().expect("строка без выключки"),
                            ragged.line_extents().1,
                            ragged.baseline(),
                            ragged_layout,
                        )
                    }
                    _ => (item, iter.line_extents().1, iter.baseline(), &layout),
                };
            let range = start..end;
            let height = points(logical.height());
            let line_height = height * style.line_spacing.max(1.0);
            let line = Line {
                height: line_height,
                baseline: points(baseline - logical.y()) + (line_height - height) / 2.0,
                offset: points(logical.x()),
                width: points(logical.width()),
                formulas: input
                    .math
                    .iter()
                    .filter(|(index, _)| range.contains(index))
                    .map(|(index, math)| (points(item.index_to_x(*index, false)), math.clone()))
                    .collect(),
                links: input
                    .links
                    .iter()
                    .filter_map(|(link, name)| {
                        let start = link.start.max(start);
                        let end = link.end.min(end);
                        (start < end).then(|| (item.x_ranges(start, end), name.clone()))
                    })
                    .collect(),
                notes: input
                    .notes
                    .iter()
                    .filter(|(index, _, _)| range.contains(index))
                    .map(|(_, number, note)| self.note(*number, note, width))
                    .collect::<Result<_>>()?,
                item,
                _layout: line_layout.clone(),
            };
            lines.push(line);
            if !iter.next_line() {
                break;
            }
            if let Some(ragged) = &mut ragged_iter {
                ragged.next_line();
            }
        }
        Ok(Paragraph {
            lines,
            before: style.before_pt,
            after: style.after_pt,
        })
    }

    /// Преобразует дерево встроенных узлов в текст и атрибуты Pango.
    ///
    /// Формулы резервируют прямоугольник подстановочным символом. Ссылки
    /// и цитаты записываются с видимым значением, а у номера сноски
    /// сохраняется ссылка на её текст для последующей вёрстки.
    pub fn inline<'a>(&self, text: &mut Text<'a>, nodes: &'a [Inline], style: &Style, width: f64) {
        for node in nodes {
            let start = text.index();
            match node {
                Inline::Text(value) => text.push(value),
                // Pango начинает новую строку внутри того же абзаца,
                // поэтому отступ первой строки не повторяется.
                Inline::LineBreak => text.push(LINE_SEPARATOR),
                Inline::Bold(children) => {
                    self.inline(
                        text,
                        children,
                        &Style {
                            bold: true,
                            ..style.clone()
                        },
                        width,
                    );
                    text.attribute(
                        pango::AttrInt::new_weight(pango::Weight::Bold).into(),
                        start,
                    );
                }
                Inline::Italic(children) => {
                    self.inline(
                        text,
                        children,
                        &Style {
                            italic: true,
                            ..style.clone()
                        },
                        width,
                    );
                    text.attribute(
                        pango::AttrInt::new_style(pango::Style::Italic).into(),
                        start,
                    );
                }
                Inline::Reference(key) => {
                    let target = &self.document.references[key];
                    text.link(&target.value, target.bookmark());
                }
                Inline::PageReference(key) => {
                    let target = &self.document.references[key];
                    let value = self
                        .pages
                        .get(&target.bookmark())
                        .map(usize::to_string)
                        .unwrap_or_else(|| "?".to_owned());
                    text.link(&value, target.bookmark());
                }
                Inline::AutoReference(key) => {
                    let target = &self.document.references[key];
                    text.link(&target.autoref_text(), target.bookmark());
                }
                Inline::Cite { keys, pages } => {
                    text.push("[");
                    for (index, part) in self.document.citation_parts(keys).iter().enumerate() {
                        if index > 0 {
                            text.push(", ");
                        }
                        text.link(&part.text, format!("Source{}", part.number));
                    }
                    if let Some(pages) = pages {
                        text.push(", с. ");
                        text.push(pages);
                    }
                    text.push("]");
                }
                Inline::Footnote(content, number) => {
                    text.push(&number.to_string());
                    text.attribute(
                        pango::AttrInt::new_rise(units(style.size_pt * 0.32)).into(),
                        start,
                    );
                    text.attribute(
                        pango::AttrSize::new_size_absolute(units(style.size_pt * 0.68)).into(),
                        start,
                    );
                    text.notes.push((start, *number, content));
                }
                Inline::Math(math) => {
                    let mut formula = self.formula(math, style);
                    formula.fit(width);
                    // Прямоугольник резервирует место для формулы при переносе и выравнивании строки.
                    let extent = pango::Rectangle::new(
                        0,
                        units(-formula.ascent()),
                        units(formula.width()),
                        units(formula.height()),
                    );
                    text.push("\u{fffc}");
                    text.attribute(pango::AttrShape::new(&extent, &extent).into(), start);
                    text.math.push((start, formula));
                }
            }
        }
    }

    /// Измеряет текст сноски с выведенным перед ним номером.
    fn note(&self, number: usize, note: &[Inline], width: f64) -> Result<Paragraph> {
        let style = &self.document.styles.footnote;
        let mut text = Text::plain(&format!("{number} "));
        self.inline(&mut text, note, style, width);
        self.layout(text, style, width)
    }

    /// Создаёт раскладку Pango с текстом и выбранной гарнитурой.
    fn basic(&self, text: &str, style: &Style, size: f64) -> pango::Layout {
        let layout = functions::create_layout(self.context);
        let mut font = pango::FontDescription::new();
        font.set_family(&style.font);
        font.set_absolute_size(f64::from(units(size)));
        if style.bold {
            font.set_weight(pango::Weight::Bold);
        }
        if style.italic {
            font.set_style(pango::Style::Italic);
        }
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        layout
    }

    /// Строит геометрию формулы с математической гарнитурой проекта.
    pub fn formula(&self, math: &Math, style: &Style) -> Formula {
        let style = Style {
            font: self.document.styles.math_font.clone(),
            ..style.clone()
        };
        let root = self.math_box(math, &style, style.size_pt);
        Formula { root, scale: 1.0 }
    }

    /// Измеряет математический текст относительно его базовой линии.
    fn glyph(&self, text: &str, style: &Style, size: f64) -> MathBox {
        let layout = self.basic(text, style, size);
        let (_, logical) = layout.extents();
        let baseline = points(layout.baseline());
        MathBox {
            width: points(logical.width()),
            ascent: baseline,
            descent: points(logical.height()) - baseline,
            content: vec![MathItem::Glyph(layout, -baseline)],
        }
    }

    /// Рекурсивно собирает прямоугольники формулы относительно базовой линии.
    ///
    /// Элементы ряда располагаются последовательно. Числитель и знаменатель
    /// центрируются вокруг линии дроби, а индексы ставятся справа от основания
    /// уменьшенным кеглем. Для корня отдельно рисуется верхняя черта.
    fn math_box(&self, node: &Math, style: &Style, size: f64) -> MathBox {
        match node {
            Math::Text(text) => {
                let text = if matches!(text.as_str(), "+" | "−" | "=" | "×" | "≤" | "≥" | "≈")
                {
                    format!("\u{2009}{text}\u{2009}")
                } else {
                    text.to_owned()
                };
                self.glyph(&text, style, size)
            }
            Math::Row(items) => {
                let mut row = MathBox::default();
                for item in items {
                    let child = self.math_box(item, style, size);
                    row.add(child, row.width, 0.0);
                }
                row
            }
            Math::Fraction(top, bottom) => {
                let top = self.math_box(top, style, size * 0.82);
                let bottom = self.math_box(bottom, style, size * 0.82);
                let width = top.width.max(bottom.width) + size * 0.28;
                let axis = -size * 0.25;
                let gap = size * 0.13;
                let mut row = MathBox {
                    width,
                    ..MathBox::default()
                };
                let (top_x, top_y) = ((width - top.width) / 2.0, axis - gap - top.descent);
                let (bottom_x, bottom_y) =
                    ((width - bottom.width) / 2.0, axis + gap + bottom.ascent);
                row.add(top, top_x, top_y);
                row.add(bottom, bottom_x, bottom_y);
                row.content
                    .push(MathItem::Rule(0.0, axis, width, size * 0.052));
                row
            }
            Math::Radical(body) => {
                let body = self.math_box(body, style, size);
                let gap = size * 0.08;
                let axis = -body.ascent - gap;
                let mut root =
                    self.glyph("√", style, size.max((body.ascent + body.descent) * 0.82));
                let start = root.width;
                let width = body.width + gap;
                root.add(body, start + gap, 0.0);
                root.ascent = root.ascent.max(-axis);
                root.content
                    .push(MathItem::Rule(start, axis, width, size * 0.052));
                root
            }
            Math::Script { base, sub, sup } => {
                let mut base = self.math_box(base, style, size);
                let x = base.width;
                let superscript = -base.ascent * 0.58;
                if let Some(sub) = sub {
                    let index = self.math_box(sub, style, size * 0.67);
                    let y = base.descent + index.ascent * 0.30;
                    base.add(index, x, y);
                }
                if let Some(sup) = sup {
                    let exponent = self.math_box(sup, style, size * 0.67);
                    base.add(exponent, x, superscript);
                }
                base
            }
            Math::Matrix { kind, rows } => self.matrix_box(*kind, rows, style, size),
            Math::Delimiter {
                left,
                right,
                body,
                auto,
            } => {
                let body = self.math_box(body, style, size);
                self.delimited_box(
                    left.as_deref(),
                    right.as_deref(),
                    body,
                    style,
                    size,
                    *auto,
                )
            }
        }
    }

    /// Собирает многострочную матрицу, `cases` или `align` с выравниванием
    /// столбцов и при необходимости обрамляет её разделителями.
    fn matrix_box(
        &self,
        kind: MatrixKind,
        rows: &[Vec<Math>],
        style: &Style,
        size: f64,
    ) -> MathBox {
        let cell_boxes = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| self.math_box(cell, style, size))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let columns = cell_boxes.iter().map(Vec::len).max().unwrap_or(0);
        let mut column_widths = vec![0.0_f64; columns];
        for row in &cell_boxes {
            for (index, cell) in row.iter().enumerate() {
                column_widths[index] = column_widths[index].max(cell.width);
            }
        }
        let column_gap = size * 0.5;
        let row_gap = size * 0.3;
        let row_metrics = cell_boxes
            .iter()
            .map(|row| {
                (
                    row.iter()
                        .map(|cell| cell.ascent)
                        .fold(0.0, f64::max),
                    row.iter()
                        .map(|cell| cell.descent)
                        .fold(0.0, f64::max),
                )
            })
            .collect::<Vec<_>>();
        let total_height = row_metrics
            .iter()
            .map(|(ascent, descent)| ascent + descent)
            .sum::<f64>()
            + row_gap * rows.len().saturating_sub(1) as f64;
        let total_width = column_widths.iter().sum::<f64>()
            + column_gap * columns.saturating_sub(1) as f64;
        let mut top = -total_height / 2.0;
        let mut result = MathBox::default();
        for (row_index, row) in cell_boxes.iter().enumerate() {
            let (ascent, descent) = row_metrics[row_index];
            let baseline = top + ascent;
            let mut x = 0.0;
            for (column, &column_width) in column_widths.iter().enumerate() {
                if let Some(cell) = row.get(column) {
                    let offset = match kind {
                        MatrixKind::Cases => 0.0,
                        MatrixKind::Align | MatrixKind::Aligned if column % 2 == 0 => {
                            column_width - cell.width
                        }
                        MatrixKind::Align | MatrixKind::Aligned => 0.0,
                        _ => (column_width - cell.width) / 2.0,
                    };
                    result.add(cell.clone(), x + offset, baseline);
                }
                x += column_width + column_gap;
            }
            result.width = result.width.max(total_width);
            top += ascent + descent + row_gap;
        }
        let (left, right) = kind.delimiters();
        if left.is_some() || right.is_some() {
            self.delimited_box(left, right, result, style, size, true)
        } else {
            result
        }
    }

    /// Обрамляет готовый математический блок парными ограничителями.
    ///
    /// При автомасштабе размер глифа подбирается по высоте содержимого,
    /// поэтому скобки растут вместе с дробями и матрицами. Без автомасштаба
    /// используется обычный кегль формулы.
    fn delimited_box(
        &self,
        left: Option<&str>,
        right: Option<&str>,
        body: MathBox,
        style: &Style,
        size: f64,
        auto: bool,
    ) -> MathBox {
        if left.is_none() && right.is_none() {
            return body;
        }
        let content_height = (body.ascent + body.descent).max(size);
        let delimiter_size = if auto {
            (content_height * 0.95).max(size)
        } else {
            size
        };
        let gap = size * 0.08;
        let body_width = body.width;
        let body_middle = (body.descent - body.ascent) / 2.0;
        let mut result = MathBox::default();
        let mut x = 0.0;
        if let Some(symbol) = left {
            let glyph = self.glyph(symbol, style, delimiter_size);
            let glyph_middle = (glyph.descent - glyph.ascent) / 2.0;
            let width = glyph.width;
            result.add(glyph, x, body_middle - glyph_middle);
            x += width + gap;
        }
        result.add(body, x, 0.0);
        if let Some(symbol) = right {
            let glyph = self.glyph(symbol, style, delimiter_size);
            let glyph_middle = (glyph.descent - glyph.ascent) / 2.0;
            result.add(glyph, x + body_width + gap, body_middle - glyph_middle);
        }
        result
    }
}

/// Измеренная формула с единым коэффициентом масштабирования.
#[derive(Clone)]
pub struct Formula {
    root: MathBox,
    scale: f64,
}

impl Formula {
    /// Уменьшает формулу до заданной ширины, когда это нужно.
    pub fn fit(&mut self, width: f64) {
        self.scale = (width / self.root.width).min(1.0);
    }

    /// Возвращает ширину после масштабирования.
    pub fn width(&self) -> f64 {
        self.root.width * self.scale
    }

    /// Возвращает суммарную высоту выше и ниже базовой линии.
    pub fn height(&self) -> f64 {
        (self.root.ascent + self.root.descent) * self.scale
    }

    /// Возвращает высоту над базовой линией после масштабирования.
    pub fn ascent(&self) -> f64 {
        self.root.ascent * self.scale
    }

    /// Рисует формулу с заданными начальной координатой и базовой линией.
    pub fn draw(&self, context: &Context, x: f64, baseline: f64) -> Result<()> {
        context.save()?;
        context.translate(x, baseline);
        context.scale(self.scale, self.scale);
        let result = self.root.draw(context, 0.0, 0.0);
        context.restore()?;
        result
    }
}

/// Прямоугольник математического узла с размерами относительно базовой линии.
#[derive(Clone, Default)]
struct MathBox {
    width: f64,
    ascent: f64,
    descent: f64,
    content: Vec<MathItem>,
}

impl MathBox {
    /// Размещает дочерний узел и обновляет границы родительского.
    ///
    /// Положительное смещение по вертикали опускает базовую линию потомка.
    fn add(&mut self, child: Self, x: f64, y: f64) {
        self.width = self.width.max(x + child.width);
        self.ascent = self.ascent.max(child.ascent - y);
        self.descent = self.descent.max(child.descent + y);
        self.content.push(MathItem::Child(child, x, y));
    }

    /// Рисует глифы, линии и дочерние узлы относительно общей точки.
    fn draw(&self, context: &Context, x: f64, baseline: f64) -> Result<()> {
        for item in &self.content {
            match item {
                MathItem::Glyph(layout, offset) => {
                    context.move_to(x, baseline + offset);
                    functions::show_layout(context, layout);
                }
                MathItem::Rule(left, offset, width, thickness) => {
                    context.rectangle(x + left, baseline + offset, *width, *thickness);
                    context.fill()?;
                }
                MathItem::Child(child, dx, dy) => child.draw(context, x + dx, baseline + dy)?,
            }
        }
        Ok(())
    }
}

/// Глиф, горизонтальная черта или вложенный прямоугольник формулы.
#[derive(Clone)]
enum MathItem {
    Glyph(pango::Layout, f64),
    Rule(f64, f64, f64, f64),
    Child(MathBox, f64, f64),
}

/// Измеренный абзац с межабзацными интервалами.
#[derive(Clone)]
pub struct Paragraph {
    pub lines: Vec<Line>,
    pub before: f64,
    pub after: f64,
}

impl Paragraph {
    /// Возвращает высоту строк вместе с интервалами до и после абзаца.
    pub fn height(&self) -> f64 {
        self.before + self.lines.iter().map(|line| line.height).sum::<f64>() + self.after
    }
}

/// Измеренная строка с расположением формул, ссылками и сносками.
///
/// Исходная раскладка хранится вместе со строкой, поскольку строка Pango
/// ссылается на данные этой раскладки.
#[derive(Clone)]
pub struct Line {
    pub height: f64,
    pub baseline: f64,
    offset: f64,
    width: f64,
    formulas: Vec<(f64, Formula)>,
    links: Vec<(Vec<i32>, String)>,
    pub notes: Vec<Paragraph>,
    item: pango::LayoutLine,
    _layout: pango::Layout,
}

impl Line {
    /// Возвращает левую границу текста относительно области строки.
    pub fn left_edge(&self) -> f64 {
        self.offset
    }

    /// Возвращает правую границу текста относительно области строки.
    pub fn right_edge(&self) -> f64 {
        self.offset + self.width
    }

    /// Рисует текст и формулы на общей базовой линии и добавляет области ссылок.
    ///
    /// Ссылка, разбитая на визуальные диапазоны Pango, получает отдельный
    /// прямоугольник на каждый диапазон.
    pub fn draw(&self, cr: &Context, left: f64, top: f64) -> Result<()> {
        let x = left + self.offset;
        let baseline = top + self.baseline;
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.move_to(x, baseline);
        functions::show_layout_line(cr, &self.item);
        for (offset, formula) in &self.formulas {
            formula.draw(cr, x + offset, baseline)?;
        }
        for (ranges, destination) in &self.links {
            for [from, to] in ranges.as_chunks::<2>().0 {
                link(
                    cr,
                    destination,
                    left + points(*from),
                    top,
                    points(to - from),
                    self.height,
                );
            }
        }
        Ok(())
    }
}

/// Добавляет прямоугольную область ссылки на именованную цель PDF.
pub fn link(cr: &Context, destination: &str, x: f64, y: f64, width: f64, height: f64) {
    if width > 0.0 {
        cr.tag_begin(
            "Link",
            &format!("dest='{destination}' rect=[{x} {y} {width} {height}]"),
        );
        cr.tag_end("Link");
    }
}
