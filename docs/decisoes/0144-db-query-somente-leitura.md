# ADR 0144: `db query` e a ferramenta MCP `db_query`, somente leitura no banco de desenvolvimento

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 §14.5 traz a ferramenta MCP `db.query`: "SQL **somente leitura** no banco de **dev/test**, com limite de linhas e mascaramento de PII", no perfil `develop`. Sem ela, um agente que quer ver os dados para depurar um teste ou uma migration precisa abrir o `db console`, que é interativo e não tem limite, ou escrever código no app só para consultar. O ADR 0009 a deixou fora do primeiro incremento do MCP, e o ADR 0053 tirou `db.reset` do MCP.

## Decisão

- **Comando do app:** `<app> db query "SQL" [--limit N] [--json]`, com o atalho `rors db query`. A ferramenta MCP `db_query` chama esse comando com `--env development --json`, sem variáveis `RORS_*` herdadas, e com a mesma trava do `db_migrate`: perfil `develop`, `RORS_ENV` vazio ou `development` e nenhuma variável `RORS__DATABASE__*` ou `RORS_ROOT` no processo do `rors mcp` (`RORS-AI-005`).
- **Só `development` e `test`:** em outro ambiente, o comando sai com `RORS-DB-038`. Para olhar outro banco, o caminho é o `db console`, que fora deles abre somente leitura (ADR 0069).
- **Três barreiras contra escrita, da mais fraca à mais forte:**
  1. o texto precisa ser uma única consulta que comece por `SELECT` ou `WITH`, sem `;` no meio e com até 10.000 caracteres;
  2. o banco executa a consulta em modo somente leitura: no PostgreSQL, numa transação `READ ONLY` desfeita no fim; no SQLite, com `PRAGMA query_only`, desligado antes de a conexão voltar ao pool;
  3. no PostgreSQL, a consulta roda por um cursor (`DECLARE … CURSOR FOR`), que recusa `WITH` com `INSERT`, `UPDATE` ou `DELETE`.

  A primeira barreira dá a mensagem clara; quem garante são as outras. Uma função que grava (`lo_create`, `nextval`) também é barrada, porque o bloqueio é do banco, não do texto.
- **Limites:** até `--limit` linhas (padrão 100, de 1 a 1000), buscadas no próprio banco: `FETCH` de `limit + 1` linhas no PostgreSQL e `LIMIT` externo no SQLite. A linha extra só diz se há mais (`truncated`). O prazo é de 10 s, com `statement_timeout` no PostgreSQL. A consulta recusada, que passou do prazo ou que o banco rejeitou sai com `RORS-DB-037`, com a mensagem do banco e sem o SQL.
- **Mascaramento:** os valores das colunas cujo nome contém um pedaço de nome de segredo ou de dado pessoal saem como `[FILTERED]`, e `masked` lista essas colunas. A lista de pedaços é fixa: `password`, `senha`, `secret`, `token`, `api_key`, `credential`, `salt`, `digest`, `otp`, `email`, `phone`, `telefone`, `celular`, `cpf`, `cnpj`, `ssn`, `card`, `cartao`, `iban`, `birth`, `nascimento`, `address`, `endereco` e variantes. `NULL` continua `NULL`, para que se veja o que está vazio.
- **Saída:** o `--json` traz `command`, `database` (URL mascarada), `columns`, `rows` (um array por linha), `truncated` e `masked`. Os valores são inteiros, números, booleanos, texto ou `null`. Datas e horas saem em RFC 3339. Binários aparecem como `<N bytes>`, e tipos sem equivalente (`NUMERIC`, `UUID`, `JSONB`) como `<TIPO>`. Sem linhas, `columns` vem vazio.
- **Porta:** `DatabaseAdmin::query(sql, limit)`, com implementação padrão que responde "não suportado", como `check_sql` e `data_migrate`.

## Alternativas consideradas

- **Recusar pelo texto, sem modo somente leitura no banco:** um analisador de SQL na fronteira sempre deixa passar algo (funções que gravam, `WITH` com escrita, extensões). O texto só filtra para dar uma mensagem boa.
- **Mascarar pelo valor (detectar e-mails e CPFs no conteúdo):** custa caro, dá falsos positivos e não pega um token sem formato. O nome da coluna é o que o schema do framework controla. Uma lista configurável por projeto fica para quando houver necessidade.
- **Permitir em qualquer ambiente, como o `db console`:** o `db query` existe para agentes, e o docs/14 restringe o MCP ao banco de desenvolvimento. Uma pessoa que precisa olhar produção tem o console, interativo e explícito.
- **Ler as linhas em fluxo (`fetch`) em vez de cursor ou `LIMIT`:** exigiria uma dependência nova (`futures`) só para isso. O cursor também preserva a ordem do `ORDER BY` sem buscar linhas a mais.

## Consequências

- O `DatabaseAdmin` ganhou o método `query`, com implementação padrão: não quebra quem implementa a porta. `DbError` ganhou a variante `ReadOnlyQuery`, e o enum já é `#[non_exhaustive]`.
- Novos códigos: `RORS-DB-037` (consulta recusada ou com erro) e `RORS-DB-038` (ambiente fora de development/test).
- No SQLite, o `LIMIT` externo depende de o SQLite manter a ordem da subconsulta, o que ele faz na prática, sem garantia formal. No PostgreSQL, a ordem é garantida pelo cursor.
- O mascaramento por nome não protege uma coluna sensível com nome neutro, como `notes` com dados pessoais. O docs/14 avisa que os valores são dados do banco de desenvolvimento, não de produção.
