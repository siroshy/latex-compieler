//! Нумерация пунктов и отступы для редактируемых списков Word.

use super::{HEADING_NUMBERING_ID, Word, twips, write_numbering_properties, xml};
use crate::config::{LIST_INDENT_MM, pt};
use crate::markup::{BULLET, List, ListEntry, ListKind};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Схема нумерации одного уровня списка с десятичным номером или маркером.
pub(super) enum ListNumbering {
    Decimal { level: usize },
    Bullet { label: String, level: usize },
}

/// Выбирает идентификатор списка после зарезервированного номера заголовков.
pub(super) fn numbering_id(index: usize) -> usize {
    HEADING_NUMBERING_ID + 1 + index
}

impl ListNumbering {
    /// Выводит схему уровней до используемого включительно с висячим отступом.
    ///
    /// Для верхнего списка сохраняется одноуровневая схема. Вложенному списку
    /// нужны определения всех предыдущих уровней, чтобы Word принял `ilvl`
    /// и отсчитывал номер на нужном уровне.
    pub(super) fn write_definition(&self, out: &mut String, id: usize) {
        let (format, label, max_level) = match self {
            Self::Decimal { level } => ("decimal", None, *level),
            Self::Bullet { label, level } => ("bullet", Some(label.as_str()), *level),
        };
        let kind = if max_level == 0 {
            "singleLevel"
        } else {
            "multilevel"
        };
        let unit = twips(pt(LIST_INDENT_MM));
        write!(
            out,
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="{kind}"/>"#,
        )
        .unwrap();
        for ilvl in 0..=max_level {
            let lvl_text = label.map_or_else(
                || format!("%{}.", ilvl + 1),
                |label| xml(label).to_owned(),
            );
            let indent = unit * (ilvl as i64 + 1);
            write!(
                out,
                r#"<w:lvl w:ilvl="{ilvl}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:suff w:val="tab"/><w:lvlText w:val="{lvl_text}"/><w:lvlJc w:val="left"/><w:pPr><w:tabs><w:tab w:val="num" w:pos="{indent}"/></w:tabs><w:ind w:left="{indent}" w:hanging="{unit}"/></w:pPr></w:lvl>"#,
            )
            .unwrap();
        }
        out.push_str("</w:abstractNum>");
    }
}

impl Word<'_> {
    /// Записывает список с нумерацией Word и абзацами продолжения.
    ///
    /// Для каждого окружения нумерованного списка создаётся отдельный
    /// экземпляр, поэтому счёт начинается с единицы. Пункты с явными
    /// метками имеют собственную схему маркера и не расходуют номера.
    /// Вложенные списки получают более глубокий уровень и увеличенный отступ.
    pub(super) fn list(&mut self, out: &mut String, list: &List, new_page: bool) {
        self.list_level(out, list, new_page, 0);
    }

    /// Записывает список указанного уровня вложенности.
    fn list_level(&mut self, out: &mut String, list: &List, mut new_page: bool, level: usize) {
        let unit = twips(pt(LIST_INDENT_MM));
        let indent = unit * (level as i64 + 1);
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
                *bullet_ids.entry(label.to_owned()).or_insert_with(|| {
                    self.add_list_numbering(ListNumbering::Bullet {
                        label: label.to_owned(),
                        level,
                    })
                })
            } else {
                *decimal_id.get_or_insert_with(|| {
                    self.add_list_numbering(ListNumbering::Decimal { level })
                })
            };

            let mut marker = true;
            for entry in &item.entries {
                match entry {
                    ListEntry::Paragraph(text) => {
                        let content = self.inlines(text, false, false);
                        out.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Normal"/>"#);
                        if new_page {
                            out.push_str("<w:pageBreakBefore/>");
                            new_page = false;
                        }
                        if marker {
                            write_numbering_properties(out, id, level as u8);
                            marker = false;
                            // Явный отступ перекрывает отступ первой строки стиля Normal.
                            write!(
                                out,
                                r#"<w:ind w:left="{indent}" w:hanging="{unit}"/>"#
                            )
                            .unwrap();
                        } else {
                            write!(out, r#"<w:ind w:left="{indent}" w:firstLine="0"/>"#)
                                .unwrap();
                        }
                        write!(out, "</w:pPr>{content}</w:p>").unwrap();
                    }
                    ListEntry::List(nested) => {
                        let nested_new_page = std::mem::replace(&mut new_page, false);
                        self.list_level(out, nested, nested_new_page, level + 1);
                    }
                }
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
