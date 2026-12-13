//! Нумерация пунктов и отступы для редактируемых списков Word.

use super::{HEADING_NUMBERING_ID, Word, twips, write_numbering_properties, xml};
use crate::config::{LIST_INDENT_MM, pt};
use crate::markup::{BULLET, List, ListKind};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Одноуровневая нумерация с десятичным номером или фиксированным маркером.
pub(super) enum ListNumbering {
    Decimal,
    Bullet(String),
}

/// Выбирает идентификатор списка после зарезервированного номера заголовков.
pub(super) fn numbering_id(index: usize) -> usize {
    HEADING_NUMBERING_ID + 1 + index
}

impl ListNumbering {
    /// Выводит одноуровневую схему с висячим отступом и позицией табуляции.
    pub(super) fn write_definition(&self, out: &mut String, id: usize) {
        let (format, label) = match self {
            Self::Decimal => ("decimal", "%1.".to_owned()),
            Self::Bullet(label) => ("bullet", xml(label)),
        };
        let indent = twips(pt(LIST_INDENT_MM));
        write!(
            out,
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:suff w:val="tab"/><w:lvlText w:val="{label}"/><w:lvlJc w:val="left"/><w:pPr><w:tabs><w:tab w:val="num" w:pos="{indent}"/></w:tabs><w:ind w:left="{indent}" w:hanging="{indent}"/></w:pPr></w:lvl></w:abstractNum>"#,
        )
        .unwrap();
    }
}

impl Word<'_> {
    /// Записывает список с нумерацией Word и абзацами продолжения.
    ///
    /// Для каждого окружения нумерованного списка создаётся отдельный
    /// экземпляр, поэтому счёт начинается с единицы. Пункты с явными
    /// метками имеют собственную схему маркера и не расходуют номера.
    /// У абзацев продолжения сохраняется отступ текста пункта.
    pub(super) fn list(&mut self, out: &mut String, list: &List, mut new_page: bool) {
        let indent = twips(pt(LIST_INDENT_MM));
        let mut decimal_id = None;
        let mut bullet_ids = BTreeMap::new();
        for item in &list.items {
            let label = item.label.as_deref().or(match list.kind {
                ListKind::Itemize => Some(BULLET),
                ListKind::Enumerate => None,
            });
            // Пункты с явной меткой не расходуют номера. У каждого
            // окружения enumerate свой экземпляр с начальным номером 1.
            let id = if let Some(label) = label {
                *bullet_ids.entry(label).or_insert_with(|| {
                    self.add_list_numbering(ListNumbering::Bullet(label.to_owned()))
                })
            } else {
                *decimal_id.get_or_insert_with(|| self.add_list_numbering(ListNumbering::Decimal))
            };

            for (index, text) in item.paragraphs.iter().enumerate() {
                let content = self.inlines(text, false, false);
                out.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Normal"/>"#);
                if new_page {
                    out.push_str("<w:pageBreakBefore/>");
                    new_page = false;
                }
                if index == 0 {
                    write_numbering_properties(out, id, 0);
                    // Явный отступ перекрывает отступ первой строки стиля Normal.
                    write!(out, r#"<w:ind w:left="{indent}" w:hanging="{indent}"/>"#).unwrap();
                } else {
                    write!(out, r#"<w:ind w:left="{indent}" w:firstLine="0"/>"#).unwrap();
                }
                write!(out, "</w:pPr>{content}</w:p>").unwrap();
            }
        }
    }

    /// Регистрирует схему списка и возвращает идентификатор для абзацев.
    fn add_list_numbering(&mut self, definition: ListNumbering) -> usize {
        let id = numbering_id(self.list_numbering.len());
        self.list_numbering.push(definition);
        id
    }
}
