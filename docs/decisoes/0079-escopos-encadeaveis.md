# 0079. `#[scopes]`: escopos encadeáveis na consulta

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [docs/04 §4.3](../04-camada-de-dados.md#escopos)

## Contexto

Desde o M2.3, um escopo é uma função comum que recebe e devolve `QueryOf<Self>`. Combinar escopos aninha chamadas de dentro para fora (`Ticket::never_reopened(Ticket::in_state(Ticket::query(), s))`), e a leitura fica na ordem inversa do que a consulta faz. O docs/04 planeja a macro `#[scopes]`, que encadeia os escopos como métodos, como os `scope` do Active Record.

`QueryOf<R>` é do `rors-record`. O app não pode acrescentar métodos inerentes a um tipo de outro crate, então os métodos precisam vir de uma trait.

## Decisão

1. **`#[scopes]`** (`rors::record::scopes`, também no prelúdio) vai num `impl Record { .. }` sem trait e sem genéricos. Cada função associada cujo primeiro argumento é `QueryOf<Self>` vira um método da trait `<Record>Scopes`, implementada para `QueryOf<Record>`:
   - o método recebe `self` e os demais argumentos da função e chama a função original. `Self` nos tipos dos argumentos vira o Record;
   - os `///` da função vão para o método da trait;
   - a função continua no `impl`, chamável como antes, e as demais funções do `impl` não mudam.
2. **Erros de compilação:** uma função que recebe `QueryOf<Self>` e devolve outra coisa, um escopo `async`, `const` ou `unsafe`, um `impl` de trait ou genérico, um `#[scopes]` com argumentos e um `impl` sem nenhum escopo. Cada mensagem diz a forma esperada.
3. **A trait é `pub` e fica no módulo do `impl`.** Fora dele, importe-a como qualquer trait de extensão. A fatia a reexporta no `mod.rs` junto com o Record, e outra fatia a usa pela API pública (docs/02 §2.4).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Métodos inerentes em `QueryOf<Record>` | O Rust não permite um `impl` inerente num tipo de outro crate |
| Trait única do framework com um tipo associado de escopos | Os escopos têm assinaturas diferentes por Record; uma trait por Record é o que o compilador consegue conferir sem genéricos complexos |
| Gerar a trait no prelúdio de cada fatia | O framework não controla os módulos do app; uma importação explícita é previsível e aparece no `rors check boundaries` |
| Escopos `async` que já executam a consulta | Misturaria montar e executar a consulta; quem executa continua sendo `all`, `first`, `count` ou `paginate` |

## Consequências

- **Positivas:**
  - `Ticket::query().in_state(s).never_reopened().all(&db)` lê na ordem em que a consulta é montada;
  - os escopos continuam funções comuns, testáveis sem a macro.
- **Negativas e riscos:**
  - um import a mais (`<Record>Scopes`) fora do módulo do Record; sem ele, o erro do compilador sugere a trait;
  - dois `#[scopes]` no mesmo Record geram duas traits com o mesmo nome, o que é erro de compilação: junte os escopos num só `impl`.
- **Migração e compatibilidade:**
  - macro nova; escopos escritos como funções continuam valendo sem mudança.
