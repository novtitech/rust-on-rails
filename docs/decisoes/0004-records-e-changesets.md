# 0004. Records e changesets (M2.2)

- **Status:** Aceita
- **Data:** 2026-12-05
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [docs/04 §4.3](../04-camada-de-dados.md#43-nível-1-record-ergonomia-do-active-record), [docs/13](../13-roadmap.md)

## Contexto

O M2.1 entregou conexão, transações e migrations, mas uma action ainda precisa de SQL à mão (`sqlx`) para ler ou gravar uma linha. O documento 04 descreve o nível 1 do `rors-record`: `#[derive(Record)]` com `find`, `all`, `create`, `update` e `delete`, e changesets (inspirados no Ecto) no lugar de callbacks. Este incremento precisa decidir:

- o tipo da chave primária. As migrations do M2.1 já criam `id` como `BIGINT` (PostgreSQL) e `INTEGER` autoincremento (SQLite), e o documento 04 mostrava UUID;
- a crate de data e hora das colunas `timestamp`;
- como os changesets validam campos;
- como o mesmo código funciona em SQLite e PostgreSQL sem `sqlx::Any` (descartado na ADR 0003) e sem `#[cfg]` no código da aplicação, já que as features de dialeto são do `rors-record`;
- como um `DbError` vira `404` ou `422` sem que o `rors-web` dependa do `rors-record`.

## Decisão

1. **Chave primária `Id<T>` sobre `i64`.** `Id<Product>` é um newtype que impede misturar ids de tabelas diferentes, serializa como número e casa com o `id` que as migrations já geram. O derive cria o apelido `ProductId = Id<Product>`. UUIDv7 fica para um marco futuro, como opção por tabela.
2. **Tipos próprios `Timestamp` e `Date`, implementados sobre a crate `time`:**
   - `Timestamp` é um instante em UTC com precisão de microssegundos (a do PostgreSQL, igual nos dois dialetos) e serializa em RFC 3339;
   - `Date` serializa como `AAAA-MM-DD`;
   - os dois cobrem os anos 0000 a 9999 (UTC), o intervalo do RFC 3339: entrada fora dele é recusada como erro de leitura, nunca com pânico;
   - nenhum tipo do `time` aparece na API pública. Cálculos usam `std::time::Duration` (`checked_add`, `checked_sub`) e acessores próprios.

   A escolha inicial foi o `chrono`, mas o `cargo deny` o recusou durante a implementação: o advisory RUSTSEC-2026-0543 o declara sem manutenção, sem versão corrigida. O advisory recomenda `jiff` ou `time`. O `sqlx` 0.9 suporta só o `time`. Tipos próprios evitam que uma nova troca de crate mude o código das aplicações.
3. **`#[derive(Record)]`** num struct com campos nomeados:
   - `#[record(table = "...")]` é obrigatório, sem pluralização mágica;
   - o campo `id: Id<Self>` é obrigatório;
   - `#[record(timestamps)]` exige `created_at` e `updated_at` do tipo `Timestamp` e os preenche;
   - o derive gera métodos inerentes: `find`, `all`, `page`, `count`, `create`, `update(&mut self, changeset, exec)` e `delete(self, exec)`. O `update` substitui o valor em memória pela linha gravada e não o altera em caso de erro: usar o valor antigo por engano fica impossível, e o original continua disponível para refazer o formulário.

   Tabela e campos são validados como identificadores SQL na compilação e sempre citados no SQL gerado. Atributos previstos para depois (`belongs_to`, `has_many`, `soft_delete`, `audited`, `database`) dão erro de compilação que diz o marco.
4. **O executor é explícito.** A trait selada `Executor` é implementada para `&Db`, `&Arc<Db>` e `&mut Tx`. Não existe conexão global.
5. **Os tipos de campo formam um conjunto fechado, pela trait selada `FieldType`:** `bool`, `i16`, `i32`, `i64`, `f32`, `f64`, `String`, `Vec<u8>`, `Timestamp`, `Date`, `Id<T>` e `Option<T>` de qualquer um deles. Toda a decodificação e o bind por dialeto ficam dentro do `rors-record`, e o código gerado não tem `#[cfg]`. Tipos próprios (`Money`, `Uuid`, JSON) chegam com o M2.3 (o JSON chegou no [ADR 0359](0359-coluna-json-no-record.md), como `Json<T>`). Desde o [ADR 0076](0076-enums-gravados-como-texto.md), o conjunto inclui os enums com `#[derive(DbEnum)]`, gravados como texto.
6. **`#[derive(Changeset)]` com `#[changeset(for = Product)]`:**
   - campos com o mesmo nome e tipo de campos do Record, conferidos na compilação; `#[changeset(skip)]` marca campos que não são coluna;
   - com a flag `prepare` (`#[changeset(for = Product, prepare)]`), o derive chama o método inerente `fn prepare(&mut self)` antes de validar, no lugar de `before_validation`/`before_save`. Essa é a forma definitiva: colunas derivadas são campos `#[serde(skip)]` preenchidos no `prepare`. A assinatura é conferida na compilação, com o erro no `prepare` do atributo;
   - `#[changeset(errors_on = "campo")]` numa coluna derivada (ex.: `slug`, calculado em `prepare`) reporta os erros dela, de validação e de banco, no campo de origem (`name`);
   - os atributos de validação são próprios, com mensagens em pt-BR: `length(min, max)`, `range(min, max)`, `not_blank`, `email`, `custom = caminho`;
   - um changeset é uma lista branca: só os campos dele são gravados (sem *mass assignment*). Atualização parcial é feita com outro changeset, com menos campos.
7. **Violação de restrição vira erro de validação no campo**, sem condição de corrida:
   - unicidade: "já está em uso" (`422`, `RORS-VAL-001`);
   - chave estrangeira ao inserir ou alterar: "não existe" (`422`), quando o banco informa a coluna (PostgreSQL);
   - só colunas gravadas pelo changeset, ou apontadas por `errors_on`, viram erro de campo. Uma coluna que o cliente não enviou (ex.: `tenant_id` numa unicidade composta) exporia o schema, então o erro vira `409` genérico: `RORS-DB-013` (unicidade) ou `RORS-DB-014` (chave estrangeira, inclusive excluir um registro ainda referenciado);
   - a coluna é lida do trecho `(colunas)=(` do `DETAIL` do PostgreSQL e da mensagem do SQLite, sem depender do idioma do servidor. O valor nunca é lido.
8. **A classificação dos erros fica na cadeia de `source()`.**
   - O `rors-core` passa a ter `ErrorClass`: tipo (não encontrado, validação ou conflito), código, mensagem pública e erros por campo. `ErrorClass` implementa `Error`.
   - Um erro de domínio se classifica expondo um `ErrorClass` como `source()`. As variantes `NotFound`, `Validation` e `Conflict` de `DbError` fazem isso.
   - A conversão `From<E> for AppError` procura o primeiro `ErrorClass` na cadeia e responde `404`, `422` ou `409` com o código e a mensagem dele. Sem `ErrorClass`, continua `500`.
   - Assim `DbError::NotFound` vira `404` (`RORS-DB-012`) sem acoplar `rors-web` e `rors-record`.
   - `FieldErrors` passa a morar no `rors-core`, e o `rors-web` o reexporta.
9. **`page(número, tamanho)` limita o tamanho a `MAX_PAGE_SIZE` (1000).** `all` é documentado como leitura sem limite, para tabelas pequenas.

10. **Evolução prevista** (para o M2.3 e o M2.4 chegarem sem mudanças incompatíveis):
    - **Paginação:** `Record::page` continua como atalho sem total, devolvendo `Vec<T>`. O `.paginate(página, tamanho)` do query builder (M2.3) devolve `Paginated<T>`, com total e próxima página. São dois níveis do documento 04 (nível 1 e nível 2), não duas formas do mesmo nível;
    - **Nomes reservados:** além dos métodos gerados hoje, `query`, `find_by`, `reload` (gerado desde o ADR 0280), `exists` e `preload` (gerados desde o ADR 0281) ficam reservados no struct do Record. O doc do derive avisa; definir um deles numa aplicação pode deixar de compilar quando o marco chegar;
    - **Traits:** `Record` e `Changeset` são implementadas só pelo derive. Itens novos (colunas tipadas, tipo da chave) podem entrar em versões menores; `COLUMNS` e `TIMESTAMPS` ficam ocultos na documentação;
    - **Chave UUID:** entra como parâmetro com padrão, `Id<T, K = i64>`, sem mudar o código que usa `Id<T>`;
    - **Validação entre campos:** um gancho `#[changeset(validate = função)]` no struct pode vir como adição.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| UUIDv7 como chave padrão | Mudaria o `id` que as migrations do M2.1 já geram (incompatível) e traria a dependência `uuid` antes de existir demanda; fica como opção futura |
| Os dois tipos de chave já no M2.2 | Dobra a superfície e os testes de um incremento que ainda fixa o básico |
| `chrono` | Sem manutenção (RUSTSEC-2026-0543), barrado pelo `cargo deny` |
| `jiff` | Recomendado pelo advisory, mas sem suporte no `sqlx` 0.9; os tipos próprios permitem migrar quando houver |
| Expor os tipos do `time` diretamente | Prende as aplicações à crate escolhida, como aconteceria com o `chrono` |
| Registro global de classificadores (`linkme`) | O registro dentro do `rors-record` usa `#[link_section]`, barrado pelo `forbid(unsafe_code)` do workspace; a cadeia de `source()` dispensa estado global |
| Crates `validator` ou `garde` | Mensagens em inglês, formato de erro próprio que precisaria de adaptação e dependências extras (regex, idna) |
| Métodos como padrão de uma trait (`Record::find`) | Exige a trait no escopo, e a documentação fica longe do tipo; métodos inerentes aparecem no rustdoc do struct da aplicação |
| `impl From<DbError> for AppError` | Impossível: o `From<E: Error>` genérico do `AppError` já cobre `DbError`, e `rors-web` não pode depender de `rors-record` (ADR 0003) |
| `find_by`, filtros e escopos neste incremento | Dependem das colunas tipadas de `db/schema.rs` (M2.3); filtros com nomes em string virariam uma segunda API para a mesma coisa |
| Callbacks (`before_save`) | Descartados no documento 04: `prepare` no changeset é determinístico e explícito |
| `update(&self) -> Self` | Compila sem aviso quando a action responde com o valor antigo (`category.update(..)?; Ok(Json(category))`) |
| `update(self) -> Self` | Perde o valor original quando a validação falha |
| `prepare(&mut self, cs: &mut ChangesetCtx<T>)` (rascunho do documento 04) | Um segundo jeito de gravar colunas derivadas; campos `#[serde(skip)]` já cobrem o caso com tipos conferidos na compilação |

## Consequências

- **Positivas:**
  - CRUD tipado em SQLite e PostgreSQL com o mesmo código;
  - `404` e `422` automáticos com `?`;
  - violação de unicidade tratada sem condição de corrida;
  - nenhuma dependência nova além de `time` (MIT/Apache-2.0) e as dependências dele.
- **Negativas e riscos:**
  - o tipo do campo precisa corresponder ao da coluna (`integer` → `i32`, `big_integer` → `i64`); divergência é detectada na leitura (`RORS-DB-003`, com a coluna no contexto), não na compilação, até o `db/schema.rs` (M2.3);
  - um erro próprio que embrulhe um `DbError` precisa expô-lo como `source()` para manter o `404`/`422`;
  - o nome do campo no erro `422` é o nome da coluna, e um `#[serde(rename)]` no changeset não é refletido;
  - "já está em uso" revela que o valor existe. Em cadastro e recuperação de senha, a action trata o erro e responde igual nos dois casos; o módulo de autenticação fará isso por padrão;
  - qualquer `ErrorClass` na cadeia de `source()` define o status: um `find` interno que falha, embrulhado num erro próprio que o expõe, vira `404`. Para responder `500`, o erro próprio não deve expor o `DbError` como `source()`;
  - sem `#[changeset(prepare)]`, um `fn prepare` definido não roda. O derive não tem como detectar o método esquecido.
- **Migração e compatibilidade:**
  - aditiva para quem usa o `rors`;
  - `FieldErrors` muda de crate, mas continua o mesmo tipo (apelido de `BTreeMap`);
  - `ErrorClass` é público no `rors-core`; aplicações podem usá-lo para classificar os próprios erros.
