# 0473. SQLite em arquivo no modo WAL por padrão (`database.sqlite_journal_mode`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0053](0053-ciclo-de-vida-do-banco.md), [ADR 0455](0455-repeticao-da-transacao-em-conflito.md), [docs/04 §4.11](../04-camada-de-dados.md#411-migrations)

## Contexto

O `sqlx` 0.9 não define o modo do journal do SQLite, e o banco fica no journal de reversão (`DELETE`). Nesse modo, quem escreve tranca o arquivo, e quem lê espera.

Cada conexão do SQLite guarda o schema em cache. Antes de executar um comando com o schema guardado, ela confere no cabeçalho do arquivo se o schema mudou. Se o arquivo está trancado por uma escrita, ela não consegue conferir e fica com o erro do cache: uma tabela criada depois que a conexão leu o schema aparece como `no such table`, em vez de o banco responder ocupado (`SQLITE_BUSY`).

Isso acontece de verdade. Depois que o `status` das migrations passou a ler a tabela de controle fora de transação, uma conexão do pool lê o schema antes do `migrate` criar as tabelas. O teste `transaction_with_retry_repeats_the_whole_transaction_after_a_conflict` (ADR 0455) tranca o banco com `BEGIN EXCLUSIVE` noutra conexão para simular um conflito. Com a máquina carregada, ele falhou em 11 de 12 execuções com `no such table: authors`. Numa aplicação, o mesmo vale para o pool que lê o banco durante uma migration, por exemplo pelo `/ready`, e depois usa a conexão enquanto outra escreve.

## Decisão

1. **WAL por padrão.** Os bancos SQLite em arquivo abrem com `PRAGMA journal_mode = WAL` em cada conexão. No WAL, quem lê não espera quem escreve: a conexão confere o schema e enxerga a tabela nova.
2. **Configurável.** A chave `database.sqlite_journal_mode` aceita `wal` (padrão) e `delete`, que volta ao journal de reversão, para um banco num sistema de arquivos de rede, onde o WAL não funciona. Outro valor é recusado no boot. O SQLite em memória e o PostgreSQL não mudam.
3. **Teste determinístico.** `crates/rors-record/tests/sqlite_journal.rs` segura três conexões do pool: uma lê o schema, outra cria a tabela e a terceira tranca o banco com `BEGIN EXCLUSIVE`. A primeira precisa achar a tabela. Sem o WAL, o teste falha sempre com `no such table: products`. Outro teste confere o modo efetivo (`PRAGMA journal_mode`) com o padrão e com `delete`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Voltar a ler a tabela de controle dentro da transação com o lock de migração | Esconde o caso do teste, mas não o da aplicação: qualquer conexão que leu o schema antes de uma migration tem o mesmo problema. E o `/ready` voltaria a esperar o lock de quem migra |
| Fechar as conexões do pool depois do `migrate` | O `migrate` não controla as conexões de outros processos nem as que estão em uso. Também custaria reabrir o pool a cada migração |
| Ajustar só o teste (conexão nova antes da trava) | O teste mostra um comportamento real do framework. Ajustá-lo deixaria a aplicação com o erro |
| WAL sem chave para desligar | O WAL exige disco local. Num sistema de arquivos de rede, o projeto precisa voltar ao `delete` (docs/17: tudo configurável) |

## Consequências

- **Positivas:**
  - uma conexão aberta antes de uma migration enxerga as tabelas novas mesmo com outra conexão escrevendo;
  - leituras e uma escrita ao mesmo tempo no SQLite, o modo recomendado para servidores web (o Rails também usa WAL por padrão desde a 7.1);
  - o teste da transação com repetição deixa de depender da temporização.
- **Negativas e riscos:**
  - o banco ganha os arquivos `-wal` e `-shm` ao lado dele. O `.gitignore` gerado já cobre `*.sqlite3*`, e o `db drop` já apaga os dois (ADR 0053). Copiar só o arquivo principal com o app no ar pode perder as últimas escritas, que ficam no `-wal` até o checkpoint;
  - um banco existente em `DELETE` muda para WAL na primeira conexão. A mudança fica gravada no arquivo, e `delete` a desfaz;
  - o WAL não funciona em sistema de arquivos de rede (NFS, SMB). Nesse caso, use `delete`.
- **Fora deste incremento:** `busy_timeout` configurável, `synchronous = NORMAL` (o par usual do WAL) e o checkpoint antes de uma cópia do banco.
- **Migração e compatibilidade:** chave nova com padrão novo. Quem precisa do comportamento antigo define `sqlite_journal_mode = "delete"`.
