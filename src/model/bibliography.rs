//! Загрузка описаний с сохранением порядка записей из YAML.

use crate::Result;
use crate::config::{read_yaml, valid_key};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use std::fmt;
use std::path::Path;

/// Схема YAML со словарём, прочитанным как упорядоченная последовательность.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BibliographyFile {
    #[serde(deserialize_with = "sources_in_order")]
    sources: Vec<(String, String)>,
}

/// Читает ключи и описания, проверяя синтаксис ключей и пригодность текста.
pub(super) fn load(path: &Path) -> Result<Vec<(String, String)>> {
    let file: BibliographyFile = read_yaml(path)?;
    for (key, description) in &file.sources {
        if !valid_key(key)
            || description.trim().is_empty()
            || description.chars().any(char::is_control)
        {
            return Err(format!(
                "{}: недопустимая запись библиографии {key:?}",
                path.display()
            )
            .into());
        }
    }
    Ok(file.sources)
}

/// Сохраняет порядок записей YAML для нумерации источников без цитат.
fn sources_in_order<'de, D>(deserializer: D) -> std::result::Result<Vec<(String, String)>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OrderedSources;
    impl<'de> Visitor<'de> for OrderedSources {
        type Value = Vec<(String, String)>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("соответствие ключей библиографическим описаниям")
        }

        fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: MapAccess<'de>,
        {
            // При обходе YAML сохраняется порядок исходного файла. Сортировка
            // по ключу изменила бы номера источников без цитат.
            let mut sources = Vec::new();
            while let Some(entry) = map.next_entry()? {
                sources.push(entry);
            }
            Ok(sources)
        }
    }
    deserializer.deserialize_map(OrderedSources)
}
