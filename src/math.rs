//! Дерево формул, из которого строятся элементы Word и геометрия PDF.
//!
//! Разбор начинается с последовательности атомов. После атома считываются
//! индекс и степень, а группы и аргументы команд разбираются рекурсивно.
//! Результат хранит структуру формулы независимо от выходного формата.

use crate::Result;
use crate::markup::{control, group};

/// Математическое дерево с рядами, дробями, корнями и индексами.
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
}

/// Разбирает формулу без внешних разделителей и проверяет, что она непустая.
pub fn parse(input: &str) -> Result<Math> {
    let math = row(input, 0)?;
    if matches!(&math, Math::Row(items) if items.is_empty()) {
        return Err("пустая формула".into());
    }
    Ok(math)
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
            name => symbol(name)
                .map(|symbol| Math::Text(symbol.into()))
                .ok_or_else(|| format!("неизвестная команда формулы \\{name}").into()),
        };
    }
    let ch = input.chars().next().ok_or("ожидался элемент формулы")?;
    if "}_^$".contains(ch) {
        return Err(format!("неожиданный символ формулы {ch:?}").into());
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
    matches!(name, "frac" | "sqrt" | "text") || symbol(name).is_some()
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
}
