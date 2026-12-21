//! Выравнивание маркеров и перенос текста пунктов списка в PDF.

use super::{Layout, Text};
use crate::Result;
use crate::config::{Align, LIST_INDENT_MM, Style, pt};
use crate::markup::{BULLET, List, ListEntry, ListKind};

impl Layout<'_> {
    /// Измеряет маркеры и размещает текст списка с отступами по уровням.
    ///
    /// Явная метка заменяет маркер пункта и не продвигает счётчик. Маркер
    /// рисуется при первом абзаце пункта, а остальные абзацы и вложенные
    /// списки сохраняют отступ текущего уровня. Слишком широкая метка
    /// приводит к ошибке вёрстки.
    pub(super) fn list(&mut self, list: &List) -> Result<()> {
        self.list_level(list)
    }

    /// Размещает один уровень списка в текущей области вёрстки.
    ///
    /// Вложенный список сдвигает левую границу на отступ текста родительского
    /// пункта, поэтому каждый уровень визуально отличается и сохраняет свою
    /// нумерацию. Границы области восстанавливаются и при ошибке вложенного
    /// списка, чтобы диагностика относилась к корректной странице.
    fn list_level(&mut self, list: &List) -> Result<()> {
        let style = Style {
            first_line_mm: 0.0,
            ..self.text.document.styles.body.clone()
        };
        let marker_style = Style {
            align: Align::Left,
            ..style.clone()
        };
        let mut number = 0;
        let mut indent = pt(LIST_INDENT_MM);
        let mut markers = Vec::with_capacity(list.items.len());

        // Измеряем маркеры до вёрстки текста, чтобы многострочные
        // пункты и пункты с длинной меткой начинались на одной вертикали.
        for item in &list.items {
            let label = match (item.label.as_deref(), list.kind) {
                (Some(label), _) => label.to_owned(),
                (None, ListKind::Itemize) => BULLET.to_owned(),
                (None, ListKind::Enumerate) => {
                    number += 1;
                    format!("{number}.")
                }
            };
            let marker = self
                .text
                .layout(Text::plain(&label), &marker_style, self.width)?;
            if marker.lines.len() != 1 {
                return Err("метка пункта списка не помещается на строке".into());
            }
            let line = marker.lines.into_iter().next().expect("одна строка метки");
            indent = indent.max(line.right_edge() + style.size_pt * 0.4);
            markers.push(line);
        }
        let width = self.width - indent;
        if width < style.size_pt {
            return Err("после метки пункта списка недостаточно места для текста".into());
        }

        for (item, marker) in list.items.iter().zip(markers) {
            let mut marker = Some(marker);
            for entry in &item.entries {
                match entry {
                    ListEntry::Paragraph(nodes) => {
                        let mut text = Text::default();
                        self.text.inline(&mut text, nodes, &style, width);
                        let paragraph = self.text.layout(text, &style, width)?;
                        self.place_paragraph(paragraph, None, 0.0, indent, marker.take())?;
                    }
                    ListEntry::List(nested) => {
                        let old_left = self.left;
                        let old_width = self.width;
                        self.left += indent;
                        self.width -= indent;
                        let result = self.list_level(nested);
                        self.left = old_left;
                        self.width = old_width;
                        result?;
                    }
                }
            }
        }
        Ok(())
    }
}
