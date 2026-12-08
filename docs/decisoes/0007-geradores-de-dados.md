# 0007. Geradores da camada de dados (M2.5)

- **Status:** Proposta
- **Data:** 2026-12-06
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0004](0004-records-e-changesets.md), [ADR 0006](0006-associacoes.md), [docs/07](../07-cli.md), [docs/13](../13-roadmap.md)

## Contexto

O M2.4 fechou a camada de dados que uma fatia usa: migrations, Records, changesets, query builder e associações. Escrever tudo isso à mão para cada tabela é repetitivo e fácil de errar: o nome da migration, o tipo Rust que corresponde ao da coluna, a chave estrangeira e o índice dela, o changeset com as validações, as cinco actions e os testes. O documento 07 prevê `rors generate migration`, `model`, `resource` e `scaffold` com campos na linha de comando (`name:string:uniq`).

Dois fatos limitam o que dá para gerar agora:

- o projeto criado por `rors new` não tem banco: sem a feature `sqlite`, sem `db/migrations` e sem `.database()`;
- o `scaffold` do documento 07 gera páginas e policy, e ainda não existem nem frontend nem autorização.

## Decisão

1. **`rors new` cria o projeto com banco.**
   - O padrão é SQLite: feature `sqlite` no `rors`, `db/migrations/mod.rs` vazio, `.database()` no `app()` e a URL em `config/development.toml` (`sqlite://db/development.sqlite3`) e `config/test.toml` (`sqlite::memory:`, um banco por `TestApp`).
   - `--db postgres` usa o PostgreSQL em desenvolvimento (`postgres://localhost/<app>_development`), com a feature `postgres` no `rors`. Os testes continuam no SQLite em memória, como no `examples/hello`: cada `TestApp` tem um banco isolado, e os testes gerados não interferem entre si. A feature `sqlite` entra só em `[dev-dependencies]`, então o binário de produção não carrega o SQLite.
   - Testar contra o PostgreSQL exige um banco isolado por `TestApp`, planejado para um marco futuro. Apontar `config/test.toml` para um PostgreSQL compartilhado faria os testes gerados interferirem entre si, então o template não sugere isso.
   - `--db none` cria o projeto sem banco, como antes.
   - Produção não recebe URL: ela vem de `RORS__DATABASE__URL`, e sem ela o boot falha (`RORS-DB-001`). Nada falha aberto.
   - O ambiente vem de `RORS_ENV`, e sem ele o app roda em `development`, com a URL de desenvolvimento. Por isso o `README.md` e o `AGENTS.md` gerados dizem que produção exige `RORS_ENV=production`.
   - Os geradores de dados exigem `db/migrations/mod.rs`. Sem ele, o erro diz como ligar o banco.
2. **Três geradores neste incremento.** `scaffold` responde que ainda não está disponível e indica o `resource`, que recebe os mesmos argumentos:

   | Comando | Gera |
   |---------|------|
   | `rors g migration <NomeEmCamel> [campos…]` | uma migration em `db/migrations/`, registrada no `mod.rs` |
   | `rors g model <Record> [campos…] [--in <fatia>]` | migration `create_<tabela>`, Record, changeset `<Record>Form` e teste de persistência |
   | `rors g resource <Record> [campos…] [--in <fatia>]` | o mesmo do `model`, mais as cinco actions JSON e o teste HTTP no lugar do de persistência |

3. **Campos `nome:tipo[:modificador…]`**, só com os tipos que o `#[derive(Record)]` já lê:

   | Tipo | Coluna | Campo |
   |------|--------|-------|
   | `string` | `t.string` | `String` (validação `length(max = 255)`; `not_blank` se obrigatório) |
   | `text` | `t.text` | `String` |
   | `integer`, `bigint` | `t.integer`, `t.big_integer` | `i32`, `i64` |
   | `float` | `t.float` | `f64` |
   | `boolean` | `t.boolean` | `bool` |
   | `date`, `datetime` | `t.date`, `t.timestamp` | `Date`, `Timestamp` |
   | `binary` | `t.binary` | `Vec<u8>` |
   | `references` | `t.references("<nome>_id", "<tabela>")` + índice | `<Alvo>Id` e `belongs_to(<Alvo>)` |

   - **Modificadores:** `null` (coluna `NULL`-ável, campo `Option<T>`), `uniq` (`.unique()`), `index` (`m.add_index`) e, desde a validação do RoRs-Bench ([ADR 0061](0061-rors-bench-de-produtividade.md)), `default=<valor>` (`.default(<literal>)` na coluna). O valor padrão vale para `string`, `text`, `integer`, `bigint`, `float` e `boolean`, é conferido contra o tipo (faixa do inteiro, `float` finito, `true`/`false`, texto com até 255 caracteres e sem caracteres de controle) e fica só no banco: o changeset continua exigindo o campo. Um número depois de `string` (`name:string:120`) é o limite: `.limit(120)` na coluna (`VARCHAR(120)` no PostgreSQL) e `length(max = 120)` no changeset; sem ele, 255. O tipo `enum{a,b}` gera um enum com `#[derive(DbEnum)]` ([ADR 0076](0076-enums-gravados-como-texto.md)).
   - **Previstos no documento 07 e ainda não disponíveis**, com erro que diz isso: `decimal`, `money`, `uuid`, `json`, `enum`, `attachment`, e o limite `string:120`. Falta o tipo Rust no Record, e gerar código que não compila seria pior que recusar.
   - `id`, `created_at` e `updated_at` são gerados sempre e não podem ser campos. Nomes repetidos, palavras reservadas do Rust e nomes fora de snake_case são recusados. O mesmo vale para o Record, a fatia de `--in` e o nome da migration: um nome que geraria código que não compila (`Type`, `--in type`) é recusado antes de escrever.
   - Nomes que parecem segredo (`password`, `password_digest`, `api_token`, `client_secret`, `*_api_key`…) são recusados: o Record gerado devolve todos os campos nas respostas JSON. Senhas chegam com o módulo de autenticação; outro segredo é acrescentado à mão com `#[serde(skip_serializing)]`.
4. **`references` aponta para um Record que já existe.** O gerador procura `pub struct <Alvo>` em `src/features/*/records.rs` e importa `crate::features::<fatia>::{<Alvo>, <Alvo>Id}`. Se o alvo não existir, o erro manda gerá-lo antes. A migration do alvo já existe, então a ordem das migrations fica correta. Chave obrigatória usa `ON DELETE RESTRICT` (o padrão da DSL); chave com `null` usa `SET NULL`.
5. **Nomes por convenção, os mesmos das associações (ADR 0006):**
   - a tabela é o plural do Record em snake_case (`OrderItem` → `order_items`);
   - a fatia padrão é a tabela, e `--in` muda;
   - os caminhos HTTP são a tabela em kebab-case (`/order-items`);
   - as rotas são `<tabela>.index|show|create|update|delete`;
   - as funções são `list_<tabela>`, `show_<record>`, `create_<record>`, `update_<record>` e `delete_<record>`;
   - a página da listagem é `<Tabela>Page` (`OrderItemsPage`).
6. **`generate migration` interpreta o nome:**

   | Nome | Corpo |
   |------|-------|
   | `CreateProducts campos…` | `create_table("products")` com os campos e `timestamps` |
   | `AddSkuToProducts campos…` | `alter_table` com os campos. Todos precisam de `:null` ou de `default=<valor>`: as linhas que já existem precisam de um valor. `uniq` vira `add_unique_index`, porque o SQLite não adiciona coluna `UNIQUE`. O Record da tabela (`#[record(table = "products")]` em `src/features/*/records.rs`) ganha os campos novos antes de `created_at`; referências, campos que já existem e o changeset ficam para quem gerou, com aviso ([ADR 0066](0066-e-commerce-de-referencia.md), lacuna 1) |
   | `RemoveSkuFromProducts sku…` | `drop_column` de cada campo (irreversível, como na DSL) |
   | `AddIndexToProducts colunas…` | `add_index`, ou `add_unique_index` com `:uniq` |
   | outro | migration vazia, com um comentário que indica a DSL |

   - O carimbo é a hora UTC atual (`AAAAMMDDhhmmss`). Se não for maior que o da última migration, o gerador usa o da última mais um segundo, e a ordem de aplicação acompanha a ordem de geração.
   - Uma migration com o mesmo nome (`*_create_products.rs`) já existente é erro.
   - Os prefixos `Create`, `Add…To`, `Remove…From` e `AddIndexTo` só valem seguidos de maiúscula: `CreatedAtBackfill` gera uma migration vazia.
7. **Escrita segura.**
   - Cada gerador monta a lista completa de arquivos a criar e alterar e confere todos os conflitos (arquivo existente, Record, rota ou função repetida) antes de escrever o primeiro. Um erro não deixa o projeto pela metade.
   - `--dry-run` mostra a lista sem escrever.
   - `--json` imprime o resultado para agentes e CI: `{"tool": "generate", "status": "ok", "dry_run": false, "changes": [{"action": "create", "path": "…"}], "warnings": [...]}`, com caminhos relativos à raiz e `/` como separador. Mudar esse formato é mudança incompatível.
   - Arquivos existentes (`records.rs`, `actions.rs`, `mod.rs`) recebem o código no fim e só os `use` (e os nomes dentro deles) que faltam. As linhas `mod` e `pub use` entram no grupo delas, em ordem, sem separar um item dos seus atributos.
   - Um Record, rota, função ou struct de página que já existe é erro. O gerador ainda não "oferece só o que falta" (princípio 3 do documento 07): isso fica para quando os templates forem sobrescrevíveis.
   - O `rustfmt` roda nos arquivos gerados que não declaram módulos (não em `mod.rs`, `lib.rs` e `main.rs`), com a edição do `Cargo.toml` do projeto.
8. **O código gerado segue o `examples/hello`**, a referência até o documento 06 ser revisado.
   - O changeset tem `deny_unknown_fields`.
   - A listagem usa `paginate` (página padrão de 20, até `MAX_PAGE_SIZE`).
   - `404`, `409` e `422` vêm do `?`.
   - Os testes migram o banco em memória e usam valores de exemplo fictícios. Com uma referência obrigatória, o teste confere que um alvo inexistente é recusado, porque o gerador não sabe criar o alvo.
   - As actions do `resource` são públicas, porque a autorização ainda não existe. Um `actions.rs` novo começa com um aviso, e a CLI repete o aviso a cada `resource`. Quando o módulo de autenticação chegar, o `resource` passa a gerar a política "negar por padrão", uma mudança de saída anunciada no CHANGELOG.
9. **Fora deste incremento:** `scaffold` com páginas e policy, factories e seeds, templates sobrescrevíveis em `.rors/templates/`, diff no `--dry-run`, `rors db migrate` automático depois de gerar, migrations de renomeação (expand/contract), índices `CONCURRENTLY` e `RemoveXFromY` reversível.
   - Os templates e os caminhos (`src/features/<fatia>/`, `db/migrations/`, `tests/`) estão hoje no código do gerador. Torná-los um ponto de extensão (layout configurável e templates do projeto) pede uma ADR própria.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Ligar o banco no primeiro `generate model` | Editaria `Cargo.toml`, `rors.toml` e `lib.rs`, que o usuário pode ter mudado; o gerador ficaria frágil e mágico |
| Só documentar como ligar o banco | O primeiro contato com `generate model` seria um erro, contra o "padrões fortes" |
| `scaffold` igual ao `resource` por enquanto | O comando mudaria de saída quando ganhasse páginas; o `resource` do documento 07 já é "scaffold sem páginas" |
| Gerar todos os tipos do documento 07 (`decimal`, `json`…) | O Record ainda não tem esses tipos; o código gerado não compilaria |
| Teste com o alvo da referência criado pelo gerador | O gerador precisaria conhecer os campos obrigatórios do alvo e os dele, recursivamente |
| `references` sem procurar o alvo | Um alvo inexistente só apareceria como erro de compilação no código gerado |
| Sempre `NOT NULL` em `AddXToY` | A migration falharia ao rodar no SQLite |

## Consequências

- **Positivas:**
  - do `rors new` a uma API JSON com banco, validação e testes em três comandos;
  - o código gerado é o mesmo que se escreveria à mão seguindo o `examples/hello`, e passa no `rors verify`;
  - erro de nome ou de tipo aparece no gerador, com a correção, e não na compilação.
- **Negativas e riscos:**
  - o plural automático tem as limitações da ADR 0006 (`Person` → `persons`). Hoje o `model` não tem opção de nome, então é preciso renomear à mão;
  - a busca do alvo de `references` lê os arquivos como texto, e um Record declarado fora de `records.rs` não é achado;
  - o teste gerado de um Record com referência obrigatória é mais fraco que o de um sem referência;
  - as rotas geradas pelo `resource` são públicas até existir autorização. O aviso no arquivo e na CLI reduz, mas não elimina, o risco de publicá-las sem proteção;
  - um projeto sem `RORS_ENV` roda em `development` mesmo num servidor. A documentação gerada avisa, mas o padrão continua sendo do framework (fora deste incremento).
- **Migração e compatibilidade:**
  - projetos novos passam a ter banco por padrão. Projetos já criados não mudam e podem ligar o banco à mão (documento 07);
  - a mensagem de `generate controller` passa a indicar `generate resource`.
