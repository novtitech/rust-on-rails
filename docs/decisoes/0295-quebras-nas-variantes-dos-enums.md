# 0295. Quebras de compatibilidade nas variantes dos enums

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/08](../08-sistema-web.md), [ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md), [ADR 0270](0270-enums-com-dados-nos-contratos.md)

## Contexto

O `rors contracts` compara o `openapi.json` novo com o versionado e recusa uma quebra de compatibilidade (ADR 0181). A comparação olha as `properties` de cada esquema de `components`. Um enum com dados, porém, vira um `oneOf` (ou um `anyOf` no `untagged`), sem `properties` no primeiro nível (ADR 0270). Por isso, remover uma variante ou mudar um campo dentro dela passava sem aviso.

## Decisão

1. **Cada ramo do `oneOf` ou do `anyOf` tem uma identidade**, tirada da forma que o `#[derive(Contract)]` gera:
   - uma variante sem dados na forma padrão do serde: o próprio `const` (`"pix"`);
   - com `tag`, dentro do objeto ou ao lado de `content`: o `const` da etiqueta, também no primeiro objeto de um `allOf` (a newtype com etiqueta interna);
   - na forma padrão com dados (`{ "card": {..} }`): a única chave, e os dados da variante são o esquema dentro dela.
2. **Os ramos são comparados pela identidade, não pela posição.** Reordenar as variantes não é quebra.
3. **Uma variante que sumiu é quebra:** `` `Payment`: a variante `voucher` foi removida ``.
4. **Uma variante nova é quebra num esquema que não chega no corpo de uma requisição** (`` `Payment`: a variante `boleto` foi adicionada ``): o cliente que trata cada variante, como um `switch` exaustivo no TypeScript, não a conhece. Num esquema de requisição, a variante nova só faz o servidor aceitar mais e passa.
5. **Dentro de uma variante que continua, valem as quebras dos campos** do ADR 0181 (campo removido, campo que mudou de tipo, campo que passou a ser obrigatório na requisição). Elas aparecem com o nome da variante: `` `Payment::card`: o campo `last4` mudou de tipo ``.
6. **Um ramo sem identidade fica de fora,** como as variantes de um `untagged` sem etiqueta (`number`, `string`). A comparação continua conservadora: aponta o que pode quebrar, sem provar que nada mais quebra.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Comparar os ramos pela posição | Reordenar as variantes no Rust viraria uma lista de quebras falsas |
| Variante nova sempre como quebra | Recusaria uma mudança compatível num enum que só chega na requisição |
| Variante nova nunca como quebra | O `switch` exaustivo do cliente sobre uma resposta deixa de cobrir todos os casos |
| Identificar os ramos do `untagged` pelo tipo | Dois ramos podem ter o mesmo tipo, e a identidade seria ambígua |

## Consequências

- **Positivas:**
  - remover ou mudar uma variante de um enum da API é recusado como as outras quebras, com a lista do que mudou.
- **Negativas:**
  - um esquema que chega na requisição e também numa resposta só conta como de requisição: uma variante nova nele passa, mesmo que um cliente leia esse esquema numa resposta.

## Verificação

- **Teste unitário** (`rors-contract/src/breaking.rs`): `enum_variants_are_compared_by_their_identity` usa um enum de resposta e um de requisição. Ele confere:
  - a ordem trocada sem quebra;
  - a variante removida nos dois;
  - a variante nova só na resposta;
  - o campo que mudou de tipo e o novo obrigatório dentro da variante;
  - a identidade pelo `const`, pela etiqueta, pela chave e pelo `allOf`;
  - nenhuma quebra entre dois documentos iguais.
- **Nos esquemas gerados de verdade:** num teste temporário com os enums `Payment`, `OrderEvent`, `Message` e `Delivery` do `hello` (forma padrão, `tag`, `tag` com `content`, newtype com etiqueta interna), a remoção de uma variante e a troca de tipo de um campo apareceram nas quatro formas, e nenhuma quebra entre documentos iguais.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem a remoção;
  - sem a comparação dentro da variante;
  - com a variante nova também na requisição;
  - sem a variante nova;
  - sem a identidade pela chave;
  - sem a identidade pelo `allOf`.
