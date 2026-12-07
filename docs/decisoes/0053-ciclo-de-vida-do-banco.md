# 0053. Ciclo de vida do banco: `db create`, `drop`, `seed`, `setup`, `reset` e `redo` (M2.8)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/04](../04-camada-de-dados.md), [docs/06](../06-estrutura-de-pastas.md), [docs/07](../07-cli.md), [docs/13](../13-roadmap.md), [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0007](0007-geradores-de-dados.md), [ADR 0008](0008-schema-e-sql-verificado.md)

## Contexto

O MVP (docs/13 §13.3) pede `db *`. O mapa da CLI (docs/07 §7.2) lista:

- `create`, `drop`, `migrate`, `rollback`, `redo`, `reset` e `status`;
- `seed` e `setup`, em que `setup` = create + migrate + seed.

A estrutura de pastas (docs/06) prevê `db/seeds/`. O binário da aplicação só tinha `migrate`, `rollback`, `status`, `schema` e `lint`. Por isso:

- um projeto PostgreSQL novo pedia `createdb` à mão antes do `db migrate`;
- não havia como gravar dados iniciais nem recomeçar o banco de desenvolvimento.

Apagar o banco é a operação mais destrutiva da CLI. Um `--env production` digitado por engano não pode apagar dados.

## Decisão

1. **Seis subcomandos novos** no binário da aplicação (`<app> db …`) e no `rors db …`, todos com `--json` e `--env`:

   | Comando | Passos |
   |---------|--------|
   | `db create` | cria o banco se não existir |
   | `db drop` | apaga o banco se existir |
   | `db seed` | roda a função de seeds |
   | `db setup` | create → migrate → seed |
   | `db reset` | drop → create → migrate → seed |
   | `db redo [--steps N]` | rollback N → migrate |

   - Cada passo é idempotente: rodar `db setup` de novo informa "o banco já existe" e "nenhuma migration aplicada".
   - O `--json` traz `{command, database, steps: [{step, created | dropped | migrations | seeded}], schema}`.
   - Depois de um passo que muda o schema, `db/schema.rs` é regenerado como no `db migrate` (ADR 0008).
2. **Criar e apagar pela porta `DatabaseAdmin`.**
   - O trait ganhou `create` e `drop_database`, com implementação padrão "não suportado". Uma camada de dados de terceiros continua compilando.
   - **SQLite:** o banco é o arquivo da URL, com caminho relativo à raiz do projeto. O `create` cria a pasta e o arquivo. O `drop` apaga o arquivo e os `-wal`, `-shm` e `-journal`. Um banco em memória é recusado (`RORS-DB-023`).
   - **PostgreSQL:** `CREATE DATABASE` e `DROP DATABASE` rodam por uma conexão ao banco de manutenção (`postgres`, ou `template1` se aquele recusar), com as credenciais e o TLS da própria URL.
     - O nome vem da URL, vai entre aspas (aspas internas dobradas) e tem até 63 bytes.
     - `postgres`, `template0` e `template1` são recusados.
     - Banco com conexões abertas (`55006`) e falta de permissão (`42501`) viram `RORS-DB-023` com o que fazer. O `DROP` não usa `WITH (FORCE)`: derrubar as conexões de outros processos fica com a pessoa.
3. **`drop` e `reset` só rodam com três condições** (senão, `RORS-DB-022`, antes de qualquer passo):
   - o ambiente é `development` ou `test`. A regra é uma lista do que é permitido, então um ambiente com nome novo (`staging`, `qa`) também é protegido;
   - o binário é um build de depuração. Sem `RORS_ENV`, o ambiente cai em `development`: o binário de release num servidor sem a variável não pode apagar o banco por esse esquecimento;
   - o banco está nesta máquina: arquivo SQLite ou PostgreSQL por socket ou loopback. Um `RORS__DATABASE__URL` de produção exportado no terminal de desenvolvimento não é apagado.

   A chave `database.allow_drop` (padrão `false`) dispensa as três condições numa execução pontual (`RORS__DATABASE__ALLOW_DROP=true`).
   - Ela só vale por variável de ambiente. Gravada em `rors.toml` ou `config/*.toml`, ela é recusada com a origem na mensagem: um arquivo versionado desligaria a trava para sempre.
   - A porta `DatabaseAdmin` ganhou `is_local`, com padrão `false` (falha fechada).
4. **Seeds são uma função registrada no builder:** `App::builder().database().seeds(seeds::run)`.
   - A função recebe o `Ctx` montado (`ctx.db()`) e devolve `Result<(), rors::SeedError>`.
   - Ela deve ser idempotente: o `db setup` roda de novo no mesmo banco.
   - Sem `.seeds(..)`, o passo informa "nenhum seed registrado" e o comando passa.
   - Um erro da função vira `RORS-DB-024`. O que ela já gravou continua no banco, sem transação implícita: um seed pode gravar em várias tabelas e chamar serviços.
5. **Projetos gerados** (`rors new` com banco) trazem `db/seeds/mod.rs` com uma função vazia, incluída em `src/lib.rs` por `#[path]` como as migrations, e `.seeds(seeds::run)`.
   - O `rors new` passa a sugerir `rors db setup`. No PostgreSQL, o `createdb` manual deixa de ser necessário.
   - O `AGENTS.md` e o `README.md` gerados citam os comandos.
6. **Fora deste incremento:**
   - `db/seeds/development.rs` por ambiente (docs/06); ~~`factories.rs` e o `factory!`~~: as factories chegaram como funções geradas ([ADR 0067](0067-factories-geradas.md));
   - ~~`db console`~~: entregue depois, com o `psql` ou o `sqlite3` e somente leitura fora de `development` e `test` ([ADR 0069](0069-db-console.md));
   - ~~`db_seed` e `db_setup` como ferramentas do MCP~~: entregues depois, com as mesmas travas do `db_migrate` (perfil `develop`, só `development`, sem `RORS__DATABASE*` no ambiente). `db_drop` e `db_reset` continuam fora do MCP, porque apagam dados.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Seeds como arquivo SQL (`db/seeds.sql`) | Não passa pelos Records nem pelas validações, e o SQL difere entre SQLite e PostgreSQL. A função Rust usa os mesmos changesets da aplicação |
| Seeds descobertos por `linkme`, como as migrations | Um único ponto de entrada é suficiente, e a ordem entre seeds fica explícita no código. O builder já é onde a aplicação se compõe |
| `DROP DATABASE … WITH (FORCE)` | Derruba as conexões do `rors server` e do worker sem avisar, e exige PostgreSQL 13+. A mensagem `RORS-DB-023` diz o que parar |
| Proibir `drop` fora de `development`/`test` sem saída | Ambientes efêmeros (preview, CI com `RORS_ENV=ci`) precisam recriar o banco. A chave explícita e desligada por padrão segue docs/17 |
| Lista de ambientes proibidos (`production`) | Falha aberta: um ambiente novo, como `staging`, ficaria desprotegido |
| Só o nome do ambiente | Sem `RORS_ENV`, o ambiente cai em `development`, e um `db reset` num servidor apagaria a produção. Build de depuração e banco local fecham esse caminho |
| Gravar o ambiente no banco (como o `ar_internal_metadata` do Rails) | Precisa de uma tabela nova e de uma migration em todo projeto. Build de release e banco remoto já cobrem o caso do servidor de produção. Fica como reforço possível |

## Consequências

- **Positivas:**
  - `rors new` → `rors db setup` → `rors server` funciona também no PostgreSQL;
  - recomeçar o banco de desenvolvimento é um comando;
  - os dados iniciais são código revisado e testado.
- **Negativas e riscos:**
  - a função de seeds roda fora de transação: um erro no meio deixa dados parciais (por isso, seeds idempotentes);
  - no PostgreSQL, o usuário da URL precisa de `CREATEDB` para o `db create`; sem isso, a mensagem diz como conceder;
  - o PostgreSQL de desenvolvimento num contêiner com outro nome de host (`db` no Docker Compose) conta como remoto e pede `RORS__DATABASE__ALLOW_DROP=true` para o `db reset`;
  - um arquivo SQLite de produção, num servidor sem `RORS_ENV` e com um build de depuração, ainda seria apagado. Um build de depuração em produção já é um erro que o `rors build` evita.
- **Migração e compatibilidade:**
  - o trait `DatabaseAdmin` ganhou três métodos com implementação padrão (compatível): `create`, `drop_database` e `is_local`;
  - `AppBuilder::seeds`, `rors::SeedError`, a chave `database.allow_drop` e os códigos `RORS-DB-022` a `RORS-DB-024` são novos;
  - projetos existentes não mudam: sem `.seeds(..)`, `db seed` só avisa.
