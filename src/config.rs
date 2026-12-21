//! Чтение манифеста и наследование стилей перед сборкой документа.
//!
//! Serde заполняет пропуски значениями по умолчанию и отклоняет неизвестные
//! поля. После этого компилятор проверяет геометрию страницы и строит полные
//! стили. PDF и DOCX получают одинаковые значения шрифтов, интервалов и полей.

use crate::code::{CodeStyle, load_code_style};
use crate::title_page::{TitlePage, TitlePageInput};
use crate::typography::Typography;
use crate::{Result, read_text};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Отступ для текста пункта списка в миллиметрах, общий для PDF и DOCX.
pub const LIST_INDENT_MM: f64 = 10.0;

/// Манифест проекта. Пути считаются относительно каталога манифеста.
///
/// Порядок `definitions` и `files` определяет, в какой момент каждое
/// объявление пользовательской команды становится доступным.
pub struct Project {
    pub title: String,
    pub title_page: TitlePage,
    pub page: Page,
    pub contents: Contents,
    pub files: Vec<Source>,
    pub definitions: Vec<PathBuf>,
    pub styles: Styles,
    pub style_files: Vec<PathBuf>,
    pub code_style: Option<PathBuf>,
    pub bibliography: Option<PathBuf>,
    pub typography: Typography,
    pub metadata: DocumentMetadata,
    pub numbering: Numbering,
    pub docx_format: Paper,
    pub docx_margins_mm: Margins,
    docx_styles: Styles,
}

/// Правила нумерации объектов и страниц документа.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Numbering {
    pub equations: EquationNumbering,
    pub pages: PageNumbering,
}

/// Нумерация титульной страницы, содержания и основного текста.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageNumbering {
    pub title: PageNumberStyle,
    pub contents: PageNumberStyle,
    pub main: PageNumberStyle,
}

impl Default for PageNumbering {
    fn default() -> Self {
        Self {
            title: PageNumberStyle::Hidden,
            contents: PageNumberStyle::Roman,
            main: PageNumberStyle::Arabic,
        }
    }
}

/// Вид отображения номера страницы.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumberStyle {
    Hidden,
    Arabic,
    Roman,
}

/// Способ нумерации формул: сквозной или по текущему разделу.
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EquationNumbering {
    #[default]
    Continuous,
    Section,
}

/// Свойства документа для PDF и `core.xml` DOCX.
#[derive(Clone, Default)]
pub struct DocumentMetadata {
    pub author: Option<String>,
    pub keywords: Option<String>,
    pub subject: Option<String>,
    pub date: Option<MetadataDate>,
    pub language: String,
}

/// Проверенная дата документа в формате W3CDTF.
#[derive(Clone)]
pub struct MetadataDate(String);

impl MetadataDate {
    /// Возвращает значение для `dcterms:created` и `dcterms:modified`.
    pub fn w3c(&self) -> &str {
        &self.0
    }

    /// Возвращает дату в формате PDF, ожидаемом Cairo.
    pub fn pdf(&self) -> String {
        // W3CDTF всегда имеет вид `YYYY-MM-DDTHH:MM:SSZ`; PDF использует `D:YYYYMMDDHHmmSSZ`.
        let digits = self
            .0
            .chars()
            .filter(|ch| ch.is_ascii_digit())
            .collect::<String>();
        format!("D:{digits}Z")
    }
}

/// Исходное содержимое `project.yaml` до загрузки внешней разметки титульника.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    title: String,
    #[serde(default)]
    title_page: TitlePageInput,
    #[serde(default)]
    page: Page,
    #[serde(default)]
    contents: Contents,
    files: Vec<Source>,
    #[serde(default)]
    definitions: Vec<PathBuf>,
    #[serde(default)]
    styles: Styles,
    #[serde(default)]
    style_files: Vec<PathBuf>,
    code_style: Option<PathBuf>,
    bibliography: Option<PathBuf>,
    #[serde(default)]
    typography: Typography,
    #[serde(default)]
    metadata: MetadataInput,
    #[serde(default)]
    variables: BTreeMap<String, VariableValue>,
    #[serde(default)]
    numbering: Numbering,
    #[serde(default)]
    docx: DocxSettingsInput,
}

/// Необработанные переопределения стилей и страницы только для DOCX.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct DocxSettingsInput {
    page: DocxPageInput,
    styles: Styles,
}

/// Необработанные параметры страницы DOCX.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct DocxPageInput {
    format: Option<Paper>,
    margins_mm: Option<MarginsPatch>,
}

/// Частичное переопределение полей страницы DOCX.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MarginsPatch {
    top: Option<f64>,
    right: Option<f64>,
    bottom: Option<f64>,
    left: Option<f64>,
}

/// Скалярное значение переменной проекта.
#[derive(Deserialize)]
#[serde(untagged)]
enum VariableValue {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    String(String),
}

impl VariableValue {
    /// Преобразует скаляр в строку и отклоняет недопустимые значения.
    fn into_string(self) -> Result<String> {
        let text = match self {
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Uint(value) => value.to_string(),
            Self::Float(value) => {
                if !value.is_finite() {
                    return Err("значение должно быть конечным числом".into());
                }
                value.to_string()
            }
            Self::String(value) => value,
        };
        if text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
        {
            return Err("значение содержит недопустимые управляющие символы".into());
        }
        Ok(text)
    }
}

/// Необработанные свойства документа из секции `metadata`.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MetadataInput {
    author: Option<String>,
    keywords: Option<KeywordsInput>,
    subject: Option<String>,
    date: Option<String>,
    language: Option<String>,
}

/// Ключевые слова могут быть строкой или списком строк.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum KeywordsInput {
    Text(String),
    List(Vec<String>),
}

impl KeywordsInput {
    /// Возвращает строковое представление ключевых слов для общих переменных.
    fn as_text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::List(items) => items.join(", "),
        }
    }
}

/// Подключаемый исходник и необязательный уровень его первого обычного заголовка.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub level: Option<u8>,
}

/// Формат листа, поля, колонтитулы и правила начала глав.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Page {
    pub format: Paper,
    pub margins_mm: Margins,
    pub header: String,
    pub footer: String,
    pub number_pages: bool,
    pub chapters_on_new_page: bool,
    pub first_page: FirstPage,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            format: Paper::A4,
            margins_mm: Margins::default(),
            header: String::new(),
            footer: String::new(),
            number_pages: true,
            chapters_on_new_page: true,
            first_page: FirstPage::default(),
        }
    }
}

/// Особые колонтитулы и номер первой страницы документа.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FirstPage {
    pub header: Option<String>,
    pub footer: Option<String>,
    pub number_pages: Option<bool>,
}

impl FirstPage {
    /// Проверяет, заданы ли отдельные настройки первой страницы.
    pub fn is_configured(&self) -> bool {
        self.header.is_some() || self.footer.is_some() || self.number_pages.is_some()
    }
}

/// Поддерживаемые форматы листа в портретной ориентации.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    A3,
    #[default]
    A4,
    Letter,
}

impl Paper {
    /// Возвращает ширину и высоту листа в миллиметрах.
    pub fn dimensions_mm(&self) -> (f64, f64) {
        match self {
            Self::A3 => (297.0, 420.0),
            Self::A4 => (210.0, 297.0),
            Self::Letter => (215.9, 279.4),
        }
    }
}

/// Поля листа в миллиметрах.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Margins {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            top: 20.0,
            right: 15.0,
            bottom: 20.0,
            left: 30.0,
        }
    }
}

/// Настройки автоматического оглавления.
///
/// Глубина определяет максимальный включаемый уровень заголовка.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Contents {
    pub enabled: bool,
    pub title: String,
    pub depth: u8,
}

impl Default for Contents {
    fn default() -> Self {
        Self {
            enabled: true,
            title: "СОДЕРЖАНИЕ".into(),
            depth: 3,
        }
    }
}

/// Горизонтальное выравнивание абзаца.
#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// Полный набор параметров текста после наследования.
///
/// Кегль и интервалы до и после абзаца заданы в типографских пунктах.
/// Отступ первой строки задан в миллиметрах, а межстрочный интервал
/// выражен множителем высоты строки.
#[derive(Clone)]
pub struct Style {
    pub font: String,
    pub size_pt: f64,
    pub line_spacing: f64,
    pub first_line_mm: f64,
    pub before_pt: f64,
    pub after_pt: f64,
    pub bold: bool,
    pub italic: bool,
    pub align: Align,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            font: "Times New Roman".into(),
            size_pt: 14.0,
            line_spacing: 1.5,
            first_line_mm: 12.5,
            before_pt: 0.0,
            after_pt: 0.0,
            bold: false,
            italic: false,
            align: Align::Justify,
        }
    }
}

/// Переопределения стандартных стилей, прочитанные из манифеста.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Styles {
    body: StylePatch,
    math_font: Option<String>,
    headings: BTreeMap<u8, StylePatch>,
    structural_heading: StylePatch,
    table: StylePatch,
    caption: StylePatch,
    source: StylePatch,
    footnote: StylePatch,
    bibliography: StylePatch,
}

/// Частичный стиль. Отсутствующее свойство сохраняет значение базового стиля.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StylePatch {
    font: Option<String>,
    size_pt: Option<f64>,
    line_spacing: Option<f64>,
    first_line_mm: Option<f64>,
    before_pt: Option<f64>,
    after_pt: Option<f64>,
    bold: Option<bool>,
    italic: Option<bool>,
    align: Option<Align>,
}

impl StylePatch {
    /// Копирует в полный стиль только свойства, заданные в YAML.
    fn apply(&self, style: &mut Style) {
        if let Some(font) = &self.font {
            style.font.clone_from(font);
        }
        macro_rules! overwrite {
            ($($property:ident),+) => {
                $(if let Some(value) = self.$property { style.$property = value; })+
            };
        }
        overwrite!(
            size_pt,
            line_spacing,
            first_line_mm,
            before_pt,
            after_pt,
            bold,
            italic,
            align
        );
    }
}

/// Проверенные стили для всех ролей текста в документе.
///
/// Индекс в `headings` соответствует уровню минус один. Именованные стили
/// доступны по ключу из команды `\style`.
#[derive(Clone)]
pub struct ResolvedStyles {
    pub body: Style,
    pub math_font: String,
    pub headings: Vec<Style>,
    pub structural_heading: Style,
    pub table: Style,
    pub caption: Style,
    pub source: Style,
    pub footnote: Style,
    pub bibliography: Style,
    pub code: Option<CodeStyle>,
    pub named: BTreeMap<String, Style>,
}

impl ResolvedStyles {
    /// Выбирает стиль заголовка. Вызывающий код передаёт уровень от 1 до 9.
    pub fn heading(&self, level: u8) -> &Style {
        &self.headings[usize::from(level - 1)]
    }
}

impl Project {
    /// Читает манифест и проверяет обязательные поля, заголовки и размеры.
    ///
    /// Заголовок документа, название оглавления и колонтитулы задаются
    /// однострочным текстом без управляющих символов. Поля листа должны
    /// оставлять текстовую область не меньше 25 на 25 мм. Внешний
    /// `title_page.yaml` загружается относительно каталога манифеста.
    pub fn load(path: &Path) -> Result<Self> {
        let manifest: Manifest = read_yaml(path)?;
        if manifest.title.trim().is_empty() || manifest.files.is_empty() {
            return Err("в project.yaml обязательны непустые title и files".into());
        }
        for (name, value) in [
            ("title", Some(manifest.title.as_str())),
            ("contents.title", Some(manifest.contents.title.as_str())),
            ("page.header", Some(manifest.page.header.as_str())),
            ("page.footer", Some(manifest.page.footer.as_str())),
            (
                "page.first_page.header",
                manifest.page.first_page.header.as_deref(),
            ),
            (
                "page.first_page.footer",
                manifest.page.first_page.footer.as_deref(),
            ),
        ] {
            if let Some(value) = value
                && value.chars().any(char::is_control)
            {
                return Err(format!("в {name} допустим только однострочный текст").into());
            }
        }
        if !(1..=9).contains(&manifest.contents.depth) {
            return Err("contents.depth должен быть от 1 до 9".into());
        }
        let margins = &manifest.page.margins_mm;
        let (width, height) = manifest.page.format.dimensions_mm();
        if [margins.top, margins.right, margins.bottom, margins.left]
            .into_iter()
            .any(|value| !value.is_finite() || value < 0.0)
            || width - margins.left - margins.right < 25.0
            || height - margins.top - margins.bottom < 25.0
        {
            return Err(
                "поля страницы должны оставлять область текста не меньше 25 × 25 мм".into(),
            );
        }
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        let docx_format = manifest.docx.page.format.unwrap_or(manifest.page.format);
        let mut docx_margins = manifest.page.margins_mm;
        if let Some(patch) = &manifest.docx.page.margins_mm {
            for (value, replacement) in [
                (&mut docx_margins.top, patch.top),
                (&mut docx_margins.right, patch.right),
                (&mut docx_margins.bottom, patch.bottom),
                (&mut docx_margins.left, patch.left),
            ] {
                if let Some(replacement) = replacement {
                    *value = replacement;
                }
            }
        }
        let (docx_width, docx_height) = docx_format.dimensions_mm();
        if [
            docx_margins.top,
            docx_margins.right,
            docx_margins.bottom,
            docx_margins.left,
        ]
        .into_iter()
        .any(|value| !value.is_finite() || value < 0.0)
            || docx_width - docx_margins.left - docx_margins.right < 25.0
            || docx_height - docx_margins.top - docx_margins.bottom < 25.0
        {
            return Err(
                "поля страницы DOCX должны оставлять область текста не меньше 25 × 25 мм".into(),
            );
        }
        // Пользовательские переменные дополняются встроенным title и
        // значениями явных полей metadata, чтобы титульник и свойства
        // документа могли использовать одни и те же значения.
        let mut variables = BTreeMap::new();
        for (name, value) in manifest.variables {
            if !valid_variable_name(&name) {
                return Err(format!(
                    "{}: некорректное имя переменной {name:?}",
                    path.display()
                )
                .into());
            }
            if name == "title" {
                return Err(format!(
                    "{}: переменная title задаётся полем title и не может быть переопределена",
                    path.display()
                )
                .into());
            }
            let value = value
                .into_string()
                .map_err(|error| format!("{}: переменная {name:?}: {error}", path.display()))?;
            variables.insert(name, value);
        }
        variables.insert("title".to_owned(), manifest.title.clone());
        for (name, value) in manifest.metadata.explicit_variables() {
            variables.entry(name.to_owned()).or_insert(value);
        }
        let metadata = manifest
            .metadata
            .resolve(&variables)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let title_page = manifest.title_page.resolve(root, &variables)?;
        Ok(Self {
            title: manifest.title,
            title_page,
            page: manifest.page,
            contents: manifest.contents,
            files: manifest.files,
            definitions: manifest.definitions,
            styles: manifest.styles,
            style_files: manifest.style_files,
            code_style: manifest.code_style,
            bibliography: manifest.bibliography,
            typography: manifest.typography,
            metadata,
            numbering: manifest.numbering,
            docx_format,
            docx_margins_mm: docx_margins,
            docx_styles: manifest.docx.styles,
        })
    }

    /// Проверяет, должна ли выводиться титульная страница.
    pub fn has_title_page(&self) -> bool {
        self.title_page.enabled
    }

    /// Разрешает наследование и проверяет все стили относительно области текста.
    ///
    /// Основной стиль наследует встроенные значения. Заголовки, подписи и
    /// сноски получают собственные базовые параметры поверх основного стиля.
    /// Частичные настройки из YAML применяются последними. Именованные стили
    /// загружаются из путей относительно `root` и наследуют основной стиль.
    pub fn resolve_styles(&self, root: &Path) -> Result<ResolvedStyles> {
        let mut body = Style::default();
        self.styles.body.apply(&mut body);
        let math_font = self.styles.math_font.as_deref().unwrap_or("Cambria Math");
        if math_font.trim().is_empty() || math_font.chars().any(char::is_control) {
            return Err("styles.math_font содержит недопустимое имя гарнитуры".into());
        }
        let mut heading = Style {
            bold: true,
            align: Align::Left,
            before_pt: 12.0,
            after_pt: 6.0,
            ..body.clone()
        };
        let headings = (1..=9)
            .map(|level| {
                let mut style = heading.clone();
                if let Some(patch) = self.styles.headings.get(&level) {
                    patch.apply(&mut style);
                }
                style
            })
            .collect::<Vec<_>>();
        if self
            .styles
            .headings
            .keys()
            .any(|key| !(1..=9).contains(key))
        {
            return Err("номера стилей заголовков должны быть от 1 до 9".into());
        }

        // У структурного заголовка свои настройки поверх базового заголовка.
        // Переопределения конкретных уровней уже применены к отдельным копиям.
        heading.align = Align::Center;
        heading.first_line_mm = 0.0;
        heading.before_pt = 0.0;
        self.styles.structural_heading.apply(&mut heading);

        let compact_style = Style {
            size_pt: 12.0,
            line_spacing: 1.0,
            first_line_mm: 0.0,
            align: Align::Left,
            ..body.clone()
        };
        let mut table = compact_style.clone();
        let mut caption = Style {
            align: Align::Center,
            ..compact_style.clone()
        };
        let mut source = Style {
            align: Align::Left,
            before_pt: 2.0,
            after_pt: 8.0,
            ..caption.clone()
        };
        let mut footnote = compact_style;
        let mut bibliography = body.clone();
        self.styles.table.apply(&mut table);
        self.styles.caption.apply(&mut caption);
        self.styles.source.apply(&mut source);
        self.styles.footnote.apply(&mut footnote);
        self.styles.bibliography.apply(&mut bibliography);

        let mut named = BTreeMap::new();
        for file in &self.style_files {
            let patches: BTreeMap<String, StylePatch> = read_yaml(&root.join(file))?;
            for (name, patch) in patches {
                if !valid_key(&name) || named.contains_key(&name) {
                    return Err(format!(
                        "{}: недопустимое или повторное имя стиля {name:?}",
                        file.display()
                    )
                    .into());
                }
                let mut style = body.clone();
                patch.apply(&mut style);
                named.insert(name, style);
            }
        }
        // Сопоставляем отступы с шириной в миллиметрах, а интервалы до и
        // после абзаца с высотой в пунктах, согласно единицам полей Style.
        let (width, height) = self.page.format.dimensions_mm();
        let text_width = width - self.page.margins_mm.left - self.page.margins_mm.right;
        let text_height_pt = pt(height - self.page.margins_mm.top - self.page.margins_mm.bottom);
        for (name, style) in [
            ("body", &body),
            ("structural_heading", &heading),
            ("table", &table),
            ("caption", &caption),
            ("source", &source),
            ("footnote", &footnote),
            ("bibliography", &bibliography),
        ]
        .into_iter()
        .chain(headings.iter().map(|style| ("headings", style)))
        .chain(named.iter().map(|(name, style)| (name.as_str(), style)))
        {
            if style.font.trim().is_empty()
                || style.font.chars().any(char::is_control)
                || !style.size_pt.is_finite()
                || !(1.0..=163.0).contains(&style.size_pt)
                || !style.line_spacing.is_finite()
                || !(1.0..=4.0).contains(&style.line_spacing)
                || !(0.0..text_width).contains(&style.first_line_mm)
                || !(0.0..text_height_pt).contains(&style.before_pt)
                || !(0.0..text_height_pt).contains(&style.after_pt)
            {
                return Err(format!("стиль {name:?} содержит недопустимые параметры").into());
            }
        }
        if self.title_page.enabled {
            for style in self.title_page.style_names() {
                if !named.contains_key(style) {
                    return Err(format!(
                        "стиль {style:?} для титульной страницы не объявлен в style_files"
                    )
                    .into());
                }
            }
        }
        let code = self
            .code_style
            .as_ref()
            .map(|file| load_code_style(&root.join(file)))
            .transpose()?;
        Ok(ResolvedStyles {
            body,
            math_font: math_font.to_owned(),
            headings,
            structural_heading: heading,
            table,
            caption,
            source,
            footnote,
            bibliography,
            code,
            named,
        })
    }
    /// Применяет переопределения DOCX к уже разрешённым общим стилям.
    ///
    /// Секция `docx.styles` меняет только `styles.xml` и связанные расчёты
    /// DOCX, не затрагивая PDF. Значения проверяются по геометрии страницы
    /// DOCX, поэтому недопустимые переопределения дают ошибку манифеста.
    pub fn resolve_docx_styles(&self, base: &ResolvedStyles) -> Result<ResolvedStyles> {
        let mut resolved = base.clone();
        if let Some(math_font) = &self.docx_styles.math_font {
            if math_font.trim().is_empty() || math_font.chars().any(char::is_control) {
                return Err("docx.styles.math_font содержит недопустимое имя гарнитуры".into());
            }
            resolved.math_font.clone_from(math_font);
        }
        self.docx_styles.body.apply(&mut resolved.body);
        if self
            .docx_styles
            .headings
            .keys()
            .any(|level| !(1..=9).contains(level))
        {
            return Err("номера стилей заголовков DOCX должны быть от 1 до 9".into());
        }
        for (level, patch) in &self.docx_styles.headings {
            patch.apply(&mut resolved.headings[usize::from(*level - 1)]);
        }
        self.docx_styles
            .structural_heading
            .apply(&mut resolved.structural_heading);
        self.docx_styles.table.apply(&mut resolved.table);
        self.docx_styles.caption.apply(&mut resolved.caption);
        self.docx_styles.source.apply(&mut resolved.source);
        self.docx_styles.footnote.apply(&mut resolved.footnote);
        self.docx_styles
            .bibliography
            .apply(&mut resolved.bibliography);
        let (width, height) = self.docx_format.dimensions_mm();
        let text_width = width - self.docx_margins_mm.left - self.docx_margins_mm.right;
        let text_height_pt = pt(height - self.docx_margins_mm.top - self.docx_margins_mm.bottom);
        for (name, style) in [
            ("body", &resolved.body),
            ("structural_heading", &resolved.structural_heading),
            ("table", &resolved.table),
            ("caption", &resolved.caption),
            ("source", &resolved.source),
            ("footnote", &resolved.footnote),
            ("bibliography", &resolved.bibliography),
        ]
        .into_iter()
        .chain(
            resolved
                .headings
                .iter()
                .map(|style| ("docx.headings", style)),
        ) {
            validate_style_params(name, style, text_width, text_height_pt)?;
        }
        Ok(resolved)
    }
}

/// Проверяет параметры разрешённого стиля относительно области текста.
fn validate_style_params(
    name: &str,
    style: &Style,
    text_width: f64,
    text_height_pt: f64,
) -> Result<()> {
    if style.font.trim().is_empty()
        || style.font.chars().any(char::is_control)
        || !style.size_pt.is_finite()
        || !(1.0..=163.0).contains(&style.size_pt)
        || !style.line_spacing.is_finite()
        || !(1.0..=4.0).contains(&style.line_spacing)
        || !(0.0..text_width).contains(&style.first_line_mm)
        || !(0.0..text_height_pt).contains(&style.before_pt)
        || !(0.0..text_height_pt).contains(&style.after_pt)
    {
        return Err(format!("стиль {name:?} содержит недопустимые параметры").into());
    }
    Ok(())
}

/// Переводит миллиметры в типографские пункты, по 72 пункта на дюйм.
pub fn pt(mm: f64) -> f64 {
    mm * 72.0 / 25.4
}

/// Десериализует YAML и добавляет путь к ошибке чтения или разбора.
pub fn read_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let source = read_text(path)?;
    serde_yaml_ng::from_str(&source).map_err(|error| format!("{}: {error}", path.display()).into())
}

impl MetadataInput {
    /// Возвращает явно заданные свойства в виде общих переменных титульника.
    fn explicit_variables(&self) -> Vec<(&'static str, String)> {
        let mut result = Vec::new();
        if let Some(author) = &self.author {
            result.push(("author", author.clone()));
        }
        if let Some(keywords) = &self.keywords {
            result.push(("keywords", keywords.as_text()));
        }
        if let Some(subject) = &self.subject {
            result.push(("subject", subject.clone()));
        }
        if let Some(date) = &self.date {
            result.push(("date", date.clone()));
        }
        if let Some(language) = &self.language {
            result.push(("language", language.clone()));
        }
        result
    }

    /// Проверяет свойства документа и нормализует дату и ключевые слова.
    ///
    /// Отсутствующее явное свойство берётся из одноимённой переменной
    /// проекта. Дата также может быть задана переменной `year`.
    fn resolve(&self, variables: &BTreeMap<String, String>) -> Result<DocumentMetadata> {
        let author = self
            .author
            .clone()
            .or_else(|| variables.get("author").cloned())
            .map(|value| checked_metadata_text(value, "metadata.author"))
            .transpose()?;
        let subject = self
            .subject
            .clone()
            .or_else(|| variables.get("subject").cloned())
            .map(|value| checked_metadata_text(value, "metadata.subject"))
            .transpose()?;
        let keywords = match self.keywords.clone() {
            Some(value) => {
                let items = match value {
                    KeywordsInput::Text(text) => vec![text],
                    KeywordsInput::List(items) => items,
                };
                if items.is_empty() {
                    return Err("metadata.keywords не может быть пустым списком".into());
                }
                let mut result = Vec::with_capacity(items.len());
                for item in items {
                    result.push(checked_metadata_text(item, "metadata.keywords")?);
                }
                Some(result.join(", "))
            }
            None => variables
                .get("keywords")
                .cloned()
                .map(|value| checked_metadata_text(value, "metadata.keywords"))
                .transpose()?,
        };
        let date = self
            .date
            .clone()
            .or_else(|| variables.get("date").cloned())
            .or_else(|| variables.get("year").cloned())
            .map(|value| parse_metadata_date(&value))
            .transpose()?;
        let language = match self
            .language
            .clone()
            .or_else(|| variables.get("language").cloned())
        {
            Some(value) => checked_metadata_language(&value)?,
            None => "ru-RU".to_owned(),
        };
        Ok(DocumentMetadata {
            author,
            keywords,
            subject,
            date,
            language,
        })
    }
}

/// Проверяет и нормализует код языка свойств документа.
fn checked_metadata_language(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().any(char::is_control)
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err("metadata.language должен быть непустым кодом языка, например ru-RU".into());
    }
    Ok(value.to_owned())
}

/// Проверяет имя переменной: буква или `_`, затем буквы, цифры и `_`.
pub fn valid_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// Проверяет однострочное непустое текстовое свойство документа.
fn checked_metadata_text(value: String, name: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(format!("в {name} допустим непустой однострочный текст").into());
    }
    Ok(value.to_owned())
}

/// Проверяет дату по ISO 8601 и приводит её к формату W3CDTF.
///
/// Поддерживаются год, год с месяцем, дата и полный момент времени UTC.
fn parse_metadata_date(value: &str) -> Result<MetadataDate> {
    const MESSAGE: &str = "metadata.date должен быть датой ISO 8601: YYYY, YYYY-MM, YYYY-MM-DD или YYYY-MM-DDTHH:MM:SSZ";
    let value = value.trim();
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = value.get(range)?;
        part.bytes()
            .all(|ch| ch.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let is_separator = |index: usize, expected: u8| value.as_bytes().get(index) == Some(&expected);
    let (month, day, time) = match value.len() {
        4 => (1, 1, "00:00:00".to_owned()),
        7 if is_separator(4, b'-') => (number(5..7).ok_or(MESSAGE)?, 1, "00:00:00".to_owned()),
        10 if is_separator(4, b'-') && is_separator(7, b'-') => (
            number(5..7).ok_or(MESSAGE)?,
            number(8..10).ok_or(MESSAGE)?,
            "00:00:00".to_owned(),
        ),
        20 if is_separator(4, b'-')
            && is_separator(7, b'-')
            && is_separator(10, b'T')
            && is_separator(13, b':')
            && is_separator(16, b':')
            && is_separator(19, b'Z') =>
        {
            let hour = number(11..13).ok_or(MESSAGE)?;
            let minute = number(14..16).ok_or(MESSAGE)?;
            let second = number(17..19).ok_or(MESSAGE)?;
            if hour > 23 || minute > 59 || second > 59 {
                return Err(MESSAGE.into());
            }
            (
                number(5..7).ok_or(MESSAGE)?,
                number(8..10).ok_or(MESSAGE)?,
                value.get(11..19).ok_or(MESSAGE)?.to_owned(),
            )
        }
        _ => return Err(MESSAGE.into()),
    };
    let year = number(0..4).ok_or(MESSAGE)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(MESSAGE.into());
    }
    Ok(MetadataDate(format!(
        "{year:04}-{month:02}-{day:02}T{time}Z"
    )))
}

/// Проверяет общий синтаксис меток, ключей источников и имён стилей.
pub fn valid_key(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_-:.".contains(ch))
}
