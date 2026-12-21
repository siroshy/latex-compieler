//! Дерево формул, из которого строятся элементы Word и геометрия PDF.
//!
//! Разбор начинается с последовательности атомов. После атома считываются
//! индекс и степень, а группы, аргументы команд, окружения матриц и
//! ограничители `\left`/`\right` разбираются рекурсивно. Результат хранит
//! структуру формулы независимо от выходного формата.

use crate::Result;
use crate::config::valid_key;
use crate::markup::{control, group};

/// Вид многострочной математической конструкции.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixKind {
    Matrix,
    Pmatrix,
    Bmatrix,
    Vmatrix,
    Cases,
    Align,
    Aligned,
}

impl MatrixKind {
    /// Определяет вид окружения по имени из `\begin{...}`.
    fn from_environment(name: &str) -> Option<Self> {
        Some(match name {
            "matrix" => Self::Matrix,
            "pmatrix" => Self::Pmatrix,
            "bmatrix" => Self::Bmatrix,
            "vmatrix" => Self::Vmatrix,
            "cases" => Self::Cases,
            "align" => Self::Align,
            "aligned" => Self::Aligned,
            _ => return None,
        })
    }

    /// Возвращает открывающий и закрывающий разделители матрицы.
    pub fn delimiters(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Self::Matrix | Self::Align | Self::Aligned => (None, None),
            Self::Pmatrix => (Some("("), Some(")")),
            Self::Bmatrix => (Some("["), Some("]")),
            Self::Vmatrix => (Some("|"), Some("|")),
            Self::Cases => (Some("{"), None),
        }
    }
}

/// Математическое дерево с рядами, дробями, корнями, индексами,
/// матрицами и автомасштабируемыми ограничителями.
///
/// Узел индексов хранит общее основание и до двух аргументов. Текстовый
/// узел может содержать символ, имя функции или текст аргумента команды.
#[derive(Debug)]
pub enum Math {
    Row(Vec<Math>),
    Text(String),
    Fraction(Box<Math>, Box<Math>),
    Radical(Box<Math>),
    Script {
        base: Box<Math>,
        sub: Option<Box<Math>>,
        sup: Option<Box<Math>>,
    },
    Matrix {
        kind: MatrixKind,
        rows: Vec<Vec<Math>>,
    },
    Delimiter {
        left: Option<String>,
        right: Option<String>,
        body: Box<Math>,
        auto: bool,
    },
}

/// Разбирает формулу без внешних разделителей и проверяет, что она непустая.
pub fn parse(input: &str) -> Result<Math> {
    let math = row(input, 0)?;
    if matches!(&math, Math::Row(items) if items.is_empty()) {
        return Err("пустая формула".into());
    }
    Ok(math)
}

/// Разбирает тело окружения `align` и возвращает дерево и метки строк.
///
/// Каждая строка `align` нумеруется отдельно, поэтому метки собираются в
/// порядке строк. Пустые строки от завершающего `\\` отбрасываются.
pub fn parse_align_environment(body: &str) -> Result<(Math, Vec<Option<String>>)> {
    parse_matrix_body(MatrixKind::Align, body, 0)
}

/// Разбирает ряд с необязательными индексом и степенью после каждого атома.
///
/// Индекс и степень относятся к тому же основанию, независимо от их порядка.
/// Для каждого основания допустим один нижний и один верхний индекс.
fn row(mut input: &str, depth: usize) -> Result<Math> {
    if depth > 64 {
        return Err("слишком глубокая вложенность формулы".into());
    }
    let mut items = Vec::new();
    while !input.trim_start().is_empty() {
        let base = atom(&mut input, depth)?;
        let mut sub = None;
        let mut sup = None;
        loop {
            let input_next = input.trim_start();
            let slot = if let Some(after) = input_next.strip_prefix('_') {
                input = after;
                &mut sub
            } else if let Some(after) = input_next.strip_prefix('^') {
                input = after;
                &mut sup
            } else {
                break;
            };
            if slot.is_some() {
                return Err("у одного элемента формулы повторяется индекс или степень".into());
            }
            *slot = Some(Box::new(atom(&mut input, depth)?));
        }
        items.push(if sub.is_some() || sup.is_some() {
            Math::Script {
                base: Box::new(base),
                sub,
                sup,
            }
        } else {
            base
        });
    }
    Ok(Math::Row(items))
}

/// Продвигается через один символ, команду с аргументами или группу.
///
/// После вызова курсор остаётся перед следующим атомом или первым индексом.
fn atom(input: &mut &str, depth: usize) -> Result<Math> {
    *input = input.trim_start();
    if input.starts_with('{') {
        return row(group(input)?, depth + 1);
    }
    if input.starts_with('\\') {
        return match control(input)? {
            "frac" => {
                let top = row(group(input)?, depth + 1)?;
                let bottom = row(group(input)?, depth + 1)?;
                Ok(Math::Fraction(Box::new(top), Box::new(bottom)))
            }
            "sqrt" => Ok(Math::Radical(Box::new(row(group(input)?, depth + 1)?))),
            "text" => Ok(Math::Text(group(input)?.to_owned())),
            "begin" => {
                let environment = group(input)?.trim();
                let kind = MatrixKind::from_environment(environment).ok_or_else(|| {
                    format!("неизвестное окружение формулы {environment:?}")
                })?;
                let body = take_environment(input, environment)?;
                let (math, _) = parse_matrix_body(kind, body, depth + 1)?;
                Ok(math)
            }
            "left" => {
                let left = parse_delimiter(input)?;
                let (body, right) = take_right(input)?;
                let body = row(body, depth + 1)?;
                Ok(Math::Delimiter {
                    left,
                    right,
                    body: Box::new(body),
                    auto: true,
                })
            }
            "\\" => Err(r"разделитель строк \\ допустим только в матрице или align".into()),
            name => symbol(name)
                .map(|symbol| Math::Text(symbol.into()))
                .ok_or_else(|| format!("неизвестная команда формулы \\{name}").into()),
        };
    }
    let ch = input.chars().next().ok_or("ожидался элемент формулы")?;
    if "}_^$".contains(ch) {
        return Err(format!("неожиданный символ формулы {ch:?}").into());
    }
    if ch == '&' {
        return Err("разделитель & допустим только в матрице или align".into());
    }
    *input = &input[ch.len_utf8()..];
    Ok(Math::Text(if ch == '-' {
        "−".into()
    } else {
        ch.to_string()
    }))
}

/// Проверяет, зарезервировано ли имя математическим парсером.
pub fn is_builtin_command(name: &str) -> bool {
    matches!(name, "frac" | "sqrt" | "text" | "begin" | "left" | "right")
        || symbol(name).is_some()
}

/// Считывает содержимое окружения до соответствующего `\end{имя}`.
///
/// Вложенные окружения учитываются по глубине, поэтому матрица внутри
/// матрицы не закроет внешнюю конструкцию раньше времени.
fn take_environment<'a>(input: &mut &'a str, name: &str) -> Result<&'a str> {
    let start = *input;
    let mut index = 0usize;
    let mut depth = 0usize;
    while index < start.len() {
        let rest = &start[index..];
        if rest.starts_with('\\') {
            let mut cursor = rest;
            let token = control(&mut cursor)?;
            if matches!(token, "begin" | "end") {
                let environment = group(&mut cursor)?.trim();
                let consumed = rest.len() - cursor.len();
                if token == "begin" {
                    depth += 1;
                } else if depth == 0 {
                    if environment != name {
                        return Err(format!(
                            "ожидалось закрытие окружения {name}, получено {environment}"
                        )
                        .into());
                    }
                    let body = &start[..index];
                    *input = &start[index + consumed..];
                    return Ok(body);
                } else {
                    depth -= 1;
                }
                index += consumed;
                continue;
            }
            index += rest.len() - cursor.len();
            continue;
        }
        let ch = rest.chars().next().expect("непустой остаток");
        index += ch.len_utf8();
    }
    Err(format!("не закрыто окружение формулы {name}").into())
}

/// Считывает содержимое до парного `\right` и его ограничитель.
///
/// Вложенные `\left`/`\right` и группы в фигурных скобках не завершают
/// внешний ограничитель.
fn take_right<'a>(input: &mut &'a str) -> Result<(&'a str, Option<String>)> {
    let start = *input;
    let mut index = 0usize;
    let mut braces = 0usize;
    let mut left_depth = 0usize;
    while index < start.len() {
        let rest = &start[index..];
        let ch = rest.chars().next().expect("непустой остаток");
        if ch == '{' {
            braces += 1;
            index += 1;
            continue;
        }
        if ch == '}' {
            braces = braces.saturating_sub(1);
            index += 1;
            continue;
        }
        if rest.starts_with('\\') {
            let mut cursor = rest;
            let token = control(&mut cursor)?;
            let consumed = rest.len() - cursor.len();
            if braces == 0 {
                if token == "left" {
                    left_depth += 1;
                } else if token == "right" {
                    if left_depth == 0 {
                        let body = &start[..index];
                        *input = &start[index + consumed..];
                        let right = parse_delimiter(input)?;
                        return Ok((body, right));
                    }
                    left_depth -= 1;
                }
            }
            index += consumed;
            continue;
        }
        index += ch.len_utf8();
    }
    Err(r"не найден парный \right для \left".into())
}

/// Разбирает один ограничитель после `\left` или `\right`.
fn parse_delimiter(input: &mut &str) -> Result<Option<String>> {
    *input = input.trim_start();
    if input.starts_with('\\') {
        let name = control(input)?;
        let value = match name {
            "{" => "{",
            "}" => "}",
            "|" => "‖",
            "langle" => "⟨",
            "rangle" => "⟩",
            "lfloor" => "⌊",
            "rfloor" => "⌋",
            "lceil" => "⌈",
            "rceil" => "⌉",
            "." => return Ok(None),
            other => return Err(format!("неизвестный ограничитель \\{other}").into()),
        };
        return Ok(Some(value.to_owned()));
    }
    let ch = input.chars().next().ok_or("ожидался ограничитель после \\left или \\right")?;
    *input = &input[ch.len_utf8()..];
    let value = match ch {
        '.' => return Ok(None),
        '(' | ')' | '[' | ']' | '|' | '<' | '>' => ch.to_string(),
        _ => return Err(format!("недопустимый ограничитель {ch:?}").into()),
    };
    Ok(Some(value))
}

/// Разбирает строки и столбцы матрицы или окружения align.
fn parse_matrix_body(
    kind: MatrixKind,
    body: &str,
    depth: usize,
) -> Result<(Math, Vec<Option<String>>)> {
    if depth > 64 {
        return Err("слишком глубокая вложенность формулы".into());
    }
    let raw_rows = split_top_level(body, true)?;
    let mut labels = Vec::with_capacity(raw_rows.len());
    let mut cleaned_rows = Vec::with_capacity(raw_rows.len());
    for row in raw_rows {
        let (cleaned, label) = strip_row_label(row)?;
        cleaned_rows.push(cleaned);
        labels.push(label);
    }
    // Конечный разделитель строк перед \end{...} не создаёт пустую строку.
    if cleaned_rows.len() > 1
        && cleaned_rows
            .last()
            .is_some_and(|row| row.trim().is_empty())
        && body.trim_end().ends_with(r"\\")
    {
        cleaned_rows.pop();
        labels.pop();
    }
    if cleaned_rows.is_empty() {
        return Err(format!("пустое математическое окружение {kind:?}").into());
    }
    let mut rows = Vec::with_capacity(cleaned_rows.len());
    for cleaned_row in &cleaned_rows {
        let mut cells = Vec::new();
        for cell in split_top_level(cleaned_row, false)? {
            let cell = cell.trim();
            if cell.is_empty() {
                cells.push(Math::Row(Vec::new()));
            } else {
                cells.push(row(cell, depth + 1)?);
            }
        }
        rows.push(cells);
    }
    Ok((Math::Matrix { kind, rows }, labels))
}

/// Удаляет команды `\label{...}` из строки и возвращает первую метку.
fn strip_row_label(row: &str) -> Result<(String, Option<String>)> {
    let mut cleaned = String::new();
    let mut rest = row;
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
        let key = group(&mut tail).map_err(|error| format!("после \\label: {error}"))?;
        let key = key.trim();
        if !valid_key(key) {
            return Err(format!("недопустимый ключ метки формулы {key:?}").into());
        }
        if label.replace(key.to_owned()).is_some() {
            return Err("в строке align допускается только одна метка".into());
        }
        rest = tail;
    }
    cleaned.push_str(rest);
    Ok((cleaned, label))
}

/// Делит содержимое окружения по строкам `\\` или столбцам `&`.
///
/// Разделители внутри групп и вложенных окружений не учитываются.
fn split_top_level(input: &str, split_rows: bool) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut braces = 0usize;
    let mut environments = 0usize;
    while index < input.len() {
        let rest = &input[index..];
        let ch = rest.chars().next().expect("непустой остаток");
        match ch {
            '{' => {
                braces += 1;
                index += 1;
                continue;
            }
            '}' => {
                braces = braces.saturating_sub(1);
                index += 1;
                continue;
            }
            '&' if !split_rows && braces == 0 && environments == 0 => {
                parts.push(&input[start..index]);
                start = index + 1;
                index = start;
                continue;
            }
            '\\' => {
                let mut cursor = rest;
                let token = control(&mut cursor)?;
                let mut consumed = rest.len() - cursor.len();
                if matches!(token, "begin" | "end") {
                    let mut after_group = cursor;
                    let _ = group(&mut after_group)?;
                    consumed = rest.len() - after_group.len();
                    if token == "begin" {
                        environments += 1;
                    } else {
                        environments = environments.saturating_sub(1);
                    }
                } else if token == "\\" && split_rows && braces == 0 && environments == 0 {
                    parts.push(&input[start..index]);
                    start = index + consumed;
                    index = start;
                    continue;
                }
                index += consumed;
                continue;
            }
            _ => index += ch.len_utf8(),
        }
    }
    parts.push(&input[start..]);
    Ok(parts)
}

/// Сопоставляет поддерживаемые команды символам Unicode и именам функций.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "varepsilon" => "ϵ",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "varphi" => "ϕ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "pm" => "±",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "infty" => "∞",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "partial" => "∂",
        "nabla" => "∇",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "in" => "∈",
        "notin" => "∉",
        "ldots" | "dots" => "…",
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "ln" => "ln",
        "log" => "log",
        "exp" => "exp",
        "lim" => "lim",
        "," => "\u{2009}",
        " " => " ",
        "{" => "{",
        "}" => "}",
        "_" => "_",
        "%" => "%",
        "&" => "&",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_share_a_base_and_allow_nested_math() {
        let Math::Row(items) = parse(r"x_i^{\frac{1}{2}}").unwrap() else {
            panic!()
        };
        assert!(matches!(
            items.as_slice(),
            [Math::Script {
                sub: Some(_),
                sup: Some(_),
                ..
            }]
        ));
        assert!(parse("x_i_j").is_err());
    }

    #[test]
    fn parses_matrices_cases_align_and_delimiters() {
        let parsed = parse(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}").unwrap();
        let Math::Row(items) = parsed else {
            panic!("ожидался ряд");
        };
        let [Math::Matrix { kind, rows }] = items.as_slice() else {
            panic!("ожидалась матрица");
        };
        assert_eq!(*kind, MatrixKind::Pmatrix);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);

        let (align, labels) = parse_align_environment(r"a &= b \label{eq:a} \\ c &= d ")
            .unwrap();
        assert!(matches!(align, Math::Matrix { kind: MatrixKind::Align, .. }));
        assert_eq!(labels, vec![Some("eq:a".to_owned()), None]);

        let parsed = parse(r"\left( \frac{a}{b} \right)").unwrap();
        let Math::Row(items) = parsed else {
            panic!("ожидался ряд");
        };
        let [Math::Delimiter {
            left,
            right,
            auto,
            ..
        }] = items.as_slice()
        else {
            panic!("ожидался ограничитель");
        };
        assert_eq!(left.as_deref(), Some("("));
        assert_eq!(right.as_deref(), Some(")"));
        assert!(auto);
        assert!(parse(r"\begin{cases} x & x > 0 \\ -x & x \le 0 \end{cases}").is_ok());
        assert!(parse(r"\left( x").is_err());
    }
}
