# 0069. `rors db console`: o cliente do banco com a conexão do app

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0053](0053-ciclo-de-vida-do-banco.md), [docs/07](../07-cli.md), [docs/09](../09-seguranca.md)

## Contexto

O docs/07 planejava `db console` como "psql/mysql/sqlite3/sqlcmd com a URL certa", e o ADR 0053 o deixou para depois. Sem ele, quem quer olhar o banco copia a URL da configuração para a linha de comando do `psql`.

Copiar a URL assim tem dois problemas. A senha fica no histórico do shell e na lista de processos, que qualquer usuário da máquina lê com `ps`. E num servidor de produção nada impede um `DELETE` digitado no banco errado.

## Decisão

1. **`<app> db console [--write]` e `rors db console [--write] [--env <ambiente>]`.** O comando lê `database.url` com as mesmas camadas de configuração do app e abre o cliente do dialeto no terminal do usuário: `psql` no PostgreSQL e `sqlite3` no SQLite. O código de saída é o do cliente.
2. **A senha não vai para a linha de comando.** A URL é lida pelo crate `url`, o mesmo parser do `sqlx`, para que o console conecte no mesmo destino que o app (um `@` na consulta não muda o host). A URL passada ao `psql` sai sem a senha, que vai em `PGPASSWORD` no ambiente do processo filho. Todo parâmetro da consulta com `password` no nome também sai, pelo mesmo critério da URL mascarada; o valor de `password=` vai em `PGPASSWORD`. A linha de abertura mostra a URL mascarada.
3. **Somente leitura fora de `development` e `test`.** Nos outros ambientes, o `psql` abre com `-c default_transaction_read_only=on` acrescentado ao parâmetro `options` da própria URL (o libpq ignora `PGOPTIONS` quando a URL já define `options`) e o `sqlite3` com `-readonly`. `--write` libera a escrita. A trava protege contra engano, não contra quem tem as credenciais: dentro do `psql`, `SET default_transaction_read_only = off` a desfaz.
4. **Caminhos do SQLite.** Um arquivo relativo parte da raiz do projeto, como no app, e nunca começa com `-` (seria opção do `sqlite3`). SQLite em memória não tem console, porque o banco só existe no processo do app.
5. **Erros.** Cliente fora do `PATH`, banco em memória ou dialeto sem console saem com o novo código `RORS-DB-025`.

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| Console próprio em Rust (REPL sobre o `sqlx`) | Reimplementa mal o que `psql` e `sqlite3` fazem bem (edição de linha, `\d`, `.schema`, formatação) |
| `psql <url com senha>` | A senha apareceria no `ps` e em `/proc/<pid>/cmdline` |
| Separar a URL à mão (último `@`, como a máscara) | A máscara pode errar para mais; aqui, um `@` na consulta deixava a senha nos argumentos e trocava o host (achado da revisão de segurança) |
| Trava de leitura por `PGOPTIONS` | Perdida em silêncio quando a URL tem `options=` (achado da revisão de segurança) |
| Escrita liberada em todo ambiente, como no Rails | Um engano no banco de produção não tem volta; o padrão seguro custa só um `--write` |

## Consequências

- O comando depende de o cliente estar instalado; a mensagem diz qual pacote instalar.
- MySQL e SQL Server, citados no docs/07, entram quando o `rors-record` falar esses dialetos.
- O `db console` não está no MCP: é interativo e pode gravar.
