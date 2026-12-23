# 0418. O tipo `uuid` nos geradores de dados

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0417](0417-uuid-como-campo-de-record.md), [ADR 0365](0365-tipo-json-nos-geradores.md), [ADR 0067](0067-factories-geradas.md), [docs/07](../07-cli.md)

## Contexto

O [ADR 0417](0417-uuid-como-campo-de-record.md) criou o campo `rors::record::Uuid`. Os geradores recusavam `campo:uuid` como tipo planejado, com a dica "use `string`". Essa dica levava a guardar o UUID como texto, com as duas grafias que o tipo próprio evita.

## Decisão

1. **`campo:uuid`** vale no `migration`, no `model`, no `resource`, no `scaffold` e no `rors g api`. Ele gera:
   - o campo `rors::record::Uuid` (ou `Option<..>` com `:null`). O caminho é completo porque o `Uuid` não está no prelude, para não colidir com o da crate `uuid` que o app use;
   - a coluna `t.uuid(..)`;
   - os modificadores `:uniq`, `:index` e `:null`. `default=` é recusado, como nos outros tipos sem literal.
2. **Valores de exemplo:**
   - os testes gerados mandam um UUID fixo e fictício (`0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b`);
   - a factory usa `rors::record::Uuid::now_v7()`, um valor novo por linha, que cabe num campo `:uniq`.
3. **No `scaffold`, o campo é texto, com `maxLength={36}`.** A forma canônica tem 36 caracteres. Um valor fora do formato volta como `422` do changeset, como os outros campos.
4. **O `rors g api` reconhece o tipo** `Uuid` (ou `rors::record::Uuid`) num Record existente.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o valor no servidor (`prepare` com `now_v7()`) | É o uso de um identificador público, mas muda o contrato do changeset: o campo some do corpo. Fica para um modificador explícito, se for pedido. |
| Recusar o `uuid` no `scaffold`, como o `json` | O UUID cabe num campo de texto, e o changeset confere o formato. Recusar obrigaria a escrever o formulário à mão. |
| `Uuid` no prelude | Um app que já importa `uuid::Uuid` deixaria de compilar ao atualizar o RoRs. |

## Consequências

- O `PLANNED_KINDS` perdeu o `uuid`. Restam `decimal`, `money` e `attachment`.
- O e2e de um projeto com `resource` e `api` sobre um Record com `uuid` passou nos testes gerados e no `rors verify`.

## Fora deste incremento

- Gerar o valor no servidor (um modificador como `:auto`).
