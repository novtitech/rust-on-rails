# 0335. `@deprecated` no `api-client.ts`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0334](0334-depreciacao-por-action.md), [ADR 0164](0164-deprecation-e-sunset.md), [ADR 0196](0196-api-client-ts.md), [docs/08](../08-sistema-web.md)

## Contexto

Uma rota depreciada já avisa de três jeitos:
- nos cabeçalhos da resposta ([ADR 0164](0164-deprecation-e-sunset.md) e [ADR 0334](0334-depreciacao-por-action.md));
- no OpenAPI, com `deprecated: true`;
- no `rors routes` e no painel.

Quem chama a API pelo cliente tipado do `rors contracts` ([ADR 0196](0196-api-client-ts.md)) só descobre a depreciação lendo os cabeçalhos em produção. O ADR 0334 deixou de fora o aviso no próprio cliente.

## Decisão

1. **A função de uma rota depreciada no `api-client.ts` ganha um JSDoc com `@deprecated`.** Ele traz as datas e o link da depreciação, por exemplo `/** @deprecated Depreciada desde 2026-11-01; sai em 2027-03-31. Veja https://… */`. Editores e o `tsc` com lint riscam a chamada e mostram o texto.
2. **As datas seguem a mesma regra dos cabeçalhos.** Valem as do `#[action]`, se houver. Senão, valem as da regra de `[[web.deprecations]]` de prefixo mais longo. Uma rota que nenhuma das duas cobre fica sem comentário.
3. **O texto fica numa linha só.** Caracteres de controle viram espaço, e um `*/` vira `*\/`, para que nenhum valor feche o comentário antes da hora. As datas e o link já são conferidos na compilação (ADR 0334) e no carregamento (ADR 0164), mas o gerador não confia nisso.
4. **`ClientOp` ganha o campo `deprecated: Option<String>`,** com o texto do JSDoc. O `rors-contract` não conhece as regras do app: quem as monta é o `rors-web`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aviso em tempo de execução (`console.warn`) | Polui o console a cada chamada, e o desenvolvedor só o vê ao rodar; o JSDoc aparece ao escrever o código |
| Ler os cabeçalhos `Deprecation` no cliente | Também só aparece ao rodar; os cabeçalhos continuam valendo para os clientes que não usam o `api-client.ts` |
| Tirar a função do cliente depois do `sunset` | A rota continua respondendo (ADR 0164); tirar a função quebraria o build de quem ainda migra |

## Consequências

- **Positivas:**
  - o aviso aparece no editor, antes da primeira chamada, com as mesmas datas dos cabeçalhos.
- **Negativas e riscos:**
  - quem monta `ClientOp` campo a campo precisa acrescentar `deprecated: None`.
- **Migração e compatibilidade:**
  - o `api-client.ts` muda só nas rotas depreciadas; o `rors contracts --check` acusa o arquivo desatualizado até ser regravado.
- **Fora deste incremento:**
  - o `@deprecated` nos tipos do `contracts.ts` (campos depreciados de um contrato; chegou no [ADR 0336](0336-campos-depreciados-nos-contratos.md)).
