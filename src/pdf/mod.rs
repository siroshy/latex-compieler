//! Разбиение документа на страницы и отрисовка рассчитанного PDF.
//!
//! При вёрстке каждый элемент получает координаты, а каждая цель ссылки
//! получает страницу. После завершения вёрстки Cairo рисует сохранённые
//! элементы и может сразу поставить итоговые номера страниц в оглавлении.
//! Размеры и координаты в модуле заданы в типографских пунктах.

mod lists;
mod text;

use crate::Result;
use crate::code::Token;
use crate::config::{Align, Style, pt};
use crate::markup::{Cell, FloatKind, Inline, table_cell_positions};
use crate::math::{Math, MatrixKind};
use crate::model::{
    BIBLIOGRAPHY_TITLE, BlockKind, Document, Heading, Target, TargetKind, list_entry_text,
    list_of_title,
};
use crate::title_page::{TitlePageBlock, TitlePageRow, TitlePageSignature};
use cairo::{Context, Format, ImageSurface, PdfMetadata, PdfOutline, PdfSurface};
use image::DynamicImage;
use std::collections::BTreeMap;
use text::{Formula, Line, Paragraph, Text, Typesetter, link};

/// Дополнительное место между основным текстом и блоком сносок.
const NOTES_GAP: f64 = 10.0;

/// Формирует PDF в памяти и возвращает байты после завершения потока Cairo.
pub fn render(document: &Document) -> Result<Vec<u8>> {
    let (width, height) = document.project.page.format.dimensions_mm();
    let surface = PdfSurface::for_stream(pt(width), pt(height), Vec::<u8>::new())?;
    surface.set_metadata(PdfMetadata::Title, &document.project.title)?;
    let metadata = &document.project.metadata;
    if let Some(author) = &metadata.author {
        surface.set_metadata(PdfMetadata::Author, author)?;
    }
    if let Some(subject) = &metadata.subject {
        surface.set_metadata(PdfMetadata::Subject, subject)?;
    }
    if let Some(keywords) = &metadata.keywords {
        surface.set_metadata(PdfMetadata::Keywords, keywords)?;
    }
    if let Some(date) = &metadata.date {
        let date = date.pdf();
        surface.set_metadata(PdfMetadata::CreateDate, &date)?;
        surface.set_metadata(PdfMetadata::ModDate, &date)?;
    }
    let context = Context::new(&surface)?;
    let page_map = stable_page_map(document, &context)?;
    let mut layout = Layout::new(document, &context, &page_map);
    layout.assemble()?;
    layout.draw(&surface)?;
    drop(layout);
    drop(context);
    let stream = surface
        .finish_output_stream()
        .map_err(|error| error.error)?;
    stream
        .downcast::<Vec<u8>>()
        .map(|bytes| *bytes)
        .map_err(|_| "не удалось получить PDF".into())
}

/// Вычисляет номера страниц закладок по вёрстке PDF.
///
/// Возвращает соответствие имени закладки (`TargetN`, `Bibliography`) и
/// номера страницы, начиная с единицы. Экспортёр DOCX использует эти номера
/// как сохранённый результат поля оглавления до его обновления в редакторе.
pub fn page_numbers(document: &Document) -> Result<BTreeMap<String, usize>> {
    let (width, height) = document.project.page.format.dimensions_mm();
    let surface = PdfSurface::for_stream(pt(width), pt(height), Vec::<u8>::new())?;
    let context = Context::new(&surface)?;
    stable_page_map(document, &context)
}

/// Повторяет вёрстку до стабилизации номеров страниц для `\pageref`.
///
/// Первый проход использует пустую карту и резервирует место под номер
/// знаком вопроса; следующие проходы подставляют реальные номера, пока
/// разбиение на страницы и сами цели ссылок не перестанут меняться.
fn stable_page_map(
    document: &Document,
    context: &Context,
) -> Result<BTreeMap<String, usize>> {
    let mut page_map = BTreeMap::new();
    for _ in 0..8 {
        let mut trial = Layout::new(document, context, &page_map);
        trial.assemble()?;
        let next = trial.page_number_map()?;
        drop(trial);
        if next == page_map {
            return Ok(page_map);
        }
        page_map = next;
    }
    Ok(page_map)
}

/// Назначение страницы для выбора стиля нумерации.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PageRole {
    Title,
    Contents,
    Main,
}

/// Геометрия одной страницы, сохраняемая вместе с её объектами.
#[derive(Clone)]
struct PageGeometry {
    left: f64,
    width: f64,
    top: f64,
    bottom: f64,
    page_width: f64,
    page_height: f64,
}

/// Отображаемый номер страницы и его числовое значение для оглавления.
struct PageNumber {
    label: Option<String>,
    number: usize,
}

/// Вычисляет геометрию текста для портретной или альбомной страницы.
fn page_geometry(page: &crate::config::Page, landscape: bool) -> PageGeometry {
    let (mut width_mm, mut height_mm) = page.format.dimensions_mm();
    if landscape {
        std::mem::swap(&mut width_mm, &mut height_mm);
    }
    let margins = &page.margins_mm;
    PageGeometry {
        left: pt(margins.left),
        width: pt(width_mm - margins.left - margins.right),
        top: pt(margins.top),
        bottom: pt(height_mm - margins.bottom),
        page_width: pt(width_mm),
        page_height: pt(height_mm),
    }
}

/// Переводит номер страницы в прописную римскую запись.
fn roman_number(value: usize) -> String {
    const NUMERALS: &[(usize, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut value = value;
    let mut result = String::new();
    for &(amount, symbol) in NUMERALS {
        while value >= amount {
            result.push_str(symbol);
            value -= amount;
        }
    }
    if result.is_empty() {
        "0".to_owned()
    } else {
        result
    }
}

/// Состояние вёрстки с геометрией страницы и номерами страниц для целей ссылок.
struct Layout<'a> {
    text: Typesetter<'a>,
    pages: Vec<Page>,
    destinations: BTreeMap<String, usize>,
    left: f64,
    width: f64,
    top: f64,
    bottom: f64,
    page_width: f64,
    page_height: f64,
    landscape: bool,
    role: PageRole,
}

/// План одной страницы с текущей вертикальной позицией и накопленными сносками.
///
/// Позиция основного текста растёт сверху вниз. Место для сносок резервируется
/// от нижней границы, а сами сноски рисуются после объектов страницы.
struct Page {
    y: f64,
    objects: Vec<Draw>,
    notes: Vec<Paragraph>,
    note_height: f64,
    role: PageRole,
    geometry: PageGeometry,
}

/// Элемент итоговой отрисовки или отложенная подстановка номера в оглавление.
enum Draw {
    Line(Line, f64, f64),
    Formula(Formula, f64, f64),
    Image(ImageSurface, f64, f64, f64, f64),
    Border(f64, f64, f64, f64),
    Rule(f64, f64, f64, f64),
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        fill: Option<(f64, f64, f64)>,
        stroke: Option<(f64, f64, f64)>,
        stroke_width: f64,
    },
    Destination(String, f64),
    ContentsPage {
        destination: String,
        y: f64,
        leader_left: f64,
    },
}

/// Измеренные строки блока кода: номер, содержимое и полная высота строки.
struct CodeLine {
    number: Option<Paragraph>,
    content: Paragraph,
    height: f64,
}

/// Измеренная ячейка таблицы с координатами объединения.
struct PreparedTableCell {
    row: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
    paragraph: Paragraph,
}

impl Page {
    /// Создаёт пустую страницу с курсором на верхней границе текста.
    fn new(geometry: PageGeometry, role: PageRole) -> Self {
        Self {
            y: geometry.top,
            objects: Vec::new(),
            notes: Vec::new(),
            note_height: 0.0,
            role,
            geometry,
        }
    }
}

impl<'a> Layout<'a> {
    /// Переводит геометрию из манифеста в пункты и создаёт первую страницу.
    fn new(
        document: &'a Document,
        context: &'a Context,
        page_map: &'a BTreeMap<String, usize>,
    ) -> Self {
        let geometry = page_geometry(&document.project.page, false);
        Self {
            text: Typesetter {
                context,
                document,
                pages: page_map,
            },
            pages: vec![Page::new(geometry.clone(), PageRole::Main)],
            destinations: BTreeMap::new(),
            left: geometry.left,
            width: geometry.width,
            top: geometry.top,
            bottom: geometry.bottom,
            page_width: geometry.page_width,
            page_height: geometry.page_height,
            landscape: false,
            role: PageRole::Main,
        }
    }

    /// Возвращает геометрию текущего раздела для новой страницы.
    fn current_geometry(&self) -> PageGeometry {
        PageGeometry {
            left: self.left,
            width: self.width,
            top: self.top,
            bottom: self.bottom,
            page_width: self.page_width,
            page_height: self.page_height,
        }
    }

    /// Назначает роль текущей страницы и открывает следующую при необходимости.
    fn start_page(&mut self, role: PageRole) {
        self.role = role;
        let geometry = self.current_geometry();
        if !self.page().objects.is_empty() || !self.page().notes.is_empty() {
            self.pages.push(Page::new(geometry, role));
        } else if let Some(page) = self.pages.last_mut() {
            page.role = role;
            page.geometry = geometry;
            page.y = self.top;
        }
    }

    /// Меняет ориентацию раздела и пересчитывает геометрию текста.
    ///
    /// Смена ориентации начинается с новой страницы, а параметры поверхности
    /// PDF обновляются перед отрисовкой каждой страницы.
    fn section(&mut self, landscape: bool) {
        if self.landscape == landscape {
            return;
        }
        self.landscape = landscape;
        let geometry = page_geometry(&self.text.document.project.page, landscape);
        if !self.page().objects.is_empty() || !self.page().notes.is_empty() {
            self.pages.push(Page::new(geometry.clone(), self.role));
        } else if let Some(page) = self.pages.last_mut() {
            page.geometry = geometry.clone();
            page.y = geometry.top;
        }
        self.left = geometry.left;
        self.width = geometry.width;
        self.top = geometry.top;
        self.bottom = geometry.bottom;
        self.page_width = geometry.page_width;
        self.page_height = geometry.page_height;
    }

    /// Вёрстает титульную страницу, оглавление, тело и автоматическую библиографию.
    ///
    /// Номера страниц оглавления остаются отложенными до вызова [Self::draw].
    /// Ошибка размещения основного блока привязывается к его исходнику.
    fn assemble(&mut self) -> Result<()> {
        let doc = self.text.document;
        let headings: Vec<_> = doc
            .headings()
            .filter(|h| h.level <= doc.project.contents.depth)
            .collect();
        let has_contents = doc.project.contents.enabled
            && (!headings.is_empty() || doc.has_automatic_bibliography());
        if doc.project.has_title_page() {
            self.start_page(PageRole::Title);
            self.title_page()?;
            self.start_page(if has_contents {
                PageRole::Contents
            } else {
                PageRole::Main
            });
        } else {
            self.start_page(if has_contents {
                PageRole::Contents
            } else {
                PageRole::Main
            });
        }
        if has_contents {
            self.contents(&headings)?;
            self.start_page(PageRole::Main);
        }
        for block in &doc.blocks {
            self.block(&block.kind)
                .map_err(|error| format!("{}:{}: {error}", block.origin.display(), block.line))?;
        }
        if doc.has_automatic_bibliography() {
            self.new_page();
            let paragraph = self.text.layout(
                Text::plain(BIBLIOGRAPHY_TITLE),
                &doc.styles.structural_heading,
                self.width,
            )?;
            self.paragraph(paragraph, Some("Bibliography".into()), 0.0)?;
            self.bibliography_entries()?;
        }
        if self.pages.len() > 1 && self.page().objects.is_empty() {
            self.pages.pop();
        }
        Ok(())
    }

    /// Размещает библиографические записи с отдельной целью для каждой цитаты.
    fn bibliography_entries(&mut self) -> Result<()> {
        let doc = self.text.document;
        for entry in &doc.bibliography {
            let body = Text::plain(&format!("{} {}", entry.number, entry.description));
            let paragraph = self
                .text
                .layout(body, &doc.styles.bibliography, self.width)?;
            self.paragraph(paragraph, Some(format!("Source{}", entry.number)), 0.0)?;
        }
        Ok(())
    }

    /// Размещает титульную страницу из блоков `title_page.yaml`.
    ///
    /// Пустой список блоков сохраняет прежнее поведение: вверху листа
    /// выводится поле `title` стилем структурного заголовка. Остальные блоки
    /// образуют дерево: строка сужает доступную область для колонок, а
    /// подпись и гриф утверждения строятся поверх той же геометрии.
    fn title_page(&mut self) -> Result<()> {
        let doc = self.text.document;
        if doc.project.title_page.blocks.is_empty() {
            let paragraph = self.text.layout(
                Text::plain(&doc.project.title),
                &doc.styles.structural_heading,
                self.width,
            )?;
            self.paragraph(paragraph, None, 0.0)?;
            return Ok(());
        }
        let blocks = doc.project.title_page.blocks.clone();
        self.title_blocks(&blocks)
    }

    /// Выводит последовательность блоков титульной страницы без переходов страниц.
    fn title_blocks(&mut self, blocks: &[TitlePageBlock]) -> Result<()> {
        for block in blocks {
            self.title_block(block)?;
        }
        Ok(())
    }

    /// Размещает один блок титульника в текущей доступной области.
    fn title_block(&mut self, block: &TitlePageBlock) -> Result<()> {
        match block {
            TitlePageBlock::Spacer { mm } => {
                let height = pt(*mm);
                if self.page().y + height > self.bottom + 0.001 {
                    return Err("блоки титульной страницы не помещаются на лист".into());
                }
                self.page_mut().y += height;
                Ok(())
            }
            TitlePageBlock::Text { style, text } => {
                let style = &self.text.document.styles.named[style];
                let paragraph = self.text.layout(Text::multiline(text), style, self.width)?;
                if self.page().y + paragraph.height() > self.bottom + 0.001 {
                    return Err("блоки титульной страницы не помещаются на лист".into());
                }
                self.paragraph(paragraph, None, 0.0)
            }
            TitlePageBlock::Rule {
                width_mm,
                thickness_mm,
                align,
            } => self.title_rule(*width_mm, *thickness_mm, *align),
            TitlePageBlock::Row(row) => self.title_row(row),
            TitlePageBlock::Signature(signature) => self.title_signature(signature),
        }
    }

    /// Рисует горизонтальную линию в текущей доступной ширине.
    fn title_rule(&mut self, width_mm: Option<f64>, thickness_mm: f64, align: Align) -> Result<()> {
        let width = width_mm.map_or(self.width, pt);
        if width > self.width + 0.001 {
            return Err("линия титульной страницы шире доступной области".into());
        }
        let offset = match align {
            Align::Center => (self.width - width) / 2.0,
            Align::Right => self.width - width,
            Align::Left | Align::Justify => 0.0,
        };
        let thickness = pt(thickness_mm);
        if self.page().y + thickness > self.bottom + 0.001 {
            return Err("блоки титульной страницы не помещаются на лист".into());
        }
        let x = self.left + offset;
        let y = self.page().y;
        self.page_mut()
            .objects
            .push(Draw::Rule(x, y, width, thickness));
        self.page_mut().y += thickness;
        Ok(())
    }

    /// Раскладывает вложенные блоки строки по колонкам на общем уровне.
    ///
    /// Каждая колонка временно получает собственную левую границу и ширину,
    /// а после обхода строка занимает высоту самой высокой колонки.
    fn title_row(&mut self, row: &TitlePageRow) -> Result<()> {
        let total = row.width_mm.map_or(self.width, pt);
        if total > self.width + 0.001 {
            return Err("строка титульной страницы шире доступной области".into());
        }
        let gap = pt(row.gap_mm);
        let count = row.columns.len();
        let available = total - gap * (count.saturating_sub(1)) as f64;
        if available <= 0.0 {
            return Err("промежутки строки титульной страницы не оставляют места колонкам".into());
        }
        let weight_sum: f64 = row.columns.iter().map(|column| column.width).sum();
        let widths = row
            .columns
            .iter()
            .map(|column| available * column.width / weight_sum)
            .collect::<Vec<_>>();
        let offset = match row.align {
            Align::Center => (self.width - total) / 2.0,
            Align::Right => self.width - total,
            Align::Left | Align::Justify => 0.0,
        };
        let base_left = self.left + offset;
        let start_y = self.page().y;
        let old_left = self.left;
        let old_width = self.width;
        let mut bottom_y = start_y;
        let mut x = 0.0;
        for (column, column_width) in row.columns.iter().zip(&widths) {
            self.left = base_left + x;
            self.width = *column_width;
            self.page_mut().y = start_y;
            if let Err(error) = self.title_blocks(&column.blocks) {
                self.left = old_left;
                self.width = old_width;
                return Err(error);
            }
            bottom_y = bottom_y.max(self.page().y);
            x += column_width + gap;
        }
        self.left = old_left;
        self.width = old_width;
        self.page_mut().y = bottom_y;
        Ok(())
    }

    /// Размещает строку подписи с линией и необязательной датой под ней.
    ///
    /// Межстрочные и межабзацные интервалы именованного стиля применяются
    /// к блоку целиком, чтобы части подписи оставались на одной базовой линии.
    fn title_signature(&mut self, signature: &TitlePageSignature) -> Result<()> {
        let style = &self.text.document.styles.named[&signature.style];
        let before = style.before_pt;
        let after = style.after_pt;
        let mut inner_style = style.clone();
        inner_style.before_pt = 0.0;
        inner_style.after_pt = 0.0;
        let gap = pt(signature.gap_mm);
        let count = signature.widths.len();
        let available = self.width - gap * (count.saturating_sub(1)) as f64;
        if available <= 0.0 {
            return Err("промежутки блока подписи не оставляют места колонкам".into());
        }
        let weight_sum: f64 = signature.widths.iter().sum();
        let widths = signature
            .widths
            .iter()
            .map(|weight| available * weight / weight_sum)
            .collect::<Vec<_>>();
        let mut xs = Vec::with_capacity(count);
        let mut x = self.left;
        for width in &widths {
            xs.push(x);
            x += width + gap;
        }
        let signature_index = usize::from(signature.role.is_some());
        let name_index = signature_index + 1;
        let role = signature
            .role
            .as_ref()
            .map(|text| {
                self.text
                    .layout(Text::multiline(text), &inner_style, widths[0])
            })
            .transpose()?;
        let name = self.text.layout(
            Text::multiline(&signature.name),
            &inner_style,
            widths[name_index],
        )?;
        // Дата занимает ширину линии подписи и колонки фамилии: так
        // стандартная строка «___» _________ 20__ г. не дробится на части.
        let date_width = widths[signature_index] + gap + widths[name_index];
        let date = signature
            .date
            .as_ref()
            .map(|text| {
                self.text
                    .layout(Text::multiline(text), &inner_style, date_width)
            })
            .transpose()?;
        let nominal = self
            .text
            .layout(Text::plain(" "), &inner_style, widths[signature_index])?;
        let row_height = role
            .as_ref()
            .map_or(0.0, Paragraph::height)
            .max(name.height())
            .max(nominal.height());
        let date_height = date.as_ref().map_or(0.0, Paragraph::height);
        let start_y = self.page().y + before;
        let end_y = start_y + row_height + date_height + after;
        if end_y > self.bottom + 0.001 {
            return Err("блоки титульной страницы не помещаются на лист".into());
        }
        if let Some(role) = &role {
            self.title_lines(role, xs[0], start_y);
        }
        self.title_lines(&name, xs[name_index], start_y);
        let baseline = role
            .as_ref()
            .and_then(|paragraph| paragraph.lines.first())
            .or_else(|| name.lines.first())
            .map_or(inner_style.size_pt, |line| line.baseline);
        let rule_y = (start_y + baseline + 1.5).min(start_y + row_height - 0.5);
        let thickness = pt(0.3);
        self.page_mut().objects.push(Draw::Rule(
            xs[signature_index],
            rule_y,
            widths[signature_index],
            thickness,
        ));
        if let Some(date) = &date {
            self.title_lines(date, xs[signature_index], start_y + row_height);
        }
        self.page_mut().y = end_y;
        Ok(())
    }

    /// Добавляет строки готового абзаца в заданную точку без сдвига курсора.
    fn title_lines(&mut self, paragraph: &Paragraph, x: f64, mut y: f64) {
        for line in &paragraph.lines {
            let height = line.height;
            self.page_mut().objects.push(Draw::Line(line.clone(), x, y));
            y += height;
        }
    }

    /// Размещает заголовок оглавления и строки выбранных уровней.
    fn contents(&mut self, headings: &[&Heading]) -> Result<()> {
        let doc = self.text.document;
        let title = self.text.layout(
            Text::plain(&doc.project.contents.title),
            &doc.styles.structural_heading,
            self.width,
        )?;
        self.paragraph(title, None, 0.0)?;
        for heading in headings {
            self.contents_row(
                &heading_title(heading),
                heading.target.bookmark(),
                heading.level,
            )?;
        }
        if doc.has_automatic_bibliography() {
            self.contents_row(BIBLIOGRAPHY_TITLE, "Bibliography".into(), 1)?;
        }
        Ok(())
    }

    /// Выводит список рисунков, таблиц или листингов с номерами страниц.
    ///
    /// Записи используют ту же отложенную подстановку номера страницы и
    /// пунктирный заполнитель, что и оглавление, поэтому номера становятся
    /// известны после завершения вёрстки.
    fn list_of(&mut self, kind: FloatKind) -> Result<()> {
        let doc = self.text.document;
        let title = self.text.layout(
            Text::plain(list_of_title(kind)),
            &doc.styles.structural_heading,
            self.width,
        )?;
        self.paragraph(title, None, 0.0)?;
        let entries = doc
            .blocks
            .iter()
            .filter_map(|block| match (&block.kind, kind) {
                (
                    BlockKind::Figure {
                        caption, target, ..
                    },
                    FloatKind::Figures,
                ) => Some((
                    list_entry_text("Рисунок", caption, target),
                    target.bookmark(),
                )),
                (
                    BlockKind::Table {
                        caption, target, ..
                    },
                    FloatKind::Tables,
                ) => Some((
                    list_entry_text("Таблица", caption, target),
                    target.bookmark(),
                )),
                (
                    BlockKind::Code {
                        caption, target, ..
                    },
                    FloatKind::Listings,
                ) => Some((
                    list_entry_text("Листинг", caption, target),
                    target.bookmark(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (title, target) in entries {
            self.contents_row(&title, target, 1)?;
        }
        Ok(())
    }

    /// Вёрстает ссылку на заголовок, оставляя справа место для номера страницы.
    ///
    /// Длинная запись переносится, а позиция номера и начала пунктирного
    /// заполнителя сохраняется у её последней строки.
    fn contents_row(&mut self, title: &str, target: String, level: u8) -> Result<()> {
        let mut style = self.text.document.styles.body.clone();
        let indent = pt(f64::from(level - 1) * 5.0).min(self.width * 0.3);
        style.align = Align::Left;
        style.first_line_mm = 0.0;
        let number_width = (style.size_pt * 3.5).min(self.width * 0.35);
        let mut text = Text::default();
        text.link(title, target.clone());
        let para = self
            .text
            .layout(text, &style, self.width - indent - number_width)?;
        self.ensure(para.lines[0].height + para.before, 0.0)?;
        self.page_mut().y += para.before;
        let last = para.lines.len() - 1;
        for (index, line) in para.lines.into_iter().enumerate() {
            self.ensure(line.height, 0.0)?;
            let y = self.page().y;
            let leader_left = self.left + indent + line.right_edge() + 6.0;
            self.line(line, self.left + indent);
            if index == last {
                self.page_mut().objects.push(Draw::ContentsPage {
                    destination: target.clone(),
                    y,
                    leader_left,
                });
            }
        }
        self.page_mut().y += para.after;
        Ok(())
    }

    /// Выбирает способ размещения блока и применяет правила перехода страниц.
    ///
    /// У формулы резервируется место для её номера. Рисунок масштабируется
    /// до доступной ширины и высоты, а изображение и подпись размещаются вместе.
    fn block(&mut self, kind: &BlockKind) -> Result<()> {
        let doc = self.text.document;
        match kind {
            BlockKind::PageBreak => self.new_page(),
            BlockKind::Section { landscape } => self.section(*landscape),
            BlockKind::ListOf { kind } => self.list_of(*kind)?,
            BlockKind::Appendix => {}
            BlockKind::Heading(heading) => {
                if heading.structural
                    || (heading.level == 1 && doc.project.page.chapters_on_new_page)
                {
                    self.new_page();
                }
                let style = if heading.structural {
                    &doc.styles.structural_heading
                } else {
                    doc.styles.heading(heading.level)
                };
                let paragraph =
                    self.text
                        .layout(Text::plain(&heading_title(heading)), style, self.width)?;
                self.paragraph(
                    paragraph,
                    Some(heading.target.bookmark()),
                    doc.styles.body.size_pt * doc.styles.body.line_spacing,
                )?;
            }
            BlockKind::Paragraph { text, style } => {
                let style = style
                    .as_ref()
                    .map_or(&doc.styles.body, |name| &doc.styles.named[name]);
                let mut content = Text::default();
                self.text.inline(&mut content, text, style, self.width);
                let paragraph = self.text.layout(content, style, self.width)?;
                self.paragraph(paragraph, None, 0.0)?;
            }
            BlockKind::Bibliography => self.bibliography_entries()?,
            BlockKind::Source { text } => {
                let style = &doc.styles.source;
                let mut content = Text::plain("Источник: ");
                self.text.inline(&mut content, text, style, self.width);
                let paragraph = self.text.layout(content, style, self.width)?;
                self.paragraph(paragraph, None, 0.0)?;
            }
            BlockKind::List(list) => self.list(list)?,
            BlockKind::Equation { math, targets } => {
                self.equation(math, targets)?;
            }
            BlockKind::Figure {
                image,
                caption,
                target,
                width_mm,
                height_mm,
            } => {
                let caption = self.caption("Рисунок", caption, target, doc.styles.caption.align)?;
                let max_height = ((self.bottom - self.top) * 0.7)
                    .min(self.bottom - self.top - caption.height() - 10.0);
                if max_height < 1.0 {
                    return Err("слишком длинная подпись к рисунку".into());
                }
                let scale = (max_height / pt(*height_mm))
                    .min(self.width / pt(*width_mm))
                    .min(1.0);
                let (width, height) = (pt(*width_mm) * scale, pt(*height_mm) * scale);
                self.ensure(height + caption.height() + 10.0, 0.0)?;
                self.destination(target.bookmark());
                let x = self.left + (self.width - width) / 2.0;
                let y = self.page().y + 5.0;
                self.page_mut()
                    .objects
                    .push(Draw::Image(cairo_image(image)?, x, y, width, height));
                self.page_mut().y = y + height + 5.0;
                self.paragraph(caption, None, 0.0)?;
            }
            BlockKind::Table {
                rows,
                caption,
                target,
                widths_mm,
                align,
            } => {
                self.table(rows, caption, target, widths_mm, align)?;
            }
            BlockKind::Code {
                tokens,
                caption,
                target,
            } => {
                self.code(tokens, caption, target)?;
            }
        }
        Ok(())
    }

    /// Размещает одиночную формулу или многострочный `align` с номерами строк.
    fn equation(&mut self, math: &Math, targets: &[Target]) -> Result<()> {
        if let Math::Matrix {
            kind: MatrixKind::Align,
            rows,
        } = math
            && targets.len() > 1
            && rows.len() == targets.len()
        {
            return self.aligned_equation(rows, targets);
        }
        let target = targets.first().ok_or("у формулы отсутствует цель ссылки")?;
        let doc = self.text.document;
        let mut style = doc.styles.caption.clone();
        style.first_line_mm = 0.0;
        style.align = Align::Right;
        let number = format!("({})", target.value);
        let gutter = (style.size_pt * (2.0 + number.len() as f64 * 0.6)).min(self.width * 0.32);
        let size = self.width - gutter * 2.0;
        let mut formula = self.text.formula(math, &doc.styles.body);
        formula.fit(size);
        let number = self.text.layout(Text::plain(&number), &style, self.width)?;
        let height = formula.height().max(number.lines[0].height);
        let spacing = 6.0;
        self.ensure(height + spacing * 2.0, 0.0)?;
        self.destination(target.bookmark());
        self.page_mut().y += spacing;
        let y = self.page().y;
        let x = self.left + (self.width - formula.width()) / 2.0;
        let baseline = y + formula.ascent() + (height - formula.height()) / 2.0;
        self.page_mut()
            .objects
            .push(Draw::Formula(formula, x, baseline));
        let line = number.lines.into_iter().next().expect("одна строка номера");
        let x = self.left;
        let dy = (height - line.height) / 2.0;
        self.page_mut().objects.push(Draw::Line(line, x, y + dy));
        self.page_mut().y = y + height + spacing;
        Ok(())
    }

    /// Размещает строки `align` с общими ширинами столбцов и номером у каждой.
    ///
    /// Столбцы с чётным индексом прижимаются вправо, с нечётным — влево, как
    /// в паре выравниваний `&=`. При нехватке ширины вся конструкция строки
    /// равномерно уменьшается, а при нехватке высоты переносится на новую
    /// страницу без разрыва отдельной строки.
    fn aligned_equation(&mut self, rows: &[Vec<Math>], targets: &[Target]) -> Result<()> {
        let doc = self.text.document;
        let mut number_style = doc.styles.caption.clone();
        number_style.first_line_mm = 0.0;
        number_style.align = Align::Right;
        let max_number_len = targets
            .iter()
            .map(|target| target.value.len())
            .max()
            .unwrap_or(1);
        let gutter =
            (number_style.size_pt * (2.0 + max_number_len as f64 * 0.6)).min(self.width * 0.32);
        let formula_width = self.width - gutter * 2.0;
        let column_gap = doc.styles.body.size_pt * 0.6;
        let mut prepared = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| {
                        let mut formula = self.text.formula(cell, &doc.styles.body);
                        formula.fit(formula_width);
                        formula
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let columns = prepared.iter().map(Vec::len).max().unwrap_or(0);
        let gap_total = column_gap * columns.saturating_sub(1) as f64;
        let mut column_widths = vec![0.0_f64; columns];
        for row in &prepared {
            for (index, formula) in row.iter().enumerate() {
                column_widths[index] = column_widths[index].max(formula.width());
            }
        }
        let natural_width = column_widths.iter().sum::<f64>() + gap_total;
        if natural_width > formula_width && natural_width > 0.0 {
            let scale = formula_width / natural_width;
            for row in &mut prepared {
                for formula in row {
                    let width = formula.width();
                    formula.fit(width * scale);
                }
            }
            column_widths.fill(0.0);
            for row in &prepared {
                for (index, formula) in row.iter().enumerate() {
                    column_widths[index] = column_widths[index].max(formula.width());
                }
            }
        }
        let total_width = column_widths.iter().sum::<f64>() + gap_total;
        let spacing = 6.0;
        for (index, target) in targets.iter().enumerate() {
            let Some(formulas) = prepared.get(index) else {
                break;
            };
            let max_ascent = formulas
                .iter()
                .map(Formula::ascent)
                .fold(0.0, f64::max);
            let max_descent = formulas
                .iter()
                .map(|formula| formula.height() - formula.ascent())
                .fold(0.0, f64::max);
            let height = max_ascent + max_descent;
            self.ensure(height + spacing * 2.0, 0.0)?;
            self.destination(target.bookmark());
            self.page_mut().y += spacing;
            let y = self.page().y;
            let baseline = y + max_ascent;
            let mut x = self.left + (self.width - total_width) / 2.0;
            for (column, &column_width) in column_widths.iter().enumerate() {
                if let Some(formula) = formulas.get(column) {
                    let offset = if column % 2 == 0 {
                        (column_width - formula.width()).max(0.0)
                    } else {
                        0.0
                    };
                    self.page_mut().objects.push(Draw::Formula(
                        formula.clone(),
                        x + offset,
                        baseline,
                    ));
                }
                x += column_width + column_gap;
            }
            let number = format!("({})", target.value);
            let paragraph =
                self.text
                    .layout(Text::plain(&number), &number_style, self.width)?;
            let line = paragraph.lines.into_iter().next().expect("одна строка номера");
            let dy = (height - line.height) / 2.0;
            let left = self.left;
            self.page_mut()
                .objects
                .push(Draw::Line(line, left, y + dy));
            self.page_mut().y = y + height + spacing;
        }
        Ok(())
    }

    /// Размещает блок кода с подписью, нумерацией строк и переносом длинных строк.
    ///
    /// Номера строк рисуются в отдельной колонке только у первой визуальной
    /// строки логической строки. При переносе продолжение остаётся в колонке
    /// кода с визуальным отступом; блок может занимать несколько страниц.
    fn code(
        &mut self,
        tokens: &[Vec<Token>],
        caption: &[crate::markup::Inline],
        target: &Target,
    ) -> Result<()> {
        let style = self
            .text
            .document
            .styles
            .code
            .as_ref()
            .ok_or("для блока code укажите code_style в project.yaml")?
            .clone();
        let caption = self.caption("Листинг", caption, target, Align::Left)?;
        let padding = pt(style.padding_mm);
        let code_font = Style {
            font: style.font.clone(),
            size_pt: style.size_pt,
            line_spacing: style.line_spacing,
            first_line_mm: 0.0,
            before_pt: 0.0,
            after_pt: 0.0,
            bold: false,
            italic: false,
            align: Align::Left,
        };
        let numbers = if style.line_numbers.enabled {
            (0..tokens.len())
                .map(|index| style.line_numbers.label(index))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let number_width = if style.line_numbers.enabled {
            let longest = numbers
                .iter()
                .max_by_key(|value| value.chars().count())
                .map(String::as_str)
                .unwrap_or_default();
            if longest.is_empty() {
                0.0
            } else {
                let paragraph = self
                    .text
                    .layout(Text::plain(longest), &code_font, self.width)?;
                paragraph
                    .lines
                    .iter()
                    .map(|line| line.right_edge())
                    .fold(0.0, f64::max)
            }
        } else {
            0.0
        };
        let content_width = self.width - 2.0 * padding - number_width;
        if content_width < 1.0 {
            return Err("слишком узкая область для блока кода".into());
        }
        let mut prepared = Vec::with_capacity(tokens.len());
        for (index, line_tokens) in tokens.iter().enumerate() {
            let mut text = Text::default();
            if line_tokens.is_empty() {
                text.push(" ");
            } else {
                for token in line_tokens {
                    let token_style = style.token_style(token.kind);
                    text.styled(
                        &token.text,
                        token_style.color,
                        token_style.bold,
                        token_style.italic,
                    );
                }
            }
            let content = self.text.layout(text, &code_font, content_width)?;
            let number = if style.line_numbers.enabled {
                let mut number_text = Text::default();
                number_text.styled(&numbers[index], style.line_numbers.color, false, false);
                Some(
                    self.text
                        .layout(number_text, &code_font, number_width.max(1.0))?,
                )
            } else {
                None
            };
            let height = content
                .height()
                .max(number.as_ref().map_or(0.0, Paragraph::height));
            prepared.push(CodeLine {
                number,
                content,
                height,
            });
        }
        if let Some(first) = prepared.first() {
            self.ensure(caption.height() + 2.0 * padding + first.height, 0.0)?;
        }
        self.destination(target.bookmark());
        self.paragraph(caption, None, 0.0)?;
        let mut index = 0;
        while index < prepared.len() {
            if self.page().y + 2.0 * padding + prepared[index].height > self.bottom + 0.001 {
                self.new_page();
            }
            let available = self.bottom - self.page().y;
            if 2.0 * padding + prepared[index].height > available + 0.001 {
                return Err("строка блока кода не помещается на страницу".into());
            }
            let mut end = index;
            let mut total = 2.0 * padding;
            while end < prepared.len() && total + prepared[end].height <= available + 0.001 {
                total += prepared[end].height;
                end += 1;
            }
            let chunk_y = self.page().y;
            let fill = style.background.map(|color| color.floats());
            let stroke = style
                .border_color
                .filter(|_| style.border_width_mm > 0.0)
                .map(|color| color.floats());
            if fill.is_some() || stroke.is_some() {
                let x = self.left;
                let width = self.width;
                self.page_mut().objects.push(Draw::Rect {
                    x,
                    y: chunk_y,
                    width,
                    height: total,
                    fill,
                    stroke,
                    stroke_width: pt(style.border_width_mm),
                });
            }
            self.page_mut().y = chunk_y + padding;
            let number_x = self.left + padding;
            let content_x = self.left + padding + number_width;
            for line in &prepared[index..end] {
                let y = self.page().y;
                if let Some(number) = &line.number
                    && let Some(first_line) = number.lines.first()
                {
                    self.page_mut()
                        .objects
                        .push(Draw::Line(first_line.clone(), number_x, y));
                }
                let mut content_y = y;
                for visual in &line.content.lines {
                    let height = visual.height;
                    self.page_mut()
                        .objects
                        .push(Draw::Line(visual.clone(), content_x, content_y));
                    content_y += height;
                }
                self.page_mut().y = y + line.height;
            }
            self.page_mut().y += padding;
            index = end;
        }
        Ok(())
    }

    /// Составляет подпись с номером цели и измеряет её с заданным выравниванием.
    fn caption(
        &self,
        label: &str,
        caption: &[crate::markup::Inline],
        target: &Target,
        align: Align,
    ) -> Result<Paragraph> {
        let mut style = self.text.document.styles.caption.clone();
        style.align = align;
        let mut text = Text::plain(&format!("{label} {} — ", target.value));
        self.text.inline(&mut text, caption, &style, self.width);
        self.text.layout(text, &style, self.width)
    }

    /// Измеряет ячейки с заданными ширинами и объединениями и размещает строки.
    ///
    /// Высота строки определяется самыми высокими ячейками, а объединённая по
    /// вертикали ячейка добавляет недостающую высоту последней строке группы.
    /// Строки, связанные вертикальным объединением, переносятся целиком, а
    /// заголовок повторяется на новой странице перед следующими строками.
    fn table(
        &mut self,
        rows: &[Vec<Cell>],
        caption: &[Inline],
        target: &Target,
        widths_mm: &[f64],
        align: &[Align],
    ) -> Result<()> {
        let caption = self.caption("Таблица", caption, target, Align::Left)?;
        let (_, positions) = table_cell_positions(rows)?;
        let padding = 4.0;
        let total_mm: f64 = widths_mm.iter().sum();
        if total_mm <= 0.0 || column_count(&positions, rows) == 0 {
            return Err("некорректные ширины столбцов таблицы".into());
        }
        let column_widths = widths_mm
            .iter()
            .map(|width| self.width * width / total_mm)
            .collect::<Vec<_>>();
        let table_style = self.text.document.styles.table.clone();
        let mut prepared = Vec::new();
        for (row_index, row) in rows.iter().enumerate() {
            for (cell, start_column) in row.iter().zip(&positions[row_index]) {
                let Some(start_column) = *start_column else {
                    continue;
                };
                let span_width: f64 = column_widths
                    [start_column..start_column + cell.colspan]
                    .iter()
                    .sum();
                let text_width = span_width - 2.0 * padding;
                if text_width < 1.0 {
                    return Err("слишком много столбцов для ширины страницы".into());
                }
                let mut style = table_style.clone();
                if pt(style.first_line_mm) >= text_width {
                    style.first_line_mm = 0.0;
                }
                style.align = align.get(start_column).copied().unwrap_or(Align::Left);
                let mut content = Text::default();
                self.text
                    .inline(&mut content, &cell.content, &style, text_width);
                let paragraph = self.text.layout(content, &style, text_width)?;
                prepared.push(PreparedTableCell {
                    row: row_index,
                    col: start_column,
                    colspan: cell.colspan,
                    rowspan: cell.rowspan,
                    paragraph,
                });
            }
        }
        let mut row_heights = vec![0.0_f64; rows.len()];
        for cell in &prepared {
            if cell.rowspan == 1 {
                row_heights[cell.row] = row_heights[cell.row]
                    .max(cell.paragraph.height() + 2.0 * padding);
            }
        }
        for cell in &prepared {
            if cell.rowspan > 1 {
                let end = (cell.row + cell.rowspan).min(rows.len());
                let current: f64 = row_heights[cell.row..end].iter().sum();
                let needed = cell.paragraph.height() + 2.0 * padding;
                if current < needed {
                    row_heights[end - 1] += needed - current;
                }
            }
        }
        let groups = table_row_groups(rows);
        let header_height = row_heights[0];
        let first_group_height: f64 = row_heights[0..groups[0].1].iter().sum();
        let first = (header_height + row_heights.get(1).copied().unwrap_or(0.0))
            .max(first_group_height);
        let page_height = self.bottom - self.top;
        if caption.height() + first + padding > page_height + 0.001 {
            return Err("строка заголовка таблицы не помещается на страницу".into());
        }
        self.ensure(caption.height() + first + padding, 0.0)?;
        self.destination(target.bookmark());
        self.paragraph(caption, None, 0.0)?;
        self.page_mut().y += padding;
        let left = self.left;
        for (index, &(start_row, end_row)) in groups.iter().enumerate() {
            let group_height: f64 = row_heights[start_row..end_row].iter().sum();
            if index > 0 && self.available() + 0.001 < group_height {
                self.new_page();
                if header_height + group_height > page_height + 0.001 {
                    return Err("строка таблицы не помещается на страницу".into());
                }
                let header_top = self.page().y;
                draw_table_cells(
                    self.page_mut(),
                    left,
                    header_top,
                    0,
                    1,
                    &prepared,
                    &row_heights,
                    &column_widths,
                    padding,
                );
                self.page_mut().y += header_height;
            }
            let group_top = self.page().y;
            draw_table_cells(
                self.page_mut(),
                left,
                group_top,
                start_row,
                end_row,
                &prepared,
                &row_heights,
                &column_widths,
                padding,
            );
            self.page_mut().y += group_height;
        }
        self.page_mut().y += 4.0;
        Ok(())
    }

    /// Размещает обычный абзац без отдельного маркера и отступа блока.
    fn paragraph(
        &mut self,
        paragraph: Paragraph,
        destination: Option<String>,
        keep: f64,
    ) -> Result<()> {
        self.place_paragraph(paragraph, destination, keep, 0.0, None)
    }

    /// Размещает измеренный абзац построчно, резервируя место для его сносок.
    ///
    /// При возможности параметр `keep` оставляет свободное место после первой
    /// строки. Это используется для заголовков. Дополнительный отступ и маркер
    /// задаются для списков. Маркер выравнивается по базовой линии первой строки.
    fn place_paragraph(
        &mut self,
        paragraph: Paragraph,
        destination: Option<String>,
        keep: f64,
        indent: f64,
        mut marker: Option<Line>,
    ) -> Result<()> {
        let first = &paragraph.lines[0];
        let notes = first.notes.iter().map(Paragraph::height).sum::<f64>();
        let required = first.height + paragraph.before;
        if required + keep + notes <= self.bottom - self.top {
            self.ensure(required + keep, notes)?;
        } else {
            self.ensure(required, notes)?;
        }
        if let Some(destination) = destination {
            self.destination(destination);
        }
        self.page_mut().y += paragraph.before;
        for line in paragraph.lines {
            let notes = line.notes.iter().map(Paragraph::height).sum();
            self.ensure(line.height, notes)?;
            if let Some(marker) = marker.take() {
                // Маркер следует за первой строкой даже при переносе
                // пункта на следующую страницу из-за сноски.
                let y = self.page().y + line.baseline - marker.baseline;
                let x = self.left;
                self.page_mut().objects.push(Draw::Line(marker, x, y));
            }
            self.line(line, self.left + indent);
        }
        self.page_mut().y += paragraph.after;
        Ok(())
    }

    /// Сохраняет строку и переносит её сноски в список сносок текущей страницы.
    fn line(&mut self, mut line: Line, x: f64) {
        let page = self.page_mut();
        let y = page.y;
        for note in line.notes.drain(..) {
            page.note_height += note.height();
            page.notes.push(note);
        }
        page.y += line.height;
        page.objects.push(Draw::Line(line, x, y));
    }

    /// Проверяет, помещается ли элемент вместе с новыми сносками.
    ///
    /// Если места недостаточно, повторяет проверку после перехода страницы.
    /// Для первой сноски на странице дополнительно резервирует зазор.
    fn ensure(&mut self, height: f64, notes: f64) -> Result<()> {
        let extra_notes = if notes > 0.0 && self.page().notes.is_empty() {
            NOTES_GAP
        } else {
            0.0
        };
        if height + notes + extra_notes <= self.available() + 0.001 {
            return Ok(());
        }
        self.new_page();
        let top = self.page().y;
        if height + notes + if notes > 0.0 { NOTES_GAP } else { 0.0 } > self.bottom - top + 0.001 {
            return Err("блок или сноска целиком не помещается на странице".into());
        }
        Ok(())
    }

    /// Возвращает свободную высоту с учётом уже размещённых сносок и зазора.
    fn available(&self) -> f64 {
        let page = self.page();
        let notes_gap = if page.notes.is_empty() {
            0.0
        } else {
            NOTES_GAP
        };
        self.bottom - page.y - page.note_height - notes_gap
    }

    /// Запоминает страницу и вертикальную координату цели перекрёстной ссылки.
    fn destination(&mut self, destination: String) {
        self.destinations
            .insert(destination.clone(), self.pages.len());
        let y = self.page().y;
        self.page_mut()
            .objects
            .push(Draw::Destination(destination, y));
    }

    /// Добавляет страницу, если на текущей уже размещены объекты.
    fn new_page(&mut self) {
        if !self.page().objects.is_empty() {
            let geometry = self.current_geometry();
            self.pages.push(Page::new(geometry, self.role));
        }
    }

    /// Сопоставляет цели ссылок с числовыми номерами их страниц.
    fn page_number_map(&self) -> Result<BTreeMap<String, usize>> {
        let numbering = self.page_numbering();
        let mut result = BTreeMap::new();
        for (name, page_index) in &self.destinations {
            let info = numbering
                .get(page_index.saturating_sub(1))
                .ok_or("цель ссылки указывает на несуществующую страницу")?;
            let value = if info.number > 0 {
                info.number
            } else {
                *page_index
            };
            result.insert(name.clone(), value);
        }
        Ok(result)
    }

    /// Вычисляет отображаемые номера страниц по стилям разделов.
    fn page_numbering(&self) -> Vec<PageNumber> {
        let styles = self.text.document.project.numbering.pages;
        let mut counters = [0usize; 3];
        let mut result = Vec::with_capacity(self.pages.len());
        for page in &self.pages {
            let (index, style) = match page.role {
                PageRole::Title => (0, styles.title),
                PageRole::Contents => (1, styles.contents),
                PageRole::Main => (2, styles.main),
            };
            let style = match style {
                crate::config::PageNumberStyle::Hidden => None,
                other => Some(other),
            };
            match style {
                Some(crate::config::PageNumberStyle::Arabic) => {
                    counters[index] += 1;
                    let value = counters[index];
                    result.push(PageNumber {
                        label: Some(value.to_string()),
                        number: value,
                    });
                }
                Some(crate::config::PageNumberStyle::Roman) => {
                    counters[index] += 1;
                    let value = counters[index];
                    result.push(PageNumber {
                        label: Some(roman_number(value)),
                        number: value,
                    });
                }
                _ => result.push(PageNumber {
                    label: None,
                    number: 0,
                }),
            }
        }
        result
    }

    /// Возвращает текущую, последнюю страницу плана.
    fn page(&self) -> &Page {
        self.pages.last().expect("существует хотя бы одна страница")
    }

    /// Возвращает текущую страницу для изменения.
    fn page_mut(&mut self) -> &mut Page {
        self.pages
            .last_mut()
            .expect("существует хотя бы одна страница")
    }

    /// Рисует страницы, добавляет PDF-закладки и подставляет номера в оглавление.
    ///
    /// Иерархия закладок восстанавливается по уровням заголовков. После
    /// объектов каждой страницы рисуются сноски и колонтитулы. На титульной
    /// странице колонтитулы пропускаются.
    fn draw(&self, surface: &PdfSurface) -> Result<()> {
        let doc = self.text.document;
        let cr = self.text.context;
        let mut parents = [0; 9];
        for heading in doc.headings() {
            let level = usize::from(heading.level - 1);
            let parent = parents[..level]
                .iter()
                .rfind(|&&id| id != 0)
                .copied()
                .unwrap_or(0);
            let destination = format!("dest='{}'", heading.target.bookmark());
            parents[level] = surface.add_outline(
                parent,
                &heading_title(heading),
                &destination,
                PdfOutline::empty(),
            )?;
            parents[level + 1..].fill(0);
        }
        if doc.has_automatic_bibliography() {
            surface.add_outline(
                0,
                BIBLIOGRAPHY_TITLE,
                "dest='Bibliography'",
                PdfOutline::empty(),
            )?;
        }
        let numbering = self.page_numbering();
        for (index, page) in self.pages.iter().enumerate() {
            surface.set_size(page.geometry.page_width, page.geometry.page_height)?;
            for object in &page.objects {
                match object {
                    Draw::Line(line, x, y) => line.draw(cr, *x, *y)?,
                    Draw::Formula(formula, x, baseline) => formula.draw(cr, *x, *baseline)?,
                    Draw::Image(image, x, y, width, height) => {
                        cr.save()?;
                        cr.translate(*x, *y);
                        cr.scale(
                            width / f64::from(image.width()),
                            height / f64::from(image.height()),
                        );
                        cr.set_source_surface(image, 0.0, 0.0)?;
                        cr.paint()?;
                        cr.restore()?;
                    }
                    Draw::Border(x, y, width, height) => {
                        cr.set_line_width(0.5);
                        cr.rectangle(*x, *y, *width, *height);
                        cr.stroke()?;
                    }
                    Draw::Rule(x, y, width, height) => {
                        cr.set_source_rgb(0.0, 0.0, 0.0);
                        cr.rectangle(*x, *y, *width, *height);
                        cr.fill()?;
                    }
                    Draw::Rect {
                        x,
                        y,
                        width,
                        height,
                        fill,
                        stroke,
                        stroke_width,
                    } => {
                        if let Some((red, green, blue)) = fill {
                            cr.set_source_rgb(*red, *green, *blue);
                            cr.rectangle(*x, *y, *width, *height);
                            cr.fill()?;
                        }
                        if let Some((red, green, blue)) = stroke {
                            cr.set_source_rgb(*red, *green, *blue);
                            cr.set_line_width(*stroke_width);
                            cr.rectangle(*x, *y, *width, *height);
                            cr.stroke()?;
                        }
                    }
                    Draw::Destination(name, y) => {
                        cr.tag_begin(
                            "cairo.dest",
                            &format!("name='{name}' x={} y={y}", page.geometry.left),
                        );
                        cr.tag_end("cairo.dest");
                    }
                    Draw::ContentsPage {
                        destination,
                        y,
                        leader_left,
                    } => {
                        let target_page = self.destinations[destination];
                        let number = numbering
                            .get(target_page.saturating_sub(1))
                            .and_then(|info| info.label.clone())
                            .unwrap_or_else(|| target_page.to_string());
                        let mut style = doc.styles.body.clone();
                        style.align = Align::Right;
                        style.first_line_mm = 0.0;
                        let geometry = &page.geometry;
                        let number =
                            self.text
                                .layout(Text::plain(&number), &style, geometry.width)?;
                        let line = &number.lines[0];
                        let number_left = geometry.left + line.left_edge();
                        let leader_right = number_left - 6.0;
                        if leader_right > *leader_left {
                            let baseline = *y + line.baseline;
                            cr.save()?;
                            cr.set_line_width(0.7);
                            cr.set_dash(&[0.7, 2.4], 0.0);
                            cr.move_to(*leader_left, baseline - 0.4);
                            cr.line_to(leader_right, baseline - 0.4);
                            cr.stroke()?;
                            cr.restore()?;
                        }
                        line.draw(cr, geometry.left, *y)?;
                        link(
                            cr,
                            destination,
                            number_left,
                            *y,
                            geometry.width - line.left_edge(),
                            line.height,
                        );
                    }
                }
            }
            if !page.notes.is_empty() {
                let geometry = &page.geometry;
                let mut y = geometry.bottom - page.note_height;
                cr.set_line_width(0.45);
                cr.move_to(geometry.left, y - 4.0);
                cr.line_to(
                    geometry.left + (geometry.width / 3.0).min(120.0),
                    y - 4.0,
                );
                cr.stroke()?;
                for note in &page.notes {
                    y += note.before;
                    for line in &note.lines {
                        line.draw(cr, geometry.left, y)?;
                        y += line.height;
                    }
                    y += note.after;
                }
            }
            self.furniture(index, page, numbering[index].label.as_deref())?;
            cr.show_page()?;
        }
        Ok(())
    }

    /// Размещает колонтитулы и номер страницы в пределах полей листа.
    fn furniture(&self, page_index: usize, page: &Page, number: Option<&str>) -> Result<()> {
        let config = &self.text.document.project.page;
        if page.role == PageRole::Title {
            return Ok(());
        }
        let mut header_text = config.header.as_str();
        let mut footer_text = config.footer.as_str();
        let mut show_number = config.number_pages && number.is_some();
        if page_index == 0 {
            if let Some(value) = &config.first_page.header {
                header_text = value;
            }
            if let Some(value) = &config.first_page.footer {
                footer_text = value;
            }
            if let Some(value) = config.first_page.number_pages {
                show_number = value && number.is_some();
            }
        }
        let geometry = &page.geometry;
        let style = Style {
            align: Align::Center,
            size_pt: 10.0,
            first_line_mm: 0.0,
            line_spacing: 1.0,
            before_pt: 0.0,
            after_pt: 0.0,
            bold: false,
            italic: false,
            ..self.text.document.styles.body.clone()
        };
        let cr = self.text.context;
        let header = self
            .text
            .layout(Text::plain(header_text), &style, geometry.width)?;
        if !header_text.is_empty() {
            let y = (geometry.top - header.height()).max(0.0) * 0.55;
            let mut top = y;
            for line in header.lines {
                line.draw(cr, geometry.left, top)?;
                top += line.height;
            }
        }
        let mut lines = Vec::new();
        if !footer_text.is_empty() {
            lines.extend(
                self.text
                    .layout(Text::plain(footer_text), &style, geometry.width)?
                    .lines,
            );
        }
        if show_number {
            lines.extend(
                self.text
                    .layout(Text::plain(number.unwrap_or_default()), &style, geometry.width)?
                    .lines,
            );
        }
        let height = lines.iter().map(|line| line.height).sum::<f64>();
        let mut y = geometry.bottom
            + ((geometry.page_height - geometry.bottom - height) * 0.55).max(0.0);
        for line in lines {
            line.draw(cr, geometry.left, y)?;
            y += line.height;
        }
        Ok(())
    }
}

/// Вычисляет число логических столбцов таблицы по позициям ячеек.
fn column_count(positions: &[Vec<Option<usize>>], rows: &[Vec<Cell>]) -> usize {
    let mut columns = 0usize;
    for (row_index, starts) in positions.iter().enumerate() {
        for (cell, start) in rows[row_index].iter().zip(starts) {
            if let Some(start) = *start {
                columns = columns.max(start + cell.colspan);
            }
        }
    }
    columns
}

/// Группирует строки, связанные вертикальными объединениями ячеек.
///
/// Граница страницы допустима только между группами, поэтому объединённая
/// ячейка никогда не разрывается между страницами.
fn table_row_groups(rows: &[Vec<Cell>]) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut start = 0usize;
    while start < rows.len() {
        let mut end = start + 1;
        let mut row = start;
        while row < end {
            for cell in &rows[row] {
                end = end.max((row + cell.rowspan).min(rows.len()));
            }
            row += 1;
        }
        groups.push((start, end));
        start = end;
    }
    groups
}

/// Рисует границы и текст ячеек, начинающихся в заданном диапазоне строк.
#[allow(clippy::too_many_arguments)]
fn draw_table_cells(
    page: &mut Page,
    left: f64,
    top: f64,
    start_row: usize,
    end_row: usize,
    cells: &[PreparedTableCell],
    row_heights: &[f64],
    column_widths: &[f64],
    padding: f64,
) {
    for cell in cells {
        if cell.row < start_row || cell.row >= end_row {
            continue;
        }
        let x = left + column_widths[..cell.col].iter().sum::<f64>();
        let width: f64 = column_widths[cell.col..cell.col + cell.colspan].iter().sum();
        let y = top + row_heights[start_row..cell.row].iter().sum::<f64>();
        let height: f64 = row_heights[cell.row..cell.row + cell.rowspan].iter().sum();
        page.objects.push(Draw::Border(x, y, width, height));
        let mut line_y = y + padding + cell.paragraph.before;
        for line in &cell.paragraph.lines {
            page.objects
                .push(Draw::Line(line.clone(), x + padding, line_y));
            line_y += line.height;
        }
    }
}

/// Формирует видимый заголовок, добавляя номер или букву приложения.
fn heading_title(heading: &Heading) -> String {
    if matches!(
        heading.target.kind,
        TargetKind::NumberedHeading | TargetKind::AppendixHeading
    ) {
        format!("{} {}", heading.target.value, heading.title)
    } else {
        heading.title.clone()
    }
}

/// Переводит RGBA в ARGB Cairo с предварительным умножением цвета на альфу.
///
/// Каждая строка учитывает шаг поверхности Cairo, а пиксель записывается
/// в порядке байтов платформы.
fn cairo_image(image: &DynamicImage) -> Result<ImageSurface> {
    let rgba = image.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let stride = Format::ARgb32.stride_for_width(width)?;
    let mut pixels = vec![0; stride as usize * height as usize];
    for (row, output) in rgba.rows().zip(pixels.chunks_exact_mut(stride as usize)) {
        for (pixel, dest) in row.zip(output.as_chunks_mut::<4>().0) {
            let [r, g, b, a] = pixel.0;
            // Cairo принимает предварительно умноженные компоненты в порядке байтов платформы.
            let channel = |value| (u32::from(value) * u32::from(a) + 127) / 255;
            let native = (u32::from(a) << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b);
            dest.copy_from_slice(&native.to_ne_bytes());
        }
    }
    Ok(ImageSurface::create_for_data(
        pixels,
        Format::ARgb32,
        width as i32,
        height as i32,
        stride,
    )?)
}
