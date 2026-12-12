<#
Mide arranque, memoria y CPU en reposo de la compilación release de Blazon.
Muestra la barra mientras mide y la cierra al terminar.

  cargo build --release; ./scripts/measure.ps1 -IdleSeconds 60
#>
param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\blazon.exe'),
    [int]$WarmSeconds = 10,
    [int]$IdleSeconds = 60
)
$ErrorActionPreference = 'Stop'

Add-Type @'
using System; using System.Runtime.InteropServices;
public static class BlazonMeasure {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
'@

$Exe = (Resolve-Path $Exe).Path
if (Get-Process blazon -ErrorAction SilentlyContinue) { throw 'Blazon ya está en marcha: ciérralo con blazon --quit.' }

$clock = [Diagnostics.Stopwatch]::StartNew()
Start-Process $Exe
$visible = $null
while ($clock.ElapsedMilliseconds -lt 10000) {
    $h = [BlazonMeasure]::FindWindow('BlazonBar', [NullString]::Value)
    if ($h -ne [IntPtr]::Zero -and [BlazonMeasure]::IsWindowVisible($h)) { $visible = $clock.ElapsedMilliseconds; break }
    Start-Sleep -Milliseconds 2
}

try {
    Start-Sleep -Seconds $WarmSeconds
    $before = @{}
    Get-Process blazon | ForEach-Object { $before[$_.Id] = $_.TotalProcessorTime }
    Start-Sleep -Seconds $IdleSeconds
    $guards = @(Get-CimInstance Win32_Process -Filter "Name='blazon.exe'" | Where-Object CommandLine -Match '--guard' | ForEach-Object ProcessId)
    $rows = Get-Process blazon | ForEach-Object {
        [pscustomobject]@{
            Proceso        = if ($guards -contains $_.Id) { 'guardian' } else { 'shell' }
            'Privada MB'   = [math]::Round($_.PrivateMemorySize64 / 1MB, 1)
            'Residente MB' = [math]::Round($_.WorkingSet64 / 1MB, 1)
            'CPU ms'       = [math]::Round(($_.TotalProcessorTime - $before[$_.Id]).TotalMilliseconds, 1)
            Hilos          = $_.Threads.Count
            Handles        = $_.HandleCount
        }
    }
    "Arranque hasta barra visible: $(if ($null -ne $visible) { "$visible ms" } else { 'no aparecio' })"
    "Reposo medido: $IdleSeconds s"
    $rows | Format-Table -AutoSize | Out-String -Width 160
}
finally {
    & $Exe --quit
}
