//! Спецификация и проверка блоков титульной страницы.
//!
//! YAML-файл титульника или встроенный объект манифеста разбирается в
//! проверенное дерево [`TitlePageBlock`]. Блоки текста и отступы задают
//! простые реквизиты, строка колонок и горизонтальная линия позволяют
//! собрать произвольные композиции, а блоки подписи и утверждения
//! покрывают типовые элементы титульного листа по ГОСТ 7.32-2017.

use crate::Result;
use crate::config::{Align, read_yaml, valid_key, valid_variable_name};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Предельная глубина вложенности строк колонок в титульнике.
const MAX_NESTING_DEPTH: usize = 8;

/// Ширина грифа утверждения по умолчанию в миллиметрах.
const DEFAULT_APPROVAL_WIDTH_MM: f64 = 85.0;

/// Толщина линии по умолчанию в миллиметрах.
const DEFAULT_RULE_THICKNESS_MM: f64 = 0.3;

/// Промежуток между колонками подписи по умолчанию в миллиметрах.
const DEFAULT_SIGNATURE_GAP_MM: f64 = 2.0;

/// Разметка титульной страницы после загрузки и проверки блоков.
#[derive(Clone)]
pub struct TitlePage {
    pub enabled: bool,
    pub blocks: Vec<TitlePageBlock>,
}

/// Блок титульной страницы.
///
/// Текст выводится в именованном стиле, отступ и линия задают геометрию,
/// строка раскладывает вложенные блоки по колонкам, а подпись связывает
/// должность, линию для подписи, фамилию и дату.
#[derive(Clone)]
pub enum TitlePageBlock {
    Text {
        style: String,
        text: String,
    },
    Spacer {
        mm: f64,
    },
    Rule {
        width_mm: Option<f64>,
        thickness_mm: f64,
        align: Align,
    },
    Row(TitlePageRow),
    Signature(TitlePageSignature),
}

/// Горизонтальная группа колонок с вложенными блоками титульника.
#[derive(Clone)]
pub struct TitlePageRow {
    /// Общая ширина строки; при отсутствии равна доступной ширине листа.
    pub width_mm: Option<f64>,
    /// Размещение строки в доступной области.
    pub align: Align,
    pub gap_mm: f64,
    pub columns: Vec<TitlePageColumn>,
}

/// Колонка строки титульника с относительной шириной.
#[derive(Clone)]
pub struct TitlePageColumn {
    pub width: f64,
    pub blocks: Vec<TitlePageBlock>,
}

/// Строка подписи: должность слева, линия и дата по центру, фамилия справа.
///
/// Если должность не задана, остаются две колонки: линия с датой и фамилия.
#[derive(Clone)]
pub struct TitlePageSignature {
    pub style: String,
    pub role: Option<String>,
    pub name: String,
    pub date: Option<String>,
    /// Относительные ширины колонок: три с должностью или две без неё.
    pub widths: Vec<f64>,
    pub gap_mm: f64,
}

/// Значение поля `title_page`: прежний флаг, путь к YAML или встроенный объект.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum TitlePageInput {
    Enabled(bool),
    File(PathBuf),
    Inline(TitlePageSpec),
}

impl Default for TitlePageInput {
    fn default() -> Self {
        Self::Enabled(false)
    }
}

impl TitlePageInput {
    /// Загружает внешний файл разметки или разбирает встроенное значение.
    pub fn resolve(self, root: &Path, variables: &BTreeMap<String, String>) -> Result<TitlePage> {
        match self {
            Self::Enabled(enabled) => Ok(TitlePage {
                enabled,
                blocks: Vec::new(),
            }),
            Self::File(path) => {
                read_yaml::<TitlePageSpec>(&root.join(path))?.resolve(variables)
            }
            Self::Inline(spec) => spec.resolve(variables),
        }
    }
}

/// Содержимое отдельного `title_page.yaml` или встроенного объекта.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TitlePageSpec {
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

impl TitlePageSpec {
    /// Проверяет описание титульника и превращает его в блоки для экспортёров.
    fn resolve(self, variables: &BTreeMap<String, String>) -> Result<TitlePage> {
        let mut blocks = Vec::with_capacity(self.blocks.len());
        for (index, block) in self.blocks.into_iter().enumerate() {
            blocks.push(block.resolve(
                format!("блок титульной страницы №{}", index + 1),
                0,
                variables,
            )?);
        }
        Ok(TitlePage {
            enabled: self.enabled,
            blocks,
        })
    }
}

/// Необработанный блок титульника, где ровно один вариант задан в YAML.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitlePageBlockSpec {
    style: Option<String>,
    text: Option<String>,
    spacer_mm: Option<f64>,
    rule: Option<RuleSpec>,
    row: Option<RowSpec>,
    signature: Option<SignatureSpec>,
    approval: Option<ApprovalSpec>,
}

/// Необработанная горизонтальная линия титульника.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct RuleSpec {
    width_mm: Option<f64>,
    thickness_mm: Option<f64>,
    align: Option<Align>,
}

/// Необработанная строка колонок титульника.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowSpec {
    #[serde(default)]
    width_mm: Option<f64>,
    #[serde(default)]
    align: Option<Align>,
    #[serde(default)]
    gap_mm: Option<f64>,
    columns: Vec<ColumnSpec>,
}

/// Необработанная колонка строки титульника.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ColumnSpec {
    #[serde(default)]
    width: Option<f64>,
    #[serde(default)]
    blocks: Vec<TitlePageBlockSpec>,
}

/// Необработанная строка подписи.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureSpec {
    style: String,
    #[serde(default)]
    role: Option<String>,
    name: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    widths: Option<Vec<f64>>,
    #[serde(default)]
    gap_mm: Option<f64>,
}

/// Необработанный гриф утверждения.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalSpec {
    style: String,
    #[serde(default)]
    heading_style: Option<String>,
    #[serde(default)]
    heading: Option<String>,
    role: String,
    name: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    width_mm: Option<f64>,
    #[serde(default)]
    align: Option<Align>,
    #[serde(default)]
    gap_mm: Option<f64>,
}

impl TitlePage {
    /// Возвращает имена всех стилей, на которые ссылаются блоки титульника.
    pub fn style_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        collect_styles(&self.blocks, &mut names);
        names
    }
}

/// Рекурсивно собирает стили текстовых и подписных блоков.
fn collect_styles<'a>(blocks: &'a [TitlePageBlock], names: &mut Vec<&'a str>) {
    for block in blocks {
        match block {
            TitlePageBlock::Text { style, .. }
            | TitlePageBlock::Signature(TitlePageSignature { style, .. }) => names.push(style),
            TitlePageBlock::Row(row) => {
                for column in &row.columns {
                    collect_styles(&column.blocks, names);
                }
            }
            TitlePageBlock::Spacer { .. } | TitlePageBlock::Rule { .. } => {}
        }
    }
}

impl TitlePageBlockSpec {
    /// Выбирает вариант блока и проверяет его параметры.
    fn resolve(
        self,
        context: String,
        depth: usize,
        variables: &BTreeMap<String, String>,
    ) -> Result<TitlePageBlock> {
        if depth > MAX_NESTING_DEPTH {
            return Err(format!("{context}: слишком глубокая вложенность блоков").into());
        }
        match (
            self.style,
            self.text,
            self.spacer_mm,
            self.rule,
            self.row,
            self.signature,
            self.approval,
        ) {
            (Some(style), Some(text), None, None, None, None, None) => {
                let style = checked_style(style, &context)?;
                let text = substitute_variables(&text, variables, &context, "text")?;
                let text =
                    normalize_title_text(&text).map_err(|error| format!("{context}: {error}"))?;
                Ok(TitlePageBlock::Text { style, text })
            }
            (None, None, Some(mm), None, None, None, None) => {
                check_nonnegative(mm, "spacer_mm", &context)?;
                Ok(TitlePageBlock::Spacer { mm })
            }
            (None, None, None, Some(rule), None, None, None) => rule.resolve(&context),
            (None, None, None, None, Some(row), None, None) => {
                row.resolve(context, depth + 1, variables)
            }
            (None, None, None, None, None, Some(signature), None) => {
                signature.resolve(&context, variables)
            }
            (None, None, None, None, None, None, Some(approval)) => {
                approval.resolve(&context, depth + 1, variables)
            }
            _ => Err(format!(
                "{context}: укажи style и text, spacer_mm, rule, row, signature или approval"
            )
            .into()),
        }
    }
}

impl RuleSpec {
    /// Проверяет размеры и выравнивание горизонтальной линии.
    fn resolve(self, context: &str) -> Result<TitlePageBlock> {
        let width_mm = self
            .width_mm
            .map(|value| check_positive(value, "rule.width_mm", context))
            .transpose()?;
        let thickness_mm = self.thickness_mm.unwrap_or(DEFAULT_RULE_THICKNESS_MM);
        check_positive(thickness_mm, "rule.thickness_mm", context)?;
        let align = check_align(self.align.unwrap_or(Align::Left), "rule.align", context)?;
        Ok(TitlePageBlock::Rule {
            width_mm,
            thickness_mm,
            align,
        })
    }
}

impl RowSpec {
    /// Проверяет геометрию строки и рекурсивно разбирает колонки.
    fn resolve(
        self,
        context: String,
        depth: usize,
        variables: &BTreeMap<String, String>,
    ) -> Result<TitlePageBlock> {
        let width_mm = self
            .width_mm
            .map(|value| check_positive(value, "row.width_mm", &context))
            .transpose()?;
        let gap_mm = self.gap_mm.unwrap_or(0.0);
        check_nonnegative(gap_mm, "row.gap_mm", &context)?;
        let align = check_align(self.align.unwrap_or(Align::Left), "row.align", &context)?;
        if self.columns.is_empty() {
            return Err(format!("{context}: row должен содержать хотя бы одну колонку").into());
        }
        let mut columns = Vec::with_capacity(self.columns.len());
        for (index, column) in self.columns.into_iter().enumerate() {
            let column_context = format!("{context}, колонка {}", index + 1);
            let width = column.width.unwrap_or(1.0);
            check_positive(width, "width", &column_context)?;
            let mut blocks = Vec::with_capacity(column.blocks.len());
            for (block_index, block) in column.blocks.into_iter().enumerate() {
                let block_context = format!("{column_context}, блок {}", block_index + 1);
                blocks.push(block.resolve(block_context, depth, variables)?);
            }
            columns.push(TitlePageColumn { width, blocks });
        }
        Ok(TitlePageBlock::Row(TitlePageRow {
            width_mm,
            align,
            gap_mm,
            columns,
        }))
    }
}

impl SignatureSpec {
    /// Проверяет реквизиты подписи и задаёт ширины её колонок.
    fn resolve(
        self,
        context: &str,
        variables: &BTreeMap<String, String>,
    ) -> Result<TitlePageBlock> {
        let style = checked_style(self.style, context)?;
        let role = self
            .role
            .map(|value| -> Result<String> {
                let value = substitute_variables(&value, variables, context, "role")?;
                normalize_title_text(&value)
                    .map_err(|error| format!("{context}: {error}").into())
            })
            .transpose()?;
        let name = substitute_variables(&self.name, variables, context, "name")?;
        let name = normalize_title_text(&name)
            .map_err(|error| format!("{context}: имя подписанта: {error}"))?;
        let date = self
            .date
            .map(|value| -> Result<String> {
                let value = substitute_variables(&value, variables, context, "date")?;
                normalize_title_text(&value)
                    .map_err(|error| format!("{context}: дата: {error}").into())
            })
            .transpose()?;
        let expected = if role.is_some() { 3 } else { 2 };
        let widths = match self.widths {
            Some(widths) => {
                if widths.len() != expected {
                    return Err(format!(
                        "{context}: signature.widths должен содержать {expected} значения"
                    )
                    .into());
                }
                for width in &widths {
                    check_positive(*width, "signature.widths", context)?;
                }
                widths
            }
            None if role.is_some() => vec![2.0, 2.0, 2.0],
            None => vec![2.0, 3.0],
        };
        let gap_mm = self.gap_mm.unwrap_or(DEFAULT_SIGNATURE_GAP_MM);
        check_nonnegative(gap_mm, "signature.gap_mm", context)?;
        Ok(TitlePageBlock::Signature(TitlePageSignature {
            style,
            role,
            name,
            date,
            widths,
            gap_mm,
        }))
    }
}

impl ApprovalSpec {
    /// Превращает гриф утверждения в строку из заголовка, должности и подписи.
    fn resolve(
        self,
        context: &str,
        depth: usize,
        variables: &BTreeMap<String, String>,
    ) -> Result<TitlePageBlock> {
        let style = checked_style(self.style, context)?;
        let heading_style = self
            .heading_style
            .map(|value| checked_style(value, context))
            .transpose()?
            .unwrap_or_else(|| style.clone());
        let heading = self
            .heading
            .unwrap_or_else(|| "УТВЕРЖДАЮ".to_owned());
        let heading = substitute_variables(&heading, variables, context, "heading")?;
        let heading = normalize_title_text(&heading)
            .map_err(|error| format!("{context}: заголовок утверждения: {error}"))?;
        let role = substitute_variables(&self.role, variables, context, "role")?;
        let role = normalize_title_text(&role)
            .map_err(|error| format!("{context}: должность: {error}"))?;
        let name = substitute_variables(&self.name, variables, context, "name")?;
        let name = normalize_title_text(&name)
            .map_err(|error| format!("{context}: имя подписанта: {error}"))?;
        let date = self
            .date
            .map(|value| -> Result<String> {
                let value = substitute_variables(&value, variables, context, "date")?;
                normalize_title_text(&value)
                    .map_err(|error| format!("{context}: дата: {error}").into())
            })
            .transpose()?;
        let width_mm = self.width_mm.unwrap_or(DEFAULT_APPROVAL_WIDTH_MM);
        check_positive(width_mm, "approval.width_mm", context)?;
        let align = check_align(
            self.align.unwrap_or(Align::Right),
            "approval.align",
            context,
        )?;
        let gap_mm = self.gap_mm.unwrap_or(DEFAULT_SIGNATURE_GAP_MM);
        check_nonnegative(gap_mm, "approval.gap_mm", context)?;
        let signature = TitlePageSignature {
            style: style.clone(),
            role: None,
            name,
            date,
            widths: vec![2.0, 3.0],
            gap_mm,
        };
        let block = TitlePageBlock::Row(TitlePageRow {
            width_mm: Some(width_mm),
            align,
            gap_mm: 0.0,
            columns: vec![TitlePageColumn {
                width: 1.0,
                blocks: vec![
                    TitlePageBlock::Text {
                        style: heading_style,
                        text: heading,
                    },
                    TitlePageBlock::Text { style, text: role },
                    TitlePageBlock::Signature(signature),
                ],
            }],
        });
        // Глубина уже проверена при входе в блок, но вложенная строка
        // не должна обходить общий предел для ручных row-блоков.
        if depth > MAX_NESTING_DEPTH {
            return Err(format!("{context}: слишком глубокая вложенность блоков").into());
        }
        Ok(block)
    }
}

/// Подставляет переменные вида `{{ имя }}` в одно текстовое поле блока.
///
/// Значения вставляются один раз и не раскрываются повторно. Неизвестная
/// переменная, недопустимое имя и незакрытая подстановка дают ошибку с
/// указанием блока и поля.
fn substitute_variables(
    value: &str,
    variables: &BTreeMap<String, String>,
    context: &str,
    field: &str,
) -> Result<String> {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("{{") {
        result.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err(format!("{context}: поле {field}: незакрытая подстановка переменной").into());
        };
        let name = after[..end].trim();
        if !valid_variable_name(name) {
            return Err(format!(
                "{context}: поле {field}: некорректное имя переменной {name:?}"
            )
            .into());
        }
        let Some(replacement) = variables.get(name) else {
            return Err(format!(
                "{context}: поле {field}: неизвестная переменная {name:?}"
            )
            .into());
        };
        result.push_str(replacement);
        rest = &after[end + 2..];
    }
    result.push_str(rest);
    Ok(result)
}

/// Проверяет имя стиля и возвращает его для сохранения в модели.
fn checked_style(style: String, context: &str) -> Result<String> {
    if valid_key(&style) {
        Ok(style)
    } else {
        Err(format!("{context}: недопустимое имя стиля {style:?}").into())
    }
}

/// Проверяет конечное положительное значение параметра.
fn check_positive(value: f64, name: &str, context: &str) -> Result<f64> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(format!("{context}: {name} должен быть положительным конечным числом").into())
    }
}

/// Проверяет конечное неотрицательное значение параметра.
fn check_nonnegative(value: f64, name: &str, context: &str) -> Result<()> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(format!("{context}: {name} должен быть неотрицательным конечным числом").into())
    }
}

/// Разрешает выравнивание элементов титульника без выключки по ширине.
fn check_align(align: Align, name: &str, context: &str) -> Result<Align> {
    if align == Align::Justify {
        Err(format!("{context}: {name} допускает left, center или right").into())
    } else {
        Ok(align)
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
