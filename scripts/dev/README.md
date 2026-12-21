# scripts/dev: verificações de regressão

Cada script imprime `PASS`/`FAIL` por critério de aceite e sai com código 1 se algo falhar.
Eles vêm das rodadas `RELATORIO-ANIMACAO-PERFORMANCE.md`, `PROMPT-AGY.md`, `PROMPT-AGY-REDESIGN.md` e `PROMPT-AGY-GENIO.md`, todas concluídas.

A ponte WSL e a geometria da janela agora são Rust (Tauri) e têm testes próprios: `npm run test:rust`. Eles substituem os antigos `wsl-cmd-check.cjs` (B1), `bridge-restart.cjs` (R1) e o teste R3 de stderr.

| Script | Itens | Como rodar |
|---|---|---|
| `side-ux-check.mjs` | U1–U4 (painel lateral) | servidor ligado + `node scripts/dev/side-ux-check.mjs [--verbose]` |
| `hooks-status-check.mjs` | U4 | `node scripts/dev/hooks-status-check.mjs` |
| `token-safety-check.mjs` | T1 | `node scripts/dev/token-safety-check.mjs` |
| `install-hooks-safety.sh` | B2 | `bash scripts/dev/install-hooks-safety.sh` |
| `anim-frames.mjs` | A1, A2, A4, A5 | servidor ligado + `node scripts/dev/anim-frames.mjs [--verbose]` |
| `anim-cost.mjs` | A3 | servidor ligado + `node scripts/dev/anim-cost.mjs [--rate 4]` |
| `side-frames.mjs` | painel lateral: animação | servidor ligado + `node scripts/dev/side-frames.mjs` |
| `genie-frames.mjs` | efeito gênio | servidor ligado + `node scripts/dev/genie-frames.mjs` (sobe um Chrome próprio com WebGL2; precisa de `CHROME_LIBS` igual ao servidor) |
| `ledger-crosscheck.mjs` | ledger de uso | `node scripts/dev/ledger-crosscheck.mjs` |
| `capture-redesign.mjs`, `capture-genie-strips.mjs` | screenshots para revisão (saem em `scripts/dev/out/`) | servidor ligado |

Notas conhecidas (já existiam antes da migração para Tauri):
- `token-safety-check.mjs` acusa `platform.claude.com/v1/oauth/token`: é a renovação do token OAuth que o coletor faz de propósito.
- `genie-frames.mjs` com CPU 4x às vezes registra `maxGap` de 50ms (> 33ms) em 1–3 casos; flutua entre execuções.

## Servidor para os testes de animação

```bash
bash scripts/dev/serve-headless.sh        # build do renderer + vite preview :5288 + Chrome headless CDP :9333
SKIP_BUILD=1 bash scripts/dev/serve-headless.sh   # reaproveita o dist/
```

- Chrome: usa `$CHROME_BIN`, senão o `chrome-headless-shell` do Playwright (`npx playwright install chromium-headless-shell`), senão `google-chrome`/`chromium`.
- Se faltar `libnss3`/`libnspr4`/`libasound2`: `sudo apt install libnss3 libnspr4 libasound2t64`, ou aponte `CHROME_LIBS` para uma pasta com essas libs.
- Portas: `PAGE_PORT`, `CDP_PORT`. A página roda no navegador, fora do app desktop, com os dados de demonstração.
- Dados de demonstração: `?demoState=scanning|offline|waiting|empty|single` (`waiting` = Claude parado num pedido de permissão; `empty` = nenhuma conta; `single` = só o Codex). Sem parâmetro: quatro contas (Claude, Codex, Antigravity e uma segunda conta do Claude, "Trabalho"), e as ações de Configurações → Contas funcionam sobre esses dados. No navegador (sem o app), `window.__islandDemo.update((s) => novoSnapshot)` troca o snapshot; o `genie-frames.mjs` usa isso para provocar um aviso e abrir o painel por ele.
- Os seletores ficam em `cdp.mjs` (`ACTIONS`). Se mudar o markup (`.island-shell`, `button[title="Recolher"]`, títulos do botão de engrenagem em `VIEW_BUTTON_TITLES`), ajuste lá, **não** afrouxe os critérios.

## Outros arquivos

- `cdp.mjs`: cliente CDP mínimo (Node ≥ 22, `WebSocket` global).
- `png.mjs`: codificador/decodificador PNG mínimo usado pelos scripts do gênio.
- `fixtures/broken-home/`: `~/.claude/settings.json` com vírgula final e `~/.gemini/config/hooks.json` com comentário e hooks de outra ferramenta (usado em `install-hooks-safety.sh`, sempre numa cópia temporária).
