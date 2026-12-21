# Guia de Correções — dock-win11

> **Para o agente (agy):** este documento lista **todos os bugs encontrados na revisão de código** do projeto `dock-win11`, em ordem de prioridade. Cada item traz **sintoma → onde → causa → correção passo a passo → critério de aceite**. Corrija na ordem indicada: vários itens mexem nos mesmos arquivos e dependem uns dos outros.
>
> Os números de linha referem-se ao código no momento da revisão (20/12/2026). Se o arquivo mudou, localize pelo nome da função ou pelo trecho citado.

---

## 0. Regras de trabalho

1. **Ordem:** primeiro a Fase P0 (bugs relatados pelo usuário), depois P1, P2 e P3. Dentro de cada fase, siga a numeração.
2. **Um item por vez:** corrija, rode `cargo test --workspace`, compile para Windows e só então passe ao próximo.
3. **Build e testes:**
   ```bash
   cargo test --workspace                                      # testes (Linux/WSL, usam MockOsBridge)
   cargo clippy --workspace --all-targets                      # sem warnings novos
   cargo xwin build --release --target x86_64-pc-windows-msvc  # binário Windows
   ```
4. **Atenção:** quase todos os bugs abaixo **só aparecem no Windows real**. Os testes passam porque o `MockOsBridge` não reproduz o comportamento do Win32 (por exemplo, o mock usa `app_id = "MSEdge"`, mas o Windows real devolve `"msedge.exe"`). Sempre que a lógica estiver em `dock-core`, **adicione um teste unitário que reproduza o cenário real** antes de corrigir.
5. **Recuperação durante os testes manuais:** se a taskbar sumir ou a área de trabalho ficar errada, use `Ctrl + Alt + Shift + R` ou `dock-win11.exe --restore-taskbar` (este último só funciona direito depois do item P1-7).
6. Não remova funcionalidades nem testes existentes. Não troque dependências de versão sem necessidade.

---

## Mapa rápido

| # | Prioridade | Bug | Arquivo principal |
|---|---|---|---|
| P0-1 | 🔴 | Dock **crasha** ao alternar Ocultação Automática | `dock-app/src/win_runtime.rs` |
| P0-2 | 🔴 | **Parte superior sobrepõe** as janelas (Pílula de Status cobre a barra de título) | `dock-core/src/layout.rs` |
| P0-3 | 🔴 | Com auto-hide ativo, sobra uma faixa morta de ~48px embaixo | `dock-win32/src/win11.rs` |
| P0-4 | 🔴 | **Preview não aparece**: apps fixados nunca são detectados como abertos | `dock-core/src/state.rs` + `win11.rs` |
| P0-5 | 🔴 | **Preview vazio**: sem miniatura, título nem botão fechar | `dock-render/src/scene.rs` |
| P0-6 | 🔴 | **Preview some** antes de o mouse chegar nele | `scene.rs` + `state.rs` |
| P1-1 | 🟠 | Lixeira apaga arquivos **permanentemente** (USB/rede) | `win11.rs` |
| P1-2 | 🟠 | `config.toml` corrompido impede o dock de abrir para sempre | `dock-core/src/config.rs` |
| P1-3 | 🟠 | "Ajustes do Dock" abre só **uma vez** por sessão | `dock-settings/src/window.rs` |
| P1-4 | 🟠 | Ajustes **revertem** pins e mudanças feitas no dock | `dock-app/src/controller.rs` |
| P1-5 | 🟠 | Duas instâncias simultâneas brigam pela taskbar | `dock-app/src/main.rs` |
| P1-6 | 🟠 | Cada evento de Ajustes faz broadcast global, grava no registro e no disco (~60/s) | `bridge.rs` + `controller.rs` |
| P1-7 | 🟠 | `--restore-taskbar` não restaura a área de trabalho | `win11.rs` |
| P1-8 | 🟠 | Panic na thread de Ajustes devolve a taskbar nativa para sempre | `win11.rs` |
| P2-1 | 🟡 | Arrastar ícone para fora não faz "poof" e o drag fica preso | `win_runtime.rs` |
| P2-2 | 🟡 | Soltar arquivo na Lixeira fixa o arquivo como app | `win_runtime.rs` |
| P2-3 | 🟡 | Clicar no dock rouba o foco do app em uso | `win_runtime.rs` |
| P2-4 | 🟡 | Dock à esquerda/direita: popups cobrem os ícones | `scene.rs` |
| P2-5 | 🟡 | Stack em Grade (Downloads) aparece vazio | `scene.rs` |
| P3-1 | 🔵 | Animação Genie desenha o atlas inteiro em vez da janela | `dock-render/src/gpu.rs` |
| P3-2 | 🔵 | Restaurar janela anima a partir de (-32000, -32000) | `controller.rs` |
| P3-3 | 🔵 | Readback da tela inteira a cada frame (travadas em 4K) | `gpu.rs` + `win_runtime.rs` |
| P3-4 | 🔵 | Texto com cor errada após trocar tema; atlas enche e nunca libera espaço | `scene.rs` + `atlas.rs` |
| P3-5 | 🔵 | Label mais largo que o atlas corrompe texels ou causa panic | `atlas.rs` |

---

# FASE P0 — Bugs relatados pelo usuário

## P0-1 · Dock crasha ao alternar "Ocultação Automática"

**Sintoma:** clicar com o botão direito no dock → "Alternar Ocultação Automática" (ou mudar a opção em Ajustes) **encerra o processo**. O mesmo acontece em "Sair", no atalho `Ctrl+Alt+Shift+R`, no `cleanup_and_exit` e em qualquer mudança de Ajustes com `reserve_work_area` ligado.

**Onde:**
- `crates/dock-app/src/win_runtime.rs`: loop principal (linha ~169, `slot.borrow_mut()`), `wnd_proc` (linhas 276–426), `cleanup_and_exit` (linha 255)
- `crates/dock-win32/src/win11.rs`: `set_work_area_inset` (~212) e `restore_work_area` (~241), que chamam `SystemParametersInfoW(SPI_SETWORKAREA, …, SPIF_SENDCHANGE)`
- `crates/dock-app/src/controller.rs`: `execute_context_action(ToggleAutoHide)` (~518) → `apply_os_policies` (~72)

**Causa raiz (reentrância de `RefCell`):**
1. O loop principal (e os handlers `WM_LBUTTONDOWN`/`WM_HOTKEY`) mantém `ACTIVE_RUNTIME.borrow_mut()` ativo enquanto chama o controller.
2. O controller chama `TaskbarGuard::apply`, que chama `SPI_SETWORKAREA` com `SPIF_SENDCHANGE`.
3. Esse broadcast envia `WM_SETTINGCHANGE` **de forma síncrona** para todas as janelas, inclusive a do próprio dock, na mesma thread. Com isso o `wnd_proc` é reentrado.
4. O braço `WM_SETTINGCHANGE` chama `slot.borrow_mut()` de novo e entra em pânico com `BorrowMutError`. O panic dentro de `extern "system"` **aborta o processo**. O panic hook ainda chama `SPI_SETWORKAREA` outra vez, reentra e entra em pânico de novo ("panic while panicking").

**Correção passo a passo:**

1. **Nunca use `borrow()`/`borrow_mut()` dentro do `wnd_proc`.** Troque todos por `try_borrow_mut()` (e `try_borrow()` no `WM_NCHITTEST`). Quando o borrow falhar, a mensagem chegou por reentrância: **adie** o processamento.
2. Crie flags de trabalho pendente em thread-local e uma mensagem privada:
   ```rust
   use std::cell::Cell;
   const WM_APP_DEFERRED: u32 = WM_APP + 1;

   thread_local! {
       static PENDING_SETTINGCHANGE: Cell<bool> = const { Cell::new(false) };
   }
   ```
3. No `wnd_proc`, para `WM_SETTINGCHANGE | WM_DISPLAYCHANGE`:
   ```rust
   let handled = ACTIVE_RUNTIME.with(|slot| match slot.try_borrow_mut() {
       Ok(mut guard) => {
           if let Some(rt) = guard.as_mut() { /* lógica atual */ }
           true
       }
       Err(_) => false, // reentrância: o loop principal ainda segura o borrow
   });
   if !handled {
       PENDING_SETTINGCHANGE.with(|p| p.set(true));
       let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED, WPARAM(0), LPARAM(0));
   }
   LRESULT(0)
   ```
   Trate `WM_APP_DEFERRED` processando as flags pendentes (com `try_borrow_mut`). No loop principal, **depois** de soltar o borrow, verifique as flags também.
4. Aplique o mesmo padrão a **todos** os braços (`WM_MOUSEMOVE`, `WM_MOUSELEAVE`, `WM_LBUTTONDOWN/UP`, `WM_RBUTTONUP`, `WM_DROPFILES`, `WM_TIMER`, `WM_HOTKEY`). Para eventos de mouse, descartar o evento em reentrância é aceitável. No `WM_NCHITTEST`, se `try_borrow` falhar, retorne `HTTRANSPARENT`.
5. **Recomendado (mais robusto):** tire as chamadas de política do SO de dentro do borrow. Faça `apply_os_policies` apenas marcar `self.os_policy_dirty = true` e, no loop principal, depois de liberar o `borrow_mut`, faça um novo borrow curto só para chamar `taskbar_guard.apply(...)`. Mesmo assim mantenha o passo 1, porque o broadcast é síncrono.
6. Envolva o corpo do `wnd_proc` em `std::panic::catch_unwind(AssertUnwindSafe(|| ...))`. Em caso de `Err`, registre o erro com `tracing::error!` e retorne `DefWindowProcW(...)`. **Um panic nunca pode atravessar a fronteira `extern "system"`.**
7. Panic hook (`win11.rs` `install_taskbar_panic_hook`): use um `AtomicBool` estático `IN_EMERGENCY_RESTORE` para que `restore_native_taskbar_emergency()` não rode duas vezes. Dentro do hook, chame `SPI_SETWORKAREA` com `SPIF_UPDATEINIFILE` **sem** `SPIF_SENDCHANGE` e depois um `PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA, 0)`, que é assíncrono e não reentra.
8. `cleanup_and_exit`: hoje faz `slot.borrow_mut().take()`, o que é seguro porque o `take()` acontece antes de `restore_now()`. Mantenha assim: retire o estado do `RefCell` **antes** de chamar qualquer API Win32.

**Critério de aceite:**
- Alternar auto-hide 20× seguidas pelo menu de contexto e por Ajustes: nenhum crash.
- "Sair", `Ctrl+Alt+Shift+R` e mudanças de Ajustes com `reserve_work_area = true`: nenhum crash.
- `grep -n "\.borrow_mut()\|\.borrow()" crates/dock-app/src/win_runtime.rs` só encontra usos **fora** do `wnd_proc`, sem nenhuma chamada Win32 enquanto o borrow está ativo.

---

## P0-2 · Parte superior sobrepondo janelas (Pílula de Status)

**Sintoma:** janelas maximizadas ficam **embaixo** da Pílula de Status, que é sempre visível (topmost) no canto superior direito. Os botões minimizar/maximizar/**fechar** ficam cobertos. Clicar no "X" aciona a pílula (Win+N / Win+A) em vez de fechar a janela.

**Onde:**
- `crates/dock-core/src/layout.rs:492` → `work_area_inset()` só reserva a borda do dock; **topo sempre 0**
- `crates/dock-render/src/scene.rs:81-83` → `StatusPillScene::build`: `height = 34.0`, `margin = 10.0`, `y = margin`
- `crates/dock-app/src/controller.rs:72` → `apply_os_policies`

**Causa:** a pílula ocupa `y ∈ [10, 44]` (lógico) numa overlay `WS_EX_TOPMOST` de tela cheia, mas a work area do Windows não reserva nada no topo.

**Correção passo a passo:**
1. Crie constantes compartilhadas em `dock-core` (por exemplo em `layout.rs` ou num novo `metrics.rs`) e use-as em `scene.rs` no lugar dos números mágicos:
   ```rust
   pub const STATUS_PILL_MARGIN: f32 = 10.0;
   pub const STATUS_PILL_HEIGHT: f32 = 34.0;
   pub const STATUS_PILL_GAP: f32 = 6.0;
   pub const STATUS_PILL_TOP_INSET: f32 = STATUS_PILL_MARGIN + STATUS_PILL_HEIGHT + STATUS_PILL_GAP; // 50
   ```
2. Reescreva `work_area_inset` para calcular **topo e borda do dock de forma independente**:
   ```rust
   pub fn work_area_inset(&self, config: &DockConfig) -> (f32, f32, f32, f32) {
       let top = if config.show_status_pill { STATUS_PILL_TOP_INSET } else { 0.0 };
       let dock = if config.auto_hide || !config.reserve_work_area {
           0.0
       } else {
           match config.position {
               DockPosition::Bottom => self.pill_rect.height + config.edge_margin + 4.0,
               DockPosition::Left | DockPosition::Right => self.pill_rect.width + config.edge_margin + 4.0,
           }
       };
       match config.position {
           DockPosition::Bottom => (0.0, top, 0.0, dock),
           DockPosition::Left => (dock, top, 0.0, 0.0),
           DockPosition::Right => (0.0, top, dock, 0.0),
       }
   }
   ```
   A reserva do topo vale **inclusive com auto-hide ligado**, porque a pílula não se esconde.
3. Garanta que `apply_os_policies()` seja chamado quando `show_status_pill` mudar (Ajustes e qualquer toggle).
4. Atualize/adicione testes em `layout.rs`: com `show_status_pill = true` → `inset.1 == 50.0`; com `false` → `inset.1 == 0.0`; com `auto_hide = true` e pílula ligada → `(0, 50, 0, 0)`.
5. Verifique o efeito em `TaskbarGuard::apply` (`bridge.rs:59`): com a pílula ligada, `has_inset` passa a ser sempre `true`, e isso interage com P0-3 e P1-6. Faça os três juntos.

**Critério de aceite:**
- Com a configuração padrão, uma janela maximizada começa em `y ≈ 50 * dpi` e os botões de fechar/maximizar podem ser clicados.
- Desligar a pílula em Ajustes devolve o topo imediatamente.
- Os testes novos de `work_area_inset` passam.

---

## P0-3 · Faixa morta embaixo com auto-hide (ou `reserve_work_area` desligado)

**Sintoma:** com auto-hide ligado, janelas maximizadas param ~48px antes do fim da tela, e sobra uma faixa vazia onde ficava a taskbar nativa.

**Onde:** `crates/dock-win32/src/win11.rs:241` (`restore_work_area`) e `crates/dock-win32/src/bridge.rs:69-73` (`TaskbarGuard::apply`).

**Causa:** quando o inset é zero, `apply` chama `restore_work_area()`, que restaura `ORIGINAL_WORK_AREA`. Esse valor foi capturado na inicialização, **com a taskbar nativa ainda visível**, e pode até ser resquício de uma execução anterior que foi morta.

**Correção passo a passo:**
1. Separe dois conceitos no `OsBridge`/`TaskbarGuard`:
   - **Durante a execução:** se a taskbar nativa estiver oculta, a work area deve ser `retângulo do monitor − inset` (o inset de P0-2 já inclui o topo da pílula). Mesmo com inset `(0,0,0,0)`, chame `set_work_area_inset((0,0,0,0))`, que resulta no monitor inteiro, em vez de `restore_work_area()`.
   - **Na saída/restauração** (`restore_now`, `Drop`, emergência): aí sim restaure a work area original (ver P1-7).
2. Em `TaskbarGuard::apply`, quando `hide_taskbar == true`, **sempre** aplique `set_work_area_inset(inset)`, já com o cache de P1-6. Quando `hide_taskbar == false` e não há inset, use `restore_work_area()`.
3. Use `GetMonitorInfoW(MonitorFromWindow(hwnd_dock, MONITOR_DEFAULTTOPRIMARY)).rcMonitor` como base, em vez de `(0, 0, SM_CXSCREEN, SM_CYSCREEN)`.

**Critério de aceite:** com auto-hide ligado e a pílula ligada, uma janela maximizada vai de `y = 50*dpi` até a **borda inferior real** da tela. Ao sair do dock, a taskbar nativa volta e as janelas maximizadas param acima dela.

---

## P0-4 · Preview não aparece: apps fixados nunca são detectados como abertos

**Sintoma:** Explorer, Edge e Terminal (fixados por padrão) **nunca** mostram o ponto de "em execução" nem o preview no hover. Aparece um ícone **duplicado** na seção de apps abertos, e clicar no ícone fixado abre uma nova instância. O mesmo vale para `.lnk` arrastados do Explorer.

**Onde:**
- `crates/dock-core/src/state.rs:262-272` → `rebuild_items`: `windows_by_key.remove(&key)`
- `crates/dock-core/src/state.rs:142` → `normalize_app_key`
- `crates/dock-win32/src/win11.rs:335` → `enumerate_windows`: `normalize_app_key(None, &exe_path)`
- `crates/dock-core/src/config.rs:198-225` → pins padrão com AUMID (`"MSEdge"`, `"Microsoft.Windows.Explorer"`, `"Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"`)

**Causa:** a chave do item fixado vem do AUMID (`"msedge"`, `"microsoft.windows.explorer"`…), mas a chave da janela vem do **nome do executável** (`"msedge.exe"`, `"explorer.exe"`, `"windowsterminal.exe"`). As chaves nunca coincidem, então `is_running()` fica sempre `false` e `tick()` nunca define `preview_item_id`.

**Correção passo a passo:**
1. **Ler o AUMID real de cada janela** em `enumerate_windows` (`win11.rs`):
   - `SHGetPropertyStoreForWindow(hwnd, &IPropertyStore::IID)` → `GetValue(&PKEY_AppUserModel_ID)` → string. As features `Win32_UI_Shell_PropertiesSystem` e `Win32_System_Com` já estão no `Cargo.toml`.
   - Para apps UWP hospedados em `ApplicationFrameHost.exe`, procure a janela filha `Windows.UI.Core.CoreWindow` (`FindWindowExW`) e use o PID/AUMID **dela**. Caso contrário todo app UWP vira "applicationframehost.exe".
   - Se não houver AUMID, use `GetApplicationUserModelId(process_handle, …)` (kernel32). Em último caso, deixe vazio.
2. **Guardar as duas identidades** em `WindowInfo`: adicione `aumid: Option<String>` (normalizado em minúsculas) e mantenha `app_id` = nome do executável em minúsculas. Atualize o `MockOsBridge` e os helpers de teste (`sample_window`).
3. **Comparar por qualquer uma das identidades** em `rebuild_items`. Substitua o `HashMap<String, Vec<WindowInfo>>` por uma busca que considere o item fixado como correspondente quando:
   - `pinned_aumid == window.aumid`, **ou**
   - `exe_filename(pinned.exec_path resolvido) == window.app_id`.

   Crie uma função pura e testável em `dock-core`:
   ```rust
   pub fn pinned_matches_window(pinned: &PinnedAppConfig, resolved_exe: &str, w: &WindowInfo) -> bool
   ```
   Cada janela só pode ser reivindicada por **um** item (marque como "claimed" para não duplicar).
4. **Resolver o executável dos pins:**
   - `.lnk`: resolva o alvo com `IShellLinkW` + `IPersistFile::Load` + `GetPath`. Faça isso uma vez e guarde em cache, no controller ou numa função do `OsBridge` como `resolve_shortcut_target`.
   - `wt.exe` (alias de execução em `%LOCALAPPDATA%\Microsoft\WindowsApps`): a janela real é `WindowsTerminal.exe`. Use o AUMID para casar, ou mantenha um pequeno mapa de aliases `{"wt.exe" → "windowsterminal.exe"}`.
   - `explorer.exe`: as janelas do Explorer têm o AUMID `Microsoft.Windows.Explorer`, então o passo 1 resolve.
5. **Testes em `state.rs`** (os atuais passam por engano, porque o mock usa `app_id "MSEdge"`). Adicione:
   - janela `{app_id: "msedge.exe", aumid: Some("msedge")}` → o pin "edge" fica `is_running()`;
   - janela `{app_id: "msedge.exe", aumid: None}` → também casa, pelo nome do exe;
   - janela `{app_id: "windowsterminal.exe", aumid: Some("microsoft.windowsterminal_8wekyb3d8bbwe!app")}` → casa com o pin Terminal;
   - nenhum item `run:msedge.exe` duplicado é criado.

**Critério de aceite:** com Edge, Explorer, Terminal e Bloco de Notas abertos, cada pin padrão mostra o ponto de execução, **não há ícones duplicados**, clicar no ícone foca a janela existente e o hover define `preview_item_id`.

---

## P0-5 · Preview vazio: sem miniatura, título ou botão fechar

**Sintoma:** ao passar o mouse sobre um app aberto aparece, no máximo, uma **caixa translúcida vazia**.

**Onde:**
- `crates/dock-render/src/scene.rs:473-520` → `build_dock_scene`, bloco "7. Live Window Preview": só faz `sprites.push` do `container_rect`; os `cards` são usados apenas no hit-test
- `crates/dock-win32/src/win11.rs:401` → `capture_window_rgba` existe, mas **ninguém chama**
- `crates/dock-render/src/gpu.rs` → não existe caminho de textura para imagens de janela

**Correção passo a passo:**

**Etapa A: desenhar os cards (rápido, faça primeiro)**
1. Para cada `WindowPreviewCard`, desenhe:
   - fundo do card (sprite branco com `palette.popup_bg_rgba` mais claro e cantos de 10px);
   - **título** com `push_label_sprite` (`scene.rs:575`), truncado com "…" na largura do card menos 32px;
   - **botão fechar**: círculo em `close_rect` + glifo "×" (label ou dois sprites finos rotacionados);
   - área da miniatura: `Rect(card.x + 8, card.y + 28, card_w - 16, card_h - 36)`. Por enquanto use o **ícone do app** centralizado como placeholder (UV do atlas pelo `item.id`).
2. Destaque o card sob o cursor (borda ou brilho) para indicar que ele pode ser clicado.

**Etapa B: miniaturas reais (recomendado: PrintWindow + texturas dedicadas)**
1. Crie em `dock-render` um `WindowThumbnailCache`: `HashMap<u64 /*hwnd*/, (wgpu::Texture, wgpu::BindGroup, Instant)>`, **separado do atlas**. O atlas só cresce (ver P3-4) e não deve receber imagens de janela.
2. Quando `preview_item_id` passar de `None` para `Some(id)` (detecte no controller), chame `os.capture_window_rgba(hwnd)` para cada janela do item (máximo 6). **Reduza no CPU** para ~2× o tamanho do card (no máximo 392×256) antes do upload. Use `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT /*=2*/)` em `capture_window_rgba`, para que janelas DX/UWP não saiam pretas.
3. Janelas **minimizadas** não podem ser capturadas (saem pretas). Guarde a última captura feita antes de minimizar (ver P3-1, mesmo cache) ou use o ícone grande como fallback.
4. No `GpuDockRenderer`, adicione um passe de sprites "texturizados por instância": um draw call por miniatura, com o bind group da textura dela. Pode reutilizar o `sprite_pipeline` trocando o bind group.
5. Expanda `WindowPreviewPopup` com `thumb_rect` por card e um campo `thumbnail_key: Option<u64>`.
6. Limpe do cache as janelas que não existem mais (após `poll_os_state`) e as entradas sem uso há mais de 30s.

**Alternativa (melhor qualidade, mais trabalho):** miniaturas ao vivo via DWM (`DwmRegisterThumbnail` + `DwmUpdateThumbnailProperties`) numa **pequena janela popup separada, não-layered**, `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, posicionada sobre `container_rect * dpi`. Miniaturas DWM **não renderizam** dentro da overlay `WS_EX_LAYERED` + `UpdateLayeredWindow`. Só adote essa alternativa depois de concluir a Etapa B.

**Critério de aceite:** passar o mouse sobre o Bloco de Notas com 2 janelas abertas mostra 2 cards com miniatura, título e "×". Clicar no card foca a janela e clicar no "×" a fecha.

---

## P0-6 · Preview some antes de o mouse chegar nele

**Sintoma:** o preview aparece, mas desaparece quando o mouse sobe do ícone em direção a ele. Nunca dá para clicar nos cards.

**Onde:**
- `crates/dock-render/src/scene.rs:491` → `let y = (anchor.1 - total_h - 32.0).max(12.0);` (e `anchor.y = icon.y - 12`), o que deixa um **vão de 44px**
- `crates/dock-core/src/state.rs:743-748` → `preview_item_id` é recalculado **somente** pelo hit-test do ícone
- `win_runtime.rs` → o vão não é interativo (`HTTRANSPARENT`), o cursor "cai" para a janela de baixo e `WM_MOUSELEAVE` limpa `cursor_pos`

**Correção passo a passo:**
1. **Encoste o popup no ícone:** `let y = (anchor.1 - total_h - 4.0).max(12.0);`, ou crie uma **ponte de hover** (`hover_bridge_rect`) do topo do ícone até a base do popup, com a largura do ícone ou do popup.
2. Torne a ponte interativa: em `controller.is_point_interactive` (`controller.rs:186`), retorne `true` também para `preview.hover_bridge_rect.contains(px, py)`. Assim o `WM_NCHITTEST` devolve `HTCLIENT` e a janela continua recebendo `WM_MOUSEMOVE`.
3. **Manter o preview aberto** em `DockState::tick` (`state.rs:743`): se o cursor estiver dentro do `container_rect` do preview ou da ponte, **mantenha** o `preview_item_id` atual em vez de recalcular pelo ícone. Como o `tick` está em `dock-core` e o retângulo vem da cena, guarde em `DockState` um `preview_hold_rect: Option<Rect>`, preenchido pelo controller após montar a cena.
4. **Período de tolerância:** adicione `preview_hide_timer: f32`. Quando o cursor sair do ícone, do popup e da ponte, só zere `preview_item_id` depois de **300ms**. Se o cursor voltar para outro ícone em execução, troque imediatamente.
5. Adicione um atraso de abertura de ~150–250ms (estilo macOS) para o preview não piscar ao passar o mouse rápido pela dock. É opcional, mas recomendado.
6. Teste em `dock-core`: cursor no ícone → preview aberto; cursor no `preview_hold_rect` → continua aberto; cursor fora por 0,2s → aberto; por 0,35s → fechado.

**Critério de aceite:** dá para sair do ícone, subir até o preview e clicar em qualquer card ou no "×" sem que ele suma.

---

# FASE P1 — Perda de dados e estabilidade

## P1-1 · Lixeira apaga arquivos permanentemente

**Onde:** `crates/dock-win32/src/win11.rs:559` → `move_to_recycle_bin`.

**Causa:** usa `FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT` **sem** `FOF_WANTNUKEWARNING`. Arquivos de USB, rede, drives sem Lixeira ou acima da cota são **destruídos sem aviso**.

**Correção:**
1. Adicione `FOF_WANTNUKEWARNING` às flags, para que o Shell avise antes de apagar definitivamente.
2. **Ou (preferível):** migre para `IFileOperation` com `FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING` e trate a recusa do usuário.
3. Verifique `SHFILEOPSTRUCTW.fAnyOperationsAborted` e o retorno. Em caso de falha ou cancelamento, registre com `tracing::warn!` e **não** atualize o status da Lixeira como se tivesse funcionado.

**Aceite:** arrastar um arquivo de um pendrive para a Lixeira do dock mostra o aviso "será excluído permanentemente" e cancelar mantém o arquivo.

---

## P1-2 · `config.toml` corrompido impede o dock de iniciar

**Onde:** `crates/dock-core/src/config.rs:282` (`save` com `fs::write`) e `crates/dock-app/src/main.rs:64` (erro de parse é fatal).

**Correção:**
1. **Gravação atômica:** escreva em `config.toml.tmp`, faça `sync_all()` e depois `fs::rename(tmp, path)`. No Windows, o `std::fs::rename` usa `MoveFileExW` com `MOVEFILE_REPLACE_EXISTING` e sobrescreve o destino.
2. **Parse tolerante:** em `main.rs`, se `from_toml` falhar, renomeie o arquivo para `config.toml.bad-<timestamp>`, registre com `tracing::error!`, use `DockConfig::default()` e salve. Erro fatal só se nem o padrão puder ser gravado.
3. Adicione `#[serde(default)]` no nível da struct `DockConfig` (se ainda não houver) para tolerar campos ausentes de versões antigas. Para enums com valores desconhecidos, use um `deserialize_with` que caia no padrão.
4. Testes: TOML truncado → carrega o padrão e cria o `.bad`; campo enum desconhecido → usa o valor padrão daquele campo.

**Aceite:** truncar o `config.toml` manualmente e abrir o dock: ele abre com o padrão e o arquivo ruim fica salvo como backup.

---

## P1-3 · "Ajustes do Dock" abre só uma vez por sessão

**Onde:** `crates/dock-settings/src/window.rs:223` e `crates/dock-app/src/win_runtime.rs:204-217`.

**Causa:** o winit 0.30 permite **um único `EventLoop` por processo**. Na segunda abertura, `EventLoop::builder().build()` retorna `Err(RecreationAttempt)`, a thread morre em silêncio e ninguém lê o `Result` do `JoinHandle`.

**Correção:**
1. Crie o event loop de Ajustes **uma única vez**, numa thread de longa duração (lazy, na primeira abertura), e guarde um `EventLoopProxy<SettingsCommand>`.
2. Defina `enum SettingsCommand { Open { config: DockConfig, dark: bool }, Close, ConfigUpdated(DockConfig) }`. Ao fechar a janela, **destrua a janela/superfície wgpu, mas não o loop** (para manter "0 MB extra" o mais próximo possível, libere `egui`/`wgpu` ao fechar).
3. Para abrir de novo, faça `proxy.send_event(SettingsCommand::Open { .. })` e, no `ApplicationHandler::user_event`, crie a janela.
4. Registre erros: quando a thread terminar, faça `join()` e `tracing::error!` do `Err`.
5. **Atenção no Windows:** o winit exige `EventLoopBuilderExtWindows::with_any_thread(true)` para rodar fora da thread principal. Mantenha isso.

**Aceite:** abrir e fechar Ajustes 5× seguidas: a janela aparece todas as vezes.

---

## P1-4 · Ajustes revertem pins e mudanças feitas no dock

**Onde:** `crates/dock-app/src/controller.rs:137` (`SettingsEvent::ConfigChanged(new_cfg)` → `apply_config(new_cfg)`).

**Causa:** o painel envia o `draft` inteiro, um snapshot de quando foi aberto. Pins, reordenações, arquivos soltos e auto-hide alternado pelo menu de contexto **são sobrescritos** e gravados em disco.

**Correção (escolha uma, a primeira é a recomendada):**
1. **Mesclar campos:** ao receber `ConfigChanged(new_cfg)`, preserve do config vivo `pinned_apps` e todo campo que o painel **não edita**:
   ```rust
   let mut merged = new_cfg;
   merged.pinned_apps = self.state.config.pinned_apps.clone();
   // + outros campos que o painel não expõe
   self.state.apply_config(merged);
   ```
2. **Eventos por campo:** `SettingsEvent::SetIconSize(f32)`, `SetAutoHide(bool)`… Dá mais trabalho, mas é o mais correto.
3. Em qualquer opção, quando o dock alterar o config (menu de contexto, hotkey, pin), envie `SettingsCommand::ConfigUpdated(cfg)` ao painel (ver P1-3) para atualizar o `draft`.
4. Teste no controller: abrir Ajustes → fixar um app → enviar `ConfigChanged(draft antigo)` → o pin permanece.

---

## P1-5 · Duas instâncias simultâneas

**Onde:** `crates/dock-app/src/main.rs:70`.

**Causa:** o autostart vem ligado por padrão. Se o usuário também abrir o exe manualmente, surgem duas overlays e dois `TaskbarGuard`, e o segundo `RegisterHotKey` falha em silêncio. Ao sair, a work area fica encolhida.

**Correção:**
1. No início do `main` (depois do parse da CLI e **antes** de `Win11Bridge::new()`), crie `CreateMutexW(None, true, w!("Local\\DockWin11.SingleInstance"))`.
2. Se `GetLastError() == ERROR_ALREADY_EXISTS`:
   - se for `--open-settings` (ou sem flags), encontre a janela existente (`FindWindowW(w!("DockWin11OverlayWindow"), None)`) e envie `PostMessageW(hwnd, WM_APP_OPEN_SETTINGS, …)`. No `wnd_proc`, trate a mensagem com `open_settings_requested = true`;
   - saia com código 0.
3. `--restore-taskbar`, `--install-autostart` e `--uninstall-autostart` devem funcionar **mesmo** com outra instância aberta: não aplique o mutex nesses caminhos.
4. Mantenha o handle do mutex vivo até o fim do processo.

**Aceite:** abrir o exe duas vezes resulta em uma única dock, e a segunda execução abre os Ajustes da primeira.

---

## P1-6 · Excesso de broadcasts, gravações no registro e no disco

**Onde:** `crates/dock-win32/src/bridge.rs:69` (`TaskbarGuard::apply`) e `crates/dock-app/src/controller.rs:130-145` (`drain_settings_events`).

**Causa:** cada evento (~60/s ao arrastar um slider) faz `SPI_SETWORKAREA` + `WM_SETTINGCHANGE` para **todas** as janelas do sistema, regrava a chave `Run` do HKCU e regrava o `config.toml`.

**Correção:**
1. `TaskbarGuard`: guarde `last_inset: Option<(f32, f32, f32, f32)>` e só chame `set_work_area_inset` quando o valor mudar (compare com tolerância de 0,5px). Zere o cache em `restore_now`.
2. `apply_os_policies`: só chame `set_autostart` quando `start_with_windows` mudar. Guarde o último valor aplicado no controller.
3. `drain_settings_events`: drene **todos** os eventos, guarde apenas o **último** `ConfigChanged` e aplique uma vez por tick.
4. **Debounce do save:** marque `config_dirty = true` com `dirty_since = Instant::now()` e salve no loop quando passarem 500ms sem novas mudanças. Na saída, salve imediatamente se estiver sujo.

**Aceite:** arrastar o slider de opacidade por 2s gera no máximo 1–2 broadcasts e uma gravação do config ao soltar. Confirme pelos logs `tracing`.

---

## P1-7 · `--restore-taskbar` não restaura a área de trabalho

**Onde:** `crates/dock-win32/src/win11.rs:93` (`restore_native_taskbar_emergency`) e `crates/dock-app/src/main.rs:42`.

**Causa:** `ORIGINAL_WORK_AREA` é um `OnceLock` preenchido só em `Win11Bridge::new()`, e o caminho `--restore-taskbar` nunca chama essa função. Com isso, o `SPI_SETWORKAREA` de restauração é pulado.

**Correção:**
1. **Persistir o original:** em `Win11Bridge::new()`, se **não** existir `%LOCALAPPDATA%\dock-win11\original_workarea.json`, grave o rect atual (capturado com a taskbar visível). Apague o arquivo numa saída limpa.
2. No caminho de emergência, quando `ORIGINAL_WORK_AREA.get()` for `None`: leia o arquivo persistido. Se ele não existir, **reconstrua**: `GetMonitorInfoW(primary).rcMonitor` menos o retângulo de `Shell_TrayWnd` (depois de `ShowWindow(SW_SHOW)`, use `GetWindowRect` e subtraia pela borda em que a taskbar está). A alternativa mais simples é `SHAppBarMessage(ABM_GETTASKBARPOS)`.
3. Cuidado: se o arquivo persistido for de uma execução anterior que morreu, ele continua válido. Esse é justamente o objetivo.

**Aceite:** matar o dock pelo Gerenciador de Tarefas e rodar `dock-win11.exe --restore-taskbar`: a taskbar volta **e** as janelas maximizadas ocupam até o topo da taskbar.

---

## P1-8 · Panic na thread de Ajustes devolve a taskbar nativa para sempre

**Onde:** `crates/dock-win32/src/win11.rs:108` (`install_taskbar_panic_hook`).

**Causa:** o hook é global do processo. Um panic do wgpu, egui ou `caps.formats[0]` na thread de Ajustes mostra a taskbar, mas o `TaskbarGuard.taskbar_hidden` continua `true`, então o `apply` nunca volta a escondê-la.

**Correção:**
1. Em `install_taskbar_panic_hook`, grave `std::thread::current().id()` da thread principal num `OnceLock<ThreadId>`. No hook, só chame `restore_native_taskbar_emergency()` se o panic ocorrer **na thread principal**. Para as outras threads, apenas registre o erro.
2. Na thread de Ajustes, envolva o loop em `catch_unwind` e, em caso de panic, envie `SettingsEvent::CloseRequested` (ou um novo `Crashed`) ao controller.
3. Troque `caps.formats[0]` (`dock-settings/src/window.rs:90`) por `caps.formats.first().copied().ok_or(...)?`.
4. Registre `device.on_uncaptured_error(...)` no wgpu do Ajustes para logar em vez de entrar em pânico.

**Aceite:** forçar um panic na thread de Ajustes (por exemplo um `panic!` temporário num botão) fecha os Ajustes, mas a dock continua com a taskbar nativa oculta.

---

# FASE P2 — Interação

## P2-1 · Arrastar ícone para fora não faz "poof" e o drag fica preso

**Onde:** `crates/dock-app/src/win_runtime.rs:324-345` (`WM_LBUTTONDOWN/UP`) e `controller.on_mouse_leave`.

**Causa:** sem `SetCapture`, quando o cursor passa por pixels com alpha 0 (o que é necessário, porque `is_detached_for_removal` exige 90px acima da pílula), `WM_MOUSEMOVE`/`WM_LBUTTONUP` vão para a janela de baixo. O `drag` continua `Some` para sempre.

**Correção:**
1. Em `WM_LBUTTONDOWN`, quando um item for pressionado (`pending_drag_start` armado), chame `SetCapture(hwnd)`.
2. Em `WM_LBUTTONUP`, chame `ReleaseCapture()` **depois** de processar `on_left_mouse_up`.
3. Trate `WM_CAPTURECHANGED` com `controller.cancel_drag()`: crie esse método para limpar `drag` e `pending_drag_start` sem reordenar.
4. Enquanto houver captura, `on_mouse_leave` **não** deve encerrar o drag.
5. Lembre do P0-1: use `try_borrow_mut` nesses braços e **não** chame `SetCapture`/`ReleaseCapture` com o borrow ativo, porque eles disparam `WM_CAPTURECHANGED` de forma síncrona.

**Aceite:** arrastar o Bloco de Notas 150px para cima e soltar faz o poof e o ícone sai. Soltar dentro da dock reordena. `Esc` ou perda de captura cancelam o drag.

---

## P2-2 · Soltar arquivo na Lixeira fixa o arquivo como app

**Onde:** `crates/dock-app/src/win_runtime.rs:374` → `cursor_pos.unwrap_or((960.0, 1020.0))`.

**Causa:** durante um drag OLE a dock não recebe `WM_MOUSEMOVE`, então `cursor_pos` fica `None` ou desatualizado. O fallback fixo cai no meio da dock em 1080p, ou fora da tela em 125%/150%.

**Correção:**
```rust
let mut pt = POINT::default();
let _ = DragQueryPoint(hdrop, &mut pt);   // coordenadas do cliente (px físicos)
// …depois do DragFinish e já com try_borrow_mut:
let px = pt.x as f32 / rt.dpi_scale;
let py = pt.y as f32 / rt.dpi_scale;
rt.controller.on_external_file_drop(&dropped, px, py);
```
Chame `DragQueryPoint` **antes** de `DragFinish`. Remova o fallback `(960, 1020)`.

**Aceite:** em 1920×1080 com 150% de escala, soltar `report.pdf` sobre a Lixeira manda o arquivo para a Lixeira. Soltar sobre a área de apps fixa o arquivo.

---

## P2-3 · Clicar no dock rouba o foco do app em uso

**Onde:** `crates/dock-app/src/win_runtime.rs:96` (`ex_style`) e a ausência de tratamento para `WM_MOUSEACTIVATE`.

**Correção:**
1. `let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_ACCEPTFILES | WS_EX_NOACTIVATE;`
2. No `wnd_proc`: `WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize)`.
3. Isso conserta também "clicar no app focado para minimizar" (`controller.rs:413`), que depende de `is_focused`.

**Aceite:** digitando no Bloco de Notas, clicar com o botão direito na dock e escolher uma opção não tira o foco do Bloco de Notas. Clicar no ícone do Bloco de Notas focado o **minimiza**.

---

## P2-4 · Dock à esquerda/direita: popups cobrem os ícones

**Onde:** `crates/dock-render/src/scene.rs` → tooltip (~348), preview (~490), stack fan/grid e menu de contexto. Todos usam `anchor.0` centrado e crescem para cima (`anchor.1 - h`).

**Correção:**
1. Crie um helper único em `scene.rs`:
   ```rust
   fn place_popup(layout: &DockLayout, icon: Rect, w: f32, h: f32, gap: f32) -> Rect {
       match layout.position {
           DockPosition::Bottom => Rect::new(icon.center_x() - w * 0.5, layout.pill_rect.y - h - gap, w, h),
           DockPosition::Left   => Rect::new(layout.pill_rect.right() + gap, icon.center_y() - h * 0.5, w, h),
           DockPosition::Right  => Rect::new(layout.pill_rect.x - w - gap, icon.center_y() - h * 0.5, w, h),
       }
       .clamp_to(12.0, 12.0, layout.screen_width - 12.0, layout.screen_height - 12.0)
   }
   ```
   Crie `Rect::clamp_to` se não existir.
2. Use o helper para tooltip, preview, stack e menu de contexto.
3. A ponte de hover do P0-6 também deve seguir a orientação: horizontal para Left/Right.
4. Testes de cena: para cada posição, o retângulo do popup **não intersecta** o `pill_rect`.

---

## P2-5 · Stack em Grade (Downloads) aparece vazio

**Onde:** `crates/dock-render/src/scene.rs:410` → ramo Grid de `StackDisplayStyle`.

**Causa:** com mais de 9 itens, `Auto` vira Grid, e esse ramo só desenha o container. Os tiles existem para o hit-test, mas não têm sprite, ícone nem nome.

**Correção:** para cada card da grade, desenhe (como o ramo Fan já faz):
1. fundo do tile (ao passar o mouse, um destaque mais claro);
2. ícone do arquivo pelo atlas (se não houver, um placeholder genérico de documento ou pasta);
3. nome com `push_label_sprite`, truncado com "…" para caber na largura do tile, em no máximo 2 linhas ou 1 linha com elipse;
4. se houver mais itens do que cabem, um botão "Abrir no Explorador" no rodapé (opcional).

**Aceite:** Downloads com 15 arquivos mostra uma grade 4×4 com ícones e nomes, e clicar abre o arquivo correto.

---

# FASE P3 — Visual e desempenho

## P3-1 · Animação Genie desenha o atlas inteiro em vez da janela

**Onde:** `crates/dock-render/src/gpu.rs:629`: o pipeline genie usa `atlas_bind_group` como `window_tex`, com UVs 0..1, ou seja, o atlas inteiro de 2048².

**Correção:**
1. Reaproveite o `WindowThumbnailCache` do P0-5: **antes** de `ShowWindow(SW_MINIMIZE)`, capture a janela com `capture_window_rgba` (PrintWindow, `PW_RENDERFULLCONTENT`), reduza para no máximo 1024px de lado e faça o upload numa textura própria com bind group próprio.
2. A animação (`enqueue_minimize_animation`) passa a carregar a chave dessa textura. O genie pipeline usa o bind group dela.
3. Guarde essa captura também para a animação de **Restore** e para o preview de janelas minimizadas.
4. Sem captura disponível: **não desenhe a malha**. Use a animação Scale com o ícone do app.

**Aceite:** minimizar o Edge pela dock mostra a imagem da própria janela "escorrendo" para o ícone.

---

## P3-2 · Restaurar janela anima a partir de (-32000, -32000)

**Onde:** `crates/dock-app/src/controller.rs:427` (usa `first_win.rect`) e `win11.rs:317-326` (janelas minimizadas reportam a posição icônica).

**Correção:**
1. Em `enumerate_windows`, para janelas com `IsIconic`, use `GetWindowPlacement(hwnd).rcNormalPosition`, convertido para lógico com o `dpi`, como `rect`. Atenção: `rcNormalPosition` está em **coordenadas de workspace**. Some o offset da work area (`rcWork.left/top` do monitor) para converter para coordenadas de tela.
2. Alternativa ou complemento: guarde no controller o rect de cada hwnd no momento do minimize e use-o no restore.

**Aceite:** minimizar o Bloco de Notas e clicar no ícone faz a animação crescer do ícone até a posição original da janela.

---

## P3-3 · Readback da tela inteira a cada frame

**Onde:** `crates/dock-render/src/gpu.rs:543-686` (`render`: textura do tamanho da tela + `copy_texture_to_buffer` + `device.poll(Wait)` + `UpdateLayeredWindow` full-screen) e `win_runtime.rs:381-388` (o timer de 300ms força `needs_render = true`).

**Correção (em etapas, da mais barata para a mais cara):**
1. **Renderizar só quando algo muda:** `poll_os_state()` deve retornar `bool`, verdadeiro apenas se janelas, tema, Lixeira, relógio (minuto) ou bateria mudaram. Só então ligue `needs_render`.
2. **Reduzir a área:** dimensione a janela layered e a render target para o **bounding box** da dock (pílula + espaço da magnificação + popups abertos), e não para a tela inteira. Reposicione com `UpdateLayeredWindow(pptDst, psize)`. A Pílula de Status pode virar uma **segunda janela layered pequena**, o que também ajuda no P0-2.
3. **Ideal (longo prazo):** trocar o readback + `UpdateLayeredWindow` por swapchain **DirectComposition** (`IDCompositionDevice` + `CreateSwapChainForComposition` com `DXGI_ALPHA_MODE_PREMULTIPLIED`), como o README promete.

**Aceite:** em repouso, o uso de CPU/GPU fica perto de 0% (sem render a cada 300ms). Em 4K, a magnificação roda sem quedas visíveis.

---

## P3-4 · Texto com cor errada após trocar o tema; atlas que só cresce

**Onde:** `crates/dock-render/src/scene.rs:575-600` (`push_label_sprite` usa a chave `txt:{text}` **sem a cor**) e `crates/dock-render/src/atlas.rs:107` (sem eviction).

**Correção:**
1. **Chave com cor:** `format!("txt:{:08x}:{}", rgba_u32, text)`. Melhor ainda: rasterize o texto **em branco** e aplique a cor como tint no shader (`SpriteInstance.color`). Assim a chave independe da cor e a troca de tema não exige rasterizar de novo.
2. **Atlas separado para texto** (rotativo): relógio, nomes de arquivo e tooltips mudam muito. Guarde-os num atlas de texto próprio com política LRU ou "limpa tudo quando encher e reinsere o que está visível no frame".
3. **Eviction/rebuild do atlas de ícones:** quando `insert` retornar `None`, limpe o atlas, reinsira os ícones dos itens visíveis e reenvie a textura inteira. Registre em `tracing::info!`.
4. Ao mudar o tema (`system_is_dark` mudou), invalide as entradas de texto se não usar o tint.

**Aceite:** trocar o Windows de escuro para claro com o dock aberto deixa todos os textos legíveis em até 1 frame. Um teste em `atlas.rs` que insere até lotar e então insere mais um verifica que o atlas é reconstruído e o novo item aparece.

---

## P3-5 · Label mais largo que o atlas corrompe texels ou causa panic

**Onde:** `crates/dock-render/src/atlas.rs:102` (`insert`) e `atlas.rs:141` (`insert_text_label`).

**Causa:** `insert` não rejeita `w + pad > width`. O `copy_from_slice` de cada linha passa do fim da linha (corrompe os vizinhos) ou do fim do buffer (panic, que hoje aborta o processo; ver P0-1).

**Correção:**
1. No começo de `insert`: `if w + 2 * pad > self.width || h + 2 * pad > self.height { return None; }`.
2. Em `insert_text_label`: limite a largura máxima, por exemplo 512px lógicos, e **trunque com "…"** antes de rasterizar (meça com `fontdue` e corte caractere a caractere).
3. Testes: inserir uma imagem com `w = width + 1` retorna `None` sem panic; um label de 255 caracteres "W" sai truncado e com largura ≤ limite.

---

# Checklist final de validação (Windows 11 real)

Execute **todas** as verificações a seguir depois de concluir as fases. Reporte o resultado de cada uma.

- [ ] Alternar auto-hide 20× (menu e Ajustes): **sem crash**.
- [ ] Janela maximizada: começa abaixo da Pílula de Status e termina acima da dock (ou na borda inferior com auto-hide).
- [ ] Botões fechar/maximizar de janelas maximizadas podem ser clicados.
- [ ] Edge, Explorer, Terminal e Bloco de Notas abertos: pontos de execução nos pins, **sem duplicatas**.
- [ ] Hover em um app aberto mostra o preview **com miniatura, título e ×**, e dá para levar o mouse até ele e clicar.
- [ ] Clicar em um app focado o minimiza com o Genie mostrando a janela. Clicar de novo o restaura a partir da posição correta.
- [ ] Arrastar um ícone para fora: poof. Reordenar: funciona. Nenhum drag fica preso.
- [ ] Soltar um arquivo na Lixeira (inclusive com escala de 150%): vai para a Lixeira. Arquivo de pendrive: mostra o aviso.
- [ ] Abrir e fechar Ajustes 5×: abre sempre. Mudanças feitas na dock com os Ajustes abertos não são perdidas.
- [ ] Abrir o exe duas vezes: continua uma única dock.
- [ ] Matar o processo e rodar `--restore-taskbar`: taskbar e work area corretas.
- [ ] Dock à esquerda e à direita: popups ao lado da dock, sem cobrir ícones.
- [ ] Stack Downloads com mais de 9 arquivos: grade com ícones e nomes.
- [ ] Trocar tema escuro/claro: textos legíveis.
- [ ] `cargo test --workspace` e `cargo clippy --workspace --all-targets` sem falhas.

---

## Hipóteses a investigar (não confirmadas na revisão)

Os pontos abaixo **não foram verificados** e podem contribuir para a sensação de que a "parte superior sobrepõe a área de trabalho". Investigue-os só depois de corrigir o P0-2 e se o problema continuar:

- A overlay é uma janela `WS_EX_TOPMOST` do **tamanho do monitor inteiro**. O Windows pode classificá-la como "app em tela cheia" (estado `QUNS_BUSY`/"rude window"), o que silencia notificações e altera o comportamento do shell. Para confirmar, use `SHQueryUserNotificationState` com a dock aberta. A correção natural é a etapa 2 do P3-3 (janela do tamanho da dock).
- Pixels com alpha > 0 fora das áreas interativas (sombra da pílula, brilho) recebem `HTTRANSPARENT` no `WM_NCHITTEST`. Esse valor só repassa o clique para janelas **da mesma thread**, não para outros processos. Se houver cliques "engolidos" perto da pílula ou da dock, avalie alternar `WS_EX_TRANSPARENT` dinamicamente quando o cursor não estiver sobre uma área interativa.
