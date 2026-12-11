#!/usr/bin/env bash
# Собирает и проверяет релизную версию компилятора для текущей системы Linux.
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

for tool in cargo rustc pkg-config; do
    if ! command -v "$tool" >/dev/null; then
        printf 'Не найдена команда %s. Установите зависимости из README.md.\n' "$tool" >&2
        exit 1
    fi
done

if ! pkg-config --print-errors --exists 'cairo >= 1.16' cairo-pdf pangocairo; then
    printf 'Установите пакеты разработки Cairo с поддержкой PDF и PangoCairo.\n' >&2
    exit 1
fi

target="$(rustc -vV | sed -n 's/^host: //p')"
if [[ "$target" != *-linux-* ]]; then
    printf 'Для сборки нужен инструментальный набор Rust для Linux.\n' >&2
    exit 1
fi

# Явная целевая платформа задаёт путь к бинарнику независимо от настроек Cargo.
target_dir="$PWD/target"
cargo build --locked --release --target "$target" --target-dir "$target_dir" --bin latex-compiler

binary="$target_dir/$target/release/latex-compiler"
"$binary" --help >/dev/null
printf 'Собрано %s\n' "$binary"
