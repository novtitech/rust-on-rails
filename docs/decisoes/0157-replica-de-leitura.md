# ADR 0157: réplica de leitura com `database.reader_url`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti

## Contexto

A docs/03 usa `ctx.db().reader()` no exemplo de action de leitura, e a docs/04 §4.11 deixava as réplicas para um ADR, sem misturar nomes de bancos com as chaves `url` e `pool` de `[database]`. Uma réplica não é outro banco: tem o mesmo schema e os mesmos Records, só que só para leitura e com algum atraso.

## Decisão

- **`database.reader_url`:**
  - string, vazia por padrão;
  - sensível como a `url`: mascarada no `Debug`, no `config show` e nas mensagens;
  - entra em `KEY_DOCS` e é definida por `RORS__DATABASE__READER_URL`.
- **`Db::reader(&self) -> &Db`:**
  - devolve o pool da réplica, ou o próprio `Db` quando ela não está configurada. O código escrito para a réplica funciona igual em desenvolvimento, sem ela;
  - `Db::has_reader()` diz qual dos dois casos vale.
- **Escolha explícita, por consulta:** sem roteamento automático. O executor já é explícito no RoRs (docs/04 §4.3), e quem chama sabe se a leitura tolera atraso.
- **Mesmas regras do primário:**
  - o mesmo `[database.pool]`;
  - a mesma exigência de TLS verificado fora de `development` e `test` (`RORS-DB-011`);
  - o mesmo dialeto: um dialeto diferente falha no boot com `RORS-DB-001`;
  - o pool é preguiçoso, como o do primário.
- **`ping`** (e com ele o `/ready`) confere o primário e a réplica. Uma réplica fora do ar tira a instância do balanceador, em vez de falhar nas leituras.
- **Transações, migrations e escritas** continuam no primário. Escrever na réplica falha no próprio banco.

## Alternativas consideradas

- **`[databases.<nome>]` com um papel `reader`:** o formato serve para bancos adicionais (outro schema, outros Records), que continuam planejados. Para uma réplica, seriam duas seções com a mesma configuração.
- **Roteamento automático (leituras na réplica, *sticky reads* depois de uma escrita):** exige saber, por requisição, se houve escrita e por quanto tempo esperar a réplica. Fica planejado, e o `reader()` explícito continua valendo depois dele.
- **Várias réplicas com balanceamento:** costuma ficar a cargo de um proxy (PgBouncer, HAProxy) ou do endereço de leitura do serviço gerenciado, que já entram numa URL só.

## Consequências

- Listas e relatórios saem do primário com uma chamada a mais (`.reader()`), sem mudar o resto do código.
- As métricas do pool (`db_pool_*`) continuam medindo só o primário.
- Nova API pública: `Db::reader` e `Db::has_reader`; nova chave `database.reader_url`.
