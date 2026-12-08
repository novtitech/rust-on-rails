# 0005. Query builder e colunas tipadas (M2.3)

- **Status:** Proposta
- **Data:** 2026-12-05
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [docs/04 §4.4 e §4.6](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel), [docs/13](../13-roadmap.md)

## Contexto

O M2.2 entregou Records com `find`, `all` e `page`, mas buscar por outra coluna que não o `id` ainda exige SQL à mão. O documento 04 prevê o nível 2: `Product::query().filter(products::price.gt(x))`, com tipos verificados na compilação. O roadmap ligava isso ao `db/schema.rs`, gerado depois de cada migration. Este incremento precisa decidir:

- de onde vêm os tipos das colunas;
- como o filtro fica dinâmico (`if let Some(..) { q = q.filter(..) }`) sem a explosão de tipos do Diesel;
- a forma de `find_by` e da paginação com total, já reservadas na ADR 0004.

As migrations aceitam SQL cru (`m.sql(up, down)`). Por isso, o schema real só pode ser conhecido por introspecção do banco, e não reexecutando a DSL. Esta ADR revê a premissa da ADR 0004 (tabela de alternativas) de que `find_by` e os filtros dependeriam do `db/schema.rs`.

## Decisão

1. **As colunas tipadas vêm do `#[derive(Record)]`.**
   - Ao lado do struct, o derive gera um módulo com o nome da tabela e uma constante por campo: `categories::name: TypedColumn<Category, String>`. O tipo é o do campo.
   - Dois Records da mesma tabela no mesmo módulo (ex.: uma projeção) colidiriam. Por isso `#[record(columns = "outro_nome")]` renomeia o módulo.
   - O nome `TypedColumn` evita conflito com o `Column` da DSL de migrations.
   - O `db/schema.rs` passa para o M2.4, junto do `sql!`, que precisa dele para validar SQL livre.
2. **Uma expressão é `Expr<R>`, com o corpo apagado e o Record no tipo.** Por isso `.filter()` aceita qualquer combinação dinâmica, mas filtrar `Category` com uma coluna de `Product` não compila.
   - **Operadores:** `eq`, `ne`, `gt`, `ge`, `lt`, `le`, `between`, `eq_any`; `is_null` e `is_not_null` só em colunas `Option<T>`; combinação com `and`, `or` e `not`.
   - **Operando:** é o valor do tipo da coluna. Colunas de texto aceitam `&str`.
   - **Referências:** `eq(&valor)` e `eq_any(&lista)` também valem nos tipos `Copy` e em `Id<T>`. Um operando errado dá erro de compilação com nota em pt-BR (`#[diagnostic::on_unimplemented]`).
   - **`Option<T>`:** numa coluna `Option<T>`, `eq` recebe `T`. Escrever `= NULL` (sempre falso no SQL) não compila; use `is_null`.
   - **`eq_any` vazio** é falso.
   - **Limite de parâmetros:** uma consulta acima do limite do banco (32766 no SQLite, 65535 no PostgreSQL) é recusada antes de executar, com `RORS-DB-015`. É um erro `500`: a aplicação limita listas que vêm do cliente.
   - **Profundidade:** `and` e `or` são n-ários, então `a.or(b).or(c)` (ou `filter` em laço) fica num nível só, de qualquer tamanho. Alternar `and`, `or` e `not` aumenta a profundidade. Acima de 32 níveis, a consulta falha com `RORS-DB-017`, sem estourar a pilha. A árvore é percorrida por recursão; sem limite, uma condição montada em laço sobre a entrada derrubaria o processo.
3. **Busca em texto: `contains`, `starts_with` e `icontains`.**
   - Usam `instr` (SQLite) e `strpos` (PostgreSQL), e não `LIKE`. Assim não há curingas para escapar, e a diferenciação de maiúsculas é a mesma nos dois bancos: o `LIKE` do SQLite ignora maiúsculas, o do PostgreSQL não.
   - `icontains` compara `lower(coluna)` com `lower(termo)`.
4. **`QueryOf<R>` vem de `R::query()`.** O nome evita conflito com o extrator `Query` do prelude, e `QueryOf` também entra no prelude (escopos escrevem `-> QueryOf<Self>`).
   - **Montagem:** `filter` acumula com `AND`. `order(col.asc())` acrescenta critérios e sempre termina em `"id"`, então a ordem é determinística, inclusive na paginação. Há também `limit` e `offset`.
   - **`NULL` na ordenação:** fica na mesma posição nos dois bancos, `NULLS LAST` em `asc` e `NULLS FIRST` em `desc` (o padrão do PostgreSQL). Sem isso, o SQLite faria o contrário.
   - **Execução:** `all`, `first` (`Option`; respeita o `offset`), `count` e `exists` (ignoram ordem, limite e deslocamento), `paginate`, `delete_all` e `delete_all_rows`. `limit` não tem teto: um valor vindo do cliente é limitado pela aplicação ou usa `paginate`.
   - **`delete_all` exige filtro.** Sem filtro, falha com `RORS-DB-016`, porque um filtro opcional que não veio apagaria a tabela. Apagar tudo é `delete_all_rows`, com nome explícito.
   - **Executor:** o mesmo explícito da ADR 0004.
5. **`R::find_by(expr, exec)` devolve o Record ou `RORS-DB-012` (`404`), como o `find`.** Para "talvez exista", existe `query().filter(..).first(..)`. O campo `id` de `DbError::NotFound` passa a ser `Option<i64>`. Isso só afeta código ainda não lançado: o M2.2 não saiu em versão.
6. **`paginate(página, tamanho)` sempre conta o total.**
   - Devolve `Paginated<T>`: `items`, `page`, `per_page`, `total` e `total_pages`, serializado nesse formato. `Paginated::new` monta o mesmo envelope fora do banco (adaptador em memória, `sql!` no M2.4).
   - O tamanho fica entre 1 e `MAX_PAGE_SIZE`.
   - São duas consultas no mesmo executor. Para que total e página sejam consistentes entre si, use uma transação.
7. **No SQLite, `Timestamp` é gravado como texto de largura fixa** (`2026-12-05T12:00:00.000000Z`). O SQLite compara texto em ordem lexicográfica, e larguras variáveis (`…:00Z` e `…:00.5Z`) ficariam fora da ordem cronológica em `gt` e `order`. Pelo mesmo motivo, o `DEFAULT` de `t.timestamps()` (e `DefaultValue::CurrentTimestamp`) no SQLite passa a ser `strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')`, no lugar de `CURRENT_TIMESTAMP` (`2026-12-05 12:00:00`).
8. **Escopos são funções comuns** que devolvem `QueryOf<Self>` ou `Expr<Self>`. A macro `#[scopes]` fica para depois.
9. **Evolução prevista (M2.4)**, sem quebrar o que existe:
   - **Joins:** `QueryOf<R, J = ()>`, com `filter` aceitando condições das tabelas ligadas. As colunas passam a sair qualificadas com a tabela quando houver join. Entregue pelo [ADR 0155](0155-join-tipado.md) noutra forma: um tipo próprio, `Joined<R, T>`, e uma subconsulta por lado em vez de colunas qualificadas;
   - **Projeções:** `select((col_a, col_b))` muda o tipo de saída da consulta;
   - **Operandos:** outra coluna e subconsultas passam a ser `Operand` (`reviews::product_id.eq(products::id)`, `eq_any(Category::query()...)`). O trait é selado, então isso é aditivo;
   - **Uma fonte de colunas:** o derive continua a única fonte das colunas do builder. O `db/schema.rs` do M2.4 confere os Records contra o banco e valida o `sql!`, sem gerar um segundo conjunto de colunas.
10. **Fora deste incremento:**
   - joins, projeções em tupla (`select`), `group_by` e agregações, que ficam para o M2.4 com as associações;
   - upsert, `update_all`, paginação por cursor, `stream` e `explain`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `db/schema.rs` gerado já no M2.3 | Exige introspecção por dialeto, a macro `schema!` e um arquivo versionado, só para obter tipos que o Record já declara; o `sql!` (M2.4) é quem precisa do schema completo |
| Nomes de coluna em string (`filter("name", ..)`) | Erro de digitação só aparece em execução; seria uma segunda API para a mesma coisa |
| Um tipo genérico por filtro (Diesel) | Queries dinâmicas viram tipos impossíveis de nomear e mensagens de erro longas |
| `LIKE` com escape de `%` e `_` | A diferença de maiúsculas entre SQLite e PostgreSQL vazaria para a aplicação |
| Nome `Query<R>` | Colide com o extrator `rors::Query` do prelude; um escopo `-> Query<Self>` não compilaria |
| `delete_all` sem filtro apaga tudo (Rails) | Falha aberta: um filtro opcional ausente apagaria a tabela |
| Árvore binária de `AND`/`OR` | Filtros em laço sobre a entrada estouram a pilha (no `Debug` e no `Drop`), derrubando o processo |
| Total opcional na paginação | Mais uma escolha para quem usa; tabelas enormes pedem paginação por cursor, que virá depois |
| `find_by` devolvendo `Option` | Toda action precisaria de `.ok_or(..)` para responder `404`; `first` cobre o caso opcional |

## Consequências

- **Positivas:**
  - filtros, ordenação e paginação tipados, com o mesmo código em SQLite e PostgreSQL;
  - colunas e operandos errados não compilam;
  - queries dinâmicas sem tipos complexos;
  - nenhuma dependência nova.
- **Negativas e riscos:**
  - o módulo com o nome da tabela pode colidir com outro item de mesmo nome no módulo do Record. O erro é de compilação, e `#[record(columns = "...")]` resolve;
  - o módulo gerado usa `use super::*`, então um tipo de campo escrito com caminho relativo (`super::X`, `self::X`) não resolve dentro dele. Escreva o tipo importado ou com caminho absoluto (`crate::...`);
  - os tipos das colunas ainda não são conferidos contra o banco: a divergência aparece na leitura (`RORS-DB-003`) até o M2.4;
  - `contains`, `starts_with` e `icontains` não usam índice (varredura da tabela). O `lower` do SQLite só converte ASCII, então `icontains` não iguala "Ç" e "ç" nele;
  - linhas gravadas por migrations anteriores no SQLite com `CURRENT_TIMESTAMP` mantêm o formato antigo e não comparam em ordem com as novas;
  - o módulo gerado não resolve um Record declarado dentro de uma função (`super::Struct` não o alcança).
- **Migração e compatibilidade:**
  - aditiva. O derive passa a gerar `query`, `find_by` e o módulo de colunas; esses nomes já estavam reservados na ADR 0004;
  - `DbError::NotFound { id }` muda de `i64` para `Option<i64>` antes do primeiro lançamento com Records.
