//! Чтение манифеста и наследование стилей перед сборкой документа.
//!
//! Serde заполняет пропуски значениями по умолчанию и отклоняет неизвестные
//! поля. После этого компилятор проверяет геометрию страницы и строит полные
//! стили. PDF и DOCX получают одинаковые значения шрифтов, интервалов и полей.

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
    pub bibliography: Option<PathBuf>,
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
    bibliography: Option<PathBuf>,
}

/// Разметка титульной страницы после загрузки и проверки блоков.
#[derive(Clone)]
pub struct TitlePage {
    pub enabled: bool,
    pub blocks: Vec<TitlePageBlock>,
}

/// Блок титульной страницы: многострочный текст в именованном стиле или отступ.
#[derive(Clone)]
pub enum TitlePageBlock {
    Text { style: String, text: String },
    Spacer { mm: f64 },
}

/// Значение поля `title_page`: прежний флаг, путь к YAML или встроенный объект.
#[derive(Deserialize)]
#[serde(untagged)]
enum TitlePageInput {
    Enabled(bool),
    File(PathBuf),
    Inline(TitlePageSpec),
}

impl Default for TitlePageInput {
    fn default() -> Self {
        Self::Enabled(false)
    }
}

/// Содержимое отдельного `title_page.yaml` или встроенного объекта.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TitlePageSpec {
    enabled: bool,
    blocks: Vec<TitlePageBlockSpec>,
}

impl Default for TitlePageSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            blocks: Vec::new(),
        }
    }
}

/// Необработанный блок титульника, где ровно один вариант задан в YAML.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitlePageBlockSpec {
    style: Option<String>,
    text: Option<String>,
    spacer_mm: Option<f64>,
}

impl TitlePageInput {
    /// Загружает внешний файл разметки или разбирает встроенное значение.
    fn resolve(self, root: &Path) -> Result<TitlePage> {
        match self {
            Self::Enabled(enabled) => Ok(TitlePage {
                enabled,
                blocks: Vec::new(),
            }),
            Self::File(path) => read_yaml::<TitlePageSpec>(&root.join(path))?.resolve(),
            Self::Inline(spec) => spec.resolve(),
        }
    }
}

impl TitlePageSpec {
    /// Проверяет описание титульника и превращает его в блоки для экспортёров.
    fn resolve(self) -> Result<TitlePage> {
        let mut blocks = Vec::with_capacity(self.blocks.len());
        for (index, block) in self.blocks.into_iter().enumerate() {
            blocks.push(block.resolve(index + 1)?);
        }
        Ok(TitlePage {
            enabled: self.enabled,
            blocks,
        })
    }
}

impl TitlePageBlockSpec {
    /// Выбирает текст или отступ и проверяет параметры конкретного блока.
    fn resolve(self, number: usize) -> Result<TitlePageBlock> {
        match (self.style, self.text, self.spacer_mm) {
            (Some(style), Some(text), None) => {
                if !valid_key(&style) {
                    return Err(format!(
                        "блок титульной страницы №{number}: недопустимое имя стиля {style:?}"
                    )
                    .into());
                }
                let text = normalize_title_text(&text)
                    .map_err(|error| format!("блок титульной страницы №{number}: {error}"))?;
                Ok(TitlePageBlock::Text { style, text })
            }
            (None, None, Some(mm)) => {
                if !mm.is_finite() || mm < 0.0 {
                    return Err(format!(
                        "блок титульной страницы №{number}: spacer_mm должен быть неотрицательным конечным числом"
                    )
                    .into());
                }
                Ok(TitlePageBlock::Spacer { mm })
            }
            _ => Err(format!(
                "блок титульной страницы №{number}: укажи style и text либо spacer_mm"
            )
            .into()),
        }
    }
}

/// Удаляет завершающие переводы строк YAML и запрещает управляющие символы.
fn normalize_title_text(value: &str) -> std::result::Result<String, &'static str> {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() {
        return Err("пустой текст");
    }
    if normalized.chars().any(|ch| ch.is_control() && ch != '\n') {
        return Err("текст содержит управляющие символы");
    }
    Ok(normalized.trim_end_matches('\n').to_owned())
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
        }
    }
}

/// Поддерживаемые форматы листа в портретной ориентации.
#[derive(Debug, Default, Deserialize)]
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
#[derive(Deserialize)]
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
pub struct ResolvedStyles {
    pub body: Style,
    pub math_font: String,
    pub headings: Vec<Style>,
    pub structural_heading: Style,
    pub table: Style,
    pub caption: Style,
    pub footnote: Style,
    pub bibliography: Style,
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
            ("title", manifest.title.as_str()),
            ("contents.title", manifest.contents.title.as_str()),
            ("page.header", manifest.page.header.as_str()),
            ("page.footer", manifest.page.footer.as_str()),
        ] {
            if value.chars().any(char::is_control) {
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
        let title_page = manifest.title_page.resolve(root)?;
        Ok(Self {
            title: manifest.title,
            title_page,
            page: manifest.page,
            contents: manifest.contents,
            files: manifest.files,
            definitions: manifest.definitions,
            styles: manifest.styles,
            style_files: manifest.style_files,
            bibliography: manifest.bibliography,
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
        let mut footnote = compact_style;
        let mut bibliography = body.clone();
        self.styles.table.apply(&mut table);
        self.styles.caption.apply(&mut caption);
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
            for block in &self.title_page.blocks {
                if let TitlePageBlock::Text { style, .. } = block
                    && !named.contains_key(style)
                {
                    return Err(format!(
                        "стиль {style:?} для титульной страницы не объявлен в style_files"
                    )
                    .into());
                }
            }
        }
        Ok(ResolvedStyles {
            body,
            math_font: math_font.to_owned(),
            headings,
            structural_heading: heading,
            table,
            caption,
            footnote,
            bibliography,
            named,
        })
    }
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

/// Проверяет общий синтаксис меток, ключей источников и имён стилей.
pub fn valid_key(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_-:.".contains(ch))
}
