//! Разбиение документа на страницы и отрисовка рассчитанного PDF.
//!
//! При вёрстке каждый элемент получает координаты, а каждая цель ссылки
//! получает страницу. После завершения вёрстки Cairo рисует сохранённые
//! элементы и может сразу поставить итоговые номера страниц в оглавлении.
//! Размеры и координаты в модуле заданы в типографских пунктах.

mod lists;
mod text;

use crate::Result;
use crate::config::{Align, Style, TitlePageBlock, pt};
use crate::model::{BIBLIOGRAPHY_TITLE, BlockKind, Document, Heading, Target, TargetKind};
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
    let context = Context::new(&surface)?;
    let mut layout = Layout::new(document, &context);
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
    let mut layout = Layout::new(document, &context);
    layout.assemble()?;
    Ok(layout.destinations)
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
    page_height: f64,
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
}

/// Элемент итоговой отрисовки или отложенная подстановка номера в оглавление.
enum Draw {
    Line(Line, f64, f64),
    Formula(Formula, f64, f64),
    Image(ImageSurface, f64, f64, f64, f64),
    Border(f64, f64, f64, f64),
    Destination(String, f64),
    ContentsPage {
        destination: String,
        y: f64,
        leader_left: f64,
    },
}

impl Page {
    /// Создаёт пустую страницу с курсором на верхней границе текста.
    fn new(top: f64) -> Self {
        Self {
            y: top,
            objects: Vec::new(),
            notes: Vec::new(),
            note_height: 0.0,
        }
    }
}

impl<'a> Layout<'a> {
    /// Переводит геометрию из манифеста в пункты и создаёт первую страницу.
    fn new(document: &'a Document, context: &'a Context) -> Self {
        let page = &document.project.page;
        let (width, height) = page.format.dimensions_mm();
        let top = pt(page.margins_mm.top);
        Self {
            text: Typesetter { context, document },
            pages: vec![Page::new(top)],
            destinations: BTreeMap::new(),
            left: pt(page.margins_mm.left),
            width: pt(width - page.margins_mm.left - page.margins_mm.right),
            top,
            bottom: pt(height - page.margins_mm.bottom),
            page_height: pt(height),
        }
    }

    /// Вёрстает титульную страницу, оглавление, тело и автоматическую библиографию.
    ///
    /// Номера страниц оглавления остаются отложенными до вызова [Self::draw].
    /// Ошибка размещения основного блока привязывается к его исходнику.
    fn assemble(&mut self) -> Result<()> {
        let doc = self.text.document;
        if doc.project.has_title_page() {
            self.title_page()?;
            self.new_page();
        }
        let headings: Vec<_> = doc
            .headings()
            .filter(|h| h.level <= doc.project.contents.depth)
            .collect();
        if doc.project.contents.enabled
            && (!headings.is_empty() || doc.has_automatic_bibliography())
        {
            self.contents(&headings)?;
            self.new_page();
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
    /// выводится поле `title` стилем структурного заголовка. Блоки текста
    /// используют именованные стили, а отступы задаются в миллиметрах.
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
        for block in &doc.project.title_page.blocks {
            match block {
                TitlePageBlock::Spacer { mm } => {
                    let height = pt(*mm);
                    if self.page().y + height > self.bottom + 0.001 {
                        return Err("блоки титульной страницы не помещаются на лист".into());
                    }
                    self.page_mut().y += height;
                }
                TitlePageBlock::Text { style, text } => {
                    let style = &doc.styles.named[style];
                    let paragraph = self.text.layout(Text::multiline(text), style, self.width)?;
                    if self.page().y + paragraph.height() > self.bottom + 0.001 {
                        return Err("блоки титульной страницы не помещаются на лист".into());
                    }
                    self.paragraph(paragraph, None, 0.0)?;
                }
            }
        }
        Ok(())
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
            BlockKind::List(list) => self.list(list)?,
            BlockKind::Equation { math, target } => {
                let mut style = doc.styles.caption.clone();
                style.first_line_mm = 0.0;
                style.align = Align::Right;
                let number = format!("({})", target.value);
                let gutter =
                    (style.size_pt * (2.0 + number.len() as f64 * 0.6)).min(self.width * 0.32);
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
            }
            BlockKind::Figure {
                image,
                caption,
                target,
            } => {
                let caption = self.caption("Рисунок", caption, target, doc.styles.caption.align)?;
                let natural_width = f64::from(image.width()) * 0.75;
                let natural_height = f64::from(image.height()) * 0.75;
                let max_height = ((self.bottom - self.top) * 0.7)
                    .min(self.bottom - self.top - caption.height() - 10.0);
                if max_height < 1.0 {
                    return Err("слишком длинная подпись к рисунку".into());
                }
                let scale = (self.width / natural_width)
                    .min(max_height / natural_height)
                    .min(1.0);
                let (width, height) = (natural_width * scale, natural_height * scale);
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
            } => {
                self.table(rows, caption, target)?;
            }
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

    /// Измеряет ячейки равной ширины и размещает целые ряды на страницах.
    ///
    /// Высоту ряда определяет самая высокая ячейка с учётом внутренних полей.
    /// Первый ряд повторяется после переноса. При первом размещении резервируется
    /// место для подписи, первого ряда и первого ряда данных при его наличии.
    fn table(
        &mut self,
        rows: &[Vec<crate::markup::Cell>],
        caption: &[crate::markup::Inline],
        target: &Target,
    ) -> Result<()> {
        let caption = self.caption("Таблица", caption, target, Align::Left)?;
        let cell_width = self.width / rows[0].len() as f64;
        let padding = 4.0;
        let text_width = cell_width - 2.0 * padding;
        if text_width < 1.0 {
            return Err("слишком много столбцов для ширины страницы".into());
        }
        let mut style = self.text.document.styles.table.clone();
        if pt(style.first_line_mm) >= text_width {
            style.first_line_mm = 0.0;
        }
        let mut prepared = Vec::new();
        for row in rows {
            let mut cells = Vec::new();
            for cell in row {
                let mut content = Text::default();
                self.text.inline(&mut content, cell, &style, text_width);
                cells.push(self.text.layout(content, &style, text_width)?);
            }
            let height = cells.iter().map(Paragraph::height).fold(0.0, f64::max) + padding * 2.0;
            prepared.push((cells, height));
        }
        let (header, header_height) = &prepared[0];
        let first = *header_height + prepared.get(1).map_or(0.0, |row| row.1);
        self.ensure(caption.height() + first + padding, 0.0)?;
        self.destination(target.bookmark());
        self.paragraph(caption, None, 0.0)?;
        self.page_mut().y += padding;
        self.table_row(header, *header_height, cell_width, padding);
        for (row, height) in &prepared[1..] {
            if self.available() < *height {
                self.new_page();
                self.ensure(header_height + height, 0.0)?;
                self.table_row(header, *header_height, cell_width, padding);
            }
            self.table_row(row, *height, cell_width, padding);
        }
        self.page_mut().y += 4.0;
        Ok(())
    }

    /// Размещает границы и текст одного ряда, затем продвигает курсор целиком.
    fn table_row(&mut self, cells: &[Paragraph], height: f64, cell_width: f64, padding: f64) {
        let row_top = self.page().y;
        for (index, cell) in cells.iter().enumerate() {
            let x = self.left + index as f64 * cell_width;
            let mut y = row_top + padding + cell.before;
            let page = self.page_mut();
            page.objects
                .push(Draw::Border(x, row_top, cell_width, height));
            for line in &cell.lines {
                page.objects.push(Draw::Line(line.clone(), x + padding, y));
                y += line.height;
            }
        }
        self.page_mut().y += height;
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
            self.pages.push(Page::new(self.top));
        }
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
        for (index, page) in self.pages.iter().enumerate() {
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
                    Draw::Destination(name, y) => {
                        cr.tag_begin(
                            "cairo.dest",
                            &format!("name='{name}' x={} y={y}", self.left),
                        );
                        cr.tag_end("cairo.dest");
                    }
                    Draw::ContentsPage {
                        destination,
                        y,
                        leader_left,
                    } => {
                        let number = self.destinations[destination].to_string();
                        let mut style = doc.styles.body.clone();
                        style.align = Align::Right;
                        style.first_line_mm = 0.0;
                        let number = self.text.layout(Text::plain(&number), &style, self.width)?;
                        let line = &number.lines[0];
                        let number_left = self.left + line.left_edge();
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
                        line.draw(cr, self.left, *y)?;
                        link(
                            cr,
                            destination,
                            number_left,
                            *y,
                            self.width - line.left_edge(),
                            line.height,
                        );
                    }
                }
            }
            if !page.notes.is_empty() {
                let mut y = self.bottom - page.note_height;
                cr.set_line_width(0.45);
                cr.move_to(self.left, y - 4.0);
                cr.line_to(self.left + (self.width / 3.0).min(120.0), y - 4.0);
                cr.stroke()?;
                for note in &page.notes {
                    y += note.before;
                    for line in &note.lines {
                        line.draw(cr, self.left, y)?;
                        y += line.height;
                    }
                    y += note.after;
                }
            }
            if index != 0 || !doc.project.has_title_page() {
                self.furniture(index + 1)?;
            }
            cr.show_page()?;
        }
        Ok(())
    }

    /// Размещает колонтитулы и номер страницы в пределах полей листа.
    fn furniture(&self, page_number: usize) -> Result<()> {
        let config = &self.text.document.project.page;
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
            .layout(Text::plain(&config.header), &style, self.width)?;
        if !config.header.is_empty() {
            let y = (self.top - header.height()).max(0.0) * 0.55;
            let mut top = y;
            for line in header.lines {
                line.draw(cr, self.left, top)?;
                top += line.height;
            }
        }
        let mut lines = Vec::new();
        if !config.footer.is_empty() {
            lines.extend(
                self.text
                    .layout(Text::plain(&config.footer), &style, self.width)?
                    .lines,
            );
        }
        if config.number_pages {
            lines.extend(
                self.text
                    .layout(Text::plain(&page_number.to_string()), &style, self.width)?
                    .lines,
            );
        }
        let height = lines.iter().map(|line| line.height).sum::<f64>();
        let mut y = self.bottom + ((self.page_height - self.bottom - height) * 0.55).max(0.0);
        for line in lines {
            line.draw(cr, self.left, y)?;
            y += line.height;
        }
        Ok(())
    }
}

/// Формирует видимый заголовок, добавляя номер при его наличии.
fn heading_title(heading: &Heading) -> String {
    if heading.target.kind == TargetKind::NumberedHeading {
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
