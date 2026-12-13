//! Синтаксис объявлений, необязательных аргументов и параметров подстановки.

use super::{Expanded, MAX_REPLACEMENT_BYTES, ends_control_word};
use crate::Result;
use crate::markup::{control, group};

#[derive(Clone, Copy)]
pub(super) enum Declaration {
    New,
    Renew,
    Def,
}

impl Declaration {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name {
            "newcommand" => Some(Self::New),
            "renewcommand" => Some(Self::Renew),
            "def" => Some(Self::Def),
            _ => None,
        }
    }
}

pub(super) struct Definition {
    arity: usize,
    default_first: Option<String>,
    def_pattern: Option<DefPattern>,
    parts: Vec<Part>,
}

struct DefPattern {
    prefix: String,
    delimiters: Vec<String>,
}

enum Part {
    Literal(String),
    Parameter(usize),
}

pub(super) fn declaration<'a>(
    kind: Declaration,
    input: &mut &'a str,
) -> Result<(&'a str, Definition)> {
    let (name, arity, default_first, def_pattern) = match kind {
        Declaration::Def => {
            let name = macro_name(input)?;
            let pattern =
                def_pattern(input).map_err(|error| format!("в определении \\{name}: {error}"))?;
            (name, pattern.delimiters.len(), None, Some(pattern))
        }
        Declaration::New | Declaration::Renew => {
            let name = if input.trim_start().starts_with('{') {
                let mut inside = group(input)?;
                let name = macro_name(&mut inside)?;
                if !inside.trim().is_empty() {
                    return Err("в фигурных скобках ожидалось одно имя команды".into());
                }
                name
            } else {
                macro_name(input)?
            };
            let arity = option(input)?
                .map(|value| {
                    let value = value.trim().as_bytes();
                    if let [digit @ b'0'..=b'9'] = value {
                        Ok(usize::from(digit - b'0'))
                    } else {
                        Err("число аргументов должно быть одной цифрой от 0 до 9")
                    }
                })
                .transpose()?
                .unwrap_or(0);
            let default = option(input)?;
            if default.is_some() && arity == 0 {
                return Err("значение по умолчанию требует хотя бы одного аргумента".into());
            }
            (name, arity, default.map(fold_lines), None)
        }
    };
    let body = group(input).map_err(|error| format!("в определении \\{name}: {error}"))?;
    let parts = parse_body(&fold_lines(body), arity)
        .map_err(|error| format!("в определении \\{name}: {error}"))?;
    Ok((
        name,
        Definition {
            arity,
            default_first,
            def_pattern,
            parts,
        },
    ))
}

fn macro_name<'a>(input: &mut &'a str) -> Result<&'a str> {
    *input = input.trim_start();
    let name = control(input).map_err(|_| "ожидалось имя пользовательской команды")?;
    if !name.bytes().all(|ch| ch.is_ascii_alphabetic()) {
        return Err("имя пользовательской команды должно состоять из латинских букв".into());
    }
    Ok(name)
}

fn def_pattern(input: &mut &str) -> Result<DefPattern> {
    let mut prefix = None;
    let mut delimiters = Vec::new();
    let mut literal_start = input.trim_start();
    *input = literal_start;

    while let Some(ch) = input.chars().next() {
        let marker = *input;
        match ch {
            '\\' => {
                control(input)?;
            }
            '#' | '{' => {
                let literal = fold_lines(&literal_start[..literal_start.len() - marker.len()]);
                if prefix.is_some() {
                    delimiters.push(literal);
                } else {
                    prefix = Some(literal);
                }
                if ch == '{' {
                    return Ok(DefPattern {
                        prefix: prefix.unwrap_or_default(),
                        delimiters,
                    });
                }
                let (index, rest) = parameter(&marker[1..])?;
                if index != delimiters.len() {
                    return Err(r"в \def параметры должны следовать по порядку от #1".into());
                }
                *input = rest;
                literal_start = rest;
            }
            _ => *input = &input[ch.len_utf8()..],
        }
    }
    Err(r"отсутствует тело определения \def".into())
}

fn option<'a>(input: &mut &'a str) -> Result<Option<&'a str>> {
    let Some(value) = input.trim_start().strip_prefix('[') else {
        return Ok(None);
    };
    let mut tail = value;
    while let Some(ch) = tail.chars().next() {
        match ch {
            ']' => {
                *input = &tail[1..];
                return Ok(Some(&value[..value.len() - tail.len()]));
            }
            '{' => {
                group(&mut tail)?;
            }
            '\\' => {
                control(&mut tail)?;
            }
            _ => tail = &tail[ch.len_utf8()..],
        }
    }
    Err("не закрыт аргумент в квадратных скобках".into())
}

fn parse_body(mut body: &str, arity: usize) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    while let Some(ch) = body.chars().next() {
        match ch {
            '\\' => {
                let start = body;
                control(&mut body)?;
                literal.push_str(&start[..start.len() - body.len()]);
            }
            '#' => {
                let tail = &body[1..];
                if let Some(rest) = tail.strip_prefix('#') {
                    literal.push('#');
                    body = rest;
                } else {
                    let (index, rest) = parameter(tail)?;
                    if index >= arity {
                        return Err(format!("параметр #{} не объявлен", index + 1).into());
                    }
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(Part::Parameter(index));
                    body = rest;
                }
            }
            _ => {
                literal.push(ch);
                body = &body[ch.len_utf8()..];
            }
        }
    }
    if !literal.is_empty() {
        parts.push(Part::Literal(literal));
    }
    Ok(parts)
}

fn parameter(input: &str) -> Result<(usize, &str)> {
    match input.as_bytes().first() {
        Some(digit @ b'1'..=b'9') => Ok((usize::from(digit - b'1'), &input[1..])),
        _ => Err("после # ожидается номер параметра от 1 до 9 или ещё один #".into()),
    }
}

pub(super) fn arguments(definition: &Definition, input: &mut &str) -> Result<Vec<String>> {
    *input = input.trim_start_matches([' ', '\t']);
    if let Some(pattern) = &definition.def_pattern
        && !pattern.prefix.is_empty()
    {
        *input = input
            .trim_start()
            .strip_prefix(&pattern.prefix)
            .filter(|rest| control_boundary(&pattern.prefix, rest))
            .ok_or_else(|| format!("после имени команды ожидалось {:?}", pattern.prefix))?;
    }
    if definition.arity == 0 {
        // Пустая группа позволяет отделить имя команды от текста.
        *input = input.strip_prefix("{}").unwrap_or(input);
        return Ok(Vec::new());
    }

    let mut values = Vec::with_capacity(definition.arity);
    if let Some(default) = &definition.default_first {
        values.push(option(input)?.map_or_else(|| default.clone(), fold_lines));
    }
    while values.len() < definition.arity {
        let delimiter = definition
            .def_pattern
            .as_ref()
            .map_or("", |pattern| &pattern.delimiters[values.len()]);
        let value = take_argument(input, delimiter)
            .map_err(|error| format!("аргумент #{}: {error}", values.len() + 1))?;
        values.push(fold_lines(value));
    }
    Ok(values)
}

fn take_argument<'a>(input: &mut &'a str, delimiter: &str) -> Result<&'a str> {
    if !delimiter.is_empty() {
        return take_delimited(input, delimiter);
    }

    *input = input.trim_start();
    let start = *input;
    match start.chars().next() {
        Some('{') => group(input),
        Some('\\') => {
            control(input)?;
            Ok(&start[..start.len() - input.len()])
        }
        Some(ch) if !matches!(ch, '}' | '$' | '&') => {
            *input = &start[ch.len_utf8()..];
            Ok(&start[..ch.len_utf8()])
        }
        _ => Err("ожидался текст или группа в фигурных скобках".into()),
    }
}

fn take_delimited<'a>(input: &mut &'a str, delimiter: &str) -> Result<&'a str> {
    let start = *input;
    let mut tail = start;
    while let Some(ch) = tail.chars().next() {
        if let Some(rest) = tail
            .strip_prefix(delimiter)
            .filter(|rest| control_boundary(delimiter, rest))
        {
            // Разделитель внутри группы пропускается. Если весь аргумент
            // заключён в одну группу, её внешние скобки в подстановку не входят.
            let value = &start[..start.len() - tail.len()];
            let mut inside = value;
            let grouped = group(&mut inside).ok().filter(|_| inside.is_empty());
            *input = rest;
            return Ok(grouped.unwrap_or(value));
        }
        match ch {
            '{' => {
                group(&mut tail)?;
            }
            '\\' => {
                control(&mut tail)?;
            }
            '}' => break,
            _ => tail = &tail[ch.len_utf8()..],
        }
    }
    Err(format!("ожидался разделитель {delimiter:?}").into())
}

fn control_boundary(pattern: &str, rest: &str) -> bool {
    !rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) || !ends_control_word(pattern)
}

impl Definition {
    pub(super) fn render(&self, values: &[String]) -> Result<String> {
        let mut replacement = Expanded::default();
        for part in &self.parts {
            let fragment = match part {
                Part::Literal(text) => text,
                Part::Parameter(index) => &values[*index],
            };
            if replacement.text.len() + fragment.len() > MAX_REPLACEMENT_BYTES {
                return Err("слишком большой текст подстановки пользовательской команды".into());
            }
            replacement.push(fragment);
        }
        Ok(replacement.text)
    }
}

fn fold_lines(value: &str) -> String {
    // Переносы в объявлении и аргументах разделяют слова. Для разрыва
    // строки или абзаца в самой подстановке служат \newline и \par.
    let mut lines = value.split('\n');
    let mut text = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        text.truncate(text.trim_end_matches([' ', '\t']).len());
        text.push(' ');
        text.push_str(line.trim_start_matches([' ', '\t']));
    }
    text
}
