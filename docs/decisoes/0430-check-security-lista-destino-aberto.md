# 0430. `rors check security` lista o destino de webhook aberto a redes privadas

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0429](0429-auditoria-de-destino-aberto-a-redes-privadas.md), [ADR 0426](0426-webhooks-enviados.md), [ADR 0137](0137-check-security.md), [ADR 0192](0192-etapa-security-no-verify.md)

## Contexto

O [ADR 0429](0429-auditoria-de-destino-aberto-a-redes-privadas.md) registra no log de auditoria, a cada boot fora dos ambientes locais, o destino com `outgoing_webhooks.<nome>.allow_private_networks = true`. Esse aviso só aparece depois do deploy.

O `rors check security` ([ADR 0137](0137-check-security.md)) já é o inventário das exceções de segurança lido sem compilar. A etapa `security` do `rors verify` ([ADR 0192](0192-etapa-security-no-verify.md)) o roda, e o PR é o lugar onde ele é revisado. A opção dos webhooks ainda não aparecia nele.

## Decisão

1. **Novo tipo de exceção `allow_private_networks`.** Ele cobre cada `[outgoing_webhooks.<nome>]` com `allow_private_networks = true` no `rors.toml` e em `config/*.toml`:
   - `subject` é `outgoing_webhooks.<nome>`;
   - `reason` é um texto fixo, porque a configuração não pede motivo: ela diz que o destino aceita loopback e redes privadas e pede para confirmar que é um serviço interno conhecido.
2. **`config/development.toml` e `config/test.toml` ficam de fora.** Nesses arquivos, a opção serve ao receptor local dos testes e nunca vale em produção. Os `credentials*` também ficam de fora, como já acontece com as outras exceções.
3. **É exceção, não erro.** O comando sai com `0` e a etapa `security` do `rors verify` continua `passed`, com a contagem de exceções para revisão no PR, como o `allow_insecure` com motivo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma etapa própria no `rors verify` | Repete o inventário que o `check security` já faz e que o `verify` já roda. |
| Erro sem um motivo versionado | A opção já é explícita e tem padrão seguro. Exigir motivo é um segundo passo para a mesma decisão (ver o [ADR 0429](0429-auditoria-de-destino-aberto-a-redes-privadas.md)). |
| Contar também os arquivos de `development` e `test` | Todo projeto que testa a entrega com um receptor local apareceria com uma exceção que nunca vale em produção. |

## Consequências

- **Positivas:** a abertura para a rede interna aparece no PR, antes do deploy, no mesmo inventário das proteções desligadas.
- **Negativas e riscos:** uma variável de ambiente `RORS__OUTGOING_WEBHOOKS__<NOME>__ALLOW_PRIVATE_NETWORKS` do deploy não aparece aqui, porque só os arquivos versionados são lidos. Ela continua coberta pelo aviso de boot do ADR 0429.
- **Contratos:**
  - o valor `allow_private_networks` em `kind` no `--json` do `rors check security`;
  - o mesmo valor na ferramenta MCP `check` com `kind: "security"`.

## Fora deste incremento

- Motivo opcional por destino, para o inventário mostrar o porquê da abertura.
