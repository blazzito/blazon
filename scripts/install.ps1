<#
Compila Blazon, lo copia a %LOCALAPPDATA%\Programs\Blazon y lo pone en el menú
Inicio. Si estaba abierto, lo cierra y lo vuelve a abrir.

  powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 [-NoStart]
#>
param([switch]$NoStart)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
cargo build --release --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE) { throw 'No compila.' }

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Blazon'
$exe = Join-Path $folder 'blazon.exe'
New-Item -ItemType Directory -Force $folder | Out-Null
$running = Get-Process blazon -ErrorAction SilentlyContinue
if ($running) {
    & $running[0].Path --quit
    $running | Wait-Process -Timeout 15
}
Copy-Item (Join-Path $root 'target\release\blazon.exe') $exe -Force

$link = (New-Object -ComObject WScript.Shell).CreateShortcut(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Blazon.lnk'))
$link.TargetPath = $exe
$link.WorkingDirectory = $folder
$link.Description = 'Barra, buscador y widgets para el escritorio'
$link.Save()
if (-not $NoStart) { Start-Process $exe }
"Instalado en $folder"
