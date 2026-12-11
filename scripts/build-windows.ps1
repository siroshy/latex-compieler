#requires -Version 5.1
# Собирает релизную версию компилятора для Windows x64 через MSYS2 UCRT64.
[CmdletBinding()]
param(
    [string] $Msys2Root = 'C:\msys64'
)

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-gnu'
$targetDir = Join-Path $repository 'target'
$bin = Join-Path $Msys2Root 'ucrt64/bin'

foreach ($tool in 'cargo.exe', 'rustc.exe', 'gcc.exe', 'pkg-config.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $bin $tool) -PathType Leaf)) {
        throw "В $bin отсутствует $tool. Установите пакеты UCRT64 из README.md или укажите -Msys2Root."
    }
}
$bin = (Resolve-Path -LiteralPath $bin).ProviderPath
$cargo = Join-Path $bin 'cargo.exe'

# Cargo, pkg-config, компоновщик и DLL должны относиться к одной среде UCRT64.
$environment = @{
    PATH = "$bin$([IO.Path]::PathSeparator)$env:PATH"
    RUSTC = Join-Path $bin 'rustc.exe'
    PKG_CONFIG = Join-Path $bin 'pkg-config.exe'
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = Join-Path $bin 'gcc.exe'
}
$previous = @{}

Push-Location -LiteralPath $repository
try {
    foreach ($name in $environment.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $environment[$name], 'Process')
    }

    & $env:PKG_CONFIG --print-errors --exists 'cairo >= 1.16' cairo-pdf pangocairo
    if ($LASTEXITCODE -ne 0) {
        throw 'Установите пакеты Cairo и Pango из MSYS2 UCRT64.'
    }

    & $cargo build --locked --release --target $target --target-dir $targetDir --bin latex-compiler
    if ($LASTEXITCODE -ne 0) {
        throw "Сборка Cargo завершилась с кодом $LASTEXITCODE."
    }

    $binary = Join-Path $targetDir "$target/release/latex-compiler.exe"
    & $binary --help | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Исполняемый файл завершился с кодом $LASTEXITCODE. Проверьте DLL из MSYS2 UCRT64."
    }
    Write-Host "Собрано $binary"
}
finally {
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}
