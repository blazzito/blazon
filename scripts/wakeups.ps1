<#
Muestra qué hilos de Blazon consumen CPU en reposo y a qué módulo pertenecen.
#>
param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\blazon.exe'),
    [int]$Seconds = 10
)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class BlazonThreads {
  [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, int id);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("ntdll.dll")] static extern int NtQueryInformationThread(IntPtr h, int kind, out IntPtr value, int size, IntPtr used);
  [DllImport("kernel32.dll")] static extern bool QueryThreadCycleTime(IntPtr h, out ulong cycles);
  public static double Cycles(int id) {
    var h = OpenThread(0x40, false, id); if (h == IntPtr.Zero) return 0;
    ulong c; QueryThreadCycleTime(h, out c); CloseHandle(h); return c;
  }
  public static long Start(int id) {
    var h = OpenThread(0x40, false, id); if (h == IntPtr.Zero) return 0;
    IntPtr v; NtQueryInformationThread(h, 9, out v, IntPtr.Size, IntPtr.Zero); CloseHandle(h); return v.ToInt64();
  }
}
'@
function Get-Cycles($id) {
    $all = @{}
    foreach ($thread in (Get-Process -Id $id).Threads) { $all[$thread.Id] = [BlazonThreads]::Cycles($thread.Id) }
    $all
}
$Exe = (Resolve-Path $Exe).Path
if (Get-Process blazon -ErrorAction SilentlyContinue) { throw 'Blazon ya está en marcha: ciérralo con blazon --quit.' }
$shell = Start-Process $Exe -PassThru
try {
    Start-Sleep -Seconds 8
    $modules = $shell.Modules | ForEach-Object { [pscustomobject]@{ Name = $_.ModuleName; From = $_.BaseAddress.ToInt64(); To = $_.BaseAddress.ToInt64() + $_.ModuleMemorySize } }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $before = Get-Cycles $shell.Id
    Start-Sleep -Seconds $Seconds
    $after = Get-Cycles $shell.Id
    $elapsed = $clock.Elapsed.TotalSeconds
    $after.Keys | ForEach-Object {
        $start = [BlazonThreads]::Start($_)
        [pscustomobject]@{
            Hilo        = $_
            'kCiclos/s' = [math]::Round(($after[$_] - $before[$_]) / $elapsed / 1000, 1)
            Modulo      = ($modules | Where-Object { $start -ge $_.From -and $start -lt $_.To }).Name
        }
    } | Sort-Object 'kCiclos/s' -Descending | Format-Table -AutoSize | Out-String -Width 120
}
finally { & $Exe --quit }
