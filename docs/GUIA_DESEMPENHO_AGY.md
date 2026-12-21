# Guia de Desempenho — Win Dock Island

> **Para o agente (agy):** este documento lista as **correções de desempenho** do Win Dock Island, em ordem de execução. Cada item traz **medição → onde → causa → correção passo a passo → critério de aceite → esforço sugerido**. Todo o trabalho acontece numa **branch nova** (seção 1). Meça antes e depois de cada item com o script da seção 2 e registre os números na seção final.
>
> O diagnóstico já foi feito: os números da seção 3 foram medidos em 21/12/2026, no PC do usuário, sobre a build equivalente à `main` (`999a30a`). Os números de linha valem para a `main` atual. Se o arquivo mudou, localize pelo nome da função ou pelo trecho citado. **Não refaça o diagnóstico do zero:** confirme com uma medição e corrija.

---

## 0. Modelo e esforço (reasoning effort) recomendados

**Recomendação principal: Claude Opus 5.5 com esforço High** para a tarefa inteira.

```bash
# sessão nova, no diretório do projeto
agy --remote-control --model claude-opus-5-5-high
# ou, numa sessão já aberta:  /model  → Claude Opus 5.5 → High
```

**Por quê:** a tarefa cruza Rust (loop de mensagens Win32, pipeline wgpu/DX12), React/CSS no WebView2 e Node no WSL. Os erros prováveis são sutis: estado da Dock desatualizado, regressão visual que os testes não pegam, quadro que deixa de ser desenhado. Errar custa mais caro que o modelo. Como o diagnóstico já está pronto, o trabalho é executar com cuidado e verificar com medição.

**Ajuste o esforço por item com `/effort`:**

| Esforço | Itens | Motivo |
|---|---|---|
| `medium` | D2, I1, I2 | mudanças locais, bem especificadas, fáceis de verificar |
| `high` | D1, D3, D4, I3, M1 | pipeline de render, cadências do loop, investigação de causa |
| `xhigh` / `max` | **não use** | mais lentos e caros, sem ganho para tarefas já especificadas. Só considere se travar no D4 depois de 2 tentativas |

**Alternativas:**
- **Quota curta** (verifique com `agy usage` antes de começar): use Claude Sonnet 5.5 (Medium) em D2, I1 e I2, e volte para Opus 5.5 High em D1, D3, D4 e I3.
- **Preferindo Gemini:** o changelog do agy descreve o **Orchestrator** como "planeja com Gemini 4 Carbon (High) e executa com Gemini 4 Hydrogen (High)". O **Gemini Helium** é descrito como voltado a "tarefas rápidas e eficientes". O changelog não compara a qualidade das famílias entre si. Se for usar Gemini, prefira o Orchestrator com Planner e Executor em High e **evite o Helium** em D1, D3 e D4.

---

## 1. Regras de trabalho

1. **Branch nova a partir da `main`:**
   ```bash
   cd /home/henri/dev/projetos/win-dock-island
   git status --porcelain   # pode listar só este guia (?? docs/GUIA_DESEMPENHO_AGY.md); qualquer outra coisa: PARE e pergunte ao usuário
   git fetch origin && git switch main && git pull --ff-only
   git switch -c perf/runtime-efficiency
   ```
   Salve o script da seção 2 em `scripts/perf/measure-perf.ps1`. O **primeiro commit** é este guia mais o script:
   `git add docs/GUIA_DESEMPENHO_AGY.md scripts/perf/measure-perf.ps1 && git commit -m "docs(perf): guia de desempenho e script de medição"`
2. **Não mexa em `crates/dock-settings/`** nesta branch. O painel de Ajustes é trabalho da branch `feat/dock-settings-panel` (veja o item S1).
3. **Um item por commit** (`perf(dock): …`, `perf(island): …`, `perf(collector): …`). Antes de cada commit:
   ```bash
   npm test                 # typecheck + testes do coletor + cargo test
   npm run test:rust:win    # cargo xwin check --workspace (Windows)
   ```
   Não há `cargo clippy` instalado nesta máquina; não conte com ele. **Faça push só quando o usuário pedir. Nunca faça merge.**
4. **Build e instalação para medir no Windows real:**
   ```bash
   npm run build:win
   cp "target/x86_64-pc-windows-msvc/release/bundle/nsis/Win Dock Island_1.0.0_x64-setup.exe" /mnt/c/Users/Public/wdi-setup.exe
   powershell.exe -NoProfile -Command 'Start-Process C:\Users\Public\wdi-setup.exe -ArgumentList "/S" -Wait'
   # o instalador nem sempre reabre o app: abra se não estiver rodando
   powershell.exe -NoProfile -Command 'if (-not (Get-Process "Win Dock Island" -EA SilentlyContinue)) { Start-Process "$env:LOCALAPPDATA\Win Dock Island\Win Dock Island.exe" }'
   rm -f /mnt/c/Users/Public/wdi-setup.exe
   ```
   Espere **30 s** depois de abrir o app antes de medir, porque a inicialização distorce os números. Para abrir os Ajustes sem o mouse, rode `"Win Dock Island.exe" --open-settings` com o app aberto.
5. **Nunca mova o mouse, clique ou envie teclas** (nem `Esc`). Teclas sintetizadas já caíram no terminal de outro agente e interromperam o trabalho dele. Validação visual e interação (passar o mouse na Dock, abrir a Island) são feitas **pelo usuário**: peça e espere.
6. **Recuperação:** se a taskbar sumir ou a área de trabalho ficar errada, use `Ctrl+Alt+Shift+R` ou `"Win Dock Island.exe" --restore-taskbar`.
7. Se um item não atingir o aceite, ajuste ou reverta e **reporte o número real**. Não declare ganho sem medição.

---

## 2. Como medir

### 2.1 Script

Salve como `scripts/perf/measure-perf.ps1`. Ele foi testado nesta máquina em 21/12/2026. Usa só APIs e contadores que **não dependem do idioma**: neste Windows em pt-BR, `\Processor(...)` e `\Thread(...)` têm nomes traduzidos e falham em silêncio, enquanto os contadores de GPU funcionam.

```powershell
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
```

**Rode sempre a partir de uma cópia em `C:\`.** Chamar o PowerShell com um caminho `\\wsl.localhost\...` já travou nesta máquina.

```bash
cp scripts/perf/measure-perf.ps1 /mnt/c/Users/Public/wdi-measure-perf.ps1
```

### 2.2 Os três estados a medir

**Atenção ao efeito do observador:** a Island anima um equalizador **enquanto qualquer agente está trabalhando**, inclusive você (o agy) e sessões do Claude Code. Medir em primeiro plano, durante o seu turno, mede o estado **ativo**, nunca o repouso.

1. **Ativo** (equalizador ligado). Rode durante o seu turno:
   ```bash
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File 'C:\Users\Public\wdi-measure-perf.ps1' -Seconds 60
   ```
2. **Repouso** (nenhum agente trabalhando). Dispare destacado, com atraso, e **encerre o seu turno**:
   ```bash
   powershell.exe -NoProfile -Command "Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','C:\Users\Public\wdi-measure-perf.ps1','-Seconds','60','-DelaySeconds','45','-Out','C:\Users\Public\wdi-perf-repouso.txt'"
   ```
   Diga ao usuário: "medição de repouso rodando; me avise daqui a 2 minutos e garanta que nenhum outro agente esteja trabalhando". No turno seguinte, leia `/mnt/c/Users/Public/wdi-perf-repouso.txt`. A linha "Input do usuario" precisa dizer **nao**; se disser SIM, repita a medição.
3. **Interação** (só para o D4). Peça ao usuário para passar o mouse de um lado ao outro da Dock durante 30 s, enquanto o script roda com `-Seconds 30`. **Você não mexe no mouse.**

O coletor Node roda dentro do WSL e é medido à parte:
`ps -o rss=,etime=,time= -p $(pgrep -f "collector/index.mjs" | head -1)`

---

## 3. Linha de base (21/12/2026, build equivalente à `main`)

**Máquina:** i7-9700KF (8 threads), 16 GB de RAM, GTX 1660 Super (6 GB), monitor de 3440×1440 a **159 Hz**, escala 100%.

| Estado | CPU total do app (da máquina) | Maiores consumidores |
|---|---|---|
| **Ativo** (equalizador) | **2,69%** (~21% de um núcleo) | webview2 gpu-process 1,90% · renderer 0,60% · dock 0,19% |
| **Repouso** (57 s) | **0,59%** | dock 0,15% · picos periódicos da Island (item I3) |
| **Repouso entre picos** (36 s) | **0,21%** | dock 0,15% · Island ~0,06% |
| Média de 2,3 h de uso real | 0,85% | gpu-process 0,52% · renderer 0,18% · dock 0,15% |

| Métrica | Valor |
|---|---|
| Acordadas/s, ativo | gpu-process ~1.960 · renderer ~660 · dock ~254 |
| Acordadas/s da Dock em repouso | **~254**: `nvoglv64.dll` (driver Vulkan da NVIDIA) ~154 · `click_through` 62,5 · thread da Dock ~27 · outras ~20 |
| IPC renderer→gpu-process, ativo | ~1,97 MB/s (não é disco) |
| GPU 3D da Dock em repouso | 0,42% (não deveria passar de 0) |
| Memória privada (Windows) | ~500–511 MB: dock 258–274 · gpu-process ~90 · renderer 88–94 · browser ~30 |
| VRAM | dock 49 MB dedicada + 43 MB compartilhada · gpu-process 25–29 MB |
| Coletor Node (WSL) | 0,01% de CPU · RSS 120 MB (pico 241 MB) |

**Antes de começar**, faça a sua própria linha de base: build da branch sem mudanças, instalação e medição de repouso e ativo, anotadas no registro (seção final).

---

## Mapa rápido (ordem de execução)

| # | Problema | Arquivo principal | Ganho esperado | Esforço |
|---|---|---|---|---|
| D2 | Driver Vulkan carregado sem uso acorda o processo ~154×/s | `crates/dock-render/src/gpu.rs` | −~150 acordadas/s | medium |
| D1 | A Dock redesenha a **tela inteira a cada 1 s**, mesmo parada | `dock-app/src/win_runtime.rs` + `gpu.rs` | GPU da Dock em repouso → ~0; CPU em repouso bem menor | high |
| I1 | Equalizador e pulsos animam a **159 quadros/s** | `src/index.css`, `CollapsedPill.tsx`, `NowCard.tsx` | ativo: de 2,7% para ~0,5% | medium |
| I2 | `click_through` lê o cursor a cada 16 ms, sempre | `src-tauri/src/click_through.rs` | −~50 acordadas/s | medium |
| D3 | O poll de 1 s faz trabalho demais | `dock-app/src/controller.rs` | Dock em repouso ≤ 0,05% | high |
| I3 | Picos de ~2 s na Island a cada ~40 s em repouso | `collector/index.mjs` + frontend | repouso sem picos | high |
| D4 | Cada quadro copia ~20 MB três vezes (GPU→CPU→DWM) | `gpu.rs` + `win_runtime.rs` | 3 a 10× menos custo durante a ampliação | high |
| M1 | Memória do WebView2 e pico do coletor | `src-tauri`, `collector/` | algumas dezenas de MB | high |
| S1 | Painel de Ajustes caro enquanto aberto (outra branch) | `crates/dock-settings/` | só verificar e reportar | — |

---

## D2 · Driver Vulkan carregado sem uso

**Medição:** no processo principal, 4 threads com início em `nvoglv64.dll` acordam ~154×/s, mesmo em repouso. Na NVIDIA, `nvoglv64.dll` é o driver OpenGL e Vulkan.

**Onde:** `crates/dock-render/src/gpu.rs:340-358` (`GpuDockRenderer::new`).

**Causa:** `wgpu::Instance::new` recebe `Backends::DX12 | Backends::VULKAN`. Enumerar a Vulkan carrega `vulkan-1.dll` e o driver da NVIDIA, que sobe threads próprias e fica residente para sempre, embora o adapter escolhido seja DX12. O painel de Ajustes já usa só DX12 (`crates/dock-settings/src/window.rs:194-195`).

**Correção:**
1. Crie a `Instance` com `wgpu::Backends::DX12` apenas e mantenha as duas tentativas atuais: hardware primeiro, depois `force_fallback_adapter: true`, que no DX12 é o WARP.
2. Só se as duas falharem, crie uma **segunda** `Instance` com `Backends::VULKAN` e tente de novo. Esse é o plano B para drivers quebrados.
3. Registre o backend escolhido com `tracing::info!("{:?}", adapter.get_info())`.

**Aceite:** o script mostra "Drivers Vulkan/OpenGL carregados no processo principal: **nenhum**" e nenhuma thread `nvoglv64.dll`. O total de acordadas/s do processo principal em repouso cai cerca de 150. A Dock desenha normalmente (peça ao usuário para confirmar).

---

## D1 · A Dock redesenha a tela inteira a cada 1 s, mesmo parada

**Medição:** em repouso, a Dock usa 0,42% da GPU 3D e ~10 ms de CPU por segundo, sem nada mudando na tela.

**Onde:**
- `crates/dock-app/src/win_runtime.rs:809-815`: o `WM_TIMER` do `OS_POLL_TIMER_ID` (1 s, criado na linha 340) chama `poll_os_state()` e faz **`rt.needs_render = true` sem condição**.
- `win_runtime.rs:456-463`: renderiza se `animating || was_animating || needs_render`.
- `crates/dock-render/src/gpu.rs:680-823` (`render`): cada render desenha a textura de **3440×1440**, faz `copy_texture_to_buffer` da tela inteira (~20 MB), espera com `device.poll(Maintain::Wait)`, copia para o DIB (~20 MB) e chama `UpdateLayeredWindow` com a tela inteira.

**Causa:** o passo 1 do item P3-3 do `docs/dock-GUIA_CORRECOES_AGY.md` ("renderizar só quando algo muda") nunca foi aplicado.

**Correção:**
1. **Pular quadros idênticos dentro do renderer** (é a rede de segurança que cobre todos os chamadores).
   - `GlassPillUniform` e `SpriteInstance` já são `Pod + PartialEq` (`crates/dock-render/src/scene.rs:11-13` e `41-43`). Guarde em `GpuDockRenderer` a assinatura do último quadro apresentado: `pill_uniform`, `sprites` e `thumbnail_sprites`.
   - Mantenha uma flag `thumbs_dirty`, ligada por `upload_thumbnail` e por evicções em `prune_thumbnails`.
   - No começo de `render()`, **antes** de `sync_atlas`: se `!atlas.is_dirty() && !thumbs_dirty` e a assinatura for igual à anterior, retorne `Ok(())` sem submeter nada.
   - Redimensionamento e mudança de DPI forçam o próximo quadro.
2. Ponha a comparação numa **função pura** (por exemplo `frame_unchanged(prev, scene) -> bool`) com teste unitário, porque o renderer exige GPU e os testes rodam no Linux. Casos de teste: cena igual pula; sprite movido 1 px redesenha; texto do relógio trocado redesenha (o UV do sprite muda); thumbnail nova redesenha.
3. Opcional: `poll_os_state()` passa a devolver `bool` (algo mudou?) e o `WM_TIMER` só liga `needs_render` quando for `true`. Isso economiza montar a cena à toa.

**Aceite:**
- Em repouso, a GPU 3D da Dock fica perto de 0 (era 0,42%) e a CPU do processo principal cai pelo menos pela metade.
- Validação com o usuário: o relógio do topo vira no minuto certo; os ícones de volume, rede e bateria atualizam; a Lixeira troca de ícone ao esvaziar; abrir e fechar apps atualiza os indicadores; a ampliação e os previews funcionam como antes.

---

## I1 · Equalizador e pulsos animam a 159 quadros/s

**Medição:** com um agente trabalhando, o processo de GPU do WebView2 usa 1,90% da máquina e o renderer 0,60%, acordando ~2.600×/s ao todo. Em repouso, os dois ficam perto de 0.

**Onde:**
- `src/index.css:85-103`: `@keyframes eq-bar` e `.animate-eq-1/2/3`, com `infinite`.
- `src/components/CollapsedPill.tsx:~149-159` (equalizador e o ponto `animate-pulse` de "esperando você") e `src/components/cards/NowCard.tsx:~79-92` (o mesmo par).
- `src/components/PeekBanner.tsx:79` (`animate-pulse`).
- A regra que pausa quando o elemento está `aria-hidden` fica em `index.css:66-72`.

**Causa:** animações CSS infinitas fazem o Chromium compor um quadro novo a cada vsync. Neste monitor, isso dá 159 quadros por segundo só para mexer 3 barrinhas de 2 px.

**Correção:**
1. Crie um componente `<Equalizer color />` compartilhado e use-o nos dois lugares. Ele é movido por um hook `useSteppedTicker(fps, enabled)` (um `setInterval` que incrementa um contador) a **~8 fps**. A altura de cada barra sai de uma tabela de ~8 quadros, ou de um seno com fases diferentes, aplicada como `transform: scaleY(v)` inline. **Sem `transition`**, porque uma transição CSS volta a animar a 159 Hz.
2. Faça o mesmo com os `animate-pulse` dessas telas: um ticker de ~4 fps alternando a opacidade, ou um indicador estático.
3. Desligue o ticker quando: `document.hidden`; `prefers-reduced-motion` (barras estáticas); o elemento estiver oculto (o mesmo critério do `aria-hidden` de hoje). Na bateria é opcional: verifique se `navigator.getBattery` existe no WebView2; se não existir, ignore.
4. Remova `.animate-eq-*` e `@keyframes eq-bar` do CSS depois que nada mais usar.

**Aceite:** com um agente trabalhando (equalizador visível), gpu-process e renderer somam **≤ 0,5%** da máquina (era 2,5%) e **≤ 400 acordadas/s** (era ~2.600). O equalizador continua parecendo "vivo": descreva a mudança ao usuário e peça a aprovação visual.

---

## I2 · `click_through` lê o cursor a cada 16 ms, sempre

**Medição:** uma thread do processo principal acorda exatamente 62,5×/s (1000/16) o tempo todo.

**Onde:** `src-tauri/src/click_through.rs:22-23` (`TICK` de 16 ms, `IDLE_TICK` de 50 ms) e o loop das linhas 36-70.

**Causa:** enquanto a janela ignora o mouse e está visível, que é o estado normal, o loop lê o cursor a cada 16 ms, mesmo com o cursor do outro lado da tela.

**Correção:**
1. Calcule a distância do cursor ao retângulo da janela (o `GetClientRect` mais `ClientToScreen` já existentes).
2. Dentro da janela ou a até `NEAR_MARGIN` (~160 px físicos, escalados pelo DPI): continue com `TICK` de 16 ms.
3. Longe: durma `FAR_TICK` de ~80 ms. Cruzar a margem leva mais que um `FAR_TICK` em velocidades normais, então a entrada continua sendo detectada a tempo.
4. Continue emitindo `island:cursor` só quando a posição mudar, como hoje.

**Aceite:** com o cursor longe da Island, essa thread fica em **≤ 15 acordadas/s**. O usuário confirma que o hover sobre a Island continua respondendo na hora.

---

## D3 · O poll de 1 s faz trabalho demais

**Medição:** a thread principal da Dock gasta ~10 ms de CPU por segundo em repouso, já descontado o redesenho que o D1 elimina. Meça de novo depois do D1, porque parte desse custo some com ele.

**Onde:** `crates/dock-app/src/controller.rs:368` (`poll_os_state`), chamada a cada 1 s pelo timer de `win_runtime.rs:340`. Ela roda tudo de uma vez:
- `refresh_windows()`
- `os.refresh_window_corners()`
- `os.query_recycle_bin()`
- `status_bar.refresh_os(...)`
- `ensure_item_icons_loaded()`

**Passo 0 (obrigatório):** meça o custo de cada chamada antes de mudar. Use `Instant` em volta de cada uma, com média logada via `tracing::debug!` a cada 60 s, ligada por variável de ambiente. Ataque primeiro as que mais custam.

**Correção:** separe as cadências.
- `refresh_windows`: já é disparada pelo SHELLHOOK (`on_shell_event`, logo abaixo em `controller.rs`). Deixe no poll só uma verificação de segurança a cada **5 s**.
- `refresh_window_corners`: já há WinEvents (`dock-win32/src/window_corners.rs`). Segurança a cada **5 s**.
- `query_recycle_bin`: a cada **15–30 s**, e logo depois de qualquer ação da própria Dock na Lixeira (soltar arquivo, esvaziar).
- `status_bar.refresh_os`: o relógio só precisa virar no minuto. Agende pelo próximo limite de minuto, em vez de redesenhar a cada segundo. Rede e volume já vêm da thread `dock-indicators` (`dock-win32/src/indicators.rs:33-35`).
- `ensure_item_icons_loaded`: só quando a lista de itens ou janelas mudar.

**Aceite:**
- Em repouso, sem os Ajustes abertos, o processo principal fica em **≤ 0,05%** da máquina e a thread da Dock em **≤ 5 acordadas/s**.
- Validação com o usuário: abrir e fechar apps reflete na Dock em ≤ 1 s; os cantos arredondados continuam certos; a Lixeira atualiza em ≤ 30 s; o relógio vira no minuto.

---

## I3 · Picos de ~2 s na Island a cada ~40 s em repouso

**Medição:** em repouso, o renderer e o gpu-process ficam em 0%, com picos de ~2 s de até 7% da máquina (em t≈8 s e t≈47 s numa janela de 57 s).

**Hipótese (não confirmada):** algum timer do coletor emite um snapshot que re-renderiza a Island e refaz animações do framer-motion. Candidatos:
- o heartbeat de 45 s (`collector/index.mjs:35`, lógica em ~144-165, `heartbeatDue`);
- os ciclos de 60 s (`HOOKS_CHECK_MS`, `LEDGER_SCAN_MS`, `ACCOUNTS_DETECT_MS`, nas linhas 30-36);
- o loop rápido de 5 s (linhas 525-536), quando `pruned || reconciled`.

**Passo 0 (obrigatório):** confirme a causa antes de mudar qualquer coisa.
1. Logue o horário de cada emit no coletor (stderr) e de cada snapshot recebido no frontend.
2. Rode uma amostragem por segundo da CPU do renderer:
   `Get-Process -Id <pid> | % TotalProcessorTime`, em loop, com timestamp.
3. Case os dois registros.
4. Para ver o que re-renderiza, use o React Profiler. O DevTools só existe em build de debug: `npm run build:win:debug` com `ISLAND_DEVTOOLS=1`, conforme `src-tauri/src/lib.rs:291-294`.

**Correção (conforme a causa):**
- (a) No coletor: o heartbeat sem mudança visível não emite um snapshot completo, ou emite um tipo de mensagem que o frontend trata sem re-renderizar.
- (b) No frontend: `React.memo`/`useMemo` nos cartões; não recriar objetos e arrays de props quando os dados não mudaram; garantir que o framer-motion não relance `animate`/`layout` com valores iguais.

**Aceite:** em repouso por 120 s, renderer mais gpu-process somam **≤ 0,05%** da máquina na média, sem picos periódicos acima de 1%.

---

## D4 · Cada quadro copia a tela inteira três vezes

**Custo estimado (não medido, pois exige interação):** 3440×1440×4 B = 19,8 MB por cópia. São três cópias por quadro (readback, cópia para o DIB, `UpdateLayeredWindow`), com o timer de animação a 8 ms (`win_runtime.rs:502-504`). Isso dá **até ~7 GB/s de banda de memória durante a ampliação**. A textura, o buffer de readback e o DIB do tamanho da tela também explicam boa parte dos ~270 MB privados da Dock.

**Onde:** `crates/dock-render/src/gpu.rs:680-823` (`render`), `gpu.rs:93-118` (`present_to_hwnd`) e a overlay do tamanho do monitor criada em `crates/dock-app/src/win_runtime.rs:305-331`. Este é o mesmo problema do P3-3 do guia antigo.

**Passo 0 (obrigatório):** faça a medição de **interação** da seção 2.2, com a ajuda do usuário, **antes** de mudar qualquer coisa.

**Correção em etapas (pare quando o aceite for atingido):**
1. **Retângulo sujo.**
   - Calcule em pixels físicos o bounding box de tudo o que o quadro desenha (pílula com a sombra, sprites, thumbnails, tooltip, stack, menu, preview), unido ao bounding box do quadro anterior, para apagar o que saiu.
   - Faça `copy_texture_to_buffer` **só desse retângulo**, com `origin` e `extent` (`bytes_per_row` alinhado a 256), e copie só essas linhas para o DIB.
   - Apresente com `UpdateLayeredWindowIndirect`, usando `prcDirty` com esse retângulo.
   - Com `modal_backdrop` (menu ou stack aberto), o retângulo é a tela inteira. É raro e aceitável.
2. **Tirar a espera síncrona.** Só faça isso se a etapa 1 não bastar: use dois buffers de readback em rodízio, apresentando o quadro N−1 enquanto o N é copiado. Isso acrescenta 1 quadro de latência.
3. **Fora deste guia** (não faça sem o usuário pedir): reduzir a overlay a duas janelas pequenas (Dock e barra do topo) ou migrar para DirectComposition.

**Aceite:**
- Na medição de interação, a CPU do processo principal cai **pelo menos 3×** em relação ao passo 0.
- Validação visual com o usuário: ícones, sombras, ampliação, previews, menus, stacks, Genie, barra do topo e tooltips sem artefatos. Nada fica "fantasma" depois de fechar menus ou previews.

---

## M1 · Memória do WebView2 e do coletor (opcional, por último)

- **WebView2 (~230 MB privados no total):** enquanto a Island estiver recolhida e sem interação, peça `MemoryUsageTargetLevel = Low` (`ICoreWebView2_19::SetMemoryUsageTargetLevel`, via `with_webview` do Tauri e `webview2-com`), e volte para `Normal` ao expandir. **Antes, verifique** se as versões de Tauri e `webview2-com` do projeto expõem essa interface. Se não expuserem, pule e reporte.
- **Coletor Node (RSS 120 MB, pico 241 MB):** logue `process.memoryUsage()` a cada 60 s e veja quando o pico acontece. O suspeito é a varredura de transcripts do `usageLedger.mjs` (~250 MB lidos em 2 h 17 min). Se for isso, processe os arquivos por streaming ou offset incremental. **Não** limite o heap com `--max-old-space-size` sem entender o pico, porque isso pode derrubar o coletor por falta de memória.

**Aceite:** a memória privada total no Windows em repouso cai para **≤ ~430 MB** (era ~500) e o pico do coletor fica em **≤ ~150 MB**. São metas aproximadas: reporte o real.

---

## S1 · Painel de Ajustes caro enquanto aberto (só verificar)

**Medição (21/12, 09:39, build da `feat/dock-settings-panel` com o painel aberto e parado):** o processo principal ficou em 1,5% de CPU, 395 MB privados (~120 MB a mais) e 184 MB de VRAM (~90 MB a mais), com 658 acordadas/s. Apareceram threads do driver DX12 da NVIDIA (`nvwgf2umx.dll`) acordando ~146×/s.

**Hipótese:** o egui está pedindo repaint contínuo, ou a superfície `Fifo` apresenta sem parar (`crates/dock-settings/src/window.rs:231`, `about_to_wait` em `308-316`, `repaint_delay` em ~356).

**Tarefa:**
- **Nesta branch**, só meça e reporte ao usuário: painel aberto e parado contra painel fechado (abra com `--open-settings`; peça ao usuário para fechar).
- Se confirmar, a correção vai na branch `feat/dock-settings-panel`, ou nesta só se ela já tiver sido mergeada na `main` e o usuário autorizar. Ela consiste em:
  - `ControlFlow::Wait` quando `repaint_delay == Duration::MAX`;
  - nada de repaint por hover sem mudança visual;
  - liberar `device`/`surface` ao fechar o painel, para a VRAM voltar ao valor de antes.

---

## Checklist final (Windows 11 real)

- [ ] `npm test` e `npm run test:rust:win` sem falhas.
- [ ] Medições de repouso e ativo depois de todos os itens, registradas abaixo.
- [ ] O script mostra "Drivers Vulkan/OpenGL carregados: nenhum".
- [ ] Repouso: app total ≤ ~0,1% da máquina, sem picos periódicos, Dock com GPU 3D ~0.
- [ ] Ativo (equalizador): app total ≤ ~0,7% da máquina.
- [ ] O usuário validou: relógio no minuto; volume, rede e bateria; Lixeira; abrir e fechar apps; ampliação; previews; menus; stacks; Genie; hover da Island; aparência do equalizador.
- [ ] Um commit por item, com os números de antes e depois na mensagem. **Sem push sem pedido. Sem merge.**

## Registro de medições

| Data/hora | Commit | Item | Estado | CPU app % | Dock % | WebView2 gpu+renderer % | Acordadas/s (total) | Priv MB | VRAM MB |
|---|---|---|---|---|---|---|---|---|---|
| 21/12 | `999a30a` | linha de base | ativo | 2,69 | 0,19 | 2,50 | ~2.900 | ~511 | ~120 |
| 21/12 | `999a30a` | linha de base | repouso | 0,59 | 0,15 | 0,44 | — | ~500 | ~124 |
| | | | | | | | | | |

## Fora do escopo

- Migração para DirectComposition, ou divisão da overlay em duas janelas (veja o D4, etapa 3).
- Tirar o coletor do WSL. Hoje o app mantém a VM do WSL ligada, o que pesa em máquinas que não usam o WSL; isso exige portar o coletor para o lado do Windows. É uma mudança grande: só com pedido do usuário.
