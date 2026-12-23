# 0043. Lint de migrations: `db lint` e a etapa `migrations` do `rors verify` (M2.7)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/04 §4.11](../04-camada-de-dados.md#411-migrations), [docs/07](../07-cli.md), [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md)

## Contexto

O escopo do MVP (docs/13) inclui "migrations com lint básico". O docs/04 descreve um `rors db lint`, rodado também no `rors build`.

Com o deploy sem janela (ADR 0039), a release anterior continua atendendo enquanto a nova sobe. Quem roda as migrations é a release nova, mas a anterior ainda usa o schema. Algumas mudanças quebram a release que está no ar ou travam a tabela:
- renomear ou apagar uma tabela ou coluna que a release anterior ainda lê;
- criar um índice numa tabela grande, que no PostgreSQL bloqueia as escritas enquanto o índice é criado.

O `Migrator` já recusa definições que não aplicam (`RORS-DB-009`), como uma coluna `NOT NULL` sem valor padrão adicionada a uma tabela. Mas só recusa no `db migrate`, quando a migration já está escrita e às vezes já foi para o repositório.

## Decisão

1. **Lint sem banco.** `Migrator::lint` confere as operações declaradas pela DSL de cada migration, na ordem das versões, sem abrir conexão.
   - Uma tabela criada na própria migration está vazia e fora de uso, então as regras não valem para ela.
   - As regras valem para as tabelas criadas em migrations anteriores, que podem ter dados.
2. **Achados:**

   | Regra | Gravidade | Quando |
   |-------|-----------|--------|
   | `invalid_definition` | erro | a mesma validação do `db migrate` (`RORS-DB-009`) para o dialeto configurado: a migration não aplica |
   | `allow_without_reason` | erro | `m.allow(..)` com motivo vazio |
   | `rename_table`, `rename_column` | aviso | renomear numa tabela existente |
   | `drop_table`, `drop_column` | aviso | apagar numa tabela existente |
   | `index_on_existing_table` | aviso | `add_index`/`add_unique_index` numa tabela existente; o único também falha com valores repetidos |

   Cada achado traz a migration, o arquivo, a mensagem e como corrigir. A correção dos renomes aponta a estratégia expand/contract do docs/04.
3. **Aceitar um risco:** `m.allow(rors::record::Lint::DropColumn, "motivo")` na migration. O achado continua no relatório, como aceito e com o motivo, e não conta como aviso.
   - Não muda o SQL gerado.
   - Erros não se aceitam: uma definição inválida não aplica, e um `allow` precisa de motivo.
4. **Comandos:**
   - `db lint [--json]` no binário da aplicação e `rors db lint [--json]` na CLI. Com erro, sai com falha e `RORS-DB-021`; só com avisos, sai com sucesso.
   - O JSON tem `status`, `code`, `errors` e `warnings` (sem contar os aceitos) e `findings`.
5. **`rors verify`** ganha a etapa `migrations` quando o projeto tem `db/migrations/`:
   - erro é falha;
   - aviso é aviso, inclusive no CI;
   - o `rors build`, que roda o `verify`, também a executa.
6. **Porta:** `DatabaseAdmin::lint() -> Option<Vec<MigrationLint>>`, com implementação padrão `None` (camada sem lint). `MigrationLint` e `LintSeverity` ficam no `rors-core`.
7. **Fora deste incremento:**
   - conferir uma coluna apagada contra os Records e o SQL do código;
   - `CREATE INDEX CONCURRENTLY`, que exige migration fora de transação;
   - `NOT NULL` adicionado depois a uma coluna existente, porque a DSL ainda não tem `change_column` (o escrito à mão chegou no [ADR 0420](0420-lint-de-set-not-null.md));
   - rodar o lint no próprio `db migrate`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Lint só das migrations pendentes no banco | No desenvolvimento a migration já foi aplicada quando o `verify` roda, e no CI não há banco. O lint precisa responder só pelo código |
| Regra própria para `NOT NULL` sem padrão, aceitável com `allow` | O `Migrator` já a recusa: aceitar o risco não faria a migration aplicar. Reusar a validação mantém uma só regra |
| Aviso do lint como falha no CI | Toda migration `Remove…From…` gerada falharia o CI. O aviso diz o que revisar, e o `allow` com motivo registra a revisão no código |
| Analisar o SQL de `m.sql(..)` | Exigiria um parser de SQL por dialeto. O SQL à mão fica sob responsabilidade de quem o escreve |

## Consequências

- **Positivas:**
  - uma migration que não aplica é apontada no `verify`, antes do `db migrate` em produção;
  - os riscos de deploy aparecem com a correção, e a decisão de aceitá-los fica versionada junto com a migration;
  - o lint roda sem banco, no CI e no `rors build`.
- **Negativas e riscos:**
  - os avisos se repetem em todo `verify` até a migration receber um `allow`;
  - o lint não sabe o tamanho da tabela: o aviso de índice aparece também nas tabelas pequenas.
- **Migração e compatibilidade:**
  - `Migration` ganhou o campo privado `allows`, sem efeito no SQL;
  - API nova: `Migration::allow`, `Lint`, `Migrator::lint`, `DatabaseAdmin::lint` (com padrão), `MigrationLint` e `LintSeverity`;
  - código novo `RORS-DB-021`;
  - a etapa `migrations` entra no `rors verify --json`.
