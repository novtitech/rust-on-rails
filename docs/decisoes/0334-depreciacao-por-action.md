# 0334. Depreciação por action no `#[action]`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0164](0164-deprecation-e-sunset.md), [ADR 0328](0328-depreciacao-no-rors-routes.md), [ADR 0329](0329-depreciacao-no-painel.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0164](0164-deprecation-e-sunset.md) deprecia um prefixo inteiro por `[[web.deprecations]]`. Isso serve para uma versão da API (`/api/v1`). Uma rota isolada, como um caminho antigo que ficou no lugar de outro, não tem prefixo próprio. Para cobri-la, hoje é preciso uma regra com o caminho exato, separada do código da action. Os ADRs 0164, 0328 e 0329 deixaram `deprecated` por action no `#[action]` como o passo seguinte.

## Decisão

1. **Atributos novos no `#[action]`:**
   - `deprecated = "AAAA-MM-DD"` dá a data da depreciação;
   - `sunset = "AAAA-MM-DD"` e `deprecation_link = "https://…"` são opcionais.

   Exemplo: `#[action(GET "/oi/{name}", deprecated = "2026-11-01", sunset = "2027-03-31", deprecation_link = "https://exemplo.com/migracao")]`.
2. **A macro confere tudo na compilação.** O build falha, com a mensagem apontando o atributo, quando:
   - uma data não existe no calendário ou está fora de 1970 a 9999;
   - o `sunset` vem antes do `deprecated`;
   - o link não é `http(s)://`, tem espaço, controle ou `<>"`, ou passa de 2048 caracteres;
   - um atributo aparece repetido;
   - `sunset` ou `deprecation_link` aparecem sem `deprecated`.

   Nenhum valor do atributo gera um cabeçalho malformado.
3. **Os cabeçalhos ficam na rota da action:** `Deprecation`, `Sunset` e `Link: rel="deprecation"`, com o mesmo formato do ADR 0164. Uma camada da própria rota os põe em toda resposta dela, inclusive as de erro dos extratores. Os cabeçalhos são montados uma vez, no boot.
4. **A action vence a regra de prefixo.** Quando a resposta já traz `Deprecation`, a camada `Security` não aplica a regra do prefixo. Assim nunca saem dois `Deprecation`, nem dois `Link` de depreciação. O mesmo vale para o `rors routes`, o `--json` e o painel `/_rors` ([ADRs 0328](0328-depreciacao-no-rors-routes.md) e [0329](0329-depreciacao-no-painel.md)): mostram as datas da action. No OpenAPI, a operação sai com `deprecated: true`.
5. **A rota continua respondendo** depois do `sunset`, como no ADR 0164.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só `[[web.deprecations]]` com o caminho exato | A data fica longe do código da action, e um parâmetro `{..}` no caminho não casa com o caminho real |
| `#[deprecated]` do Rust | Avisa quem chama a função, não o cliente HTTP, e não carrega `sunset` nem link |
| Conferir as datas no boot | Um erro de digitação só aparece ao subir o app; a macro já tem tudo na compilação |
| Somar a regra do prefixo à da action | Dois `Deprecation` na mesma resposta contradizem a RFC 9745 |

## Consequências

- **Positivas:**
  - a data mora junto da action e aparece nos cabeçalhos, no OpenAPI, no `rors routes` e no painel;
  - erros de data falham no build.
- **Negativas e riscos:**
  - uma camada a mais só nas rotas depreciadas; as outras não mudam.
- **Migração e compatibilidade:**
  - os atributos são novos e opcionais;
  - `ActionDef` ganha o campo `deprecated` em `rors::__private`, preenchido pela macro.
- **Fora deste incremento:**
  - o aviso de compilação para quem chama a action pelo cliente tipado (`api-client.ts`) com `@deprecated` no JSDoc (chegou no [ADR 0335](0335-deprecated-no-api-client.md)).
