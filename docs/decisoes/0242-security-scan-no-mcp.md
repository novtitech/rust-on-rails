# 0242. `security_scan` no MCP

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [ADR 0223](0223-security-scan.md), [ADR 0241](0241-pnpm-audit-no-security-scan.md), [docs/14 §14.5](../14-ia-nativa.md#145-servidor-mcp-do-projeto-rors-mcp)

## Contexto

O `rors security scan` (ADR 0223) reúne numa varredura os exames de segurança do RoRs e as ferramentas da cadeia de suprimentos. O ADR 0223 deixou a ferramenta MCP para depois.

Pelo MCP, um agente já roda o `verify` e os `check` parciais, mas não tinha a varredura de segurança. Para vê-la, precisaria de um shell, que o servidor MCP não oferece. A skill `rors-security-review` e o fluxo de "antes de abrir o PR" ficavam sem a evidência da cadeia de suprimentos.

## Decisão

1. **`security_scan`** é uma ferramenta MCP do perfil `read`. Ela roda a mesma varredura da CLI, com as mesmas etapas e regras, e devolve o mesmo relatório do `--json`: `tool`, `status` e `steps`.
2. **Argumentos:** `offline` e `no_authz`, booleanos e falsos por padrão, equivalentes a `--offline` e `--no-authz`. Um argumento desconhecido ou de outro tipo é recusado, como nas demais ferramentas.
3. **Marcada como `runs_code`.** O `authz` compila o app, e o `cargo deny`, o `cargo audit` e o `npm` ou o `pnpm` são programas externos, com rede fora do `--offline`. Por isso:
   - a anotação não declara somente leitura (`readOnlyHint: false`, `openWorldHint: true`);
   - com a auditoria ligada, a chamada é registrada antes de rodar e não roda se o registro falhar.
4. **Sem saída no canal do protocolo.** A varredura passou a ter uma coleta separada da impressão (`security_scan::collect`). A CLI imprime cada etapa ao terminar; a ferramenta MCP não imprime nada, porque a saída padrão é o canal JSON-RPC.
5. **Fora deste incremento:** o baseline DAST e um prazo total para a varredura. Hoje cada ferramenta tem o prazo de etapa do `rors verify`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um `kind` novo no `check` | O `check` promete verificações rápidas e sem compilar; a varredura roda ferramentas externas e o `authz` compila |
| Perfil `develop` | A varredura não grava arquivos nem o banco; o `verify`, que também compila e roda código, já é do perfil `read` |
| Tratar como somente leitura, sem auditoria prévia | Roda programas externos e acessa a rede; a regra das ferramentas que executam código é registrar antes |

## Consequências

- **Positivas:**
  - o agente obtém a evidência de segurança do projeto sem shell, no mesmo formato da CLI;
  - a CLI e o MCP usam a mesma coleta, sem uma segunda implementação.
- **Negativas:**
  - sem `offline`, a chamada acessa a rede (RustSec e o registro do npm), como a CLI;
  - o motivo de uma etapa pulada menciona a opção da CLI (`pulada com --no-authz`), não o argumento do MCP.
- **Verificação:**
  - teste do servidor MCP num projeto temporário com `web/pnpm-lock.yaml`: as etapas, as puladas com o motivo, a recusa de um argumento de outro tipo e o registro `started` na auditoria antes de rodar;
  - o teste das anotações inclui a ferramenta;
  - os testes falham sem a ferramenta, sem `runs_code` e sem repassar `no_authz`;
  - num projeto gerado, uma chamada real pelo `rors mcp` (stdio) com `offline` e `no_authz` devolveu `passed`, e cada linha da saída padrão era JSON-RPC válido.
