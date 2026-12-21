; Установщик latex-compiler для Windows x64.
;
; Обычно скрипт запускается через scripts/deploy.py: он подготавливает
; каталог с exe, DLL из MSYS2 UCRT64, лицензией, README и примерами
; и передаёт пути через директивы /D. При ручном запуске ISCC значения
; ниже можно переопределить теми же директивами.
;
; По умолчанию установка идёт для текущего пользователя без прав
; администратора (в %LOCALAPPDATA%\Programs и HKCU\Environment). В диалоге
; или ключами /ALLUSERS и /CURRENTUSER можно выбрать установку для всех
; пользователей с повышением прав.

#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif

#ifndef VersionInfoVersion
  #define VersionInfoVersion "0.2.0.0"
#endif

#ifndef SourceDir
  #define SourceDir "..\..\dist\0.1.0\windows\stage"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\dist\0.1.0\windows"
#endif

#ifndef OutputBaseName
  #define OutputBaseName "latex-compiler-" + AppVersion + "-windows-x64-setup"
#endif

#ifndef AppPublisher
  #define AppPublisher "siroshy"
#endif

#ifndef AppURL
  #define AppURL "https://github.com/siroshy/latex-compieler"
#endif

[Setup]
AppId={{B7C6E2D1-4F3A-4D8B-9E2C-7A1B5D6F8C90}
AppName=latex-compiler
AppVersion={#AppVersion}
AppVerName=latex-compiler {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}
VersionInfoVersion={#VersionInfoVersion}
VersionInfoProductVersion={#VersionInfoVersion}
VersionInfoDescription=Компилятор научных документов в PDF и DOCX
DefaultDirName={autopf}\latex-compiler
DefaultGroupName=latex-compiler
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
LicenseFile={#SourceDir}\LICENSE
UninstallDisplayName=latex-compiler
UninstallDisplayIcon={app}\latex-compiler.exe
ChangesEnvironment=yes

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; Шаблоны проектов устанавливаются в пользовательский каталог данных, чтобы
; пользователь мог добавлять и изменять собственные шаблоны.
Source: "{#SourceDir}\templates\*"; DestDir: "{localappdata}\latex-compiler\templates"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\latex-compiler"; Filename: "{app}\latex-compiler.exe"
Name: "{group}\Удалить latex-compiler"; Filename: "{uninstallexe}"

[Registry]
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: IsAdminInstallMode and NeedsAddPath(ExpandConstant('{app}'))
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: (not IsAdminInstallMode) and NeedsAddPath(ExpandConstant('{app}'))

[Code]
function QueryPath(var Value: string): Boolean;
begin
  if IsAdminInstallMode then
    Result := RegQueryStringValue(
      HKEY_LOCAL_MACHINE,
      'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
      'Path', Value)
  else
    Result := RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Value);
end;

procedure WritePath(const Value: string);
begin
  if IsAdminInstallMode then
    RegWriteExpandStringValue(
      HKEY_LOCAL_MACHINE,
      'SYSTEM\CurrentControlSet\Control\Session Manager\Environment',
      'Path', Value)
  else
    RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Value);
end;

function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not QueryPath(OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + ExpandConstant('{app}') + ';', ';' + OrigPath + ';') = 0;
end;

procedure RemoveFromPath();
var
  OrigPath, NewPath, AppDir, Rest, Segment: string;
  P: Integer;
begin
  AppDir := ExpandConstant('{app}');
  if not QueryPath(OrigPath) then
    exit;
  NewPath := '';
  Rest := OrigPath;
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P = 0 then
    begin
      Segment := Rest;
      Rest := '';
    end
    else
    begin
      Segment := Copy(Rest, 1, P - 1);
      Delete(Rest, 1, P);
    end;
    if (Segment <> '') and (Lowercase(Segment) <> Lowercase(AppDir)) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Segment;
    end;
  end;
  if NewPath <> OrigPath then
    WritePath(NewPath);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath();
end;
