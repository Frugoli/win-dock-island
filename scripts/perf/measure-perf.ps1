# measure-perf.ps1: mede o impacto do Win Dock Island (processo principal + WebView2 + wsl.exe filhos).
# Uso: powershell -NoProfile -ExecutionPolicy Bypass -File measure-perf.ps1 -Seconds 60 [-DelaySeconds 30] [-Out C:\caminho\saida.txt]
# Usa só APIs e contadores que não dependem do idioma do Windows (os nomes de contador em pt-BR são traduzidos).
param([int]$Seconds = 60, [int]$DelaySeconds = 0, [string]$Out = "")
$ErrorActionPreference = "Stop"
Add-Type @"
using System; using System.Runtime.InteropServices;
public class PM {
  [StructLayout(LayoutKind.Sequential)] public struct LII { public uint cbSize; public uint dwTime; }
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LII l);
  public static uint LastInput() { var l = new LII(); l.cbSize = 8; GetLastInputInfo(ref l); return l.dwTime; }
  [DllImport("kernel32.dll")] public static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
  [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint a, bool i, uint id);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("ntdll.dll")] static extern int NtQueryInformationThread(IntPtr h, int c, out IntPtr info, int len, IntPtr ret);
  public static long ThreadStart(uint tid) { IntPtr h = OpenThread(0x0040, false, tid); if (h == IntPtr.Zero) return 0; IntPtr a; int r = NtQueryInformationThread(h, 9, out a, IntPtr.Size, IntPtr.Zero); CloseHandle(h); return r == 0 ? a.ToInt64() : 0; }
}
"@
if ($DelaySeconds -gt 0) { Start-Sleep -Seconds $DelaySeconds }
$ncpu = [Environment]::ProcessorCount
$rootProc = Get-Process -Name "Win Dock Island" | Sort-Object StartTime | Select-Object -First 1
$root = $rootProc.Id
$all = Get-CimInstance Win32_Process
$ids = New-Object System.Collections.Generic.List[int]; $ids.Add($root)
do { $added = $false; foreach ($p in $all) { if ($ids.Contains([int]$p.ParentProcessId) -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId); $added = $true } } } while ($added)
$label = @{}
foreach ($p in $all | Where-Object { $ids.Contains([int]$_.ProcessId) }) {
  $label[[int]$p.ProcessId] = if ($p.ProcessId -eq $root) { "dock/host (principal)" } elseif ($p.Name -eq "msedgewebview2.exe") { if ($p.CommandLine -match "--type=([a-z-]+)") { "webview2 " + $Matches[1] } else { "webview2 browser" } } else { $p.Name }
}
$filter = ($ids | ForEach-Object { "IDProcess=$_" }) -join " OR "
function ThreadSnap { $h = @{}; foreach ($t in Get-CimInstance Win32_PerfRawData_PerfProc_Thread -Filter $filter) { $h["$($t.IDProcess):$($t.IDThread)"] = [double]$t.ContextSwitchesPerSec }; $h }
function CpuSnap { $h = @{}; foreach ($id in $ids) { $p = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($p) { $h[$id] = $p.TotalProcessorTime.TotalMilliseconds } }; $h }
$gpuPaths = @(); foreach ($id in $ids) { $gpuPaths += "\GPU Engine(pid_$($id)_*engtype_3D)\Utilization Percentage"; $gpuPaths += "\GPU Process Memory(pid_$($id)_*)\Dedicated Usage"; $gpuPaths += "\GPU Process Memory(pid_$($id)_*)\Shared Usage" }

$in0 = [PM]::LastInput(); $i0 = 0; $k0 = 0; $u0 = 0; [void][PM]::GetSystemTimes([ref]$i0, [ref]$k0, [ref]$u0)
$th0 = ThreadSnap; $cpu0 = CpuSnap; $sw = [Diagnostics.Stopwatch]::StartNew()
$gpu = @{}; $vded = @{}; $vshr = @{}; $n = 0; $cpuMax = @{}; $prevCpu = $cpu0; $prevT = 0.0
while ($sw.Elapsed.TotalSeconds -lt $Seconds) {
  $s = (Get-Counter -Counter $gpuPaths -ErrorAction SilentlyContinue).CounterSamples; $n++
  foreach ($id in $ids) {
    $gpu[$id] = [double]$gpu[$id] + ($s | Where-Object { $_.Path -like "*pid_$($id)_*engtype_3d)*" } | Measure-Object CookedValue -Sum).Sum
    $vded[$id] = [double]$vded[$id] + ($s | Where-Object { $_.Path -like "*pid_$($id)_*dedicated usage" } | Measure-Object CookedValue -Sum).Sum
    $vshr[$id] = [double]$vshr[$id] + ($s | Where-Object { $_.Path -like "*pid_$($id)_*shared usage" } | Measure-Object CookedValue -Sum).Sum
  }
  $t = $sw.Elapsed.TotalMilliseconds; $c = CpuSnap
  foreach ($id in $c.Keys) { if ($prevCpu.ContainsKey($id) -and $t -gt $prevT) { $r = ($c[$id] - $prevCpu[$id]) / ($t - $prevT) / $ncpu * 100; if ($r -gt [double]$cpuMax[$id]) { $cpuMax[$id] = $r } } }
  $prevCpu = $c; $prevT = $t
  Start-Sleep -Milliseconds 700
}
$el = $sw.Elapsed.TotalSeconds; $th1 = ThreadSnap; $cpu1 = CpuSnap; $in1 = [PM]::LastInput()
$i1 = 0; $k1 = 0; $u1 = 0; [void][PM]::GetSystemTimes([ref]$i1, [ref]$k1, [ref]$u1)
$sysCpu = 100.0 * ((($k1 - $k0) + ($u1 - $u0)) - ($i1 - $i0)) / (($k1 - $k0) + ($u1 - $u0))
$csw = @{}; $thr = @()
foreach ($k in $th1.Keys) { if ($th0.ContainsKey($k)) { $d = ($th1[$k] - $th0[$k]) / $el; $p = [int]$k.Split(":")[0]; $csw[$p] = [double]$csw[$p] + $d; if ($p -eq $root) { $thr += [pscustomobject]@{ tid = [uint32]$k.Split(":")[1]; csw = $d } } } }
$mods = $rootProc.Modules | ForEach-Object { [pscustomobject]@{ n = $_.ModuleName; b = $_.BaseAddress.ToInt64(); e = $_.BaseAddress.ToInt64() + $_.ModuleMemorySize } }

$o = New-Object System.Collections.Generic.List[string]
$o.Add(("Win Dock Island: medicao de {0:N0}s em {1:yyyy-MM-dd HH:mm:ss} ({2} CPUs logicos)" -f $el, (Get-Date), $ncpu))
$o.Add(("Input do usuario durante a medicao: {0}   |   CPU do sistema inteiro: {1:N2}%" -f $(if ($in1 -ne $in0) { "SIM (resultado inclui interacao)" } else { "nao (repouso)" }), $sysCpu))
$o.Add("")
$o.Add(("{0,-26} {1,8} {2,8} {3,9} {4,9} {5,9} {6,8} {7,9}" -f "processo", "CPU%", "CPU%max", "priv MB", "WS MB", "VRAM MB", "GPU3D%", "csw/s"))
$T = @{ cpu = 0.0; priv = 0.0; ws = 0.0; vram = 0.0; gpu = 0.0; csw = 0.0 }
foreach ($id in $ids) {
  $p = Get-Process -Id $id -ErrorAction SilentlyContinue; if (-not $p -or -not $cpu0.ContainsKey($id)) { continue }
  $cpu = ($cpu1[$id] - $cpu0[$id]) / ($el * 1000) / $ncpu * 100
  $vr = ($vded[$id] + $vshr[$id]) / [math]::Max($n, 1) / 1MB; $g = $gpu[$id] / [math]::Max($n, 1)
  $o.Add(("{0,-26} {1,8:N3} {2,8:N2} {3,9:N1} {4,9:N1} {5,9:N1} {6,8:N2} {7,9:N1}" -f $label[$id], $cpu, [double]$cpuMax[$id], ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $vr, $g, [double]$csw[$id]))
  $T.cpu += $cpu; $T.priv += $p.PrivateMemorySize64 / 1MB; $T.ws += $p.WorkingSet64 / 1MB; $T.vram += $vr; $T.gpu += $g; $T.csw += [double]$csw[$id]
}
$o.Add(("{0,-26} {1,8:N3} {2,8} {3,9:N1} {4,9:N1} {5,9:N1} {6,8:N2} {7,9:N1}" -f "TOTAL", $T.cpu, "", $T.priv, $T.ws, $T.vram, $T.gpu, $T.csw))
$o.Add(("(CPU% = da maquina inteira; x{0} = % de um nucleo. priv = memoria privada; WS soma paginas compartilhadas, entao o total superestima.)" -f $ncpu))
$o.Add("")
$o.Add("Threads do processo principal que mais acordam (modulo de origem):")
foreach ($t in $thr | Sort-Object csw -Descending | Select-Object -First 8) {
  $a = [PM]::ThreadStart($t.tid); $m = $mods | Where-Object { $a -ge $_.b -and $a -lt $_.e } | Select-Object -First 1
  $o.Add(("  {0,8:N1}/s  tid {1,6}  {2}" -f $t.csw, $t.tid, $(if ($m) { "$($m.n)+0x{0:X}" -f ($a - $m.b) } else { "?" })))
}
$nv = $rootProc.Modules | Where-Object { $_.ModuleName -match "^(nvoglv64|vulkan-1|amdvlk64|igvk64)\.dll$" } | ForEach-Object { $_.ModuleName }
$o.Add(("Drivers Vulkan/OpenGL carregados no processo principal: {0}" -f $(if ($nv) { $nv -join ", " } else { "nenhum" })))
$o | ForEach-Object { $_ }
if ($Out) { [IO.File]::WriteAllLines($Out, $o) }
