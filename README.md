# Компилятор научных документов

Компилятор на Rust собирает отчёты, статьи и диссертации из нескольких текстовых файлов
в PDF и редактируемый DOCX. Настройки страницы и стили обоих форматов задаются в
`project.yaml`. Базовые значения полей, шрифтов, интервалов и нумерации взяты из пп. 6.1–6.3
[ГОСТ 7.32-2017](https://protect.gost.ru/gost/details/7d280e43-7036-4a69-8e6e-d15867028343).

## Установка и запуск

Нужны Rust с Cargo версии 1.88 или новее, Cairo 1.16 или новее и PangoCairo. На Debian и Ubuntu
следующая команда устанавливает системные зависимости.

```bash
sudo apt install build-essential pkg-config libcairo2-dev libpango1.0-dev fonts-liberation fonts-dejavu-extra
```

```bash
cargo run -- check examples/report/project.yaml
cargo run -- build examples/report/project.yaml
cargo run -- build examples/report/project.yaml --format docx --out-dir build/word
```

`check` проверяет исходники, стили, рисунки, метки и источники.
`build` по умолчанию записывает `build/project.pdf` и `build/project.docx`.
Флаг `--format` принимает `pdf`, `docx` или `both`.
Если путь к проекту пропущен, команда ищет `project.yaml` в текущей папке.
Ошибки в исходниках содержат путь к файлу и номер строки начала блока.

## Сборка исполняемого файла

Оба скрипта собирают релиз по `Cargo.lock`, проверяют запуск с `--help` и печатают
полный путь к исполняемому файлу.

### Linux

После установки зависимостей запустите скрипт из корня репозитория.

```bash
./scripts/build-linux.sh
```

Для Linux x86-64 с GNU libc файл будет в `target/x86_64-unknown-linux-gnu/release/latex-compiler`.
Этот пример использует его для создания PDF и DOCX.

```bash
./target/x86_64-unknown-linux-gnu/release/latex-compiler build examples/report/project.yaml
```

### Windows x64

Установите [MSYS2](https://www.msys2.org/), обновите пакеты командой `pacman -Syu`
и откройте терминал **MSYS2 UCRT64**. Установите Rust, GCC, pkg-config, Cairo и Pango
из этого окружения. [Документация MSYS2 UCRT64](https://www.msys2.org/docs/environments/)

```bash
pacman -S --needed mingw-w64-ucrt-x86_64-rust mingw-w64-ucrt-x86_64-gcc \
  mingw-w64-ucrt-x86_64-pkgconf mingw-w64-ucrt-x86_64-cairo mingw-w64-ucrt-x86_64-pango
```

В PowerShell из корня репозитория выполните скрипт. Если MSYS2 установлен в другой
каталог, укажите его параметром `-Msys2Root`, например `-Msys2Root 'D:\msys64'`.

```powershell
.\scripts\build-windows.ps1
```

Результат находится в `target\x86_64-pc-windows-gnu\release\latex-compiler.exe`.
Для запуска из PowerShell добавьте каталог DLL MSYS2 в `PATH` текущего сеанса.
Если MSYS2 установлен в другом месте, используйте его путь.

```powershell
$env:Path = "C:\msys64\ucrt64\bin;$env:Path"
.\target\x86_64-pc-windows-gnu\release\latex-compiler.exe build examples/report/project.yaml
```

## Настройки проекта

Полный пример находится в [examples/report/project.yaml](examples/report/project.yaml).

```yaml
title: Отчёт об измерениях
title_page: true
page:
  format: a4
  margins_mm: { top: 20, right: 15, bottom: 20, left: 30 }
  number_pages: true
  chapters_on_new_page: true
contents: { enabled: true, depth: 3 }
styles:
  body: { font: Liberation Serif, size_pt: 14, line_spacing: 1.5 }
  math_font: DejaVu Math TeX Gyre
  headings:
    2: { size_pt: 13, bold: true }
style_files: [styles.yaml]
bibliography: references.yaml
files:
  - path: chapters/methods.tex
  - path: chapters/measurements.tex
    level: 2
```

- `files` определяет порядок сборки. `level` устанавливает уровень первого обычного
  заголовка файла. Остальные обычные заголовки сдвигаются на ту же величину.
  Пустой файл можно оставить в списке как заготовку, в том числе с заданным `level`.
  `contents.depth` задаёт глубину оглавления от 1 до 9.
- `page.format` принимает `a4`, `a3` или `letter`. `page.header` и `page.footer`
  задают текст колонтитулов. `title_page` добавляет страницу с названием
  и скрывает колонтитулы на ней. По умолчанию основной текст использует Times New Roman,
  а формулы — Cambria Math. Для близкого отображения установите выбранные гарнитуры
  на машине сборки PDF и в системе, где открывается Word.
- `styles` принимает настройки `body`, `headings`, `structural_heading`, `table`,
  `caption`, `footnote` и `bibliography`. Свойства стиля — `font`, `size_pt`,
  `line_spacing`, `first_line_mm`, `before_pt`, `after_pt`, `bold`, `italic`
  и `align`. Варианты выравнивания — `left`, `center`, `right`, `justify`.
- `style_files` перечисляет YAML-файлы с именованными стилями. Каждый такой файл
  содержит соответствие имени набору свойств. Именованный стиль наследует `body`.
  Пути в манифесте считаются от каталога `project.yaml`, а пути к рисункам —
  от каталога исходника с командой `\figure`.

## Синтаксис исходников

Пустая строка начинает новый абзац. Символ `%` начинает комментарий до конца строки.
Символ `~` вставляет неразрывный пробел.

| Назначение | Синтаксис |
| --- | --- |
| Заголовки | `\section{Методы}`, `\subsection{Данные}`, `\subsubsection{Подготовка}`, `\paragraph{Проверка}` |
| Заголовок без номера | `\section*{Примечание}` |
| Структурный раздел с новой страницы | `\structsection{Введение}` |
| Метка заголовка | `\section{Методы}\label{sec:methods}` |
| Абзац по именованному стилю | `\style{remark}{Текст примечания}` |
| Выделение текста | `\textbf{Текст}`, `\emph{Текст}`, `\textit{Текст}` |
| Формула внутри абзаца | `$x_i = \frac{a}{b}$` |
| Рисунок с подписью | `\figure{plot.png}{График измерений}{fig:plot}` |
| Сноска в абзаце | `\footnote{Текст сноски}` |
| Перекрёстная ссылка и цитата | `\ref{fig:plot}` и `\cite{source1,source2}` |
| Явный разрыв страницы | `\pagebreak` или `\newpage` на отдельной строке |

В этом примере показаны блочная формула и таблица.

```tex
\begin{equation}
  x_i = \frac{a_i}{\sqrt{b_i}}\label{eq:example}
\end{equation}

\begin{table}{Результаты измерений}{tab:results}
Параметр & Значение \\
A & 12 \\
B & 15 \\
\end{table}
```

В таблице каждая строка исходника задаёт строку таблицы, а `&` разделяет
ячейки. Первая строка становится заголовком и повторяется на следующих страницах.
Для литерального амперсанда используется `\&`. Число столбцов должно совпадать во
всех строках. Поддерживаются изображения PNG и JPEG.

### Список источников

Файл `references.yaml` содержит ключи и вручную оформленные описания.

```yaml
sources:
  gost: "ГОСТ 7.32-2017. Отчёт о научно-исследовательской работе. Структура и правила оформления."
```

Команда `\cite{gost}` вставляет номер в квадратных скобках. Компилятор нумерует
источники в порядке первого цитирования и добавляет список в конец документа.

## Обновление DOCX и границы поддержки

DOCX содержит редактируемые формулы, таблицы и сноски, а также поля оглавления,
номеров страниц, подписей и перекрёстных ссылок. В Word для пересчёта нажмите
`Ctrl+A` и `F9`. При обновлении оглавления выберите **Обновить целиком**.
До первого обновления оглавление уже содержит названия и ссылки на разделы,
а номера страниц заполняет редактор. Библиографию и её нумерацию пересчитывает
компилятор при сборке.

PDF рассчитывает переносы строк и страниц самостоятельно. DOCX передаёт редактору
те же параметры страницы и явные разрывы, а остальные переносы зависят от редактора
и установленных шрифтов.

Синтаксис покрывает перечисленные команды и базовые формулы с дробями, корнями,
индексами, степенями, греческими буквами и распространёнными операторами.
Совместимость с произвольными пакетами и макросами LaTeX пока не реализована.
Профиль задаёт базовое оформление ГОСТ, а обязательные структурные части отчёта
автор задаёт в исходниках. Титульная страница из примера содержит только название.
Полный комплект реквизитов титульного листа и формат библиографических описаний
подготавливает автор. Строка таблицы и отдельная сноска в PDF должны помещаться на страницу.

## Проверки

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Парсер и сборка ссылок находятся в `src/markup.rs`, `src/math.rs` и `src/model.rs`.
Экспортёры читают общую модель. DOCX хранится в пакете OOXML, PDF формируется
через Cairo и Pango. Для сборки документов используются библиотеки общего назначения.
