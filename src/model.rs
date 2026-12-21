//! Общая модель документа с разрешёнными стилями, метками и нумерацией.
//!
//! Первый проход связывает исходные блоки со стилями, файлами изображений
//! и целями перекрёстных ссылок. Второй проверяет текстовые ссылки на уже
//! собранные цели и назначает номера цитат и сносок. Экспортёры получают
//! модель после обоих проходов.

mod bibliography;

use crate::Result;
use crate::code::Token;
use crate::config::{EquationNumbering, Project, ResolvedStyles};
use crate::markup::{self, Cell, FloatKind, Inline, List, ListEntry, SourceBlock};
use crate::math::{Math, MatrixKind};
use image::{DynamicImage, ImageFormat};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Заголовок библиографии, которую экспортёр добавляет автоматически.
pub const BIBLIOGRAPHY_TITLE: &str = "СПИСОК ИСПОЛЬЗОВАННЫХ ИСТОЧНИКОВ";

/// Собранный документ, общий для обоих экспортёров.
///
/// Ключи ссылок ведут к целям, ключи цитат ведут к номерам библиографии.
/// Записи библиографии расположены в порядке присвоенных номеров.
pub struct Document {
    pub project: Project,
    pub styles: ResolvedStyles,
    pub docx_styles: ResolvedStyles,
    pub blocks: Vec<Block>,
    pub references: BTreeMap<String, Target>,
    pub citations: BTreeMap<String, usize>,
    pub bibliography: Vec<BibliographyEntry>,
    bibliography_in_source: bool,
}

/// Блок готового документа. Путь и строка используются для ошибок экспорта.
pub struct Block {
    pub origin: PathBuf,
    pub line: usize,
    pub kind: BlockKind,
}

/// Элемент документа после загрузки ресурсов и назначения целей ссылок.
pub enum BlockKind {
    Paragraph {
        text: Vec<Inline>,
        style: Option<String>,
    },
    Heading(Heading),
    Equation {
        math: Math,
        targets: Vec<Target>,
    },
    Figure {
        image: DynamicImage,
        caption: Vec<Inline>,
        target: Target,
        width_mm: f64,
        height_mm: f64,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        caption: Vec<Inline>,
        target: Target,
        widths_mm: Vec<f64>,
        align: Vec<crate::config::Align>,
    },
    Code {
        tokens: Vec<Vec<Token>>,
        caption: Vec<Inline>,
        target: Target,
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

/// Заголовок с итоговым уровнем и общей для обоих форматов целью ссылки.
///
/// Признак структурного раздела определяет оформление и начало новой страницы.
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub structural: bool,
    pub target: Target,
}

/// Вид цели, по которому экспортёр выбирает представление номера или поля.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    NumberedHeading,
    AppendixHeading,
    Heading,
    Equation,
    Figure,
    Table,
    Listing,
}

/// Цель ссылки с уникальным идентификатором и отображаемым значением.
///
/// Значение содержит номер объекта или текст ненумерованного заголовка.
/// Идентификатор назначается и объектам без метки, например для оглавления.
#[derive(Clone)]
pub struct Target {
    pub id: usize,
    pub kind: TargetKind,
    pub value: String,
}

impl Target {
    /// Строит имя якоря, пригодное для закладок Word и целей PDF.
    pub fn bookmark(&self) -> String {
        format!("Target{}", self.id)
    }

    /// Формирует подпись для `\autoref` по виду цели и её номеру.
    pub fn autoref_text(&self) -> String {
        let word = match self.kind {
            TargetKind::Figure => "рисунок",
            TargetKind::Table => "таблица",
            TargetKind::Equation => "формула",
            TargetKind::Listing => "листинг",
            TargetKind::NumberedHeading | TargetKind::Heading => "раздел",
            TargetKind::AppendixHeading => "приложение",
        };
        if self.kind == TargetKind::Heading {
            format!("{word} «{}»", self.value)
        } else {
            format!("{word} {}", self.value)
        }
    }
}

/// Часть номера цитирования с диапазоном или отдельным источником.
pub struct CitationPart {
    pub text: String,
    pub number: usize,
}

/// Заголовок списка объектов по виду.
pub fn list_of_title(kind: FloatKind) -> &'static str {
    match kind {
        FloatKind::Figures => "СПИСОК РИСУНКОВ",
        FloatKind::Tables => "СПИСОК ТАБЛИЦ",
        FloatKind::Listings => "СПИСОК ЛИСТИНГОВ",
    }
}

/// Формирует строку списка объектов с подписью и номером цели.
pub fn list_entry_text(label: &str, caption: &[Inline], target: &Target) -> String {
    let caption = inline_plain_text(caption);
    if caption.trim().is_empty() {
        format!("{label} {}", target.value)
    } else {
        format!("{label} {} — {}", target.value, caption)
    }
}

/// Преобразует встроенные узлы подписи в простой текст для списков.
pub fn inline_plain_text(nodes: &[Inline]) -> String {
    let mut result = String::new();
    for node in nodes {
        match node {
            Inline::Text(text) => result.push_str(text),
            Inline::LineBreak => result.push(' '),
            Inline::Bold(children) | Inline::Italic(children) => {
                result.push_str(&inline_plain_text(children));
            }
            Inline::Reference(_) | Inline::PageReference(_) | Inline::AutoReference(_) => {
                result.push('…');
            }
            Inline::Cite { .. } => result.push_str("[…]"),
            Inline::Math(_) => result.push('…'),
            Inline::Footnote(_, number) => result.push_str(&number.to_string()),
        }
    }
    result
}

/// Библиографическое описание с номером, назначенным при сборке.
pub struct BibliographyEntry {
    pub number: usize,
    pub description: String,
}

impl Document {
    /// Читает проект, раскрывает команды и строит проверенную модель документа.
    ///
    /// После загрузки определений главы читаются в порядке манифеста.
    /// Ссылки проверяются после сбора всех меток, поэтому цель может находиться
    /// в следующем файле. Даже если список литературы расположен в середине
    /// документа, источники сначала нумеруются по первому появлению цитаты.
    pub fn load(path: &Path) -> Result<Self> {
        let project = Project::load(path)?;
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        let styles = project.resolve_styles(root)?;
        let docx_styles = project.resolve_docx_styles(&styles)?;
        let sources_in_order = project
            .bibliography
            .as_ref()
            .map(|file| bibliography::load(&root.join(file)))
            .transpose()?;
        let sources = sources_in_order.as_ref().map(|entries| {
            entries
                .iter()
                .map(|(key, description)| (key.as_str(), description.as_str()))
                .collect::<BTreeMap<_, _>>()
        });

        // Файлы определений читаются до текста и в порядке манифеста.
        // Та же таблица сохраняется между главами в порядке их подключения.
        let mut definitions = markup::Definitions::default();
        for file in &project.definitions {
            definitions.load(&root.join(file))?;
        }

        // Сначала регистрируем все цели, в том числе из последующих файлов.
        let (page_width_mm, page_height_mm) = project.page.format.dimensions_mm();
        let mut assembly = Assembly {
            equation_numbering: project.numbering.equations,
            text_width_mm: page_width_mm
                - project.page.margins_mm.left
                - project.page.margins_mm.right,
            text_height_mm: page_height_mm
                - project.page.margins_mm.top
                - project.page.margins_mm.bottom,
            ..Assembly::default()
        };
        for entry in &project.files {
            let path = root.join(&entry.path);
            let blocks = markup::parse_file(&path, &mut definitions, &project.typography)?;
            let shift = level_shift(&blocks, entry.level)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            for block in blocks {
                let kind = assembly
                    .add(block.kind, &path, shift, &styles)
                    .map_err(|error| format!("{}:{}: {error}", path.display(), block.line))?;
                assembly.blocks.push(Block {
                    origin: path.clone(),
                    line: block.line,
                    kind,
                });
            }
        }
        if assembly.blocks.is_empty() {
            return Err("в подключённых файлах нет текста".into());
        }

        // Второй проход проверяет ссылки и нумерует источники и сноски по первому появлению.
        let mut validation = Validation {
            references: &assembly.references,
            sources: sources.as_ref(),
            citations: BTreeMap::new(),
            bibliography: Vec::new(),
            bibliography_in_source: false,
            footnotes: 0,
        };
        for block in &mut assembly.blocks {
            validation
                .block(&mut block.kind)
                .map_err(|error| format!("{}:{}: {error}", block.origin.display(), block.line))?;
        }
        // Сначала сохраняем номера всех цитат, даже если они стоят после
        // списка. Остальным записям назначаем номера в порядке файла YAML.
        if validation.bibliography_in_source
            && let Some(entries) = &sources_in_order
        {
            for (key, _) in entries {
                validation.cite(key)?;
            }
        }
        Ok(Self {
            project,
            styles,
            docx_styles,
            blocks: assembly.blocks,
            citations: validation.citations,
            bibliography: validation.bibliography,
            bibliography_in_source: validation.bibliography_in_source,
            references: assembly.references,
        })
    }

    /// Проверяет, нужно ли экспортёру добавить список литературы в конец.
    pub fn has_automatic_bibliography(&self) -> bool {
        !self.bibliography_in_source && !self.bibliography.is_empty()
    }

    /// Возвращает заголовки в порядке документа для оглавления и закладок.
    pub fn headings(&self) -> impl Iterator<Item = &Heading> {
        self.blocks.iter().filter_map(|block| match &block.kind {
            BlockKind::Heading(heading) => Some(heading),
            _ => None,
        })
    }

    /// Формирует части цитирования, сворачивая подряд идущие номера в диапазоны.
    ///
    /// Номера сортируются по возрастанию; последовательность из трёх и более
    /// номеров превращается в диапазон `1–3`, остальные перечисляются через
    /// запятую. Диапазон ссылается на первый источник последовательности.
    pub fn citation_parts(&self, keys: &[String]) -> Vec<CitationPart> {
        let mut numbers = keys
            .iter()
            .filter_map(|key| self.citations.get(key).copied())
            .collect::<Vec<_>>();
        numbers.sort_unstable();
        numbers.dedup();
        let mut parts = Vec::new();
        let mut index = 0usize;
        while index < numbers.len() {
            let start = numbers[index];
            let mut end = start;
            while index + 1 < numbers.len() && numbers[index + 1] == end + 1 {
                index += 1;
                end = numbers[index];
            }
            if end - start >= 2 {
                parts.push(CitationPart {
                    text: format!("{start}–{end}"),
                    number: start,
                });
            } else {
                for number in start..=end {
                    parts.push(CitationPart {
                        text: number.to_string(),
                        number,
                    });
                }
            }
            index += 1;
        }
        parts
    }
}

/// Вычисляет общий сдвиг уровней относительно первого обычного заголовка файла.
///
/// Структурные заголовки не участвуют в расчёте. Для пустого файла сдвиг нулевой.
fn level_shift(blocks: &[markup::Located], level: Option<u8>) -> Result<i16> {
    let Some(level) = level else { return Ok(0) };
    if !(1..=9).contains(&level) {
        return Err("уровень подключения должен быть от 1 до 9".into());
    }
    // Пустая заготовка не содержит заголовков, которые нужно сдвигать.
    if blocks.is_empty() {
        return Ok(0);
    }
    let first = blocks.iter().find_map(|block| match block.kind {
        SourceBlock::Heading {
            level,
            structural: false,
            ..
        } => Some(level),
        _ => None,
    });
    let first = first.ok_or("для переопределения уровня файл должен содержать заголовок")?;
    Ok(i16::from(level) - i16::from(first))
}

/// Состояние первого прохода со счётчиками и общим пространством меток.
#[derive(Default)]
struct Assembly {
    blocks: Vec<Block>,
    references: BTreeMap<String, Target>,
    sections: [usize; 9],
    appendix: bool,
    equation_numbering: EquationNumbering,
    text_width_mm: f64,
    text_height_mm: f64,
    equations: usize,
    section_equations: usize,
    figures: usize,
    tables: usize,
    listings: usize,
    next_id: usize,
}

impl Assembly {
    /// Превращает блок исходника в блок документа и регистрирует его цель.
    ///
    /// У обычного заголовка учитывается сдвиг файла. Для нумерованного
    /// подраздела должны существовать номера всех родительских уровней.
    /// При увеличении счётчика уровня более глубокие обнуляются. Формулы,
    /// рисунки и таблицы нумеруются отдельными сквозными счётчиками.
    fn add(
        &mut self,
        kind: SourceBlock,
        source: &Path,
        shift: i16,
        styles: &ResolvedStyles,
    ) -> Result<BlockKind> {
        Ok(match kind {
            SourceBlock::Paragraph { text, style } => {
                if let Some(name) = &style
                    && !styles.named.contains_key(name)
                {
                    return Err(format!("неизвестный стиль {name:?}").into());
                }
                BlockKind::Paragraph { text, style }
            }
            SourceBlock::Heading {
                level,
                mut title,
                numbered,
                structural,
                label,
            } => {
                if structural {
                    title = title.to_uppercase();
                }
                let level = if structural {
                    1
                } else {
                    i16::from(level) + shift
                };
                if !(1..=9).contains(&level) {
                    return Err("переопределённый уровень заголовка выходит за пределы 1–9".into());
                }
                let index = (level - 1) as usize;
                let target = if numbered {
                    if self.sections[..index].contains(&0) {
                        return Err(
                            "у нумерованного подраздела отсутствует родительский раздел".into()
                        );
                    }
                    self.sections[index] += 1;
                    self.sections[index + 1..].fill(0);
                    if index == 0 {
                        self.section_equations = 0;
                    }
                    if self.appendix {
                        let top = appendix_letter(self.sections[0])?;
                        let number = if index == 0 {
                            top
                        } else {
                            let mut parts = vec![top];
                            parts.extend(
                                self.sections[1..=index]
                                    .iter()
                                    .map(usize::to_string),
                            );
                            parts.join(".")
                        };
                        self.target(TargetKind::AppendixHeading, number, label)?
                    } else {
                        let number = self.sections[..=index]
                            .iter()
                            .map(usize::to_string)
                            .collect::<Vec<_>>()
                            .join(".");
                        self.target(TargetKind::NumberedHeading, number, label)?
                    }
                } else {
                    self.target(TargetKind::Heading, title.clone(), label)?
                };
                BlockKind::Heading(Heading {
                    level: level as u8,
                    title,
                    structural,
                    target,
                })
            }
            SourceBlock::Equation { math, labels } => {
                let row_count = match &math {
                    Math::Matrix {
                        kind: MatrixKind::Align,
                        rows,
                    } => rows.len(),
                    _ => 1,
                };
                let mut targets = Vec::with_capacity(row_count);
                for index in 0..row_count {
                    let value = self.next_equation_number();
                    let label = labels.get(index).cloned().flatten();
                    targets.push(self.target(TargetKind::Equation, value, label)?);
                }
                BlockKind::Equation { math, targets }
            }
            SourceBlock::Figure {
                path,
                caption,
                label,
                options,
            } => {
                let path = source.parent().unwrap_or_else(|| Path::new(".")).join(path);
                let image = load_figure(&path)?;
                let natural_width_mm = pixels_to_mm(image.width());
                let natural_height_mm = pixels_to_mm(image.height());
                let (width_mm, height_mm) = options.resolve(
                    natural_width_mm,
                    natural_height_mm,
                    self.text_width_mm,
                    self.text_height_mm * 0.7,
                );
                self.figures += 1;
                let target =
                    self.target(TargetKind::Figure, self.figures.to_string(), Some(label))?;
                BlockKind::Figure {
                    image,
                    caption,
                    target,
                    width_mm,
                    height_mm,
                }
            }
            SourceBlock::Table {
                rows,
                caption,
                label,
                options,
            } => {
                let (columns, _) = markup::table_cell_positions(&rows)?;
                let (widths_mm, align) =
                    options.resolve(columns, self.text_width_mm, styles.table.align)?;
                self.tables += 1;
                let target =
                    self.target(TargetKind::Table, self.tables.to_string(), Some(label))?;
                BlockKind::Table {
                    rows,
                    caption,
                    target,
                    widths_mm,
                    align,
                }
            }
            SourceBlock::Code {
                language,
                code,
                caption,
                label,
            } => {
                let Some(code_style) = &styles.code else {
                    return Err("для блока code укажите code_style в project.yaml".into());
                };
                let tokens = crate::code::tokenize(&language, &code, code_style.tab_width)?;
                self.listings += 1;
                let target =
                    self.target(TargetKind::Listing, self.listings.to_string(), Some(label))?;
                BlockKind::Code {
                    tokens,
                    caption,
                    target,
                }
            }
            SourceBlock::List(list) => BlockKind::List(list),
            SourceBlock::Source { text } => BlockKind::Source { text },
            SourceBlock::Section { landscape } => BlockKind::Section { landscape },
            SourceBlock::ListOf { kind } => BlockKind::ListOf { kind },
            SourceBlock::Appendix => {
                self.appendix = true;
                self.sections.fill(0);
                self.section_equations = 0;
                BlockKind::Appendix
            }
            SourceBlock::Bibliography => BlockKind::Bibliography,
            SourceBlock::PageBreak => BlockKind::PageBreak,
        })
    }

    /// Назначает следующий номер формулы с учётом настройки нумерации.
    fn next_equation_number(&mut self) -> String {
        self.equations += 1;
        match self.equation_numbering {
            EquationNumbering::Continuous => self.equations.to_string(),
            EquationNumbering::Section => {
                self.section_equations += 1;
                let prefix = if self.appendix {
                    appendix_letter(self.sections[0]).unwrap_or_else(|_| "0".to_owned())
                } else {
                    self.sections[0].to_string()
                };
                format!("{prefix}.{}", self.section_equations)
            }
        }
    }

    /// Выделяет идентификатор и при наличии метки регистрирует цель.
    ///
    /// Повторное определение метки завершается ошибкой сборки.
    fn target(&mut self, kind: TargetKind, value: String, label: Option<String>) -> Result<Target> {
        self.next_id += 1;
        let target = Target {
            id: self.next_id,
            kind,
            value,
        };
        if let Some(key) = label {
            if self.references.contains_key(&key) {
                return Err(format!("повторная метка {key:?}").into());
            }
            self.references.insert(key, target.clone());
        }
        Ok(target)
    }
}

/// Возвращает заглавную букву приложения по номеру, начиная с единицы.
fn appendix_letter(index: usize) -> Result<String> {
    const LETTERS: &str = "АБВГДЕЖЗИКЛМНОПРСТУФХЦЧШЩЭЮЯ";
    if index == 0 {
        return Err("приложение должно находиться в нумерованном разделе".into());
    }
    LETTERS
        .chars()
        .nth(index - 1)
        .map(|letter| letter.to_string())
        .ok_or_else(|| "слишком много приложений".into())
}

/// Переводит размер растра в миллиметры при разрешении 96 DPI.
fn pixels_to_mm(pixels: u32) -> f64 {
    f64::from(pixels) * 0.75 * 25.4 / 72.0
}

/// Определяет формат PNG, JPEG или SVG и декодирует изображение в общий растр.
fn load_figure(path: &Path) -> Result<DynamicImage> {
    let load = || -> Result<DynamicImage> {
        let bytes = std::fs::read(path)?;
        let format = image::guess_format(&bytes).ok();
        match format {
            Some(format @ (ImageFormat::Png | ImageFormat::Jpeg)) => {
                Ok(image::load_from_memory_with_format(&bytes, format)?)
            }
            _ if looks_like_svg(&bytes) => load_svg(&bytes, path),
            _ => Err("поддерживаются рисунки PNG, JPEG и SVG".into()),
        }
    };
    load().map_err(|error| format!("{}: {error}", path.display()).into())
}

/// Проверяет, похоже ли содержимое файла на SVG-документ.
fn looks_like_svg(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && text.contains("<svg"))
}

/// Растеризует SVG в общий формат изображения для PDF и DOCX.
///
/// Поддерживаются векторные и растровые элементы, которые умеет разбирать
/// `resvg`; скрипты и внешние сетевые ресурсы не выполняются. Слишком большой
/// холст отклоняется до выделения памяти, а ошибки разбора содержат причину.
fn load_svg(bytes: &[u8], path: &Path) -> Result<DynamicImage> {
    const MAX_SVG_PIXELS: u64 = 50_000_000;
    let source = std::str::from_utf8(bytes).map_err(|_| "SVG должен быть в кодировке UTF-8")?;
    let mut options = resvg::usvg::Options {
        resources_dir: path.parent().map(Path::to_path_buf),
        ..Default::default()
    };
    options.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(source, &options)
        .map_err(|error| format!("не удалось разобрать SVG: {error}"))?;
    let size = tree.size().to_int_size();
    if size.width() == 0 || size.height() == 0 {
        return Err("SVG имеет нулевой размер".into());
    }
    if u64::from(size.width()) * u64::from(size.height()) > MAX_SVG_PIXELS {
        return Err("SVG слишком большой для растеризации".into());
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or("не удалось выделить память для SVG")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );
    let pixels = pixmap.take();
    let image = image::RgbaImage::from_raw(size.width(), size.height(), pixels)
        .ok_or("не удалось получить растр SVG")?;
    Ok(DynamicImage::ImageRgba8(image))
}

/// Состояние второго прохода с нумерацией цитат и сносок.
struct Validation<'a> {
    references: &'a BTreeMap<String, Target>,
    sources: Option<&'a BTreeMap<&'a str, &'a str>>,
    citations: BTreeMap<String, usize>,
    bibliography: Vec<BibliographyEntry>,
    bibliography_in_source: bool,
    footnotes: usize,
}

impl Validation<'_> {
    /// Проверяет текстовые узлы блока и уникальность явной библиографии.
    ///
    /// Для таблицы подпись обрабатывается перед ячейками, как при чтении
    /// исходника. В списке абзацы обходятся последовательно по пунктам.
    fn block(&mut self, block: &mut BlockKind) -> Result<()> {
        match block {
            BlockKind::Paragraph { text, .. } | BlockKind::Source { text } => self.inlines(text)?,
            BlockKind::List(list) => self.list(list)?,
            BlockKind::Section { .. } | BlockKind::ListOf { .. } | BlockKind::Appendix => {}
            BlockKind::Figure { caption, .. } => self.inlines(caption)?,
            BlockKind::Table { rows, caption, .. } => {
                self.inlines(caption)?;
                for cell in rows.iter_mut().flatten() {
                    self.inlines(&mut cell.content)?;
                }
            }
            BlockKind::Code { caption, .. } => self.inlines(caption)?,
            BlockKind::Bibliography => {
                if self.sources.is_none() {
                    return Err(
                        r"для \printbibliography укажите bibliography в project.yaml".into(),
                    );
                }
                if self.bibliography_in_source {
                    return Err(r"\printbibliography допускается один раз в документе".into());
                }
                self.bibliography_in_source = true;
            }
            _ => {}
        }
        Ok(())
    }

    /// Обходит абзацы и вложенные списки, проверяя все текстовые узлы.
    fn list(&mut self, list: &mut List) -> Result<()> {
        for item in &mut list.items {
            for entry in &mut item.entries {
                match entry {
                    ListEntry::Paragraph(text) => self.inlines(text)?,
                    ListEntry::List(nested) => self.list(nested)?,
                }
            }
        }
        Ok(())
    }

    /// Рекурсивно проверяет ссылки и назначает номера в порядке чтения.
    ///
    /// Повторные ключи внутри одной команды цитирования удаляются с
    /// сохранением порядка первого появления. Ссылки внутри выделения и
    /// текста сноски учитываются наравне со ссылками основного текста.
    fn inlines(&mut self, items: &mut [Inline]) -> Result<()> {
        for item in items {
            match item {
                Inline::Bold(children) | Inline::Italic(children) => self.inlines(children)?,
                Inline::Footnote(children, number) => {
                    self.footnotes += 1;
                    *number = self.footnotes;
                    self.inlines(children)?;
                }
                Inline::Reference(key)
                | Inline::PageReference(key)
                | Inline::AutoReference(key) => {
                    if !self.references.contains_key(key) {
                        return Err(format!("ссылка на неизвестную метку {key:?}").into());
                    }
                }
                Inline::Cite { keys, .. } => {
                    let mut unique = BTreeSet::new();
                    keys.retain(|key| unique.insert(key.clone()));
                    for key in keys {
                        self.cite(key)?;
                    }
                }
                Inline::Text(_) | Inline::Math(_) | Inline::LineBreak => {}
            }
        }
        Ok(())
    }

    /// Присваивает следующий номер известному источнику при первом вызове.
    ///
    /// Повторный вызов для того же ключа сохраняет существующую запись.
    fn cite(&mut self, key: &str) -> Result<()> {
        if self.citations.contains_key(key) {
            return Ok(());
        }
        let description = self
            .sources
            .and_then(|sources| sources.get(key))
            .ok_or_else(|| format!("неизвестный источник {key:?}"))?;
        let number = self.bibliography.len() + 1;
        self.citations.insert(key.to_owned(), number);
        self.bibliography.push(BibliographyEntry {
            number,
            description: (*description).to_owned(),
        });
        Ok(())
    }
}
