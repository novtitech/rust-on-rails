# 0036. Consultas por requisição e detector de N+1 (M6.9)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/04 §4.9](../04-camada-de-dados.md#49-carregamento-antecipado-com-with), [docs/10 §10.10](../10-observabilidade.md#1010-painel-de-desenvolvimento-_rors), [ADR 0006](0006-associacoes.md), [ADR 0035](0035-painel-de-desenvolvimento.md)

## Contexto

O `rors-record` não carrega associações sozinho: `category.parent(&db).await?` dentro de um laço é visivelmente uma consulta por volta (ADR 0006). Mesmo visível, o N+1 passa na revisão e nos testes, porque o resultado está certo e só o número de consultas cresce. Com um agente escrevendo o código, o padrão aparece com frequência.

O docs/README promete "N+1 detectado em dev e bloqueado em teste". O painel `/_rors` (ADR 0035) mostra as requisições, mas ainda não as consultas de cada uma.

Todas as consultas do Record e do `sql!` passam pelos três métodos de `Conn` no `rors-record` (`fetch_optional`, `fetch_all` e `execute`), com o SQL já montado com marcadores (`?`, `$1`) e os valores à parte.

## Decisão

1. **Coletor por requisição no `rors-core` (`rors_core::query_log`):**
   - um `tokio::task_local!` que a camada web abre em volta de cada requisição;
   - o `Conn` registra o SQL, a duração e se deu certo. Fora de um escopo, não copia nem o SQL;
   - as consultas são agrupadas pelo SQL exato: até 50 modelos por requisição, cada um com no máximo 1024 bytes. Os demais entram só nos totais (`untracked`);
   - **os valores nunca são guardados**, só o SQL com os marcadores;
   - consultas em tasks criadas com `tokio::spawn` ficam fora do escopo, assim como as migrations e as consultas do worker.
2. **Detector:** um `SELECT` com o mesmo SQL que roda `database.n_plus_one_threshold` vezes ou mais (padrão `5`, de 2 a 1000) numa requisição é um provável N+1 (`RORS-DB-020`).

   | `database.n_plus_one` | Efeito |
   |-----------------------|--------|
   | `auto` (padrão) | `warn` em `development`, `raise` em `test`, `off` nos demais |
   | `warn` | Aviso no log (alvo `rors.n_plus_one`, com o método, a rota modelo, o SQL e as vezes) e marca no painel |
   | `raise` | A resposta vira `500` com `RORS-DB-020`, com o SQL, as vezes e como corrigir |
   | `off` | Não mede. Com o painel ativo, as consultas continuam listadas |

   - Em produção, o padrão não mede nada: nem camada, nem cópia de SQL.
   - `raise` troca a resposta depois que a action rodou. Os efeitos dela (gravações já confirmadas) continuam. É um aviso de teste, não uma proteção.
3. **Painel:** cada requisição em `/_rors/api/requests` ganha `queries` (`count`, `total_ms`, `templates[]` com `sql`, `count`, `total_ms`, `errors` e `n_plus_one`, e `untracked`). Na página HTML, um `<details>` mostra os SQL, com o N+1 em destaque.
4. **Fora deste incremento:**
   - `EXPLAIN` no painel;
   - N+1 em jobs;
   - os modelos de consulta normalizados (`IN (?, ?)` com tamanhos diferentes contam como SQL diferentes);
   - a métrica `db.client.operation.duration`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Contar pelo `tracing` (spans do `sqlx`) | Depende do formato dos spans de uma dependência e não separa as requisições sem um `Layer` global. O `task_local` é explícito e não depende do subscriber |
| Detectar no laço (associação chamada em vários Records) | Exige estado nas associações e só cobre o Record. Contar o SQL repetido cobre também o `sql!` e as buscas por id |
| `raise` também em `development` | Uma página quebrada no meio do desenvolvimento atrapalha mais que ajuda. O aviso e o painel bastam, e o teste bloqueia antes do merge |
| Limite padrão `2` ou `3` | Buscar o mesmo usuário duas ou três vezes numa requisição (sessão, policy, action) é repetição, não N+1, e quebraria testes que estão certos |
| Guardar os valores para mostrar a consulta completa | Os valores são dados de usuário (e-mails, tokens) e iriam para a memória do painel e para o log |

## Consequências

- **Positivas:**
  - um N+1 introduzido por pessoa ou agente quebra o teste de ponta a ponta, com o SQL e o caminho para corrigir;
  - o painel mostra quantas consultas cada requisição fez e quanto tempo levaram.
- **Negativas e riscos:**
  - em `development` e `test`, cada consulta custa uma cópia do SQL e um `Mutex`;
  - testes de projetos existentes com repetição legítima de 5 ou mais `SELECT` iguais passam a falhar. A mensagem indica `database.n_plus_one_threshold` e `database.n_plus_one = "warn"`;
  - o `rors-core` passou a depender do `tokio` (já no workspace) para o `task_local!`.
- **Migração e compatibilidade:**
  - `DatabaseSection` ganhou `n_plus_one` e `n_plus_one_threshold`;
  - o enum novo `NPlusOneMode`;
  - o módulo novo `rors_core::query_log`.
