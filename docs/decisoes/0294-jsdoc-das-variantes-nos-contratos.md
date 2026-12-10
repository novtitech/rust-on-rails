# 0294. JSDoc das variantes e dos campos de variante nos contratos

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [ADR 0016](0016-contratos-typescript.md), [ADR 0270](0270-enums-com-dados-nos-contratos.md)

## Contexto

O `#[derive(Contract)]` leva os `///` do tipo e dos campos de struct para o `contracts.ts` (JSDoc) e para o JSON Schema (`description`). Nos enums, só o `///` do próprio enum chegava ao TypeScript: os das variantes e os dos campos de uma variante se perdiam, e o ADR 0270 deixou isso de fora. Um agente que lê o `contracts.ts` ou o OpenAPI não via o que cada variante significa.

## Decisão

1. **O `///` de uma variante vira um bloco JSDoc acima da linha dela na união**, no mesmo formato do JSDoc dos campos de struct:

   ```ts
   export type Delivery =
     /**
      * Retirada na loja.
      */
     | { via: "pickup" }
     | { via: "courier"; name: string };
   ```

2. **Num enum sem dados**, a união continua numa linha enquanto nenhuma variante tiver `///`. Com uma variante documentada, ela passa a ter uma linha por variante, como a dos enums com dados.
3. **O `///` de um campo de variante vira um JSDoc inline** antes do campo, numa linha só (`{ via: "mail"; /** CEP de destino. */ zip: string }`). As linhas do comentário são unidas por espaço, e um `*/` no texto é escapado, como no JSDoc dos campos de struct.
4. **No JSON Schema:**
   - o ramo do `oneOf` ou do `anyOf` de uma variante documentada ganha `description`;
   - cada propriedade documentada de uma variante também.
   O enum sem dados continua um `enum` de textos, sem `description` por valor, porque o JSON Schema não tem onde pô-la sem mudar a forma do esquema.
5. **O `rors contracts --breaking` não muda:** ele compara a forma dos esquemas, e a `description` não é quebra.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Quebrar o objeto inline em várias linhas para o JSDoc dos campos | Muda o texto de todos os enums com dados, documentados ou não, e o `contracts.ts` de quem já usa |
| `oneOf` de `const` para descrever cada valor de um enum sem dados | A forma do esquema mudaria só por causa de um comentário |
| Comentário `//` em vez de JSDoc | O editor não mostra `//` no hover; o JSDoc é o formato que o resto do arquivo usa |

## Consequências

- **Positivas:**
  - o significado de cada variante e de cada campo chega ao TypeScript e ao OpenAPI;
  - nada muda para um enum sem `///` nas variantes.
- **Negativas:**
  - num enum sem dados, documentar uma variante muda o `contracts.ts` de uma linha para várias, e o `rors contracts --check` acusa a diferença até o arquivo ser gerado de novo.

## Verificação

- **Teste de ponta a ponta** (`examples/hello/tests/contracts.rs`): `variant_docs_become_jsdoc_and_schema_descriptions` confere:
  - o enum sem dados com uma variante documentada, uma linha por variante;
  - o enum com `tag`, com o JSDoc de duas linhas de uma variante, o JSDoc inline de dois campos (um deles de duas linhas) e uma variante sem `///`;
  - a união de uma linha do enum sem nenhuma variante documentada;
  - a `description` dos ramos e das propriedades, e a falta dela sem `///`.
- **Teste unitário** (`rors-macros/src/contract.rs`): `inline_docs_join_the_lines_and_cannot_close_the_comment`.
- **O TypeScript gerado** passa no `tsc --noEmit --strict`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem o JSDoc da variante do enum sem dados;
  - sem o JSDoc da variante do enum com dados;
  - sem o JSDoc inline do campo;
  - sem a `description` do campo;
  - sem a `description` da variante.
  O teste unitário quebra sem o escape do `*/`.
