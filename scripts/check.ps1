<#
Comprueba que Blazon oculta la barra de Windows y que el guardián la devuelve,
con el área útil original, cuando el shell muere de golpe. Solo termina el
proceso que arranca este script.
#>
param([string]$Exe = (Join-Path $PSScriptRoot '..\target\release\blazon.exe'))
$ErrorActionPreference = 'Stop'

Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class BlazonCheck {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Right, B; }
  [StructLayout(LayoutKind.Sequential)] public struct MI { public int Size; public R Monitor, Work; public uint Flags; }
  delegate bool Each(IntPtr m, IntPtr dc, IntPtr r, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr clip, Each f, IntPtr p);
  [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MI info);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string n);
  [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  // Blazon crea otra ventana de esta clase: interesa la de Explorer.
  static IntPtr Bar() {
    uint shell, owner; GetWindowThreadProcessId(GetShellWindow(), out shell);
    var h = IntPtr.Zero;
    while ((h = FindWindowEx(IntPtr.Zero, h, "Shell_TrayWnd", null)) != IntPtr.Zero) {
      GetWindowThreadProcessId(h, out owner); if (owner == shell) return h; }
    return h;
  }
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int index);
  public static string State() {
    var work = new List<string>();
    EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (m, dc, r, p) => {
      var i = new MI(); i.Size = Marshal.SizeOf(typeof(MI)); GetMonitorInfo(m, ref i);
      work.Add(i.Work.L + "," + i.Work.T + "-" + i.Work.Right + "," + i.Work.B); return true; }, IntPtr.Zero);
    var hidden = (GetWindowLong(Bar(), -20) & 0x20) != 0;
    return "barra de Windows " + (hidden ? "oculta" : "visible") + ", area util " + string.Join(" ; ", work);
  }
}
'@
[void][BlazonCheck]::SetProcessDPIAware()

$Exe = (Resolve-Path $Exe).Path
if (Get-Process blazon -ErrorAction SilentlyContinue) { throw 'Blazon ya está en marcha: ciérralo con blazon --quit.' }

$before = [BlazonCheck]::State()
$shell = Start-Process $Exe -PassThru
try {
    Start-Sleep -Seconds 3
    $during = [BlazonCheck]::State()
}
finally {
    if (-not $shell.HasExited) { $shell.Kill() }
}
Start-Sleep -Seconds 3
$after = [BlazonCheck]::State()

"Antes:          $before"
"Con Blazon:     $during"
"Tras matarlo:   $after"
$left = @(Get-Process blazon -ErrorAction SilentlyContinue).Count
if ($after -eq $before -and $during -match 'oculta' -and $left -eq 0) { 'OK' } else { "FALLO (procesos restantes: $left)"; exit 1 }
