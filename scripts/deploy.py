#!/usr/bin/env python3
"""Сборка и упаковка релиза latex-compiler для Linux, Windows и macOS.

Скрипт читает версию из файла VERSION, синхронизирует её с Cargo.toml и
Cargo.lock и собирает пакеты текущей платформы. Для сборки всех трёх платформ
используется GitHub Actions: скрипт запускает workflow deploy.yml и скачивает
готовые артефакты в dist/<version>/<platform>/.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VERSION_FILE = ROOT / "VERSION"
DIST_DIR = ROOT / "dist"
INNO_SCRIPT = ROOT / "packaging" / "windows" / "latex-compiler.iss"
APP_NAME = "latex-compiler"
PUBLISHER = "siroshy"
REPO_URL = "https://github.com/siroshy/latex-compieler"
WORKFLOW_NAME = "deploy.yml"
PLATFORMS = ("linux", "windows", "macos")

SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
)

SYSTEM_DLLS = {
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "cfgmgr32.dll",
    "comctl32.dll",
    "comdlg32.dll",
    "crypt32.dll",
    "cryptbase.dll",
    "cryptsp.dll",
    "d3d11.dll",
    "dbghelp.dll",
    "devobj.dll",
    "dnsapi.dll",
    "dwmapi.dll",
    "dxgi.dll",
    "gdi32.dll",
    "iertutil.dll",
    "imm32.dll",
    "iphlpapi.dll",
    "kernel32.dll",
    "kernelbase.dll",
    "mpr.dll",
    "msimg32.dll",
    "mswsock.dll",
    "msvcrt.dll",
    "ncrypt.dll",
    "netapi32.dll",
    "normaliz.dll",
    "ntdll.dll",
    "ntdsapi.dll",
    "ole32.dll",
    "oleacc.dll",
    "oleaut32.dll",
    "opengl32.dll",
    "powrprof.dll",
    "profapi.dll",
    "propsys.dll",
    "psapi.dll",
    "rpcrt4.dll",
    "schannel.dll",
    "sechost.dll",
    "secur32.dll",
    "setupapi.dll",
    "shcore.dll",
    "shell32.dll",
    "shlwapi.dll",
    "sspcli.dll",
    "ucrtbase.dll",
    "uiautomationcore.dll",
    "urlmon.dll",
    "user32.dll",
    "userenv.dll",
    "usp10.dll",
    "uxtheme.dll",
    "version.dll",
    "wintrust.dll",
    "winhttp.dll",
    "wininet.dll",
    "winmm.dll",
    "winspool.drv",
    "wldap32.dll",
    "ws2_32.dll",
    "wtsapi32.dll",
}


class DeployError(RuntimeError):
    """Ошибка сборки или упаковки релиза."""


def log(message: str) -> None:
    print(f"[deploy] {message}", flush=True)


def run(
    command: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    printable = " ".join(str(part) for part in command)
    log(f"$ {printable}")
    try:
        return subprocess.run(
            command,
            cwd=cwd or ROOT,
            env=env,
            check=True,
            text=True,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE if capture else None,
        )
    except FileNotFoundError as error:
        raise DeployError(f"Не найдена команда {command[0]!r}") from error
    except subprocess.CalledProcessError as error:
        details = ""
        if capture and error.stderr:
            details = f"\n{error.stderr.strip()}"
        raise DeployError(
            f"Команда завершилась с кодом {error.returncode}: {printable}{details}"
        ) from error


def git_output(args: list[str]) -> str:
    result = run(["git", *args], capture=True)
    return result.stdout.strip()


def current_host() -> str:
    if sys.platform.startswith("linux"):
        return "linux"
    if sys.platform == "win32":
        return "windows"
    if sys.platform == "darwin":
        return "macos"
    raise DeployError(f"Неподдерживаемая ОС: {sys.platform}")


def read_version() -> str:
    if not VERSION_FILE.is_file():
        raise DeployError("В корне репозитория отсутствует файл VERSION")
    version = VERSION_FILE.read_text(encoding="utf-8").strip()
    if not SEMVER_RE.fullmatch(version):
        raise DeployError(
            f"VERSION должен содержать версию semver без префикса v, получено {version!r}"
        )
    return version


def sync_version(version: str) -> None:
    """Обновляет version в Cargo.toml и Cargo.lock по файлу VERSION."""
    cargo_toml = ROOT / "Cargo.toml"
    lines = cargo_toml.read_text(encoding="utf-8").splitlines(keepends=True)
    in_package = False
    changed_toml = False
    for index, line in enumerate(lines):
        stripped = line.strip()
        if stripped == "[package]":
            in_package = True
            continue
        if in_package and stripped.startswith("["):
            in_package = False
        if in_package and re.match(r"^\s*version\s*=", line):
            newline = "\n" if line.endswith("\n") else ""
            replacement = f'version = "{version}"{newline}'
            changed_toml = replacement != line
            lines[index] = replacement
            break
    else:
        raise DeployError("В Cargo.toml не найдена секция [package] с полем version")
    if changed_toml:
        cargo_toml.write_text("".join(lines), encoding="utf-8")
        log(f"Cargo.toml: version обновлена до {version}")

    cargo_lock = ROOT / "Cargo.lock"
    lock_lines = cargo_lock.read_text(encoding="utf-8").splitlines(keepends=True)
    in_our_package = False
    changed_lock = False
    for index, line in enumerate(lock_lines):
        stripped = line.strip()
        if stripped == "[[package]]":
            in_our_package = False
        elif stripped == f'name = "{APP_NAME}"':
            in_our_package = True
        elif in_our_package and stripped.startswith("version = "):
            newline = "\n" if line.endswith("\n") else ""
            replacement = f'version = "{version}"{newline}'
            changed_lock = replacement != line
            lock_lines[index] = replacement
            break
    else:
        raise DeployError(f"В Cargo.lock не найден пакет {APP_NAME}")
    if changed_lock:
        cargo_lock.write_text("".join(lock_lines), encoding="utf-8")
        log(f"Cargo.lock: version обновлена до {version}")


def cargo_manifest_version() -> str:
    lines = (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines()
    in_package = False
    for line in lines:
        stripped = line.strip()
        if stripped == "[package]":
            in_package = True
            continue
        if in_package and stripped.startswith("["):
            in_package = False
        if in_package:
            match = re.match(r'^\s*version\s*=\s*"([^"]+)"', line)
            if match:
                return match.group(1)
    raise DeployError("В Cargo.toml не найдена секция [package] с полем version")


def cargo_lock_version() -> str:
    lines = (ROOT / "Cargo.lock").read_text(encoding="utf-8").splitlines()
    in_our_package = False
    for line in lines:
        stripped = line.strip()
        if stripped == "[[package]]":
            in_our_package = False
        elif stripped == f'name = "{APP_NAME}"':
            in_our_package = True
        elif in_our_package:
            match = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    raise DeployError(f"В Cargo.lock не найден пакет {APP_NAME}")


def check_version_synced(version: str) -> None:
    """Проверяет, что Cargo.toml и Cargo.lock уже содержат версию из VERSION."""
    manifest = cargo_manifest_version()
    lock = cargo_lock_version()
    if manifest != version or lock != version:
        raise DeployError(
            f"Версия в VERSION ({version}) не совпадает с Cargo.toml ({manifest}) "
            f"и Cargo.lock ({lock}). Обновите version или запустите "
            "scripts/deploy.py локально для синхронизации."
        )


def numeric_version(version: str) -> str:
    parts = version.split("-", 1)[0].split("+", 1)[0].split(".")
    numbers = [int(part) for part in parts]
    while len(numbers) < 4:
        numbers.append(0)
    return ".".join(str(number) for number in numbers[:4])


def rust_host() -> str:
    result = run(["rustc", "-vV"], capture=True)
    for line in result.stdout.splitlines():
        if line.startswith("host: "):
            return line[6:].strip()
    raise DeployError("Не удалось определить host-платформу rustc")


def host_arch(host: str) -> str:
    machine = host.split("-", 1)[0]
    if machine in ("x86_64", "amd64"):
        return "x86_64"
    if machine in ("aarch64", "arm64"):
        return "aarch64"
    return machine


def macos_arch() -> str:
    machine = rust_host().split("-", 1)[0]
    if machine in ("x86_64", "amd64"):
        return "x86_64"
    if machine in ("aarch64", "arm64"):
        return "arm64"
    return machine


def deb_arch(host: str) -> str:
    architecture = host_arch(host)
    mapping = {
        "x86_64": "amd64",
        "aarch64": "arm64",
        "armv7l": "armhf",
        "i686": "i386",
    }
    return mapping.get(architecture, architecture)


def ensure_tool(name: str) -> None:
    if shutil.which(name) is None:
        raise DeployError(f"Не найдена команда {name}. Установите зависимости из README.md.")


def copy_docs(destination: Path) -> None:
    """Копирует лицензию, README, версию и примеры в каталог пакета."""
    destination.mkdir(parents=True, exist_ok=True)
    for name in ("LICENSE", "README.md", "VERSION"):
        shutil.copy2(ROOT / name, destination / name)
    examples = ROOT / "examples"
    if examples.is_dir():
        shutil.copytree(
            examples,
            destination / "examples",
            ignore=shutil.ignore_patterns("build", "*.tmp", "*.tmp.*"),
        )


def copy_templates(destination: Path) -> None:
    """Копирует встроенные шаблоны проектов в каталог пакета."""
    source = ROOT / "templates"
    if not source.is_dir():
        raise DeployError("В корне репозитория отсутствует каталог templates")
    destination.mkdir(parents=True, exist_ok=True)
    shutil.copytree(
        source,
        destination / "templates",
        ignore=shutil.ignore_patterns("*.tmp", "*.tmp.*", "__pycache__"),
    )


def reset_output(out_dir: Path) -> None:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)


def write_checksums(out_dir: Path) -> None:
    lines = []
    for path in sorted(out_dir.rglob("*")):
        if not path.is_file() or path.name == "SHA256SUMS":
            continue
        if "stage" in path.relative_to(out_dir).parts:
            continue
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {path.relative_to(out_dir).as_posix()}")
    (out_dir / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")


def add_to_tar(tar: tarfile.TarFile, source: Path, arcname: str) -> None:
    tar.add(source, arcname=arcname, recursive=False)
    if source.is_dir():
        for child in sorted(source.iterdir()):
            add_to_tar(tar, child, f"{arcname}/{child.name}")


def build_zip(zip_path: Path, root_name: str, source: Path) -> None:
    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(source.rglob("*")):
            relative = path.relative_to(source)
            arcname = f"{root_name}/{relative.as_posix()}"
            if path.is_dir():
                archive.writestr(arcname + "/", b"")
                continue
            info = zipfile.ZipInfo.from_file(path, arcname)
            info.compress_type = zipfile.ZIP_DEFLATED
            if os.name != "nt":
                info.external_attr = (stat.S_IMODE(path.stat().st_mode) << 16) | 0o600
            with path.open("rb") as source_file:
                archive.writestr(info, source_file.read())


def verify_binary(binary: Path, version: str, env: dict[str, str] | None = None) -> None:
    result = run([str(binary), "--version"], env=env, capture=True)
    output = result.stdout.strip()
    if output != f"{APP_NAME} {version}":
        raise DeployError(
            f"Бинарник сообщил версию {output!r}, ожидалась {f'{APP_NAME} {version}'!r}"
        )


def build_linux(version: str) -> Path:
    if sys.platform != "linux":
        raise DeployError("Платформа linux собирается только на Linux")
    for tool in ("cargo", "rustc", "pkg-config"):
        ensure_tool(tool)
    host = rust_host()
    if "-linux-" not in host:
        raise DeployError(f"Для сборки Linux нужен Linux-таргет rustc, получен {host}")
    run(["bash", str(ROOT / "scripts" / "build-linux.sh")])
    binary = ROOT / "target" / host / "release" / APP_NAME
    if not binary.is_file():
        raise DeployError(f"После сборки не найден бинарник {binary}")
    verify_binary(binary, version)

    out_dir = DIST_DIR / version / "linux"
    reset_output(out_dir)
    architecture = host_arch(host)
    with tempfile.TemporaryDirectory(prefix="latex-compiler-linux-") as temp:
        temp_dir = Path(temp)
        root_name = f"{APP_NAME}-{version}-linux-{architecture}"
        archive_root = temp_dir / root_name
        archive_root.mkdir()
        shutil.copy2(binary, archive_root / APP_NAME)
        (archive_root / APP_NAME).chmod(0o755)
        copy_docs(archive_root)
        copy_templates(archive_root)
        archive_path = out_dir / f"{root_name}.tar.gz"
        with tarfile.open(archive_path, "w:gz") as archive:
            add_to_tar(archive, archive_root, root_name)

        package_root = temp_dir / "deb"
        package_root.mkdir()
        deb_arch_name = deb_arch(host)
        binary_dir = package_root / "usr" / "bin"
        binary_dir.mkdir(parents=True)
        shutil.copy2(binary, binary_dir / APP_NAME)
        (binary_dir / APP_NAME).chmod(0o755)
        doc_dir = package_root / "usr" / "share" / "doc" / APP_NAME
        copy_docs(doc_dir)
        copy_templates(package_root / "usr" / "share" / APP_NAME)
        control_dir = package_root / "DEBIAN"
        control_dir.mkdir()
        installed_size = sum(
            path.stat().st_size for path in package_root.rglob("*") if path.is_file()
        ) // 1024
        control = (
            f"Package: {APP_NAME}\n"
            f"Version: {version}\n"
            "Section: tex\n"
            "Priority: optional\n"
            f"Architecture: {deb_arch_name}\n"
            f"Maintainer: {PUBLISHER} <{PUBLISHER}@users.noreply.github.com>\n"
            f"Installed-Size: {installed_size}\n"
            "Depends: libc6, libcairo2 (>= 1.16), libpango-1.0-0, libpangocairo-1.0-0\n"
            "Recommends: fonts-liberation, fonts-dejavu-core\n"
            f"Homepage: {REPO_URL}\n"
            "Description: компилятор научных документов в PDF и DOCX\n"
            " Собирает отчёты, статьи и диссертации из project.yaml и исходников\n"
            " в PDF и редактируемый DOCX с оформлением по ГОСТ 7.32-2017.\n"
        )
        (control_dir / "control").write_text(control, encoding="utf-8")
        (control_dir / "control").chmod(0o644)
        deb_path = out_dir / f"{APP_NAME}_{version}_{deb_arch_name}.deb"
        ensure_tool("dpkg-deb")
        run(
            [
                "dpkg-deb",
                "--root-owner-group",
                "--build",
                str(package_root),
                str(deb_path),
            ]
        )
    write_checksums(out_dir)
    return out_dir


def find_iscc() -> Path:
    candidates = []
    for name in ("ISCC.exe", "iscc", "iscc.exe"):
        found = shutil.which(name)
        if found:
            candidates.append(Path(found))
    for env_name in ("INNO_SETUP_HOME", "INNO_SETUP_DIR"):
        value = os.environ.get(env_name)
        if value:
            candidates.append(Path(value) / "ISCC.exe")
    for env_name in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"):
        value = os.environ.get(env_name)
        if value:
            base = Path(value)
            candidates.extend(
                [
                    base / "Inno Setup 6" / "ISCC.exe",
                    base / "Programs" / "Inno Setup 6" / "ISCC.exe",
                ]
            )
    candidates.append(Path(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"))
    candidates.append(Path(r"C:\Program Files\Inno Setup 6\ISCC.exe"))
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise DeployError(
        "Не найден ISCC.exe из Inno Setup 6. Установите Inno Setup 6 или "
        "задайте переменную INNO_SETUP_HOME."
    )


def find_objdump(msys2_root: Path) -> Path:
    candidates = [
        msys2_root / "ucrt64" / "bin" / "objdump.exe",
        msys2_root / "ucrt64" / "bin" / "x86_64-w64-mingw32-objdump.exe",
        msys2_root / "usr" / "bin" / "objdump.exe",
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    for candidate in (msys2_root / "ucrt64" / "bin").glob("*objdump*.exe"):
        return candidate
    raise DeployError(f"В {msys2_root / 'ucrt64' / 'bin'} не найден objdump.exe")


def pe_imports(path: Path, objdump: Path) -> list[str]:
    result = run([str(objdump), "-p", str(path)], capture=True)
    imports = []
    for match in re.finditer(r"^\s*DLL Name:\s*(\S+)\s*$", result.stdout, re.MULTILINE):
        name = match.group(1)
        if name not in imports:
            imports.append(name)
    return imports


def is_system_dll(name: str) -> bool:
    lowered = name.lower()
    return (
        lowered in SYSTEM_DLLS
        or lowered.startswith("api-ms-win-")
        or lowered.startswith("ext-ms-win-")
    )


def collect_windows_dlls(
    binary: Path, stage: Path, msys2_root: Path
) -> list[Path]:
    """Рекурсивно копирует несистемные DLL из MSYS2 UCRT64 рядом с exe."""
    bin_dir = msys2_root / "ucrt64" / "bin"
    available = {path.name.lower(): path for path in bin_dir.glob("*.dll")}
    system_root = Path(os.environ.get("SystemRoot", r"C:\Windows"))
    system32 = system_root / "System32"
    objdump = find_objdump(msys2_root)
    copied: dict[str, Path] = {}
    queue = [binary]
    while queue:
        source = queue.pop(0)
        for dll_name in pe_imports(source, objdump):
            lowered = dll_name.lower()
            if is_system_dll(lowered) or lowered in copied:
                continue
            candidate = available.get(lowered)
            if candidate is None:
                # Некоторые системные DLL (например, bcryptprimitives.dll)
                # отсутствуют в статическом списке, но поставляются Windows.
                if (system32 / dll_name).is_file():
                    continue
                raise DeployError(
                    f"Не найдена зависимость {dll_name} для {source.name} в {bin_dir}"
                )
            destination = stage / candidate.name
            shutil.copy2(candidate, destination)
            copied[lowered] = destination
            queue.append(destination)
    return sorted(copied.values())


def sign_windows(path: Path) -> None:
    """Подписывает файл Authenticode, если заданы переменные сертификата."""
    certificate = os.environ.get("WINDOWS_SIGN_CERTIFICATE", "").strip()
    if not certificate:
        return
    password = os.environ.get("WINDOWS_CERTIFICATE_PASSWORD", "")
    signtool = os.environ.get("SIGNTOOL") or shutil.which("signtool.exe")
    if not signtool and os.name == "nt":
        signtool = shutil.which("signtool")
    if not signtool or not Path(signtool).is_file():
        raise DeployError(
            "Задан WINDOWS_SIGN_CERTIFICATE, но не найден signtool.exe. "
            "Установите Windows SDK или задайте переменную SIGNTOOL."
        )
    command = [
        signtool,
        "sign",
        "/fd",
        "SHA256",
        "/tr",
        "http://timestamp.digicert.com",
        "/td",
        "SHA256",
        "/f",
        certificate,
    ]
    if password:
        command.extend(["/p", password])
    command.append(str(path))
    log(f"Подпись Windows: {path.name}")
    run(command)


def notary_credentials() -> tuple[str, str, str] | None:
    apple_id = os.environ.get("MACOS_NOTARY_APPLE_ID", "").strip()
    team_id = os.environ.get("MACOS_NOTARY_TEAM_ID", "").strip()
    password = os.environ.get("MACOS_NOTARY_PASSWORD", "")
    if not any((apple_id, team_id, password)):
        return None
    if not all((apple_id, team_id, password)):
        raise DeployError(
            "Для нотаризации macOS задайте MACOS_NOTARY_APPLE_ID, "
            "MACOS_NOTARY_TEAM_ID и MACOS_NOTARY_PASSWORD."
        )
    return apple_id, team_id, password


def notarize_macos(path: Path, *, staple: bool = True) -> bool:
    credentials = notary_credentials()
    if credentials is None:
        return False
    apple_id, team_id, password = credentials
    xcrun = shutil.which("xcrun")
    if xcrun is None:
        raise DeployError("Для нотаризации macOS не найдена команда xcrun")
    run(
        [
            xcrun,
            "notarytool",
            "submit",
            str(path),
            "--apple-id",
            apple_id,
            "--team-id",
            team_id,
            "--password",
            password,
            "--wait",
        ]
    )
    if staple:
        run([xcrun, "stapler", "staple", str(path)])
    return True


def build_windows(version: str, msys2_root: Path) -> Path:
    if sys.platform != "win32":
        raise DeployError("Платформа windows собирается только на Windows")
    if not (msys2_root / "ucrt64" / "bin" / "cargo.exe").is_file():
        raise DeployError(
            f"В {msys2_root / 'ucrt64' / 'bin'} нет cargo.exe. Укажите MSYS2_ROOT "
            "или параметр --msys2-root."
        )
    powershell = shutil.which("powershell") or shutil.which("pwsh")
    if powershell is None:
        raise DeployError("Не найдена PowerShell для запуска build-windows.ps1")
    run(
        [
            powershell,
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            str(ROOT / "scripts" / "build-windows.ps1"),
            "-Msys2Root",
            str(msys2_root),
        ]
    )
    binary = (
        ROOT
        / "target"
        / "x86_64-pc-windows-gnu"
        / "release"
        / "latex-compiler.exe"
    )
    if not binary.is_file():
        raise DeployError(f"После сборки не найден файл {binary}")
    env = os.environ.copy()
    env["PATH"] = f"{msys2_root / 'ucrt64' / 'bin'}{os.pathsep}{env.get('PATH', '')}"
    verify_binary(binary, version, env=env)

    out_dir = DIST_DIR / version / "windows"
    reset_output(out_dir)
    with tempfile.TemporaryDirectory(prefix="latex-compiler-windows-") as temp:
        stage = Path(temp) / "stage"
        stage.mkdir()
        shutil.copy2(binary, stage / "latex-compiler.exe")
        sign_windows(stage / "latex-compiler.exe")
        dlls = collect_windows_dlls(binary, stage, msys2_root)
        log(f"Скопировано DLL зависимостей: {len(dlls)}")
        copy_docs(stage)
        copy_templates(stage)
        portable_root_name = f"{APP_NAME}-{version}-windows-x64"
        portable_zip = out_dir / f"{portable_root_name}.zip"
        build_zip(portable_zip, portable_root_name, stage)

        iscc = find_iscc()
        base_name = f"{APP_NAME}-{version}-windows-x64-setup"
        run(
            [
                str(iscc),
                f"/DAppVersion={version}",
                f"/DVersionInfoVersion={numeric_version(version)}",
                f"/DSourceDir={stage}",
                f"/DOutputDir={out_dir}",
                f"/DOutputBaseName={base_name}",
                f"/DAppPublisher={PUBLISHER}",
                f"/DAppURL={REPO_URL}",
                str(INNO_SCRIPT),
            ]
        )
        installer = out_dir / f"{base_name}.exe"
        if not installer.is_file():
            raise DeployError(f"Inno Setup не создал установщик {installer}")
        sign_windows(installer)
    write_checksums(out_dir)
    return out_dir


def build_macos(version: str) -> Path:
    if sys.platform != "darwin":
        raise DeployError("Платформа macos собирается только на macOS")
    for tool in ("cargo", "rustc", "pkg-config", "hdiutil"):
        ensure_tool(tool)
    env = os.environ.copy()
    brew = shutil.which("brew")
    if brew:
        try:
            prefix = run([brew, "--prefix"], capture=True).stdout.strip()
            pkg_paths = [f"{prefix}/lib/pkgconfig", f"{prefix}/share/pkgconfig"]
            existing = env.get("PKG_CONFIG_PATH")
            if existing:
                pkg_paths.append(existing)
            env["PKG_CONFIG_PATH"] = os.pathsep.join(pkg_paths)
        except DeployError:
            pass
    result = subprocess.run(
        [
            "pkg-config",
            "--print-errors",
            "--exists",
            "cairo >= 1.16",
            "cairo-pdf",
            "pangocairo",
        ],
        env=env,
    )
    if result.returncode != 0:
        raise DeployError(
            "Установите Cairo и Pango: brew install cairo pango pkg-config"
        )
    host = rust_host()
    run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "--target",
            host,
            "--bin",
            APP_NAME,
        ],
        env=env,
    )
    binary = ROOT / "target" / host / "release" / APP_NAME
    if not binary.is_file():
        raise DeployError(f"После сборки не найден бинарник {binary}")
    verify_binary(binary, version, env=env)

    out_dir = DIST_DIR / version / "macos"
    reset_output(out_dir)
    architecture = macos_arch()
    app = out_dir / f"{APP_NAME}.app"
    contents = app / "Contents"
    macos_dir = contents / "MacOS"
    resources = contents / "Resources"
    macos_dir.mkdir(parents=True)
    resources.mkdir(parents=True)
    shutil.copy2(binary, macos_dir / APP_NAME)
    (macos_dir / APP_NAME).chmod(0o755)
    copy_docs(resources)
    copy_templates(resources)
    plist = {
        "CFBundleName": APP_NAME,
        "CFBundleDisplayName": APP_NAME,
        "CFBundleIdentifier": "com.siroshy.latex-compiler",
        "CFBundleExecutable": APP_NAME,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": "11.0",
    }
    with (contents / "Info.plist").open("wb") as plist_file:
        plistlib.dump(plist, plist_file)

    identity = os.environ.get("MACOS_SIGN_IDENTITY", "").strip()
    codesign = shutil.which("codesign")
    if identity:
        if codesign is None:
            raise DeployError("Задан MACOS_SIGN_IDENTITY, но не найдена команда codesign")
        run(
            [
                codesign,
                "--force",
                "--deep",
                "--options",
                "runtime",
                "--timestamp",
                "--sign",
                identity,
                str(app),
            ]
        )
    elif codesign:
        run([codesign, "--force", "--deep", "--sign", "-", str(app)])

    ditto = shutil.which("ditto")
    has_notary = notary_credentials() is not None
    if has_notary:
        if ditto is None:
            raise DeployError("Для нотаризации macOS не найдена команда ditto")
        with tempfile.TemporaryDirectory(prefix="latex-compiler-notary-") as temp:
            notary_zip = Path(temp) / "latex-compiler.zip"
            run(
                [
                    ditto,
                    "-c",
                    "-k",
                    "--sequesterRsrc",
                    "--keepParent",
                    str(app),
                    str(notary_zip),
                ]
            )
            if not notarize_macos(notary_zip, staple=False):
                raise DeployError("Не удалось запустить нотаризацию приложения macOS")
        xcrun = shutil.which("xcrun")
        if xcrun is None:
            raise DeployError("Для staple приложения macOS не найдена команда xcrun")
        run([xcrun, "stapler", "staple", str(app)])

    zip_path = out_dir / f"{APP_NAME}-{version}-macos-{architecture}.zip"
    if ditto:
        run(
            [
                ditto,
                "-c",
                "-k",
                "--sequesterRsrc",
                "--keepParent",
                str(app),
                str(zip_path),
            ]
        )
    else:
        build_zip(zip_path, f"{APP_NAME}.app", app)

    with tempfile.TemporaryDirectory(prefix="latex-compiler-dmg-") as temp:
        dmg_root = Path(temp)
        shutil.copytree(app, dmg_root / f"{APP_NAME}.app", symlinks=True)
        (dmg_root / "Applications").symlink_to("/Applications")
        dmg_path = out_dir / f"{APP_NAME}-{version}-macos-{architecture}.dmg"
        run(
            [
                "hdiutil",
                "create",
                "-volname",
                f"{APP_NAME} {version}",
                "-srcfolder",
                str(dmg_root),
                "-ov",
                "-format",
                "UDZO",
                str(dmg_path),
            ]
        )
        if has_notary:
            notarize_macos(dmg_path)
    write_checksums(out_dir)
    return out_dir


def remote_slug() -> str:
    url = git_output(["remote", "get-url", "origin"])
    patterns = [
        r"^git@github\.com:(?P<slug>.+?)(?:\.git)?$",
        r"^https?://github\.com/(?P<slug>.+?)(?:\.git)?$",
        r"^ssh://git@github\.com/(?P<slug>.+?)(?:\.git)?$",
    ]
    for pattern in patterns:
        match = re.match(pattern, url)
        if match:
            return match.group("slug")
    raise DeployError(f"Не удалось определить GitHub-репозиторий из origin {url!r}")


def deploy_via_github(version: str) -> Path:
    """Запускает workflow deploy.yml и скачивает артефакты всех платформ."""
    if shutil.which("gh") is None:
        raise DeployError(
            "Для --platform all нужен GitHub CLI (gh). Установите gh или "
            "собирайте платформы по отдельности на их ОС."
        )
    branch = git_output(["rev-parse", "--abbrev-ref", "HEAD"])
    if branch == "HEAD":
        raise DeployError("Нельзя запустить deploy из detached HEAD")
    status = git_output(["status", "--porcelain"])
    if status:
        raise DeployError(
            "Рабочее дерево изменено. Закоммитьте и отправьте изменения в origin "
            "перед запуском сборки через GitHub Actions."
        )
    head = git_output(["rev-parse", "HEAD"])
    remote = git_output(["ls-remote", "origin", f"refs/heads/{branch}"])
    if not remote or remote.split()[0] != head:
        raise DeployError(
            f"Локальная ветка {branch} не совпадает с origin/{branch}. "
            "Отправьте изменения перед запуском deploy."
        )
    slug = remote_slug()
    started = time.time()
    run(
        [
            "gh",
            "workflow",
            "run",
            WORKFLOW_NAME,
            "--repo",
            slug,
            "--ref",
            branch,
            "-f",
            f"version={version}",
        ]
    )
    run_id = None
    for _ in range(30):
        result = run(
            [
                "gh",
                "run",
                "list",
                "--repo",
                slug,
                "--workflow",
                WORKFLOW_NAME,
                "--branch",
                branch,
                "--event",
                "workflow_dispatch",
                "--limit",
                "10",
                "--json",
                "databaseId,headSha,createdAt,status",
            ],
            capture=True,
        )
        runs = json.loads(result.stdout)
        for item in runs:
            if item.get("headSha") != head:
                continue
            created = item.get("createdAt", "")
            match = re.match(r"(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})", created)
            if not match:
                continue
            stamp = time.mktime(time.strptime(match.group(1), "%Y-%m-%dT%H:%M:%S"))
            if stamp >= started - 10:
                run_id = item["databaseId"]
                break
        if run_id is not None:
            break
        time.sleep(2)
    if run_id is None:
        raise DeployError("Не удалось найти запущенный workflow deploy.yml")
    log(f"Ожидание workflow run {run_id}...")
    run(["gh", "run", "watch", str(run_id), "--repo", slug, "--exit-status"])
    with tempfile.TemporaryDirectory(prefix="latex-compiler-download-") as temp:
        download_dir = Path(temp)
        run(
            [
                "gh",
                "run",
                "download",
                str(run_id),
                "--repo",
                slug,
                "--dir",
                str(download_dir),
            ]
        )
        for platform in PLATFORMS:
            artifact = download_dir / f"release-{platform}"
            if not artifact.is_dir():
                raise DeployError(f"В артефактах workflow нет {artifact.name}")
            target = DIST_DIR / version / platform
            reset_output(target)
            for child in artifact.iterdir():
                destination = target / child.name
                if child.is_dir():
                    shutil.copytree(child, destination)
                else:
                    shutil.copy2(child, destination)
    log(f"Артефакты всех платформ: {DIST_DIR / version}")
    return DIST_DIR / version


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(
            "Собирает релиз latex-compiler. Отдельная платформа собирается "
            "локально на своей ОС, а --platform all запускает GitHub Actions "
            "для Windows, macOS и Linux и скачивает артефакты."
        )
    )
    parser.add_argument(
        "--platform",
        choices=("all", *PLATFORMS),
        default="all",
        help="платформа для сборки (по умолчанию all через GitHub Actions)",
    )
    parser.add_argument(
        "--version",
        dest="expected_version",
        help="проверить, что содержимое VERSION совпадает с указанной версией",
    )
    parser.add_argument(
        "--msys2-root",
        default=os.environ.get("MSYS2_ROOT", r"C:\msys64"),
        help=r"каталог MSYS2 для сборки Windows (по умолчанию C:\msys64)",
    )
    parser.add_argument(
        "--check-version",
        action="store_true",
        help="не изменять Cargo.toml и Cargo.lock, а завершаться ошибкой при расхождении",
    )
    parser.add_argument(
        "--check-version-only",
        action="store_true",
        help="только проверить согласованность версии и завершить работу",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        version = read_version()
        if args.expected_version and args.expected_version != version:
            raise DeployError(
                f"VERSION содержит {version!r}, а ожидалась версия "
                f"{args.expected_version!r}"
            )
        if args.check_version_only:
            check_version_synced(version)
            log(f"Версия {version} согласована с Cargo.toml и Cargo.lock")
            return 0
        if args.check_version:
            check_version_synced(version)
        else:
            sync_version(version)
        if args.platform == "all":
            deploy_via_github(version)
            return 0
        host = current_host()
        if args.platform != host:
            raise DeployError(
                f"Платформа {args.platform} собирается на {args.platform}, "
                f"а текущая ОС — {host}. Для сборки всех трёх платформ "
                "используйте --platform all (GitHub Actions)."
            )
        if args.platform == "linux":
            output = build_linux(version)
        elif args.platform == "windows":
            output = build_windows(version, Path(args.msys2_root))
        else:
            output = build_macos(version)
        log(f"Релиз {version} для {args.platform}: {output}")
        return 0
    except DeployError as error:
        print(f"Ошибка: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
