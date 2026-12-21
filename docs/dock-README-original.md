# dock-win11

Dock estilo **macOS (Sonoma/Sequoia & Liquid Glass)** para **Windows 11**, construída em **Rust puro** com aceleração por GPU (**DirectComposition + `wgpu` DX12**), Pílula de Status flutuante (Relógio, Ações Rápidas e Bandeja) e painel de **Ajustes do Dock** sob demanda em `egui`.

## Recursos Implementados

- **Visual macOS autêntico**:
  - Presets de material: **Sonoma/Sequoia Glass**, **Liquid Glass** e **Win11 Mica** com shader WGSL (borda especular, brilho vertical, sombra suave e anti-banding).
  - Sincronização automática com o tema **Claro/Escuro** do Windows 11.
- **Física e efeitos clássicos do macOS**:
  - **Magnificação parabólica (lupa)** suave a 60/120+ FPS com molas criticamente amortecidas.
  - **Animação Bounce** parabólica ao abrir aplicativos.
  - **Indicadores brilhantes** de aplicativos em execução + seção de **aplicativos recentes** com divisores de vidro.
  - **Minimizar/restaurar janelas** com a animação nativa do Windows 11.
  - **Pré-visualização de janelas** ao passar o mouse (com botão de foco e fechamento).
  - **Drag-and-drop**: reordenar apps fixados, arrastar arquivos/pastas do Explorador para fixar ou criar Stack, puxar ícone para fora com animação **Poof** para remover.
  - **Lixeira funcional**: arrastar arquivos para enviar à Lixeira, esvaziar pelo menu de contexto e abrir a Lixeira.
  - **Stacks de pastas** (ex.: Downloads) com exibição automática em **Leque (Fan)** ou **Grade (Grid)**.
- **Integração nativa e segura com o Windows 11**:
  - Oculta a barra de tarefas nativa (`Shell_TrayWnd` + monitores secundários) e reserva a área útil (`WorkArea`) enquanto fixa.
  - **Restauração garantida da taskbar**: RAII guard (`Drop`), panic hook global, `WM_ENDSESSION`, atalho de emergência **`Ctrl + Alt + Shift + R`** e flag CLI `--restore-taskbar`.
  - **Inicialização com o Windows** via Registro do usuário (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, sem exigir UAC/Admin).
  - **Pílula de Status** discreta no canto superior direito: Relógio, Bateria, Ações Rápidas (`Win+A`), Notificações (`Win+N`) e acesso à Bandeja.
  - **0% CPU em repouso**: o loop entra em espera passiva (`MsgWaitForMultipleObjectsEx`) assim que todas as animações assentam.
- **Painel de Configurações sob demanda (`dock-settings`)**:
  - Janela em `egui` + `wgpu` espelhando *Ajustes do Sistema → Mesa e Dock* do macOS, com preview ao vivo e **0 MB de RAM extra quando fechada**.

## Estrutura do Workspace

```text
crates/
├── dock-core/      # Cross-platform: Config TOML, Física, Layout/Lupa, Estado
├── dock-win32/     # Integração Win11 (windows-rs) + Traits & MockOsBridge para testes
├── dock-render/    # Shaders WGSL, Paletas, TextureAtlas, Cena GPU + DirectComposition/wgpu
├── dock-settings/  # Painel de Ajustes estilo macOS (egui + wgpu sob demanda)
└── dock-app/       # Binário dock-win11.exe, CLI, Controller, Pílula de Status e Runtime Win32
```

## Compilação e Execução

### Cross-compilar para Windows 11 direto do WSL Linux (`cargo-xwin`)
```bash
cargo xwin build --release --target x86_64-pc-windows-msvc
```
O executável será gerado em:
`target/x86_64-pc-windows-msvc/release/dock-win11.exe`

### Compilar nativamente no Windows 11
```powershell
cargo build --release
.\target\release\dock-win11.exe
```

### Flags de Linha de Comando (CLI)
```text
dock-win11.exe --open-settings         # Abre já exibindo os Ajustes do Dock
dock-win11.exe --no-hide-taskbar       # Mantém a barra de tarefas nativa visível (modo teste)
dock-win11.exe --restore-taskbar       # Restaura imediatamente a taskbar nativa do Windows e sai
dock-win11.exe --install-autostart     # Registra inicialização automática com o Windows
dock-win11.exe --uninstall-autostart   # Remove da inicialização automática
dock-win11.exe --config <CAMINHO>      # Usa um arquivo config.toml customizado
```

## Testes e Cobertura (Linux / WSL)

```bash
cargo test --workspace
```
