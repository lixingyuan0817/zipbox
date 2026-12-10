@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1

set "ZIPBOX_OUTPUT=%CD%\target\packages"
set "ZIPBOX_STAGE=%ZIPBOX_OUTPUT%\.zipbox-%RANDOM%-%RANDOM%-%RANDOM%"
set "ZIPBOX_PAYLOAD=%ZIPBOX_STAGE%\payload"
mkdir "%ZIPBOX_STAGE%" || goto :setup_failed
mkdir "%ZIPBOX_PAYLOAD%" || goto :failed

cargo build --release --locked --bin zipbox --message-format=json-render-diagnostics > "%ZIPBOX_STAGE%\cargo.jsonl" || goto :failed

powershell.exe -NoProfile -NonInteractive -Command ^
    "$ErrorActionPreference = 'Stop';" ^
    "$messages = Join-Path $env:ZIPBOX_STAGE 'cargo.jsonl';" ^
    "$artifact = Get-Content -LiteralPath $messages -Encoding UTF8 |" ^
    "    Where-Object { $_.StartsWith('{') } | ForEach-Object { ConvertFrom-Json -InputObject $_ } |" ^
    "    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'zipbox' -and $_.executable } | Select-Object -First 1;" ^
    "if (-not $artifact -or [IO.Path]::GetFileName($artifact.executable) -ne 'zipbox.exe') { throw 'Cargo did not report zipbox.exe.' };" ^
    "Copy-Item -LiteralPath $artifact.executable -Destination (Join-Path $env:ZIPBOX_PAYLOAD 'zipbox.exe');" ^
    "Copy-Item -LiteralPath @('LICENSE', 'README.md') -Destination $env:ZIPBOX_PAYLOAD;" ^
    "foreach ($crate in @('gpui-pre', 'gpui-pre-apple', 'gpui-pre-d3d11')) {" ^
    "    $source = Join-Path 'vendor' $crate;" ^
    "    $destination = Join-Path $env:ZIPBOX_PAYLOAD $source;" ^
    "    [IO.Directory]::CreateDirectory($destination) | Out-Null;" ^
    "    Copy-Item -LiteralPath (Join-Path $source 'LICENSE-APACHE') -Destination $destination;" ^
    "    foreach ($notice in (Get-ChildItem -LiteralPath $source -Filter 'NOTICE*' -File)) {" ^
    "        Copy-Item -LiteralPath $notice.FullName -Destination $destination;" ^
    "    }" ^
    "};" ^
    "Add-Type -AssemblyName System.IO.Compression.FileSystem;" ^
    "[IO.Compression.ZipFile]::CreateFromDirectory($env:ZIPBOX_PAYLOAD, (Join-Path $env:ZIPBOX_STAGE 'ZipBox-windows.zip'));"
if errorlevel 1 goto :failed

move /Y "%ZIPBOX_STAGE%\ZipBox-windows.zip" "%ZIPBOX_OUTPUT%\" >nul || goto :failed
rmdir /S /Q "%ZIPBOX_STAGE%"
echo Packaged "%ZIPBOX_OUTPUT%\ZipBox-windows.zip"
popd
exit /b 0

:failed
rmdir /S /Q "%ZIPBOX_STAGE%"
:setup_failed
echo Packaging failed. 1>&2
popd
exit /b 1
