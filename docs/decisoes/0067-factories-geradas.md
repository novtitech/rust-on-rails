# 0067. Factories geradas em `db/seeds/factories.rs`

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0007](0007-geradores-de-dados.md), [ADR 0053](0053-ciclo-de-vida-do-banco.md), [ADR 0066](0066-e-commerce-de-referencia.md), [docs/06](../06-estrutura-de-pastas.md), [docs/07](../07-cli.md)

## Contexto

O docs/06 e o docs/07 planejavam factories em `db/seeds/factories.rs`, compartilhadas por seeds e testes. A forma prevista era `factory!(Product { name: fake::Name, ... })`. Os ADRs 0007 e 0053 deixaram as factories para depois.

Sem elas, cada teste monta os dados do zero. No e-commerce de referência (ADR 0066), os testes criam categorias e produtos por requisições HTTP de administrador, só para ter uma linha no banco. Os testes gerados pelo `rors generate model` montam o changeset a partir de um JSON.

## Decisão

1. **Funções geradas, sem macro.** O `rors generate model`, o `resource` e o `scaffold` acrescentam ao `db/seeds/factories.rs` duas funções por Record:

   ```rust
   /// `ProductForm` válido com dados fictícios; `n` diferencia as linhas, para campos únicos.
   pub fn product_form(n: u32, category_id: CategoryId) -> ProductForm {
       ProductForm {
           name: format!("Name {n}"),
           price_cents: 1,
           sku: i32::try_from(n).unwrap_or(i32::MAX),
           born_on: rors::record::Date::today(),
           notes: None,
           category_id,
       }
   }

   /// Grava um `Product` de exemplo.
   pub async fn create_product<'e>(
       n: u32,
       category_id: CategoryId,
       exec: impl Executor<'e>,
   ) -> Result<Product, DbError> {
       Product::create(product_form(n, category_id), exec).await
   }
   ```

   - O `_form` monta o changeset, então a gravação passa pelas validações da aplicação. Para mudar um campo, use `ProductForm { price_cents: 0, ..product_form(1) }`.
   - O `create_` grava em qualquer executor: o `Db`, ou uma `Tx` num seed.
2. **Valores fictícios válidos pelas regras do changeset gerado:**

   | Tipo | Valor |
   |------|-------|
   | Texto (`string`) | `"<Campo> {n}"`, que difere a cada `n` e respeita o `not_blank` e o limite de 255 |
   | `text` | `"Texto de exemplo"` |
   | Número | `1`, ou `n` quando o campo é `:uniq` |
   | `boolean` | `true` |
   | `date` | `Date::today()` |
   | `datetime` | `Timestamp::now()` |
   | `binary` | `vec![1, 2, 3]` |
   | Campo `:null` | `None` |
   | Referência obrigatória | Vira parâmetro (`category_id: CategoryId`), porque a linha de destino precisa existir antes |

3. **Onde fica.** O módulo é `db/seeds/factories.rs`, declarado como `pub mod factories;` em `db/seeds/mod.rs`.
   - Ele faz parte da biblioteca do app. Os testes de integração o usam como `<app>::seeds::factories::create_product(1, cat.id, &db)`, e os seeds como `factories::create_product(..)`.
   - Projetos sem `db/seeds/mod.rs`, anteriores ao ADR 0053, não ganham factories.
   - Sem `use` que possa sobrar: `Date` e `Timestamp` vão com o caminho completo. Assim, o clippy com `-D warnings` do `rors verify` passa com qualquer combinação de campos.
4. **O teste gerado continua como era.** O `rors generate model` ainda monta o changeset do teste a partir do JSON de exemplo. Trocar esse teste pela factory fica para depois.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `factory!(Product { name: fake::Name, ... })`, como no docs/07 | Exige uma macro nova e o crate `fake`, com suas dependências. As funções geradas fazem o mesmo trabalho com código comum, que o compilador confere quando o Record muda e que agentes e pessoas leem sem conhecer uma DSL |
| Factories em `tests/support/` | Os seeds não as alcançariam: `tests/` não faz parte da biblioteca |
| Dados aleatórios a cada execução | Testes deixam de ser determinísticos. O `n` explícito gera dados distintos e repetíveis |

## Consequências

- **Positivas:**
  - um teste cria a linha de que precisa em uma chamada, passando pelas mesmas validações da aplicação;
  - os seeds de desenvolvimento usam as mesmas funções.
- **Negativas e riscos:**
  - o arquivo cresce com o número de Records;
  - uma mudança no changeset feita à mão, como um campo novo, exige atualizar o `_form`. O compilador aponta o campo que falta.
- **Migração e compatibilidade:** projetos existentes ganham o `factories.rs` na próxima vez que um gerador de Record rodar. Os Records que já existiam não ganham factory sozinhos.
