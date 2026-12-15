[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path $PSScriptRoot '..\..\target\modern'),
    [string]$Publisher = 'CN=Sirius Workspace'
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$OutDir = [IO.Path]::GetFullPath($OutDir)
$build = Join-Path $root 'target\modern-work'
$stage = Join-Path $build 'sparse'
$assets = Join-Path $stage 'Assets'
foreach ($dir in @($assets, $OutDir)) {
    [void][IO.Directory]::CreateDirectory($dir)
}

$locator = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $locator -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Missing Visual Studio x64 C++ tools.' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$old = @{}
Push-Location -LiteralPath $build
try {
    $variables = & $env:ComSpec /d /c ('call "{0}" >nul && set' -f $vcvars)
    if ($LASTEXITCODE) { throw 'Failed to load the x64 MSVC environment.' }
    foreach ($line in $variables) {
        if ($line -match '^(PATH|INCLUDE|LIB|LIBPATH|WindowsSdkVerBinPath)=(.*)$') {
            $key = $Matches[1]
            $old[$key] = [Environment]::GetEnvironmentVariable($key)
            [Environment]::SetEnvironmentVariable($key, $Matches[2])
        }
    }
    $pack = Join-Path $env:WindowsSdkVerBinPath 'x64\makeappx.exe'
    # Reuse the app's menu translations. Only these ten literal strings go into the DLL.
    $menus = @{}
    foreach ($row in [IO.File]::ReadAllLines("$root\crates\sirius-i18n\locales\menus.txt")) {
        $cols = $row.Split('|')
        $menus[$cols[0]] = $cols
    }
    $keys = @('显示全部面板','隐藏全部面板','解锁布局','锁定布局','新建分组','添加文件夹面板…','一键整理桌面','撤销上次操作','设置…','切换工作空间…')
    $labels = foreach ($key in $keys) {
        $cols = $menus[$key]
        if ($cols.Count -ne 8 -or ($cols -match '(^$|["\\])')) { throw "Invalid menu label $key" }
        '{ L"' + ($cols -join '", L"') + '" },'
    }
    [IO.File]::WriteAllLines("$build\sirius_menu_labels.inc", [string[]]$labels, [Text.Encoding]::UTF8)
    $flags = @("/I$build",'/nologo','/std:c++20','/utf-8','/DUNICODE','/D_UNICODE','/W4','/WX','/permissive-','/MT','/O2','/EHsc','/guard:cf')
    & cl.exe @flags /LD "$PSScriptRoot\menu.cpp" /Fe:SiriusMenu.dll /link "/DEF:$PSScriptRoot\menu.def" /guard:cf /CETCOMPAT advapi32.lib shlwapi.lib uuid.lib
    if ($LASTEXITCODE) { throw 'SiriusMenu compile failed.' }
    & cl.exe @flags "$PSScriptRoot\smoke.cpp" /Fe:smoke.exe /link advapi32.lib ole32.lib uuid.lib /guard:cf
    if ($LASTEXITCODE) { throw 'COM smoke test compile failed.' }
    # Never invoke the actual app from the test. Both entry points below use the
    # smoke-test EXE. The fixture intentionally includes spaces in its path.
    $fixture = Join-Path $build 'COM smoke test'
    [void][IO.Directory]::CreateDirectory($fixture)
    Copy-Item -LiteralPath '.\SiriusMenu.dll','.\smoke.exe' -Destination $fixture -Force
    Copy-Item -LiteralPath '.\smoke.exe' -Destination "$fixture\sirius-app.exe" -Force
    & "$fixture\smoke.exe"
    if ($LASTEXITCODE) { throw 'COM smoke test failed.' }

    [xml]$package = Get-Content -LiteralPath "$PSScriptRoot\AppxManifest.xml" -Raw -Encoding UTF8
    [xml]$exe = Get-Content -LiteralPath "$root\crates\sirius-app\app.manifest" -Raw -Encoding UTF8
    $package.Package.Identity.Publisher = $Publisher
    if ($exe.assembly.msix.publisher -cne $Publisher -or
        $exe.assembly.msix.packageName -cne $package.Package.Identity.Name -or
        $exe.assembly.msix.applicationId -cne $package.Package.Applications.Application.Id) {
        throw 'The embedded EXE identity and the sparse package must match.'
    }
    $class = $package.SelectSingleNode("//*[local-name()='Class']")
    $items = $package.SelectNodes("//*[local-name()='ItemType']")
    if ($items.Count -ne 1 -or $items[0].Type -cne 'DesktopBackground' -or
        $items[0].Verb.Clsid -ne $class.Id -or $class.Id -ne '181C59FB-5CE9-4F5A-BC2A-480D1F927F53') {
        throw 'Unexpected COM registration or shell menu scope.'
    }
    $package.Save((Join-Path $stage 'AppxManifest.xml'))
    Add-Type -AssemblyName System.Drawing
    $iconFile = Join-Path $root 'packaging\sirius.ico'
    foreach ($size in 44, 50, 150) {
        $name = if ($size -eq 50) { 'StoreLogo.png' } else { "Square$($size)x$($size)Logo.png" }
        $icon = [System.Drawing.Icon]::new($iconFile, $size, $size)
        $bitmap = [System.Drawing.Bitmap]::new($size,$size)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.DrawIcon($icon,[System.Drawing.Rectangle]::new(0,0,$size,$size))
            $bitmap.Save((Join-Path $assets $name), [System.Drawing.Imaging.ImageFormat]::Png)
        }
        finally {
            $graphics.Dispose()
            $bitmap.Dispose()
            $icon.Dispose()
        }
    }
    # Use an explicit mapping. No executable, DLL or stale file enters the identity package.
    $files = @('[Files]')
    foreach ($file in 'AppxManifest.xml','Assets\StoreLogo.png','Assets\Square44x44Logo.png','Assets\Square150x150Logo.png') {
        $files += ('"{0}" "{1}"' -f (Join-Path $stage $file), $file)
    }
    [IO.File]::WriteAllLines((Join-Path $build 'mapping.txt'),[string[]]$files,[Text.Encoding]::Unicode)
    # MakeAppx normally requires the externally located executable and DLL.
    # First run all SDK checks on a disposable validation package with a test EXE.
    $validation = $files + @('"smoke.exe" "sirius-app.exe"','"SiriusMenu.dll" "SiriusMenu.dll"')
    [IO.File]::WriteAllLines((Join-Path $build 'validation.txt'),[string[]]$validation,[Text.Encoding]::Unicode)
    & $pack pack /o /f validation.txt /p schema-validation-only.msix
    if ($LASTEXITCODE) { throw 'MSIX schema validation failed.' }
    & $pack pack /o /nv /f mapping.txt /p SiriusIdentity.msix
    if ($LASTEXITCODE) { throw 'Sparse package build failed.' }
    Copy-Item -LiteralPath '.\SiriusMenu.dll','.\SiriusIdentity.msix' -Destination $OutDir -Force
    Write-Output "Built SiriusMenu.dll and unsigned SiriusIdentity.msix in $OutDir"
}
finally {
    foreach ($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key, $old[$key]) }
    Pop-Location
}
