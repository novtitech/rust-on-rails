# 0223. `rors security scan`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0137](0137-check-security.md), [ADR 0192](0192-etapa-security-no-verify.md), [ADR 0222](0222-check-crypto.md), [docs/09 §9.10](../09-seguranca.md#910-segredos-auditoria-e-resposta-a-incidentes)

## Contexto

A docs/09 §9.10 planeja o `rors security scan` como a varredura contínua do projeto. Ele reúne o `cargo-audit`, o `cargo-deny`, o `npm audit`, os `rors check security`, `authz` e `crypto` e, opcionalmente, um baseline DAST. Cada peça existe, mas rodá-las uma a uma e interpretar cada saída fica a cargo de quem lembra. Sem uma delas, a varredura fica cega sem ninguém perceber.

## Decisão

1. **`rors security scan [--json] [--offline] [--no-authz]`** roda, na ordem:

   | Etapa | O quê | Ausente |
   |---|---|---|
   | `security` | `rors check security` (sem compilar) | — |
   | `crypto` | `rors check crypto` (sem compilar) | — |
   | `authz` | `check authz` do app (compila; `--no-authz` pula) | — |
   | `deny` | `cargo deny check advisories bans sources`; com `deny.toml` no projeto, `cargo deny check` inteiro, com as licenças | aviso localmente, falha no CI |
   | `audit` | `cargo audit` | `skipped`: o `cargo deny` já cobre o RustSec |
   | `npm-audit` | `npm audit --audit-level=high` em `web/` (só com `web/package.json`) | aviso localmente, falha no CI |

   As três primeiras são as mesmas etapas do `rors verify`, com as mesmas regras.
2. **Ferramenta ausente não passa em silêncio:** uma ferramenta obrigatória que falta é aviso localmente e falha no CI (`CI` definida), com o comando de instalação. Um achado é falha sempre.
3. **Sem `deny.toml`, sem licenças:** o padrão do `cargo deny` recusaria toda licença. O projeto que quer conferir licenças escreve o próprio `deny.toml`.
4. **`--offline`:** o `cargo deny` usa o banco local do RustSec (`--offline`) e o `cargo audit` também (`--no-fetch --stale`). O `npm audit`, que precisa de rede, sai como `skipped` com o motivo. O que foi pulado aparece no relatório.
5. **Saída:** as etapas no formato do `rors verify` (`▸ nome ✔/✗/⚠`). `--json` traz `tool`, `status` (`passed`, `warning` ou `failed`) e `steps` (`name`, `status`, `seconds`, `reason` e `output`). O código de saída é `1` com alguma etapa `failed`.
6. **Fora deste incremento:** o baseline DAST (OWASP ZAP), o `pnpm audit` (chegou no [ADR 0241](0241-pnpm-audit-no-security-scan.md)) e a ferramenta MCP (chegou no [ADR 0242](0242-security-scan-no-mcp.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ferramenta ausente vira `skipped` | Uma varredura "limpa" sem ter visto as dependências é falsa segurança; no CI, falha |
| Exigir o `cargo audit` | Ele lê o mesmo banco do RustSec que o `cargo deny`; exigir os dois só pede uma instalação a mais |
| Instalar as ferramentas sozinho | Baixar e compilar binários sem pedir é uma mudança na máquina que a pessoa não escolheu |
| `npm audit --omit=dev` | As ferramentas de build também entram na cadeia de suprimentos |

## Consequências

- Um comando dá o estado de segurança do projeto, para pessoas, agentes e o CI.
- O resultado depende das ferramentas instaladas, e o relatório diz quais faltaram.
- Num projeto gerado, a varredura sem rede passou: `security`, `crypto`, `authz` e `deny` passaram, e o `audit` saiu como opcional ausente. Sem rede, nem o `npm audit` nem a atualização do banco do RustSec foram exercitados no ambiente desta mudança.
