# Win Dock Island

Dock estilo **macOS** (Rust puro, GPU `wgpu`/DX12) **+ Dynamic Island** (Tauri 2 + React) para
**Windows 11**, num único app. Integra os projetos `dock-win11` e `win-dynamic-island`.

Os dois vêm **ligados por padrão**:

- **Dock** embaixo (ou à esquerda/direita), substituindo a barra de tarefas nativa, com os
  **ícones de status** no canto superior direito: Bandeja (ícones ocultos), Rede (Wi-Fi com
  barras de sinal, cabo ou sem conexão), Volume (ondas ou mudo), Bateria (com %, carregando ou
  baixa) e Data/Hora ("Dom 20 dez 15:45"). Cada um é um ícone separado, como na barra de menus
  do macOS. Cada ícone abre seu painel do Windows **logo abaixo dele, na barra do topo**, como
  os menus do macOS (e não embaixo, onde ficava a barra nativa). Volume e Bateria abrem as
  Configurações rápidas, alinhadas à direita com os ícones. A Rede abre a lista de redes Wi-Fi
  (no cabo, a página principal das Configurações rápidas). O `^` abre os ícones ocultos da
  bandeja, centralizados sob ele. O relógio abre a Central de Notificações e o calendário, que o
  Windows já põe à direita, do topo até a base. Um segundo clique fecha o painel. Abertas pelo
  teclado (Win+A), as Configurações rápidas também vão para o topo.
- **Dynamic Island** encaixada na **barra do topo** que a Dock reserva, centralizada no monitor
  como o notch do macOS.
- **Espaço das janelas (estilo macOS):** janelas maximizadas ficam a `window_gap` (padrão 8 px)
  das bordas da tela, da Dock e da barra do topo. A mesma medida separa a ilha da borda de cima
  e das janelas. Com 8 px, a ilha recolhida (38 px) fica em y = 8..46, as janelas começam em
  y = 54 e os ícones de status (30 px) ficam centralizados na mesma linha da ilha (y = 27).
  Ajuste em "Ajustes do Dock" → Windows ("Espaço das janelas"), de 0 a 24 px. Com 0, a ilha
  encosta no topo, como um notch.
- **Cantos arredondados em todas as janelas (estilo macOS):** o Windows 11 nunca arredonda
  janelas maximizadas. Por isso, maximizar faz um "zoom", como o botão verde do Mac: a janela
  continua normal e ocupa exatamente a área de trabalho, e o Windows desenha os cantos
  arredondados, a borda e a sombra. Maximizar de novo (botão, duplo clique na barra de título,
  Win+↑) enquanto ela ocupa a área volta ao tamanho anterior. Uma janela que já abriu ocupando
  tudo vai para 2/3 da área, centralizada. As janelas soltas também pedem cantos redondos ao DWM
  (assim, as sem moldura ficam redondas também). Janelas em tela cheia, ou que cobrem o monitor
  inteiro, ficam como o Windows desenha. Janelas encaixadas (Snap: arrastar para a borda,
  Win+←/→, Snap Layouts) viram janelas normais na zona do encaixe, como no macOS: cantos
  redondos e `window_gap` entre elas nas divisões. Arrastada para fora, a janela volta ao
  tamanho anterior ao ser solta. Ao desligar a opção ou
  fechar a Dock, as janelas em zoom voltam a ser maximizadas, com o tamanho anterior guardado.
  A opção fica em "Ajustes do Dock" → Windows e vem ligada.

```text
┌───────────────────────────── barra do topo: 8 + ilha 38 + 8 = 54 px ─────────────────────────────┐
│                  ╭──── Dynamic Island ────╮         ╭^╮ ╭wifi╮ ╭vol╮ ╭86% ▭╮ ╭Dom 20 dez 15:45╮  │
│                  ╰────────────────────────╯         ╰─╯ ╰────╯ ╰───╯ ╰─────╯ ╰────────────────╯  │
│ ┌────────────── janelas maximizadas: 8 px das bordas, da barra do topo e da Dock ──────────────┐ │
│ │                                                                                              │ │
│ └──────────────────────────────────────────────────────────────────────────────────────────────┘ │
│                              ╭──────────── Dock ────────────╮                                    │
└──────────────────────────────────────────────────────────────────────────────────────────────────┘
```

## Arquitetura

Um processo, um executável (`Win Dock Island.exe`):

| Parte | Onde | Thread |
|---|---|---|
| Host Tauri, janela da ilha, bandeja, ponte WSL | `src-tauri/` | principal (tao/WebView2) |
| Dock: overlay Win32, renderer `wgpu`, física, AppBar | `crates/dock-*` | `dock` (loop Win32 próprio) |
| Ajustes do Dock (`egui` + `winit`) | `crates/dock-settings` | `dock-settings` (sob demanda) |
| Coletor de telemetria (Node) | `collector/` | processo no WSL2 (`wsl.exe`) |

- `crates/dock-app/src/embedded.rs` sobe a Dock numa thread própria e a para com segurança.
  Ao parar, a Dock devolve a taskbar e a work area. Enquanto espera, a thread principal atende
  as mensagens *enviadas* (o broadcast síncrono da work area), o que evita deadlock.
- Um panic na thread da Dock ou na thread principal restaura a taskbar nativa. Um panic numa
  thread da ilha ou dos Ajustes não restaura, porque a Dock continua rodando
  (`dock_win32::register_critical_thread`).
- A Dock reserva a barra do topo enquanto a ilha estiver no topo do monitor principal, mesmo com
  os ícones de status desligados (`dock_core::reserve_top_bar`, altura `top_bar_height`). A ilha
  se posiciona pelo topo do monitor, a `window_gap` da borda
  (`island_core::window_bounds::top_bar_island_bounds`). A janela da ilha começa 20 px acima
  disso (transparente, fora da tela) para manter o espaço da sombra. O painel lateral ignora o
  espaço das janelas (`without_window_gap`) e continua encostado na borda direita. A Dock publica
  o valor para a ilha em `dock_app::embedded::window_gap()`.
- Cantos das janelas (`dock_win32::window_corners`): um hook `EVENT_OBJECT_LOCATIONCHANGE` na
  thread da Dock acompanha maximizar e restaurar, e o poll de 1 s cobre janelas novas e mudanças
  da work area. As janelas são reposicionadas com `SetWindowPlacement`/`SetWindowPos`
  assíncronos, então um app travado nunca trava a Dock. Testado no Windows: uma região de janela
  (`SetWindowRgn`) não serve, porque o DWM não a aplica à barra de título nem ao fundo Mica que
  ele mesmo desenha. Um app que se re-maximiza sozinho fica maximizado por 30 s após 6
  tentativas em 3 s. Panic, parada da Dock e desligar a opção desfazem tudo.
- Barra de tarefas nativa: a Dock a deixa em ocultar automaticamente e a esconde
  (`dock_win32::appbar`). O Explorer volta a mostrá-la de vez em quando. Visível, ela subia
  sempre que o cursor encostava na borda de baixo fora da Dock. Escondida de verdade, a borda
  não a revela. Por isso um hook `EVENT_OBJECT_SHOW` a esconde de novo na hora (medido: menos
  de 60 ms), e o poll de 1 s confere também.
- Painéis dos ícones de status (`dock_win32::flyouts`, thread própria): o Windows põe as
  Configurações rápidas e os ícones ocultos acima da própria taskbar, mesmo escondida. A janela
  das Configurações rápidas (`ControlCenterWindow`, do ShellHost) vai do topo do monitor até a
  base da área de trabalho, com o painel embaixo. Redimensioná-la só corta o painel, mas movê-la
  move o painel, e a parte transparente deixa os cliques passarem para a Dock. Por isso a janela
  sobe (em parte acima da tela) até o painel ficar sob os ícones. Com o painel aberto, a UI
  Automation (`ControlCenterRegion`) informa onde ele está a cada 10 ms, então ele cresce para
  baixo. O `^` da taskbar escondida não recebe cliques: Win+B dá o foco a ele e a UI Automation
  o aciona (só se o foco estiver mesmo no `SystemTrayIcon`). Um hook `EVENT_OBJECT_SHOW` pega
  os painéis abertos de qualquer jeito, e `SetWindowPos` é assíncrono, então um shell travado
  nunca trava a Dock. Ao parar a Dock, os painéis voltam a abrir onde o Windows os põe.
- Rede e volume são lidos numa thread própria (`dock_win32::indicators`: IP Helper, WLAN e Core
  Audio), para que a thread da Dock nunca espere por esses serviços.
- **WSL:** o app também inicia com o Windows (autostart da Dock). Por isso a ilha só liga o
  coletor quando o WSL está rodando: chamar `wsl.exe` no login daria boot no WSL. Quando o WSL é
  desligado, a ilha se esconde e espera, e a Dock continua. A cada 5 s ela procura o processo da
  VM (`vmmem`/`vmmemWSL`), sem disparar `wsl.exe`, e só então confirma com
  `wsl.exe --list --running`. Também faz uma confirmação completa a cada minuto. O launcher do
  WSL (`--wsl-ready`) reconecta na hora. Com a Dock desligada, vale o comportamento original:
  WSL desligado fecha o app.

```text
crates/
├── dock-core/      # Config TOML, física, layout/lupa, estado (cross-platform)
├── dock-win32/     # Integração Win11 (windows-rs), AppBar, MockOsBridge para testes
├── dock-render/    # Shaders WGSL, atlas, cena GPU
├── dock-settings/  # Painel "Ajustes do Dock" (egui + wgpu sob demanda)
└── dock-app/       # Controller, runtime Win32, CLI, launcher e modo embutido
src-tauri/
├── core/           # island-core: settings, geometria, ponte WSL (testável no Linux)
└── src/            # Host Tauri: dock.rs, wsl_wait.rs, display.rs, tray.rs, ...
src/                # Renderer React da Dynamic Island
collector/          # Coletor Node (roda dentro do WSL2)
docs/               # README original da dock e guia de correções (dock-win11)
```

## Build (do WSL para o Windows)

Pré-requisitos (os mesmos dos dois projetos): `rustup target add x86_64-pc-windows-msvc`,
`cargo install --locked cargo-xwin`, `sudo apt install -y nsis lld llvm clang`, Node ≥ 22.

```bash
npm install
npm run build:win          # exe release + instalador NSIS (currentUser)
npm run build:win:debug    # assets embutidos + devtools, sem instalador
npm run build:win:dev      # carrega http://localhost:5173 (rode `npm run dev:vite`)
```

Saída: `target/x86_64-pc-windows-msvc/release/Win Dock Island.exe` e o instalador em
`target/x86_64-pc-windows-msvc/release/bundle/nsis/`.

## Linha de comando

```text
"Win Dock Island.exe"                        # Dock + Dynamic Island (padrão)
"Win Dock Island.exe" --no-dock              # só a Dynamic Island nesta sessão
"Win Dock Island.exe" --no-island            # só a Dock nesta sessão
"Win Dock Island.exe" --open-settings        # abre os Ajustes do Dock (também numa instância já aberta)
"Win Dock Island.exe" --no-hide-taskbar      # mantém a taskbar nativa visível (modo teste)
"Win Dock Island.exe" --restore-taskbar      # restaura a taskbar nativa e a work area, e sai
"Win Dock Island.exe" --install-autostart    # registra a inicialização com o Windows, e sai
"Win Dock Island.exe" --uninstall-autostart  # remove da inicialização, e sai
"Win Dock Island.exe" --config <CAMINHO>     # config.toml da Dock customizado
"Win Dock Island.exe" --wsl-ready            # (launcher do WSL) reconecta a ilha agora
```

Uma segunda execução não abre outra instância: ela repassa os argumentos para a que já está
aberta. `--restore-taskbar` e `--install/--uninstall-autostart` funcionam mesmo assim. Em caso
de emergência, use **`Ctrl + Alt + Shift + R`** para restaurar a taskbar.

## Configurações

| O quê | Arquivo | Onde editar |
|---|---|---|
| Dynamic Island + `dockEnabled` | `%APPDATA%\com.henri.windockisland\island-settings.json` | Configurações da ilha, bandeja |
| Dock | `%APPDATA%\dock-win11\config.toml` (mesmo caminho da dock antiga) | "Ajustes do Dock…" |
| Log | `%APPDATA%\dock-win11\dock.log` | |

- **Bandeja** (acessível pelo ícone de bandeja `^` dos ícones de status, já que a taskbar
  nativa fica oculta):
  Mostrar/Ocultar Dynamic Island, Atualizar limites, **Dock** (liga/desliga, persistido),
  **Ajustes do Dock…**, ocultar em tela cheia e Sair.
- "Sair do Win Dock Island", no menu da Dock, fecha o app inteiro. Se a Dock falhar, só ela
  para: aparece um aviso e a ilha continua.
- Na primeira execução o app copia o `island-settings.json` da Win Dynamic Island. O valor
  `DockWin11` de `HKCU\...\Run` passa a apontar para o novo executável.

## Testes

```bash
npm test                   # typecheck + coletor + Rust (dock + island-core) no Linux/WSL
npm run test:rust:win      # cargo xwin check de todo o workspace para Windows (inclui o app Tauri)
node --test src/**/__tests__/*.test.mjs
```

`cargo test` sem `--workspace` usa os `default-members`. O app Tauri (`src-tauri`) só compila
para Windows, porque no Linux precisaria do WebKitGTK.

## Migrando dos dois apps antigos

1. Instale o `Win Dock Island` (instalador NSIS) e abra-o uma vez.
2. Na ilha, abra Configurações → **Instalar hooks**. Os hooks do Claude Code, Codex e
   Antigravity apontam para `AppData\Local\Win Dynamic Island\collector\hook-notify.mjs`, e
   reinstalar os aponta para a nova pasta.
3. Troque o launcher no `~/.bashrc`, de
   `.../win-dynamic-island/scripts/launch-win-island.sh` para
   `.../win-dock-island/scripts/launch-win-island.sh`.
4. Desinstale a "Win Dynamic Island" e pare de usar o `dock-win11.exe`. Se a dock antiga ainda
   estiver aberta, a Dock do app novo não sobe (mesmo mutex) e avisa.
