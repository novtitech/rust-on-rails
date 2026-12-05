# 0003. Fundação da camada de dados: sqlx, seção `[database]` e migrations em DSL Rust

- **Status:** Aceita
- **Data:** 2026-12-05
- **Autores:** @edinaldo-novti
- **Relacionados:** [04-camada-de-dados](../04-camada-de-dados.md), [06-estrutura-de-pastas](../06-estrutura-de-pastas.md), [17-configuracao-e-modularidade](../17-configuracao-e-modularidade.md), [13-roadmap](../13-roadmap.md)

## Contexto

O marco M2 entrega o `rors-record` descrito no documento 04. O escopo é grande demais para um único PR, e o primeiro incremento (M2.1) fixa contratos que os seguintes vão usar: onde fica a configuração do banco, como as migrations são escritas e registradas, e como o banco chega às actions. O documento 06 previa um `config/database.toml` separado; o documento 04, migrations em DSL Rust.

## Decisão

1. **Entrega em quatro incrementos:** M2.1 fundação (este ADR); M2.2 `#[derive(Record)]` e changesets; M2.3 query builder tipado e `db/schema.rs`; M2.4 `sql!`, associações e geradores `model`/`scaffold`.
2. **Driver:** `sqlx` 0.9 sem features padrão (`runtime-tokio`, `tls-rustls-ring`, `sqlite-bundled`, `postgres`). Sem `sqlite-load-extension` (carregar código nativo via SQL é superfície de ataque desnecessária) e sem as macros do sqlx (o RoRs terá as próprias). SQLite e PostgreSQL são *features* do `rors-record`; MySQL, MariaDB e SQL Server vêm depois.
3. **Configuração na seção `[database]`** da configuração em camadas já existente (`rors.toml` → `config/<env>.toml` → `RORS__DATABASE__URL`), e não em `config/database.toml`. Um único mecanismo, com origem de cada valor e chaves documentadas. A URL é **sensível**: aparece mascarada em `config show` e `config explain`. Sem `database.url`, a aplicação não tem banco; exigir o banco sem URL é erro de boot.
4. **Migrations em DSL Rust** (`m.create_table("products", |t| { ... })`), reversíveis via `change`, gerando o SQL de cada dialeto. Escape para SQL específico com `m.sql(up, down)`. Cada migration é registrada com `#[migration("AAAAMMDDhhmmss_nome")]` (versão validada em compilação) e descoberta no link via `linkme`, como as actions. As migrations ficam embutidas no binário; a tabela de controle é `rors_schema_migrations`. Cada migration roda na própria transação.
5. **Acesso nas actions:** `ctx.db()` devolve o `Db` registrado no boot por `.database()`. O pool é criado de forma preguiçosa (sem conexão no boot); `rors config check` e `db status` exercitam a conexão.
6. **Comandos:** o binário da aplicação ganha `db migrate`, `db rollback [--steps N]` e `db status [--json]`; a CLI `rors db ...` os repassa.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Arquivos `.sql` por dialeto (estilo sqlx) | SQL duplicado por banco; menos portável e mais difícil para agentes gerarem corretamente |
| `config/database.toml` com carregador próprio | Segundo mecanismo de configuração, sem origem dos valores e sem validação de chaves |
| `sqlx::Any` como executor único | Perde tipos específicos de cada dialeto que os níveis 1 e 2 vão precisar |
| Conectar no boot | Boot e testes passariam a depender do banco no ar; o pool preguiçoso falha na primeira consulta com erro claro |

## Consequências

- Positivas: contratos de configuração e migrations estáveis para os próximos incrementos; agentes descrevem o schema em Rust tipado.
- Negativas e riscos: a DSL cobre um subconjunto de DDL no M2.1 (tabelas, colunas, índices, chaves estrangeiras); o resto usa `m.sql(...)`. PostgreSQL só é testado no CI (serviço em contêiner).
- Requisito: o `sqlx` 0.9 exige Rust 1.94, e o `rust-version` do workspace inteiro sobe para 1.94. Um valor único evita que o resolvedor (que respeita o menor `rust-version` dos membros) segure versões antigas, inclusive com vulnerabilidades corrigidas.
- TLS com o banco: `tls-rustls-ring` só oferece grupos clássicos, um desvio do backend `aws-lc-rs` com troca de chaves híbrida previsto no documento 09. Ele vale até o módulo `rors-crypto` unificar o provider do `rustls`, e então o sqlx passa a `tls-rustls-aws-lc-rs`. Fora de `development` e `test`, PostgreSQL remoto exige TLS verificado (`sslmode=verify-full`/`verify-ca`, `RORS-DB-011`); o opt-out é explícito: `database.allow_insecure_tls`.
- `rors::record::sqlx` é reexportado como escape hatch (docs/17), sem verificação de schema, para SQL escrito à mão. A versão do `sqlx` passa a fazer parte do contrato: uma *major* do `sqlx` é uma mudança incompatível do `rors`.
- O crate `rors-migrate`, previsto no documento 03, foi absorvido pelo `rors-record`: DSL, gerador de SQL e executor ficam juntos.
- Licenças novas na cadeia do TLS: ISC (`ring`, `rustls-webpki`), Zlib (`foldhash`) e CDLA-Permissive-2.0 só para `webpki-roots` (lista de CAs da Mozilla); registradas no `deny.toml` com gatilho de revisão.
- O `rors-web` não depende do `rors-record`: os comandos `db` usam a porta `DatabaseAdmin` do `rors-core`, registrada por `.database()` via `AppBuilder::on_boot`.
- Migração e compatibilidade: `database` deixa de ser seção reservada e passa a ser interpretada; projetos com `[database] dialects = [...]` (exemplo antigo do documento 06) precisam trocar para `url`. O documento 06 é atualizado neste PR.
