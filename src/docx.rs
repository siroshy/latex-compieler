//! Упаковка структуры документа в OOXML с редактируемыми полями Word.
//!
//! Сначала формируется XML тела и собираются используемые ресурсы. Затем
//! тело, стили, нумерация, сноски и изображения упаковываются в ZIP вместе
//! со связями и описаниями типов. Разбиение по страницам выполняет Word
//! с учётом разрывов, заданных в документе.

mod lists;

use self::lists::ListNumbering;
use crate::Result;
use crate::code::{Color, Token};
use crate::config::{Align, PageNumberStyle, Style, pt};
use crate::markup::{Cell, FloatKind, Inline, table_cell_positions};
use crate::math::{Math, MatrixKind};
use crate::model::{
    BIBLIOGRAPHY_TITLE, BlockKind, Document, Heading, Target, TargetKind, list_entry_text,
    list_of_title,
};
use crate::title_page::{TitlePageBlock, TitlePageRow, TitlePageSignature};
use image::ImageFormat;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

/// Возвращает предупреждения о риске расхождения вёрстки DOCX в Word.
///
/// Word пересчитывает поля и переносит строки по установленным шрифтам,
/// поэтому для нестандартных гарнитур и дробных размеров, которые Word
/// округляет до полупунктов или до долей строки, сборка предупреждает о
/// возможном расхождении с PDF и рекомендует обновить поля после открытия.
pub fn layout_warnings(document: &Document) -> Vec<String> {
    const STANDARD_FONTS: &[&str] = &[
        "Times New Roman",
        "Arial",
        "Calibri",
        "Cambria",
        "Cambria Math",
        "Courier New",
        "Symbol",
        "Tahoma",
        "Verdana",
    ];
    let styles = &document.docx_styles;
    let mut all_styles = vec![
        &styles.body,
        &styles.structural_heading,
        &styles.table,
        &styles.caption,
        &styles.source,
        &styles.footnote,
        &styles.bibliography,
    ];
    all_styles.extend(styles.headings.iter());
    all_styles.extend(styles.named.values());
    let mut fonts = std::collections::BTreeSet::new();
    let mut rounded_sizes = std::collections::BTreeSet::new();
    let mut rounded_spacing = false;
    for style in all_styles {
        fonts.insert(style.font.clone());
        let half_points = style.size_pt * 2.0;
        if (half_points - half_points.round()).abs() > 1e-6 {
            rounded_sizes.insert(style.size_pt.to_string());
        }
        let lines = style.line_spacing * 240.0;
        if (lines - lines.round()).abs() > 1e-6 {
            rounded_spacing = true;
        }
    }
    if let Some(code) = &styles.code {
        fonts.insert(code.font.clone());
    }
    fonts.insert(styles.math_font.clone());
    let unusual_fonts = fonts
        .into_iter()
        .filter(|font| !STANDARD_FONTS.contains(&font.as_str()))
        .collect::<Vec<_>>();
    if unusual_fonts.is_empty() && rounded_sizes.is_empty() && !rounded_spacing {
        return Vec::new();
    }
    let mut details = Vec::new();
    if !unusual_fonts.is_empty() {
        details.push(format!("шрифты: {}", unusual_fonts.join(", ")));
    }
    if !rounded_sizes.is_empty() {
        details.push(format!(
            "размеры округляются Word: {}",
            rounded_sizes.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if rounded_spacing {
        details.push("межстрочный интервал округляется Word".to_owned());
    }
    vec![format!(
        "вёрстка DOCX может отличаться от PDF ({}). После открытия в Word обновите поля (Ctrl+A, F9), чтобы пересчитать оглавление, ссылки и номера страниц.",
        details.join("; ")
    )]
}

/// Формирует DOCX в памяти из проверенной модели документа.
pub fn render(document: &Document) -> Result<Vec<u8>> {
    let page_numbers = if document.project.contents.enabled {
        crate::pdf::page_numbers(document)?
    } else {
        BTreeMap::new()
    };
    let initial_role = initial_page_role(document);
    let first_page = document.project.page.first_page.is_configured()
        && !document.project.has_title_page();
    let first_header = first_page
        && !first_page_header(document).is_empty();
    let first_footer = first_page
        && (!first_page_footer(document).is_empty()
            || first_page_shows_number(document));
    let mut writer = Word {
        document,
        notes: Vec::new(),
        images: Vec::new(),
        list_numbering: Vec::new(),
        page_width: page_text_width(document, false),
        page_numbers,
        section_page_format: page_format(document, initial_role),
        section_title_page: document.project.has_title_page() || first_page,
        section_landscape: false,
        section_written: false,
        after_section_break: false,
        has_first_header: first_header,
        has_first_footer: first_footer,
    };
    let body = writer.body()?;
    writer.package(body)
}

/// Роль первой страницы документа для выбора стиля нумерации.
fn initial_page_role(document: &Document) -> PageRole {
    if document.project.has_title_page() {
        PageRole::Title
    } else if has_contents(document) {
        PageRole::Contents
    } else {
        PageRole::Main
    }
}

/// Проверяет, будет ли документ содержать раздел оглавления.
fn has_contents(document: &Document) -> bool {
    if !document.project.contents.enabled {
        return false;
    }
    document
        .headings()
        .any(|heading| heading.level <= document.project.contents.depth)
        || document.has_automatic_bibliography()
}

/// Роль страницы для выбора номера в DOCX.
#[derive(Clone, Copy)]
enum PageRole {
    Title,
    Contents,
    Main,
}

/// Возвращает формат и начальный номер страницы в формате Word.
fn page_format(document: &Document, role: PageRole) -> Option<(&'static str, Option<usize>)> {
    let pages = document.project.numbering.pages;
    let style = match role {
        PageRole::Title => pages.title,
        PageRole::Contents => pages.contents,
        PageRole::Main => pages.main,
    };
    match style {
        PageNumberStyle::Hidden => None,
        PageNumberStyle::Arabic => Some(("decimal", Some(1))),
        PageNumberStyle::Roman => Some(("upperRoman", Some(1))),
    }
}

/// Текст верхнего колонтитула первой страницы с учётом переопределения.
fn first_page_header(document: &Document) -> &str {
    document
        .project
        .page
        .first_page
        .header
        .as_deref()
        .unwrap_or(&document.project.page.header)
}

/// Текст нижнего колонтитула первой страницы с учётом переопределения.
fn first_page_footer(document: &Document) -> &str {
    document
        .project
        .page
        .first_page
        .footer
        .as_deref()
        .unwrap_or(&document.project.page.footer)
}

/// Проверяет, выводится ли номер на первой странице документа.
fn first_page_shows_number(document: &Document) -> bool {
    let page = &document.project.page;
    page.first_page
        .number_pages
        .unwrap_or(page.number_pages)
        && page_format(document, initial_page_role(document)).is_some()
}

/// Ширина текстовой области для указанной ориентации страницы.
fn page_text_width(document: &Document, landscape: bool) -> f64 {
    let (mut width, mut height) = document.project.docx_format.dimensions_mm();
    if landscape {
        std::mem::swap(&mut width, &mut height);
    }
    pt(width
        - document.project.docx_margins_mm.left
        - document.project.docx_margins_mm.right)
}

/// Сборщик основного XML и ресурсов, на которые он ссылается.
///
/// Идентификаторы изображений и схем списков выводятся из порядка их сбора.
/// Номера сносок приходят из общей модели документа. Номера страниц
/// заголовков нужны для сохранённого результата поля оглавления.
struct Word<'a> {
    document: &'a Document,
    notes: Vec<(usize, String)>,
    images: Vec<Vec<u8>>,
    list_numbering: Vec<ListNumbering>,
    page_width: f64,
    page_numbers: BTreeMap<String, usize>,
    section_page_format: Option<(&'static str, Option<usize>)>,
    section_title_page: bool,
    section_landscape: bool,
    section_written: bool,
    after_section_break: bool,
    has_first_header: bool,
    has_first_footer: bool,
}

impl Word<'_> {
    /// Формирует содержимое тела от титульной страницы до свойств секции.
    ///
    /// Запрошенный разрыв страницы переносится на следующий выводимый абзац.
    /// Заголовки получают стили, уровни и закладки, а нетекстовые блоки
    /// записываются соответствующими элементами OOXML.
    fn body(&mut self) -> Result<String> {
        let doc = self.document;
        let mut out = String::new();
        let mut new_page = false;
        let headings: Vec<_> = doc
            .headings()
            .filter(|h| h.level <= doc.project.contents.depth)
            .collect();
        let contents_enabled = has_contents(doc);
        if doc.project.has_title_page() {
            if doc.project.title_page.blocks.is_empty() {
                paragraph(
                    &mut out,
                    "StructuralHeading",
                    false,
                    None,
                    &run(&doc.project.title, ""),
                );
            } else {
                self.title_page(&mut out)?;
            }
            self.section_written = true;
            self.finish_section(&mut out)?;
            self.start_section(if contents_enabled {
                PageRole::Contents
            } else {
                PageRole::Main
            });
            new_page = false;
        }
        if contents_enabled {
            self.contents(&mut out, false, &headings);
            self.section_written = true;
            self.finish_section(&mut out)?;
            self.start_section(PageRole::Main);
            new_page = false;
        }
        for block in &doc.blocks {
            if let BlockKind::Section { landscape } = &block.kind {
                if self.section_landscape != *landscape {
                    if self.section_written {
                        self.finish_section(&mut out)?;
                        self.section_page_format = self
                            .section_page_format
                            .map(|(format, _)| (format, None));
                        self.section_title_page = false;
                        self.after_section_break = true;
                    }
                    self.section_landscape = *landscape;
                    self.page_width = page_text_width(doc, *landscape);
                }
                continue;
            }
            if matches!(block.kind, BlockKind::Appendix) {
                continue;
            }
            let suppress_break = std::mem::take(&mut self.after_section_break);
            if suppress_break {
                new_page = false;
            }
            match &block.kind {
                BlockKind::PageBreak => new_page = true,
                BlockKind::Section { .. } | BlockKind::Appendix => {}
                BlockKind::ListOf { kind } => {
                    self.list_of(&mut out, *kind, new_page);
                    new_page = false;
                }
                BlockKind::Heading(heading) => {
                    let chapter = (heading.structural
                        || (heading.level == 1 && doc.project.page.chapters_on_new_page))
                        && !suppress_break;
                    let level = heading.level;
                    let numbered = heading.target.kind == TargetKind::NumberedHeading;
                    let appendix_numbered =
                        heading.target.kind == TargetKind::AppendixHeading;
                    let style = if heading.structural {
                        "StructuralOutline".to_owned()
                    } else if numbered || appendix_numbered {
                        format!("Heading{level}")
                    } else {
                        format!("UnnumberedHeading{level}")
                    };
                    let title = if appendix_numbered {
                        // Закладка охватывает только буквенный номер, чтобы поле REF
                        // возвращало обозначение приложения, а не весь заголовок.
                        format!(
                            "{}{}",
                            anchor(&heading.target, &run(&heading.target.value, "")),
                            run(&format!(" {}", heading.title), "")
                        )
                    } else {
                        anchor(&heading.target, &run(&heading.title, ""))
                    };
                    paragraph(
                        &mut out,
                        &style,
                        chapter || new_page,
                        numbered.then_some(level),
                        &title,
                    );
                    new_page = false;
                }
                BlockKind::Paragraph { text, style } => {
                    let style = style
                        .as_ref()
                        .map_or_else(|| "Normal".to_owned(), |name| format!("Named_{name}"));
                    let text = self.inlines(text, false, false);
                    paragraph(&mut out, &style, new_page, None, &text);
                    new_page = false;
                }
                BlockKind::Bibliography => {
                    // Пустой список не должен поглощать отложенный разрыв страницы.
                    if !doc.bibliography.is_empty() {
                        self.bibliography_entries(&mut out, new_page);
                        new_page = false;
                    }
                }
                BlockKind::List(list) => {
                    self.list(&mut out, list, new_page);
                    new_page = false;
                }
                BlockKind::Source { text } => {
                    let text = format!(
                        "{}{}",
                        run("Источник: ", ""),
                        self.inlines(text, false, false)
                    );
                    paragraph(&mut out, "Source", new_page, None, &text);
                    new_page = false;
                }
                BlockKind::Equation { math, targets } => {
                    let center = twips(self.page_width / 2.0);
                    let right = twips(self.page_width);
                    if let Math::Matrix {
                        kind: MatrixKind::Align,
                        rows,
                    } = math
                        && rows.len() > 1
                        && targets.len() == rows.len()
                    {
                        for (row, target) in rows.iter().zip(targets) {
                            let breaks = if new_page {
                                "<w:pageBreakBefore/>"
                            } else {
                                ""
                            };
                            let number = anchor(target, &sequence(target, "Уравнение"));
                            let formula = equation_row(row);
                            write!(out, r#"<w:p><w:pPr><w:pStyle w:val="Equation"/>{breaks}<w:tabs><w:tab w:val="center" w:pos="{center}"/><w:tab w:val="right" w:pos="{right}"/></w:tabs></w:pPr><w:r><w:tab/></w:r>{formula}<w:r><w:tab/></w:r>{}{number}{}</w:p>"#, run("(", ""), run(")", "")).unwrap();
                            new_page = false;
                        }
                    } else if let Some(target) = targets.first() {
                        let breaks = if new_page { "<w:pageBreakBefore/>" } else { "" };
                        let number = anchor(target, &sequence(target, "Уравнение"));
                        let formula = equation(math);
                        write!(out, r#"<w:p><w:pPr><w:pStyle w:val="Equation"/>{breaks}<w:tabs><w:tab w:val="center" w:pos="{center}"/><w:tab w:val="right" w:pos="{right}"/></w:tabs></w:pPr><w:r><w:tab/></w:r>{formula}<w:r><w:tab/></w:r>{}{number}{}</w:p>"#, run("(", ""), run(")", "")).unwrap();
                        new_page = false;
                    }
                }
                BlockKind::Figure {
                    image,
                    caption,
                    target,
                    width_mm,
                    height_mm,
                } => {
                    let mut png = Cursor::new(Vec::new());
                    image.write_to(&mut png, ImageFormat::Png)?;
                    self.images.push(png.into_inner());
                    let id = self.images.len();
                    let cx = emu(pt(*width_mm));
                    let cy = emu(pt(*height_mm));
                    let drawing = format!(
                        r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Рисунок {id}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{id}" name="Рисунок {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="Image{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
                    );
                    paragraph(&mut out, "Figure", new_page, None, &drawing);
                    let caption = self.caption("Рисунок", caption, target);
                    paragraph(&mut out, "Caption", false, None, &caption);
                    new_page = false;
                }
                BlockKind::Table {
                    rows,
                    caption,
                    target,
                    widths_mm,
                    align,
                } => {
                    let caption = self.caption("Таблица", caption, target);
                    paragraph(&mut out, "TableCaption", new_page, None, &caption);
                    self.table(&mut out, rows, widths_mm, align)?;
                    new_page = false;
                }
                BlockKind::Code {
                    tokens,
                    caption,
                    target,
                } => {
                    let caption = self.caption("Листинг", caption, target);
                    paragraph(&mut out, "TableCaption", new_page, None, &caption);
                    self.code(&mut out, tokens)?;
                    new_page = false;
                }
            }
            self.section_written = true;
        }
        if doc.has_automatic_bibliography() {
            let title = anchor_named(
                doc.blocks.len() + 1,
                "Bibliography",
                &run(BIBLIOGRAPHY_TITLE, ""),
            );
            paragraph(&mut out, "StructuralOutline", true, None, &title);
            self.bibliography_entries(&mut out, false);
            self.section_written = true;
        }
        out.push_str(&self.section_properties());
        Ok(out)
    }

    /// Завершает текущую секцию OOXML разрывом перед следующей.
    fn finish_section(&mut self, out: &mut String) -> Result<()> {
        let properties = self.section_properties();
        write!(out, "<w:p><w:pPr>{properties}</w:pPr></w:p>").unwrap();
        self.section_written = false;
        Ok(())
    }

    /// Начинает секцию с новым стилем нумерации страниц.
    fn start_section(&mut self, role: PageRole) {
        self.section_page_format = page_format(self.document, role);
        self.section_title_page = false;
        self.section_landscape = false;
        self.page_width = page_text_width(self.document, false);
        self.after_section_break = true;
        self.section_written = false;
    }

    /// Собирает свойства секции с учётом ориентации, колонтитулов и номеров.
    fn section_properties(&self) -> String {
        let doc = self.document;
        let page = &doc.project.page;
        let (mut width, mut height) = doc.project.docx_format.dimensions_mm();
        if self.section_landscape {
            std::mem::swap(&mut width, &mut height);
        }
        let m = &doc.project.docx_margins_mm;
        let mut references = String::new();
        if !page.header.is_empty() {
            references.push_str(r#"<w:headerReference w:type="default" r:id="Header"/>"#);
        }
        if !(page.footer.is_empty() && !page.number_pages) {
            references.push_str(r#"<w:footerReference w:type="default" r:id="Footer"/>"#);
        }
        if self.section_title_page && self.has_first_header {
            references.push_str(r#"<w:headerReference w:type="first" r:id="HeaderFirst"/>"#);
        }
        if self.section_title_page && self.has_first_footer {
            references.push_str(r#"<w:footerReference w:type="first" r:id="FooterFirst"/>"#);
        }
        let page_numbering = match self.section_page_format {
            Some((format, Some(start))) => {
                format!(r#"<w:pgNumType w:fmt="{format}" w:start="{start}"/>"#)
            }
            Some((format, None)) => format!(r#"<w:pgNumType w:fmt="{format}"/>"#),
            None => String::new(),
        };
        let title_page = if self.section_title_page {
            "<w:titlePg/>"
        } else {
            ""
        };
        format!(
            r#"<w:sectPr>{references}<w:pgSz w:w="{}" w:h="{}"/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="0"/>{page_numbering}{title_page}</w:sectPr>"#,
            twips(pt(width)), twips(pt(height)), twips(pt(m.top)), twips(pt(m.right)),
            twips(pt(m.bottom)), twips(pt(m.left)), twips(pt(m.top * 0.45)), twips(pt(m.bottom * 0.45))
        )
    }

    /// Выводит записи библиографии и ставит закладку на каждое описание.
    fn bibliography_entries(&self, out: &mut String, mut new_page: bool) {
        for entry in &self.document.bibliography {
            let text = anchor_named(
                self.document.blocks.len() + 1 + entry.number,
                &format!("Source{}", entry.number),
                &run(&format!("{} {}", entry.number, entry.description), ""),
            );
            paragraph(out, "Bibliography", new_page, None, &text);
            new_page = false;
        }
    }

    /// Записывает поле оглавления и исходный результат с рабочими ссылками.
    ///
    /// Номера страниц берутся из вёрстки PDF и сохраняются прямо в строках
    /// поля, поэтому оглавление читается до обновления полей в Word. Редактор
    /// может пересчитать поле с учётом собственного разбиения по страницам.
    fn contents(&self, out: &mut String, new_page: bool, headings: &[&Heading]) {
        let depth = self.document.project.contents.depth;
        paragraph(
            out,
            "StructuralHeading",
            new_page,
            None,
            &run(&self.document.project.contents.title, ""),
        );
        let instruction = format!(r#"TOC \o "1-{depth}" \h \z \u"#);
        let mut start = field_start(&instruction);
        let tabs = format!(
            r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="{}"/></w:tabs>"#,
            twips(self.page_width)
        );
        for heading in headings {
            let prefix = if matches!(
                heading.target.kind,
                TargetKind::NumberedHeading | TargetKind::AppendixHeading
            ) {
                format!("{} ", heading.target.value)
            } else {
                String::new()
            };
            let text = run(&format!("{prefix}{}", heading.title), "");
            let text = hyperlink(&heading.target.bookmark(), &text);
            let page = self
                .page_numbers
                .get(&heading.target.bookmark())
                .copied()
                .unwrap_or(1);
            toc_entry(out, heading.level, &start, &text, page, &tabs);
            start.clear();
        }
        if self.document.has_automatic_bibliography() {
            let title = hyperlink("Bibliography", &run(BIBLIOGRAPHY_TITLE, ""));
            let page = self.page_numbers.get("Bibliography").copied().unwrap_or(1);
            toc_entry(out, 1, &start, &title, page, &tabs);
        }
        paragraph(out, "TocEnd", false, None, FIELD_END);
    }

    /// Выводит список рисунков, таблиц или листингов с кэшированными страницами.
    fn list_of(&mut self, out: &mut String, kind: FloatKind, new_page: bool) {
        paragraph(
            out,
            "StructuralHeading",
            new_page,
            None,
            &run(list_of_title(kind), ""),
        );
        let tabs = format!(
            r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="{}"/></w:tabs>"#,
            twips(self.page_width)
        );
        let entries = self
            .document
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
        for (title, bookmark) in entries {
            let text = hyperlink(&bookmark, &run(&title, ""));
            let page = self.page_numbers.get(&bookmark).copied().unwrap_or(1);
            toc_entry(out, 1, "", &text, page, &tabs);
        }
    }

    /// Выводит блок кода таблицей из колонки номеров и колонки токенов.
    ///
    /// Каждая логическая строка становится отдельным рядом, поэтому перенос
    /// длинной строки в Word не дублирует её номер. Цвета, начертание, фон,
    /// рамка и отступы берутся из `code_style.yaml`.
    fn code(&self, out: &mut String, tokens: &[Vec<Token>]) -> Result<()> {
        let Some(style) = self.document.docx_styles.code.as_ref() else {
            return Err("для блока code укажите code_style в project.yaml".into());
        };
        let total_width = twips(self.page_width);
        let padding = mm_twips(style.padding_mm);
        let numbers = if style.line_numbers.enabled {
            (0..tokens.len())
                .map(|index| style.line_numbers.label(index))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let number_width = if style.line_numbers.enabled {
            let max_chars = numbers
                .iter()
                .map(|value| value.chars().count())
                .max()
                .unwrap_or(0) as f64;
            twips(style.size_pt * 0.62 * max_chars) + 2 * padding
        } else {
            0
        };
        let code_width = total_width - number_width;
        if code_width < twips(style.size_pt * 2.0) {
            return Err("слишком мало места для текста блока кода".into());
        }
        let shading = style
            .background
            .map(|color| {
                format!(
                    r#"<w:shd w:val="clear" w:color="auto" w:fill="{}"/>"#,
                    color.hex()
                )
            })
            .unwrap_or_default();
        let borders = if let Some(color) =
            style.border_color.filter(|_| style.border_width_mm > 0.0)
        {
            let size = border_size(style.border_width_mm);
            let color = color.hex();
            format!(
                r#"<w:tblBorders><w:top w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/><w:left w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/><w:bottom w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/><w:right w:val="single" w:sz="{size}" w:space="0" w:color="{color}"/><w:insideH w:val="nil"/><w:insideV w:val="nil"/></w:tblBorders>"#
            )
        } else {
            r#"<w:tblBorders><w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/><w:insideH w:val="nil"/><w:insideV w:val="nil"/></w:tblBorders>"#.to_owned()
        };
        write!(
            out,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{total_width}" w:type="dxa"/><w:jc w:val="left"/>{borders}<w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#
        )
        .unwrap();
        if style.line_numbers.enabled {
            write!(out, r#"<w:gridCol w:w="{number_width}"/>"#).unwrap();
        }
        write!(out, r#"<w:gridCol w:w="{code_width}"/>"#).unwrap();
        out.push_str("</w:tblGrid>");
        for (index, line) in tokens.iter().enumerate() {
            out.push_str("<w:tr><w:trPr><w:cantSplit/></w:trPr>");
            if style.line_numbers.enabled {
                write!(
                    out,
                    r#"<w:tc><w:tcPr><w:tcW w:w="{number_width}" w:type="dxa"/>{shading}<w:tcMar><w:left w:w="{padding}" w:type="dxa"/><w:right w:w="{padding}" w:type="dxa"/></w:tcMar><w:vAlign w:val="top"/></w:tcPr>"#
                )
                .unwrap();
                let line_number = &numbers[index];
                let formatting = token_format(style.line_numbers.color, false, false);
                code_paragraph(out, &run(line_number, &formatting));
                out.push_str("</w:tc>");
            }
            write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{code_width}" w:type="dxa"/>{shading}<w:tcMar><w:left w:w="{padding}" w:type="dxa"/><w:right w:w="{padding}" w:type="dxa"/></w:tcMar><w:vAlign w:val="top"/></w:tcPr>"#
            )
            .unwrap();
            let mut runs = String::new();
            for token in line {
                let token_style = style.token_style(token.kind);
                let formatting =
                    token_format(token_style.color, token_style.bold, token_style.italic);
                runs.push_str(&run(&token.text, &formatting));
            }
            code_paragraph(out, &runs);
            out.push_str("</w:tc></w:tr>");
        }
        out.push_str("</w:tbl>");
        Ok(())
    }

    /// Выводит редактируемую таблицу с ширинами, выравниванием и объединениями.
    ///
    /// Объединение по горизонтали записывается `gridSpan`, по вертикали —
    /// `vMerge` с продолжением в следующих строках. Для всех рядов задаётся
    /// запрет разбиения между страницами, а первый ряд помечается как заголовок.
    fn table(
        &mut self,
        out: &mut String,
        rows: &[Vec<Cell>],
        widths_mm: &[f64],
        align: &[Align],
    ) -> Result<()> {
        let (columns, positions) = table_cell_positions(rows)?;
        let grid_widths = widths_mm
            .iter()
            .map(|width| mm_twips(*width))
            .collect::<Vec<_>>();
        let total_width: i64 = grid_widths.iter().sum();
        write!(
            out,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{total_width}" w:type="dxa"/><w:tblBorders>"#
        )
        .unwrap();
        for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            write!(
                out,
                r#"<w:{edge} w:val="single" w:sz="4" w:color="333333"/>"#
            )
            .unwrap();
        }
        out.push_str(r#"</w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar>"#);
        for edge in ["top", "left", "bottom", "right"] {
            write!(out, r#"<w:{edge} w:w="80" w:type="dxa"/>"#).unwrap();
        }
        out.push_str("</w:tblCellMar></w:tblPr><w:tblGrid>");
        for width in &grid_widths {
            write!(out, r#"<w:gridCol w:w="{width}"/>"#).unwrap();
        }
        out.push_str("</w:tblGrid>");
        let mut origins = BTreeMap::new();
        let mut continuations = BTreeMap::new();
        for (row_index, row) in rows.iter().enumerate() {
            for (cell, start_column) in row.iter().zip(&positions[row_index]) {
                let Some(start_column) = *start_column else {
                    continue;
                };
                origins.insert((row_index, start_column), cell);
                for offset in 1..cell.rowspan {
                    continuations.insert((row_index + offset, start_column), cell.colspan);
                }
            }
        }
        for row_index in 0..rows.len() {
            out.push_str("<w:tr><w:trPr><w:cantSplit/>");
            if row_index == 0 {
                out.push_str("<w:tblHeader/>");
            }
            out.push_str("</w:trPr>");
            let mut column = 0usize;
            while column < columns {
                if let Some(cell) = origins.get(&(row_index, column)) {
                    let span_width: i64 = grid_widths[column..column + cell.colspan]
                        .iter()
                        .sum();
                    out.push_str("<w:tc><w:tcPr>");
                    write!(
                        out,
                        r#"<w:tcW w:w="{span_width}" w:type="dxa"/>"#
                    )
                    .unwrap();
                    if cell.colspan > 1 {
                        write!(out, r#"<w:gridSpan w:val="{}"/>"#, cell.colspan).unwrap();
                    }
                    if cell.rowspan > 1 {
                        out.push_str(r#"<w:vMerge w:val="restart"/>"#);
                    }
                    out.push_str("</w:tcPr>");
                    let content = self.inlines(&cell.content, false, false);
                    let jc = word_align(align.get(column).copied().unwrap_or(Align::Left));
                    table_paragraph(out, jc, &content);
                    out.push_str("</w:tc>");
                    column += cell.colspan;
                } else if let Some(&colspan) = continuations.get(&(row_index, column)) {
                    let span_width: i64 =
                        grid_widths[column..column + colspan].iter().sum();
                    out.push_str("<w:tc><w:tcPr>");
                    write!(
                        out,
                        r#"<w:tcW w:w="{span_width}" w:type="dxa"/>"#
                    )
                    .unwrap();
                    if colspan > 1 {
                        write!(out, r#"<w:gridSpan w:val="{colspan}"/>"#).unwrap();
                    }
                    out.push_str("<w:vMerge/></w:tcPr>");
                    table_paragraph(out, "left", "");
                    out.push_str("</w:tc>");
                    column += colspan;
                } else {
                    return Err("не заполнена сетка таблицы".into());
                }
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        Ok(())
    }

    /// Собирает подпись из поля номера, его закладки и текста подписи.
    fn caption(&mut self, label: &str, caption: &[Inline], target: &Target) -> String {
        let number = anchor(target, &sequence(target, label));
        format!(
            "{}{number}{}{}",
            run(&format!("{label} "), ""),
            run(" — ", ""),
            self.inlines(caption, false, false)
        )
    }

    /// Преобразует встроенные элементы в текстовые фрагменты, поля и формулы.
    ///
    /// Рекурсивный обход передаёт флаги выделения во вложенный текст.
    /// Перекрёстные ссылки становятся полями REF, цитаты ведут к закладкам
    /// библиографии, а текст сноски накапливается для отдельной части пакета.
    fn inlines(&mut self, nodes: &[Inline], bold: bool, italic: bool) -> String {
        let mut out = String::new();
        let formatting = match (bold, italic) {
            (true, true) => "<w:b/><w:i/>",
            (true, false) => "<w:b/>",
            (false, true) => "<w:i/>",
            _ => "",
        };
        for node in nodes {
            match node {
                Inline::Text(text) => out.push_str(&run(text, formatting)),
                Inline::LineBreak => out.push_str("<w:r><w:br/></w:r>"),
                Inline::Bold(children) => out.push_str(&self.inlines(children, true, italic)),
                Inline::Italic(children) => out.push_str(&self.inlines(children, bold, true)),
                Inline::Math(math) => out.push_str(&equation(math)),
                Inline::Reference(key) => {
                    let target = &self.document.references[key];
                    let numbering = if target.kind == TargetKind::NumberedHeading {
                        r" \w"
                    } else {
                        ""
                    };
                    out.push_str(&field(
                        &format!(r"REF {}{numbering} \h", target.bookmark()),
                        &target.value,
                        formatting,
                    ));
                }
                Inline::PageReference(key) => {
                    let target = &self.document.references[key];
                    let page = self
                        .page_numbers
                        .get(&target.bookmark())
                        .map(usize::to_string)
                        .unwrap_or_else(|| "1".to_owned());
                    out.push_str(&field(
                        &format!(r"PAGEREF {} \h", target.bookmark()),
                        &page,
                        formatting,
                    ));
                }
                Inline::AutoReference(key) => {
                    let target = &self.document.references[key];
                    out.push_str(&hyperlink(
                        &target.bookmark(),
                        &run(&target.autoref_text(), formatting),
                    ));
                }
                Inline::Cite { keys, pages } => {
                    out.push_str(&run("[", formatting));
                    for (index, part) in self.document.citation_parts(keys).iter().enumerate() {
                        if index != 0 {
                            out.push_str(&run(", ", formatting));
                        }
                        out.push_str(&hyperlink(
                            &format!("Source{}", part.number),
                            &run(&part.text, formatting),
                        ));
                    }
                    if let Some(pages) = pages {
                        out.push_str(&run(&format!(", с. {pages}"), formatting));
                    }
                    out.push_str(&run("]", formatting));
                }
                Inline::Footnote(content, number) => {
                    write!(out, r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{number}"/></w:r>"#).unwrap();
                    let content = self.inlines(content, false, false);
                    self.notes.push((*number, content));
                }
            }
        }
        out
    }

    /// Записывает ZIP-пакет, его части, связи и объявления типов содержимого.
    ///
    /// Условные части создаются по собранным ресурсам и настройкам документа.
    /// Связи документа связывают идентификаторы из XML с частями пакета.
    fn package(self, body: String) -> Result<Vec<u8>> {
        let zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut package = Package(zip);
        let doc = self.document;
        let mut relationships = String::new();
        let mut types = String::new();
        package.word_part(
            "Styles",
            "styles",
            "styles",
            &styles(doc),
            &mut relationships,
            &mut types,
        )?;
        package.word_part(
            "Numbering",
            "numbering",
            "numbering",
            &numbering(doc, &self.list_numbering),
            &mut relationships,
            &mut types,
        )?;
        package.word_part(
            "Settings",
            "settings",
            "settings",
            &format!(r#"<w:settings xmlns:w="{W}" xmlns:m="{M}"><w:updateFields w:val="true"/><m:mathPr><m:mathFont m:val="{}"/></m:mathPr></w:settings>"#, xml(&doc.docx_styles.math_font)),
            &mut relationships,
            &mut types,
        )?;
        if !self.notes.is_empty() {
            package.word_part(
                "Footnotes",
                "footnotes",
                "footnotes",
                &self.footnotes(),
                &mut relationships,
                &mut types,
            )?;
        }
        if !doc.project.page.header.is_empty() {
            let mut xml = format!(r#"<w:hdr xmlns:w="{W}">"#);
            paragraph(
                &mut xml,
                "HeaderFooter",
                false,
                None,
                &run(&doc.project.page.header, ""),
            );
            xml.push_str("</w:hdr>");
            package.word_part(
                "Header",
                "header",
                "header",
                &xml,
                &mut relationships,
                &mut types,
            )?;
        }
        if doc.project.page.number_pages || !doc.project.page.footer.is_empty() {
            let xml = footer_xml(&doc.project.page.footer, doc.project.page.number_pages);
            package.word_part(
                "Footer",
                "footer",
                "footer",
                &xml,
                &mut relationships,
                &mut types,
            )?;
        }
        if self.has_first_header {
            let mut xml = format!(r#"<w:hdr xmlns:w="{W}">"#);
            paragraph(
                &mut xml,
                "HeaderFooter",
                false,
                None,
                &run(first_page_header(doc), ""),
            );
            xml.push_str("</w:hdr>");
            package.word_part(
                "HeaderFirst",
                "headerFirst",
                "header",
                &xml,
                &mut relationships,
                &mut types,
            )?;
        }
        if self.has_first_footer {
            let xml = footer_xml(first_page_footer(doc), first_page_shows_number(doc));
            package.word_part(
                "FooterFirst",
                "footerFirst",
                "footer",
                &xml,
                &mut relationships,
                &mut types,
            )?;
        }
        for (index, data) in self.images.iter().enumerate() {
            let id = index + 1;
            write!(
                relationships,
                r#"<Relationship Id="Image{id}" Type="{R}/image" Target="media/image{id}.png"/>"#
            )
            .unwrap();
            package.bytes(&format!("word/media/image{id}.png"), data)?;
        }
        package.xml("word/document.xml", &format!(r#"<w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:m="{M}"><w:body>{body}</w:body></w:document>"#))?;
        package.xml("docProps/core.xml", &core_properties(doc))?;
        let ns = "http://schemas.openxmlformats.org/package/2006/relationships";
        package.xml("_rels/.rels", &format!(r#"<Relationships xmlns="{ns}"><Relationship Id="Office" Type="{R}/officeDocument" Target="word/document.xml"/><Relationship Id="Core" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#))?;
        package.xml(
            "word/_rels/document.xml.rels",
            &format!(r#"<Relationships xmlns="{ns}">{relationships}</Relationships>"#),
        )?;
        package.xml("[Content_Types].xml", &format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{types}</Types>"#))?;
        Ok(package.0.finish()?.into_inner())
    }

    /// Записывает блоки титульной страницы из `title_page.yaml`.
    ///
    /// Текстовый блок становится абзацем именованного стиля с явными
    /// переносами строк, отступ — пустым абзацем с точной высотой строки,
    /// строка колонок — таблицей без границ, а подпись собирается из
    /// ячеек с нижней границей под линией.
    fn title_page(&self, out: &mut String) -> Result<()> {
        let width = twips(self.page_width);
        self.title_blocks(out, &self.document.project.title_page.blocks, width)
    }

    /// Записывает последовательность блоков титульника в заданной ширине.
    fn title_blocks(&self, out: &mut String, blocks: &[TitlePageBlock], width: i64) -> Result<()> {
        for block in blocks {
            match block {
                TitlePageBlock::Spacer { mm } => {
                    self.title_tiny_paragraph(out, mm_twips(*mm));
                }
                TitlePageBlock::Text { style, text } => {
                    paragraph(
                        out,
                        &format!("Named_{style}"),
                        false,
                        None,
                        &multiline_run(text),
                    );
                }
                TitlePageBlock::Rule {
                    width_mm,
                    thickness_mm,
                    align,
                } => self.title_rule(out, width, *width_mm, *thickness_mm, *align)?,
                TitlePageBlock::Row(row) => self.title_row(out, width, row)?,
                TitlePageBlock::Signature(signature) => {
                    self.title_signature(out, width, signature)?;
                }
            }
        }
        Ok(())
    }

    /// Записывает пустой абзац с точной высотой строки для отступа.
    fn title_tiny_paragraph(&self, out: &mut String, height: i64) {
        write!(
            out,
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{height}" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/><w:szCs w:val="2"/></w:rPr></w:pPr></w:p>"#
        )
        .unwrap();
    }

    /// Записывает линию как абзац с нижней границей и заданными отступами.
    fn title_rule(
        &self,
        out: &mut String,
        width: i64,
        width_mm: Option<f64>,
        thickness_mm: f64,
        align: Align,
    ) -> Result<()> {
        let rule_width = width_mm.map_or(width, mm_twips);
        if rule_width > width {
            return Err("линия титульной страницы шире доступной области".into());
        }
        let left = match align {
            Align::Center => (width - rule_width) / 2,
            Align::Right => width - rule_width,
            Align::Left | Align::Justify => 0,
        };
        let right = width - rule_width - left;
        let height = mm_twips(thickness_mm).max(1);
        let border = border_size(thickness_mm);
        write!(
            out,
            r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="{border}" w:space="0" w:color="000000"/></w:pBdr><w:spacing w:before="0" w:after="0" w:line="{height}" w:lineRule="exact"/><w:ind w:left="{left}" w:right="{right}"/><w:rPr><w:sz w:val="2"/><w:szCs w:val="2"/></w:rPr></w:pPr></w:p>"#
        )
        .unwrap();
        Ok(())
    }

    /// Записывает строку блоков как таблицу без границ с относительными колонками.
    fn title_row(&self, out: &mut String, width: i64, row: &TitlePageRow) -> Result<()> {
        let total = row.width_mm.map_or(width, mm_twips);
        if total > width {
            return Err("строка титульной страницы шире доступной области".into());
        }
        let gap = mm_twips(row.gap_mm);
        let count = row.columns.len();
        let available = total - gap * count.saturating_sub(1) as i64;
        if available <= 0 {
            return Err("промежутки строки титульной страницы не оставляют места колонкам".into());
        }
        let weights = row
            .columns
            .iter()
            .map(|column| column.width)
            .collect::<Vec<_>>();
        let content = distribute(available, &weights);
        let grid = content
            .iter()
            .enumerate()
            .map(|(index, cell)| cell + if index + 1 == count { 0 } else { gap })
            .collect::<Vec<_>>();
        let align = match row.align {
            Align::Center => "center",
            Align::Right => "right",
            Align::Left | Align::Justify => "left",
        };
        write!(
            out,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{total}" w:type="dxa"/><w:jc w:val="{align}"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#
        )
        .unwrap();
        for cell in &grid {
            write!(out, r#"<w:gridCol w:w="{cell}"/>"#).unwrap();
        }
        out.push_str("</w:tblGrid><w:tr><w:trPr><w:cantSplit/></w:trPr>");
        for (index, column) in row.columns.iter().enumerate() {
            let cell_width = grid[index];
            write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{cell_width}" w:type="dxa"/><w:vAlign w:val="top"/>"#
            )
            .unwrap();
            if index + 1 < count {
                write!(
                    out,
                    r#"<w:tcMar><w:right w:w="{gap}" w:type="dxa"/></w:tcMar>"#
                )
                .unwrap();
            }
            out.push_str("</w:tcPr>");
            let before = out.len();
            self.title_blocks(out, &column.blocks, content[index])?;
            if out.len() == before {
                title_empty_paragraph(out);
            } else if out.ends_with("</w:tbl>") {
                // Ячейка Word должна заканчиваться абзацем, а не вложенной таблицей.
                title_empty_paragraph(out);
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr></w:tbl>");
        Ok(())
    }

    /// Записывает строку подписи как таблицу из одной или двух строк.
    ///
    /// В первой строке размещаются должность, линия подписи и фамилия.
    /// Линия проводится нижней границей средней ячейки, а дата при наличии
    /// выносится во вторую строку под ней.
    fn title_signature(
        &self,
        out: &mut String,
        width: i64,
        signature: &TitlePageSignature,
    ) -> Result<()> {
        let count = signature.widths.len();
        let gap = mm_twips(signature.gap_mm);
        let available = width - gap * count.saturating_sub(1) as i64;
        if available <= 0 {
            return Err("промежутки блока подписи не оставляют места колонкам".into());
        }
        let content = distribute(available, &signature.widths);
        let grid = content
            .iter()
            .enumerate()
            .map(|(index, cell)| cell + if index + 1 == count { 0 } else { gap })
            .collect::<Vec<_>>();
        let style = &self.document.docx_styles.named[&signature.style];
        let before = twips(style.before_pt);
        let after = twips(style.after_pt);
        let style_id = format!("Named_{}", signature.style);
        let has_role = signature.role.is_some();
        let signature_index = usize::from(has_role);
        let name_index = signature_index + 1;

        write!(
            out,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/><w:jc w:val="left"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#
        )
        .unwrap();
        for cell in &grid {
            write!(out, r#"<w:gridCol w:w="{cell}"/>"#).unwrap();
        }
        out.push_str("</w:tblGrid>");

        // Первая строка: должность, зарезервированная линия и фамилия.
        let row_after = if signature.date.is_some() { 0 } else { after };
        out.push_str("<w:tr><w:trPr><w:cantSplit/></w:trPr>");
        for (index, &cell_width) in grid.iter().enumerate() {
            let borders = if index == signature_index {
                format!(
                    r#"<w:tcBorders><w:bottom w:val="single" w:sz="{}" w:space="0" w:color="000000"/></w:tcBorders>"#,
                    border_size(0.3)
                )
            } else {
                String::new()
            };
            write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{cell_width}" w:type="dxa"/>{borders}"#
            )
            .unwrap();
            if index + 1 < count {
                write!(
                    out,
                    r#"<w:tcMar><w:right w:w="{gap}" w:type="dxa"/></w:tcMar>"#
                )
                .unwrap();
            }
            out.push_str(r#"<w:vAlign w:val="bottom"/></w:tcPr>"#);
            let text = if has_role && index == 0 {
                multiline_run(signature.role.as_deref().unwrap_or_default())
            } else if index == name_index {
                multiline_run(&signature.name)
            } else {
                String::new()
            };
            title_paragraph(out, &style_id, before, row_after, &text);
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");

        // Вторая строка нужна только при наличии даты под линией подписи.
        // Дата занимает объединённые ячейки линии и фамилии, чтобы строка
        // с датой не переносилась на узкую колонку подписи.
        if let Some(date) = &signature.date {
            out.push_str("<w:tr><w:trPr><w:cantSplit/></w:trPr>");
            if has_role {
                write!(
                    out,
                    r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/><w:tcMar><w:right w:w="{gap}" w:type="dxa"/></w:tcMar></w:tcPr>"#,
                    grid[0]
                )
                .unwrap();
                title_paragraph(out, &style_id, 0, after, "");
                out.push_str("</w:tc>");
            }
            let span = count - signature_index;
            let date_width: i64 = grid[signature_index..].iter().sum();
            write!(
                out,
                r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/><w:tcW w:w="{date_width}" w:type="dxa"/></w:tcPr>"#
            )
            .unwrap();
            title_paragraph(out, &style_id, 0, after, &multiline_run(date));
            out.push_str("</w:tc>");
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        Ok(())
    }

    /// Записывает разделители сносок и абзацы, связанные по номерам с телом.
    fn footnotes(&self) -> String {
        let mut out = format!(
            r#"<w:footnotes xmlns:w="{W}" xmlns:m="{M}"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#
        );
        for (number, text) in &self.notes {
            write!(out, r#"<w:footnote w:id="{number}">"#).unwrap();
            let content = format!(
                r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>{}{text}"#,
                run(" ", "")
            );
            paragraph(&mut out, "FootnoteText", false, None, &content);
            out.push_str("</w:footnote>");
        }
        out.push_str("</w:footnotes>");
        out
    }
}

/// Формирует XML нижнего колонтитула с текстом и полем PAGE.
fn footer_xml(text: &str, show_number: bool) -> String {
    let mut xml = format!(r#"<w:ftr xmlns:w="{W}">"#);
    let mut footer = run(text, "");
    if show_number {
        if !text.is_empty() {
            paragraph(&mut xml, "HeaderFooter", false, None, &footer);
        }
        footer = field("PAGE", "1", "");
    }
    paragraph(&mut xml, "HeaderFooter", false, None, &footer);
    xml.push_str("</w:ftr>");
    xml
}

/// Формирует свойства документа для `docProps/core.xml`.
fn core_properties(doc: &Document) -> String {
    let metadata = &doc.project.metadata;
    let mut out = String::from(
        r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
    );
    write!(out, "<dc:title>{}</dc:title>", xml(&doc.project.title)).unwrap();
    if let Some(author) = &metadata.author {
        write!(out, "<dc:creator>{}</dc:creator>", xml(author)).unwrap();
    }
    if let Some(subject) = &metadata.subject {
        write!(out, "<dc:subject>{}</dc:subject>", xml(subject)).unwrap();
    }
    if let Some(keywords) = &metadata.keywords {
        write!(out, "<cp:keywords>{}</cp:keywords>", xml(keywords)).unwrap();
    }
    if !metadata.language.is_empty() {
        write!(out, "<dc:language>{}</dc:language>", xml(&metadata.language)).unwrap();
    }
    if let Some(date) = &metadata.date {
        let date = xml(date.w3c());
        write!(
            out,
            r#"<dcterms:created xsi:type="dcterms:W3CDTF">{date}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{date}</dcterms:modified>"#,
        )
        .unwrap();
    }
    out.push_str("</cp:coreProperties>");
    out
}

/// ZIP-пакет OOXML, который строится в памяти.
struct Package(ZipWriter<Cursor<Vec<u8>>>);

impl Package {
    /// Создаёт запись ZIP и записывает содержимое части.
    fn bytes(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.0.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        self.0.write_all(data)?;
        Ok(())
    }

    /// Записывает XML-часть с декларацией UTF-8.
    fn xml(&mut self, name: &str, body: &str) -> Result<()> {
        self.bytes(
            name,
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>{body}")
                .as_bytes(),
        )
    }

    /// Записывает часть Word и дополняет описания её связи и типа.
    fn word_part(
        &mut self,
        id: &str,
        file: &str,
        kind: &str,
        body: &str,
        rels: &mut String,
        types: &mut String,
    ) -> Result<()> {
        write!(
            rels,
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{file}.xml"/>"#
        )
        .unwrap();
        write!(types, r#"<Override PartName="/word/{file}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#).unwrap();
        self.xml(&format!("word/{file}.xml"), body)
    }
}

/// Формирует стили абзацев для стандартных ролей и именованных стилей проекта.
///
/// Стили заголовков содержат уровни структуры, используемые Word для
/// навигации и обновления оглавления.
fn styles(doc: &Document) -> String {
    let s = &doc.docx_styles;
    let language = doc.project.metadata.language.as_str();
    let mut out = format!(r#"<w:styles xmlns:w="{W}">"#);
    style(&mut out, "Normal", &s.body, "", true, language);
    for level in 1..=9 {
        let outline = format!(r#"<w:keepNext/><w:outlineLvl w:val="{}"/>"#, level - 1);
        style(
            &mut out,
            &format!("Heading{level}"),
            s.heading(level),
            &outline,
            false,
            language,
        );
        style(
            &mut out,
            &format!("UnnumberedHeading{level}"),
            s.heading(level),
            &outline,
            false,
            language,
        );
        let mut toc = s.body.clone();
        toc.align = Align::Left;
        toc.first_line_mm = f64::from(level - 1) * 5.0;
        style(&mut out, &format!("TOC{level}"), &toc, "", false, language);
    }
    style(
        &mut out,
        "StructuralHeading",
        &s.structural_heading,
        "<w:keepNext/>",
        false,
        language,
    );
    style(
        &mut out,
        "StructuralOutline",
        &s.structural_heading,
        r#"<w:keepNext/><w:outlineLvl w:val="0"/>"#,
        false,
        language,
    );
    style(&mut out, "TableText", &s.table, "", false, language);
    style(&mut out, "Caption", &s.caption, "", false, language);
    style(&mut out, "Source", &s.source, "", false, language);
    let mut table_caption = s.caption.clone();
    table_caption.align = Align::Left;
    table_caption.after_pt += 4.0;
    style(
        &mut out,
        "TableCaption",
        &table_caption,
        "<w:keepNext/>",
        false,
        language,
    );
    style(&mut out, "FootnoteText", &s.footnote, "", false, language);
    style(&mut out, "Bibliography", &s.bibliography, "", false, language);
    if let Some(code) = &s.code {
        let code_style = Style {
            font: code.font.clone(),
            size_pt: code.size_pt,
            line_spacing: code.line_spacing,
            first_line_mm: 0.0,
            before_pt: 0.0,
            after_pt: 0.0,
            bold: false,
            italic: false,
            align: Align::Left,
        };
        style(&mut out, "Code", &code_style, "", false, language);
    }
    let figure = Style {
        align: Align::Center,
        first_line_mm: 0.0,
        before_pt: 5.0,
        after_pt: 5.0,
        ..s.caption.clone()
    };
    style(&mut out, "Figure", &figure, "<w:keepNext/>", false, language);
    let equation = Style {
        align: Align::Left,
        first_line_mm: 0.0,
        line_spacing: 1.0,
        before_pt: 6.0,
        after_pt: 6.0,
        ..s.body.clone()
    };
    style(&mut out, "Equation", &equation, "", false, language);
    let mut furniture = Style {
        align: Align::Center,
        first_line_mm: 0.0,
        size_pt: 10.0,
        line_spacing: 1.0,
        before_pt: 0.0,
        after_pt: 0.0,
        bold: false,
        italic: false,
        ..s.body.clone()
    };
    style(&mut out, "HeaderFooter", &furniture, "", false, language);
    furniture.size_pt = 1.0;
    style(&mut out, "TocEnd", &furniture, "", false, language);
    for (name, settings) in &s.named {
        style(
            &mut out,
            &format!("Named_{name}"),
            settings,
            "",
            false,
            language,
        );
    }
    out.push_str("</w:styles>");
    out
}

/// Записывает свойства стиля с переводом исходных размеров в единицы Word.
fn style(
    out: &mut String,
    id: &str,
    style: &Style,
    extra: &str,
    default: bool,
    language: &str,
) {
    let default = if default { r#" w:default="1""# } else { "" };
    let name = id.strip_prefix("Heading").map_or_else(
        || id.strip_prefix("Named_").unwrap_or(id).to_owned(),
        |level| format!("heading {level}"),
    );
    let name = xml(&name);
    let font = xml(&style.font);
    let align = match style.align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "both",
    };
    let bold = if style.bold { "<w:b/>" } else { "" };
    let italic = if style.italic { "<w:i/>" } else { "" };
    let keep = if extra.contains("<w:keepNext/>") {
        "<w:keepNext/>"
    } else {
        ""
    };
    let outline = extra.strip_prefix("<w:keepNext/>").unwrap_or(extra);
    let size = (style.size_pt * 2.0).round() as i64;
    write!(
        out,
        r#"<w:style w:type="paragraph" w:styleId="{id}"{default}><w:name w:val="{name}"/><w:pPr>{keep}<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="auto"/><w:ind w:firstLine="{}"/><w:jc w:val="{align}"/>{outline}</w:pPr><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}" w:cs="{font}"/>{bold}{italic}<w:color w:val="000000"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/><w:lang w:val="{}"/></w:rPr></w:style>"#,
        twips(style.before_pt), twips(style.after_pt), (style.line_spacing * 240.0).round() as i64, twips(pt(style.first_line_mm)), xml(language),
    ).unwrap();
}

/// Идентификатор схемы и экземпляра иерархической нумерации заголовков.
const HEADING_NUMBERING_ID: usize = 1;

/// Формирует определения нумерации и затем ссылающиеся на них экземпляры.
///
/// У заголовков девять уровней с составным номером. Схемы списков записываются
/// после схемы заголовков и получают отдельные идентификаторы.
fn numbering(doc: &Document, list_numbering: &[ListNumbering]) -> String {
    let mut out = format!(
        r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="{HEADING_NUMBERING_ID}"><w:multiLevelType w:val="multilevel"/>"#
    );
    for index in 0..9 {
        let number = (1..=index + 1)
            .map(|level| format!("%{level}"))
            .collect::<Vec<_>>()
            .join(".");
        let indent = twips(pt(doc.docx_styles.heading(index + 1).first_line_mm));
        write!(out, r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/><w:lvlText w:val="{number}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="0" w:firstLine="{indent}"/></w:pPr></w:lvl>"#).unwrap();
    }
    out.push_str("</w:abstractNum>");
    // В части numbering сначала идут определения, затем их экземпляры.
    for (index, definition) in list_numbering.iter().enumerate() {
        definition.write_definition(&mut out, lists::numbering_id(index));
    }
    write_numbering_instance(&mut out, HEADING_NUMBERING_ID);
    for index in 0..list_numbering.len() {
        write_numbering_instance(&mut out, lists::numbering_id(index));
    }
    out.push_str("</w:numbering>");
    out
}

/// Создаёт экземпляр нумерации со ссылкой на одноимённую схему.
fn write_numbering_instance(out: &mut String, id: usize) {
    write!(
        out,
        r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#
    )
    .unwrap();
}

/// Привязывает абзац к экземпляру нумерации и его уровню с нуля.
fn write_numbering_properties(out: &mut String, id: usize, level: u8) {
    write!(
        out,
        r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr>"#,
    )
    .unwrap();
}

/// Записывает абзац со стилем, опциональным разрывом и уровнем заголовка.
///
/// Параметр `text` содержит уже сформированный вложенный XML.
fn paragraph(out: &mut String, style: &str, page_break: bool, numbering: Option<u8>, text: &str) {
    write!(out, r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>"#).unwrap();
    if page_break {
        out.push_str("<w:pageBreakBefore/>");
    }
    if let Some(level) = numbering {
        write_numbering_properties(out, HEADING_NUMBERING_ID, level - 1);
    }
    write!(out, "</w:pPr>{text}</w:p>").unwrap();
}

/// Записывает строку оглавления с табулятором и сохранённым номером страницы.
fn toc_entry(out: &mut String, level: u8, start: &str, title: &str, page: usize, tabs: &str) {
    write!(
        out,
        r#"<w:p><w:pPr><w:pStyle w:val="TOC{level}"/>{tabs}</w:pPr>{start}{title}<w:r><w:tab/></w:r>{}</w:p>"#,
        run(&page.to_string(), "")
    )
    .unwrap();
}

/// Оборачивает математическое дерево в элемент Office Math.
fn equation(math: &Math) -> String {
    let mut out = "<m:oMath>".to_owned();
    math_xml(&mut out, math);
    out.push_str("</m:oMath>");
    out
}

/// Формирует OMML-формулу одной строки `align` из её ячеек.
fn equation_row(cells: &[Math]) -> String {
    let mut out = "<m:oMath>".to_owned();
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push_str(r#"<m:r><m:t xml:space="preserve"> </m:t></m:r>"#);
        }
        math_xml(&mut out, cell);
    }
    out.push_str("</m:oMath>");
    out
}

/// Строит OMML-матрицу из строк и столбцов.
fn matrix_xml(rows: &[Vec<Math>]) -> String {
    let mut out = "<m:m>".to_owned();
    for row in rows {
        out.push_str("<m:mr>");
        for cell in row {
            out.push_str("<m:e>");
            math_xml(&mut out, cell);
            out.push_str("</m:e>");
        }
        out.push_str("</m:mr>");
    }
    out.push_str("</m:m>");
    out
}

/// Оборачивает OMML-выражение штатным разделителем Word.
fn delimited_xml(left: Option<&str>, right: Option<&str>, inner: &str) -> String {
    format!(
        r#"<m:d><m:dPr><m:begChr m:val="{}"/><m:endChr m:val="{}"/></m:dPr><m:e>{inner}</m:e></m:d>"#,
        xml(left.unwrap_or("")),
        xml(right.unwrap_or(""))
    )
}

/// Рекурсивно переводит математические узлы в редактируемые элементы Word.
fn math_xml(out: &mut String, math: &Math) {
    match math {
        Math::Text(text) => write!(
            out,
            r#"<m:r><m:t xml:space="preserve">{}</m:t></m:r>"#,
            xml(text)
        )
        .unwrap(),
        Math::Row(items) => {
            for item in items {
                math_xml(out, item);
            }
        }
        Math::Fraction(top, bottom) => {
            out.push_str("<m:f><m:num>");
            math_xml(out, top);
            out.push_str("</m:num><m:den>");
            math_xml(out, bottom);
            out.push_str("</m:den></m:f>");
        }
        Math::Radical(body) => {
            out.push_str(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>"#);
            math_xml(out, body);
            out.push_str("</m:e></m:rad>");
        }
        Math::Script { base, sub, sup } => {
            let tag = match (sub.is_some(), sup.is_some()) {
                (true, true) => "sSubSup",
                (true, false) => "sSub",
                _ => "sSup",
            };
            write!(out, "<m:{tag}><m:e>").unwrap();
            math_xml(out, base);
            out.push_str("</m:e>");
            if let Some(sub) = sub {
                out.push_str("<m:sub>");
                math_xml(out, sub);
                out.push_str("</m:sub>");
            }
            if let Some(sup) = sup {
                out.push_str("<m:sup>");
                math_xml(out, sup);
                out.push_str("</m:sup>");
            }
            write!(out, "</m:{tag}>").unwrap();
        }
        Math::Matrix { kind, rows } => {
            if matches!(kind, MatrixKind::Align | MatrixKind::Aligned) {
                out.push_str("<m:eqArr>");
                for row in rows {
                    out.push_str("<m:e>");
                    for (index, cell) in row.iter().enumerate() {
                        if index > 0 {
                            out.push_str(r#"<m:r><m:t xml:space="preserve"> </m:t></m:r>"#);
                        }
                        math_xml(out, cell);
                    }
                    out.push_str("</m:e>");
                }
                out.push_str("</m:eqArr>");
            } else {
                let inner = matrix_xml(rows);
                let (left, right) = kind.delimiters();
                match (left, right) {
                    (None, None) => out.push_str(&inner),
                    _ => out.push_str(&delimited_xml(left, right, &inner)),
                }
            }
        }
        Math::Delimiter {
            left, right, body, ..
        } => {
            let mut inner = String::new();
            math_xml(&mut inner, body);
            out.push_str(&delimited_xml(left.as_deref(), right.as_deref(), &inner));
        }
    }
}

/// Создаёт закладку с идентификатором и именем цели из модели.
fn anchor(target: &Target, inner: &str) -> String {
    anchor_named(target.id, &target.bookmark(), inner)
}

/// Окружает готовый XML началом и концом одной закладки.
fn anchor_named(id: usize, name: &str, inner: &str) -> String {
    format!(r#"<w:bookmarkStart w:id="{id}" w:name="{name}"/>{inner}<w:bookmarkEnd w:id="{id}"/>"#)
}

/// Оборачивает готовый XML ссылкой на внутреннюю закладку.
fn hyperlink(anchor: &str, inner: &str) -> String {
    format!(r#"<w:hyperlink w:anchor="{anchor}">{inner}</w:hyperlink>"#)
}

/// Завершающая часть составного поля Word.
const FIELD_END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

/// Записывает начало поля, инструкцию и разделитель перед сохранённым результатом.
fn field_start(instruction: &str) -> String {
    let instruction = xml(instruction);
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin" w:dirty="true"/></w:r><w:r><w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
    )
}

/// Собирает составное поле с текстом, видимым до обновления редактором.
fn field(instruction: &str, value: &str, formatting: &str) -> String {
    format!(
        "{}{}{FIELD_END}",
        field_start(instruction),
        run(value, formatting)
    )
}

/// Записывает номер объекта в поле SEQ со счётчиком соответствующего вида.
fn sequence(target: &Target, label: &str) -> String {
    field(&format!(r"SEQ {label} \* ARABIC"), &target.value, "")
}

/// Записывает фрагмент текста Word с экранированием и сохранением пробелов.
fn run(text: &str, formatting: &str) -> String {
    let text = xml(text);
    if formatting.is_empty() {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    } else {
        format!(r#"<w:r><w:rPr>{formatting}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }
}

/// Формирует содержимое абзаца, сохраняя явные переводы строк как `w:br`.
fn multiline_run(text: &str) -> String {
    let mut out = String::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push_str("<w:r><w:br/></w:r>");
        }
        out.push_str(&run(line, ""));
    }
    out
}

/// Экранирует символы, специальные для текста и атрибутов XML.
fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Формирует параметры текстового фрагмента для токена кода.
fn token_format(color: Color, bold: bool, italic: bool) -> String {
    let mut formatting = format!(r#"<w:color w:val="{}"/>"#, color.hex());
    if bold {
        formatting.push_str("<w:b/>");
    }
    if italic {
        formatting.push_str("<w:i/>");
    }
    formatting
}

/// Записывает абзац ячейки таблицы с заданным выравниванием столбца.
fn table_paragraph(out: &mut String, align: &str, content: &str) {
    write!(
        out,
        r#"<w:p><w:pPr><w:pStyle w:val="TableText"/><w:jc w:val="{align}"/></w:pPr>{content}</w:p>"#
    )
    .unwrap();
}

/// Переводит выравнивание модели в значение `w:jc` для Word.
fn word_align(align: Align) -> &'static str {
    match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "both",
    }
}

/// Записывает абзац кода в ячейку таблицы без дополнительных интервалов.
fn code_paragraph(out: &mut String, runs: &str) {
    write!(
        out,
        r#"<w:p><w:pPr><w:pStyle w:val="Code"/><w:spacing w:before="0" w:after="0"/></w:pPr>{runs}</w:p>"#
    )
    .unwrap();
}

/// Переводит миллиметры в двадцатые доли пункта для WordprocessingML.
fn mm_twips(mm: f64) -> i64 {
    twips(pt(mm))
}

/// Переводит толщину линии в восьмые доли пункта для границы Word.
fn border_size(thickness_mm: f64) -> i64 {
    ((pt(thickness_mm) * 8.0).round() as i64).clamp(2, 96)
}

/// Распределяет ширину между колонками пропорционально их весам.
///
/// Остаток от округления добавляется последней колонке, чтобы сумма
/// ширин точно совпадала с доступной шириной.
fn distribute(total: i64, weights: &[f64]) -> Vec<i64> {
    let sum: f64 = weights.iter().sum();
    let mut result = Vec::with_capacity(weights.len());
    let mut used = 0;
    for (index, weight) in weights.iter().enumerate() {
        if index + 1 == weights.len() {
            result.push(total - used);
        } else {
            let width = (total as f64 * weight / sum).round() as i64;
            result.push(width);
            used += width;
        }
    }
    result
}

/// Записывает пустой абзац минимальной высоты для завершения ячейки таблицы.
fn title_empty_paragraph(out: &mut String) {
    out.push_str(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/><w:szCs w:val="2"/></w:rPr></w:pPr></w:p>"#,
    );
}

/// Записывает абзац титульника с явными интервалами до и после.
fn title_paragraph(out: &mut String, style: &str, before: i64, after: i64, text: &str) {
    write!(
        out,
        r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:spacing w:before="{before}" w:after="{after}"/></w:pPr>{text}</w:p>"#
    )
    .unwrap();
}

/// Переводит размер в двадцатые доли пункта для WordprocessingML.
fn twips(points: f64) -> i64 {
    (points * 20.0).round() as i64
}

/// Переводит размер в английские метрические единицы для DrawingML.
fn emu(points: f64) -> i64 {
    (points * 12700.0).round() as i64
}




