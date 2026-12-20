//! Стиль блоков кода и встроенный токенизатор исходников.
//!
//! Файл `code_style.yaml` задаёт моноширинный шрифт, интервалы, фон,
//! нумерацию строк и цвета групп токенов. Токенизатор не использует внешние
//! библиотеки и поддерживает популярные языки, перечисленные в [`tokenize`].

mod lexer;

use crate::Result;
use crate::config::read_yaml;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

pub use lexer::{Token, TokenKind, tokenize};

/// Цвет в формате RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Color {
    /// Разбирает цвет `#RRGGBB` или `#RGB`.
    pub fn parse(value: &str) -> std::result::Result<Self, &'static str> {
        let hex = value
            .trim()
            .strip_prefix('#')
            .ok_or("цвет должен начинаться с #")?;
        let digits = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 => hex.to_owned(),
            _ => return Err("цвет должен быть в формате #RRGGBB или #RGB"),
        };
        if !digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err("цвет содержит недопустимые символы");
        }
        let parse = |part: &str| u8::from_str_radix(part, 16).expect("hex-пара уже проверена");
        Ok(Self {
            red: parse(&digits[0..2]),
            green: parse(&digits[2..4]),
            blue: parse(&digits[4..6]),
        })
    }

    /// Возвращает цвет в виде `RRGGBB` для OOXML.
    pub fn hex(self) -> String {
        format!("{:02X}{:02X}{:02X}", self.red, self.green, self.blue)
    }

    /// Возвращает компоненты в диапазоне 0..1 для Cairo/Pango.
    pub fn floats(self) -> (f64, f64, f64) {
        (
            f64::from(self.red) / 255.0,
            f64::from(self.green) / 255.0,
            f64::from(self.blue) / 255.0,
        )
    }
}

/// Цвет и начертание группы токенов.
#[derive(Clone, Debug)]
pub struct TokenStyle {
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
}

/// Параметры нумерации строк блока кода.
#[derive(Clone, Debug)]
pub struct LineNumbersStyle {
    pub enabled: bool,
    pub color: Color,
    pub start: usize,
    pub format: String,
    pub separator: String,
}

impl LineNumbersStyle {
    /// Формирует подпись строки с учётом шаблона и разделителя.
    pub fn label(&self, index: usize) -> String {
        let number = self.start + index;
        format!(
            "{}{}",
            self.format.replace("{n}", &number.to_string()),
            self.separator
        )
    }
}

/// Полный проверенный стиль блоков кода.
#[derive(Clone, Debug)]
pub struct CodeStyle {
    pub font: String,
    pub size_pt: f64,
    pub line_spacing: f64,
    pub tab_width: usize,
    pub padding_mm: f64,
    pub background: Option<Color>,
    pub border_color: Option<Color>,
    pub border_width_mm: f64,
    pub line_numbers: LineNumbersStyle,
    tokens: BTreeMap<String, TokenStyle>,
}

impl CodeStyle {
    /// Возвращает стиль группы токенов, наследуя незаданные поля от `plain`.
    pub fn token_style(&self, kind: TokenKind) -> &TokenStyle {
        self.tokens
            .get(kind.name())
            .or_else(|| self.tokens.get("plain"))
            .expect("стиль plain всегда присутствует")
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CodeStyleFile {
    font: String,
    size_pt: f64,
    line_spacing: f64,
    tab_width: usize,
    padding_mm: f64,
    background: Option<String>,
    border_color: Option<String>,
    border_width_mm: f64,
    line_numbers: LineNumbersFile,
    #[serde(alias = "colors")]
    tokens: BTreeMap<String, TokenStyleFile>,
}

impl Default for CodeStyleFile {
    fn default() -> Self {
        Self {
            font: "DejaVu Sans Mono".into(),
            size_pt: 10.0,
            line_spacing: 1.0,
            tab_width: 4,
            padding_mm: 2.0,
            background: None,
            border_color: None,
            border_width_mm: 0.2,
            line_numbers: LineNumbersFile::default(),
            tokens: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LineNumbersFile {
    enabled: bool,
    color: String,
    start: usize,
    format: String,
    separator: String,
}

impl Default for LineNumbersFile {
    fn default() -> Self {
        Self {
            enabled: true,
            color: "#6e7781".into(),
            start: 1,
            format: "{n}".into(),
            separator: "  ".into(),
        }
    }
}

#[derive(Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct TokenStyleFile {
    color: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
}

/// Загружает и проверяет файл стиля кода.
pub fn load_code_style(path: &Path) -> Result<CodeStyle> {
    let file: CodeStyleFile = read_yaml(path)?;
    file.resolve()
        .map_err(|error| format!("{}: {error}", path.display()).into())
}

impl CodeStyleFile {
    /// Проверяет все параметры файла и собирает полные стили токенов.
    fn resolve(self) -> std::result::Result<CodeStyle, String> {
        if self.font.trim().is_empty() || self.font.chars().any(char::is_control) {
            return Err("font должен быть непустым именем гарнитуры".into());
        }
        if !self.size_pt.is_finite() || !(1.0..=163.0).contains(&self.size_pt) {
            return Err("size_pt должен быть числом от 1 до 163".into());
        }
        if !self.line_spacing.is_finite() || !(1.0..=4.0).contains(&self.line_spacing) {
            return Err("line_spacing должен быть числом от 1 до 4".into());
        }
        if !(1..=16).contains(&self.tab_width) {
            return Err("tab_width должен быть целым от 1 до 16".into());
        }
        if !self.padding_mm.is_finite() || !(0.0..=50.0).contains(&self.padding_mm) {
            return Err("padding_mm должен быть числом от 0 до 50".into());
        }
        if !self.border_width_mm.is_finite() || !(0.0..=10.0).contains(&self.border_width_mm) {
            return Err("border_width_mm должен быть числом от 0 до 10".into());
        }
        let background = self
            .background
            .as_deref()
            .map(Color::parse)
            .transpose()
            .map_err(|error| format!("background: {error}"))?;
        let border_color = self
            .border_color
            .as_deref()
            .map(Color::parse)
            .transpose()
            .map_err(|error| format!("border_color: {error}"))?;
        let line_numbers = self.line_numbers.resolve()?;

        let plain_patch = self.tokens.get("plain").cloned().unwrap_or_default();
        let plain_color = plain_patch
            .color
            .as_deref()
            .map(Color::parse)
            .transpose()
            .map_err(|error| format!("tokens.plain.color: {error}"))?
            .unwrap_or(Color {
                red: 0x24,
                green: 0x29,
                blue: 0x2f,
            });
        let plain = TokenStyle {
            color: plain_color,
            bold: plain_patch.bold.unwrap_or(false),
            italic: plain_patch.italic.unwrap_or(false),
        };
        let mut tokens = BTreeMap::new();
        tokens.insert("plain".to_owned(), plain.clone());
        for (name, patch) in &self.tokens {
            if name == "plain" {
                continue;
            }
            if !TokenKind::NAMES.contains(&name.as_str()) {
                return Err(format!(
                    "неизвестная группа токенов {name:?}; допустимы: {}",
                    TokenKind::NAMES.join(", ")
                ));
            }
            let color = patch
                .color
                .as_deref()
                .map(Color::parse)
                .transpose()
                .map_err(|error| format!("tokens.{name}.color: {error}"))?
                .unwrap_or(plain.color);
            tokens.insert(
                name.clone(),
                TokenStyle {
                    color,
                    bold: patch.bold.unwrap_or(plain.bold),
                    italic: patch.italic.unwrap_or(plain.italic),
                },
            );
        }
        for name in TokenKind::NAMES {
            tokens
                .entry((*name).to_owned())
                .or_insert_with(|| plain.clone());
        }
        Ok(CodeStyle {
            font: self.font,
            size_pt: self.size_pt,
            line_spacing: self.line_spacing,
            tab_width: self.tab_width,
            padding_mm: self.padding_mm,
            background,
            border_color,
            border_width_mm: self.border_width_mm,
            line_numbers,
            tokens,
        })
    }
}

impl LineNumbersFile {
    /// Проверяет параметры нумерации строк.
    fn resolve(self) -> std::result::Result<LineNumbersStyle, String> {
        let color =
            Color::parse(&self.color).map_err(|error| format!("line_numbers.color: {error}"))?;
        if !self.format.contains("{n}") {
            return Err("line_numbers.format должен содержать {n}".into());
        }
        if self.format.chars().any(char::is_control) || self.separator.chars().any(char::is_control)
        {
            return Err("line_numbers содержит управляющие символы".into());
        }
        Ok(LineNumbersStyle {
            enabled: self.enabled,
            color,
            start: self.start,
            format: self.format,
            separator: self.separator,
        })
    }
}
