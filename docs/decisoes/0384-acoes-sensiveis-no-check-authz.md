# 0384. As ações `sensitive` no `rors routes --json` e no `check authz`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0383](0383-acoes-sensiveis.md), [ADR 0025](0025-policies-e-check-authz.md), [ADR 0376](0376-check-authz-confere-leituras.md)

## Contexto

O [ADR 0383](0383-acoes-sensiveis.md) trouxe `#[action(.., sensitive)]`: o `authorize!` dessas actions registra também a decisão que permite. A marca ficava só no código. Quem revisa a autorização, ou configura a coleta da trilha de auditoria, precisava procurar as actions marcadas uma a uma.

## Decisão

1. **O `ActionDef` ganha `sensitive: bool`**, preenchido pelo `#[action]`. O `RouteInfo` também ganha o campo. No JSON do `rors routes --json`, ele aparece como `"sensitive": true` só nas actions marcadas e fica ausente nas demais, como o `skip_authz`.
2. **O `check authz` lista as actions sensíveis:**
   - no JSON, o campo `sensitive` traz nome, método, path, arquivo e linha de cada uma, com comandos e leituras juntos;
   - no texto, um bloco "Sensíveis".

   A lista é informativa: não muda o status nem o código de saída.
3. O app de referência marca `products.delete` como sensível.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só no `rors routes` | O `check authz` é onde a autorização é revisada, e ele já lista os `skip_authz` para conferência |
| Avisar das actions de comando que não são sensíveis | Quase toda escrita não é sensível; o aviso viraria ruído e seria ignorado |
| Sempre serializar `"sensitive": false` | Mudaria todas as linhas do JSON das rotas; o campo ausente segue o padrão do `skip_authz` e do `body_limit` |

## Consequências

- **Positivas:** a lista do que vai para a auditoria sai de um comando, também para agentes (`--json`).
- **Negativas e riscos:** nenhum de comportamento. O `ActionDef` é gerado pela macro, e quem o montasse à mão (`__private`) precisa do campo novo.
- **Migração e compatibilidade:** aditiva no JSON. O campo novo só aparece quando verdadeiro.
- **Fora deste incremento:**
  - a auditoria das decisões em banco;
  - o id do sujeito no evento (chegou no ADR 0385).

## Verificação

- **`check_authz_lists_command_actions_without_authorization`** (`examples/hello/tests/cli.rs`) confere:
  - o campo `sensitive` do JSON, com só `products.delete`;
  - o bloco "Sensíveis" do texto, com `DELETE /products/{id}  products.delete`.

  Com o `RouteInfo` ignorando a marca do `ActionDef`, o teste falha.
