//! Типографские преобразования текстовых узлов разметки.
//!
//! Правила применяются только к содержимому [`Inline::Text`] и простому
//! тексту заголовков. Формулы, блоки кода, пути и метки не изменяются, а
//! экранированные символы защищены служебным маркером до конца обработки.
//! Каждый абзац получает отдельное состояние парных кавычек.

use crate::markup::Inline;
use serde::Deserialize;

/// Служебный маркер перед экранированным символом в промежуточном тексте.
///
/// Управляющие символы запрещены в исходниках проекта, поэтому символ
/// `NUL` не может встретиться в разметке и безопасно отличает экранированный
/// литерал от обычного текста.
pub const PROTECTED: char = '\0';

/// Настройки типографских правил из манифеста.
///
/// Все правила включены по умолчанию и соответствуют ГОСТ-профилю отчёта.
/// Каждое правило можно отключить отдельно.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Typography {
    pub dashes: bool,
    pub quotes: bool,
    pub non_breaking_spaces: bool,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            dashes: true,
            quotes: true,
            non_breaking_spaces: true,
        }
    }
}

/// Состояние обработки одного абзаца: правила и открытая парная кавычка.
struct Typographer<'a> {
    rules: &'a Typography,
    quote_open: bool,
}

impl Typographer<'_> {
    /// Преобразует один текстовый узел и удаляет маркеры защиты.
    fn transform(&mut self, raw: &str) -> String {
        let chars = decode(raw);
        let mut output = Vec::with_capacity(chars.len());
        let mut index = 0;
        while index < chars.len() {
            let item = chars[index];
            if !item.protected && self.rules.dashes && item.ch == '-' {
                let mut end = index;
                while end < chars.len() && !chars[end].protected && chars[end].ch == '-' {
                    end += 1;
                }
                let mut count = end - index;
                while count >= 3 {
                    output.push(TextChar::plain('—'));
                    count -= 3;
                }
                while count >= 2 {
                    output.push(TextChar::plain('–'));
                    count -= 2;
                }
                if count == 1 {
                    output.push(TextChar::plain('-'));
                }
                index = end;
                continue;
            }
            if !item.protected && self.rules.quotes && item.ch == '"' {
                let quote = if self.quote_open { '»' } else { '«' };
                self.quote_open = !self.quote_open;
                output.push(TextChar::plain(quote));
                index += 1;
                continue;
            }
            output.push(item);
            index += 1;
        }
        if self.rules.non_breaking_spaces {
            apply_non_breaking_spaces(&mut output);
        }
        output.into_iter().map(|item| item.ch).collect()
    }
}

/// Символ текста и признак того, что он пришёл из экранированной записи.
#[derive(Clone, Copy)]
struct TextChar {
    ch: char,
    protected: bool,
}

impl TextChar {
    fn plain(ch: char) -> Self {
        Self {
            ch,
            protected: false,
        }
    }
}

/// Разбирает промежуточную строку и отделяет защищённые литералы.
fn decode(raw: &str) -> Vec<TextChar> {
    let mut result = Vec::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == PROTECTED {
            if let Some(literal) = chars.next() {
                result.push(TextChar {
                    ch: literal,
                    protected: true,
                });
            }
        } else {
            result.push(TextChar::plain(ch));
        }
    }
    result
}

/// Преобразует текстовые узлы и вложенные выделения одного абзаца.
///
/// Состояние кавычек общее для выделений внутри абзаца, а содержимое сноски
/// обрабатывается как отдельный абзац со своей парой кавычек.
pub fn transform_inlines(rules: &Typography, nodes: &mut [Inline]) {
    let mut typographer = Typographer {
        rules,
        quote_open: false,
    };
    transform_nodes(&mut typographer, nodes);
}

/// Рекурсивно обходит выделения и сноски, оставляя формулы и ссылки как есть.
fn transform_nodes(typographer: &mut Typographer<'_>, nodes: &mut [Inline]) {
    for node in nodes {
        match node {
            Inline::Text(text) => *text = typographer.transform(text),
            Inline::Bold(children) | Inline::Italic(children) => {
                transform_nodes(typographer, children);
            }
            Inline::Footnote(children, _) => {
                let mut nested = Typographer {
                    rules: typographer.rules,
                    quote_open: false,
                };
                transform_nodes(&mut nested, children);
            }
            Inline::LineBreak
            | Inline::Reference(_)
            | Inline::PageReference(_)
            | Inline::AutoReference(_)
            | Inline::Cite { .. }
            | Inline::Math(_) => {}
        }
    }
}

/// Преобразует самостоятельную строку простого текста без вложенных узлов.
pub fn transform_text(rules: &Typography, raw: &str) -> String {
    Typographer {
        rules,
        quote_open: false,
    }
    .transform(raw)
}

/// Заменяет пробелы после коротких предлогов и перед единицами измерения.
///
/// Неразрывный пробел уже представлен символом U+00A0 и не затрагивается.
/// Экранированный пробел сохраняется обычным, как и слово из букв, которое
/// не входит в списки коротких слов или единиц измерения.
fn apply_non_breaking_spaces(chars: &mut [TextChar]) {
    for index in 0..chars.len() {
        if chars[index].ch != ' ' || chars[index].protected {
            continue;
        }
        let short_preposition = previous_word(chars, index).is_some_and(|word| {
            let lowered = word.to_lowercase();
            SHORT_WORDS.contains(&lowered.as_str())
        }) && chars.get(index + 1).is_some_and(|next| {
            next.ch.is_alphanumeric() || "«\"'([{".contains(next.ch)
        });
        let before_unit = previous_token(chars, index)
            .last()
            .is_some_and(|ch| ch.is_ascii_digit())
            && next_unit(chars, index).as_deref().is_some_and(is_unit);
        if short_preposition || before_unit {
            chars[index].ch = '\u{a0}';
        }
    }
}

/// Возвращает предшествующее пробелу слово, если оно состоит только из букв.
fn previous_word(chars: &[TextChar], space: usize) -> Option<String> {
    let token = token_before(chars, space);
    let first_letter = token.iter().position(|item| item.ch.is_alphabetic())?;
    let letters = &token[first_letter..];
    if letters.iter().all(|item| item.ch.is_alphabetic()) && !letters.is_empty() {
        Some(letters.iter().map(|item| item.ch).collect())
    } else {
        None
    }
}

/// Возвращает символы непустого токена непосредственно перед пробелом.
fn token_before(chars: &[TextChar], space: usize) -> Vec<TextChar> {
    let mut start = space;
    while start > 0 && !chars[start - 1].ch.is_whitespace() {
        start -= 1;
    }
    chars[start..space].to_vec()
}

/// Проверяет, что перед пробелом стоит число, а после — единица измерения.
fn previous_token(chars: &[TextChar], space: usize) -> Vec<char> {
    token_before(chars, space)
        .into_iter()
        .map(|item| item.ch)
        .collect()
}

/// Возвращает слово после пробела без завершающей пунктуации.
fn next_unit(chars: &[TextChar], space: usize) -> Option<String> {
    let mut end = space + 1;
    while end < chars.len() && !chars[end].ch.is_whitespace() {
        end += 1;
    }
    if end == space + 1 {
        return None;
    }
    let mut token: String = chars[space + 1..end].iter().map(|item| item.ch).collect();
    while token
        .chars()
        .last()
        .is_some_and(|ch| ".,;:!?)]}»\"'".contains(ch))
    {
        token.pop();
    }
    (!token.is_empty()).then_some(token)
}

/// Проверяет, является ли слово распространённой единицей измерения.
fn is_unit(token: &str) -> bool {
    const UNITS: &[&str] = &[
        "%", "°C", "°С", "°", "мм", "см", "м", "км", "г", "кг", "мг", "т", "с", "сек", "мин", "ч",
        "л", "мл", "Гц", "кГц", "МГц", "ГГц", "В", "мВ", "кВ", "А", "мА", "Ом", "кОм", "МОм", "Вт",
        "кВт", "МВт", "Дж", "кДж", "Н", "Па", "кПа", "МПа", "К", "Б", "КБ", "МБ", "ГБ", "бит",
        "байт", "мм²", "см²", "м²", "м³", "мм³", "см³", "шт", "экз", "руб", "руб.", "р.", "тыс",
        "млн", "млрд", "мм/с", "м/с", "км/ч", "об/мин", "мм.рт.ст.",
    ];
    UNITS.contains(&token)
}

/// Короткие русские предлоги, союзы и частицы, после которых ставится
/// неразрывный пробел по правилам типографики ГОСТ-профиля.
const SHORT_WORDS: &[&str] = &[
    "а", "без", "безо", "бы", "в", "во", "да", "для", "до", "же", "за", "и", "из", "изо",
    "или", "к", "как", "ко", "ли", "на", "над", "не", "ни", "но", "о", "об", "обо", "от", "ото",
    "по", "под", "при", "про", "с", "со", "то", "у", "что", "чем",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_rules_and_respects_protection() {
        let rules = Typography::default();
        let mut raw = format!(
            "Тест --- и --, \"кавычки\". В 5 кг, {PROTECTED}\"литерал{PROTECTED}\", {PROTECTED}-."
        );
        // Явный неразрывный пробел из `~` уже пришёл символом U+00A0.
        raw.push_str(" 10\u{a0}мм.");
        let result = transform_text(&rules, &raw);
        assert_eq!(
            result,
            "Тест — и –, «кавычки». В\u{a0}5\u{a0}кг, \"литерал\", -. 10\u{a0}мм."
        );
    }

    #[test]
    fn allows_disabling_rules_individually() {
        let rules = Typography {
            dashes: false,
            quotes: true,
            non_breaking_spaces: false,
        };
        assert_eq!(transform_text(&rules, "a -- \"b\" в c"), "a -- «b» в c");
        let rules = Typography {
            dashes: true,
            quotes: false,
            non_breaking_spaces: false,
        };
        assert_eq!(transform_text(&rules, "a -- \"b\""), "a – \"b\"");
    }
}
