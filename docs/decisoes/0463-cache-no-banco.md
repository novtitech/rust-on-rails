# 0463. Cache no banco

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0462](0462-cache-em-memoria.md), [ADR 0202](0202-idempotencia-compartilhada.md), [docs/03](../03-arquitetura-interna.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O [ADR 0462](0462-cache-em-memoria.md) trouxe o `rors-cache` com o serviço `memory`: cada instância tem o seu cache, e reiniciar esvazia. Com duas instâncias atrás do proxy (o deploy blue/green já sobe duas), o mesmo total é calculado em cada uma, e um `delete` depois de uma mudança só limpa a instância que o recebeu: a outra continua servindo o valor velho até o prazo vencer.

Um cache compartilhado pede um serviço fora do processo. O Redis é o usual, mas exige um serviço a mais na infraestrutura e um cliente novo (dependência que pede aprovação). Toda aplicação com `.database()` já tem um banco compartilhado entre as instâncias, e o framework já guarda nele a fila de jobs, as sessões e as respostas de idempotência.

## Decisão

1. **`cache.store = "database"`.** Os valores vão para a tabela `rors_cache` do banco da aplicação: `cache_key` (texto, único), `value` (o JSON, em texto) e `expires_at` (milissegundos desde 1970, com índice). O SQL é fixo, com parâmetros, nos dois dialetos:
   - o `put` é um *upsert*, com `ON CONFLICT (cache_key) DO UPDATE`;
   - o `get` lê só o que não venceu;
   - o `delete` usa `RETURNING expires_at` para dizer se havia um valor válido.

   Não há dependência nova: o `rors-record` entra como dependência opcional do `rors-cache`, ligada pelas features `sqlite` e `postgres` da fachada.
2. **A tabela vem de uma migration da aplicação**, como a da auditoria: `rors::cache::create_cache_table(m)`. Sem a tabela, a aplicação sobe, e a primeira operação dá `RORS-CACHE-006`, com a dica de criar a tabela.
3. **`.database()` antes de `.cache()`.** O `install` do cache pega o `Db` registrado pelo `.database()`. Se o `database` foi pedido e não há banco, o boot para com `RORS-CACHE-001`, e a mensagem diz a ordem certa. Nos outros serviços, o banco é ignorado.
4. **O prazo usa o relógio de parede.** O `memory` mede com o `Instant` do processo. O `database` é lido por processos diferentes e precisa de um relógio comum: `SystemTime`, em milissegundos, com soma saturada. O prazo continua limitado a um ano (`MAX_TTL`).
5. **A purga tira os vencidos e o excesso.** A cada 256 gravações de um processo, um `DELETE ... WHERE expires_at <= agora` apaga os vencidos, com a ajuda do índice. Se a tabela ainda passa de `cache.max_entries`, saem as linhas que venceriam antes, como no `memory` cheio. Uma falha na purga só vai para o log, e a gravação vale. Entre uma purga e outra, a tabela passa do limite por algumas linhas (no máximo 255 por processo).
6. **O `fetch` não falha com o banco.** Com o banco fora do ar (ou sem a tabela), o `fetch` calcula o valor e o devolve, e a falha vai para o log com nível `warn`. O cache é uma otimização: a página continua respondendo, só mais devagar. Depois de uma leitura que falhou, o `fetch` não tenta gravar: com o pool esgotado, a gravação esperaria de novo o prazo de conexão. O `get`, o `put` e o `delete` devolvem `RORS-CACHE-006`, porque quem os chama pediu a operação no cache. O erro do banco fica como causa (`source()`), para o log.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Redis primeiro | Um serviço a mais na infraestrutura e um cliente novo, que pede aprovação. O banco já existe em toda aplicação com `.database()`. O Redis continua no plano. |
| Criar a tabela sozinho no boot | O framework não muda o esquema fora das migrations (a auditoria, a fila e as sessões seguem a mesma regra), e o `db schema --check` deixaria de ver a tabela. |
| `fetch` falhar quando o banco falha | Uma queda do cache derrubaria páginas que funcionam sem ele. Quem precisa do erro usa o `get` e o `put`. |
| Conferir `max_entries` a cada gravação | Contar as linhas a cada gravação custa uma consulta a mais. Na purga, o custo se divide por 256 gravações, e só o prazo não bastaria: com chaves vindas da requisição e prazos longos, nada vence, e a tabela encheria o disco do banco. |
| Ignorar `max_entries` no banco | A tabela cresceria sem teto com chaves vindas da requisição, um caminho de negação de serviço que o app sem cache não tinha. |
| Purgar num job agendado | Exigiria `.jobs()` para usar o cache. A purga na gravação não depende de nada, e só quem grava gera linhas para purgar. |
| Valor em binário (`BLOB`/`BYTEA`) | O JSON já é texto. Em texto, a tabela é legível no `psql` e no `sqlite3` para depurar. |

## Consequências

- Duas instâncias com o mesmo banco veem os mesmos valores, e um `delete` numa vale para as duas. Os valores também sobrevivem a um reinício.
- Cada leitura é uma consulta ao banco, mais barata que o cálculo que ela evita, mas não de graça. Para valores lidos a cada requisição, o `memory` ainda é mais rápido.
- Com chaves vindas da requisição (por usuário, por busca), a tabela chega a `cache.max_entries` linhas, cada uma com até `cache.max_value_bytes` e uma chave de até 250 bytes. No pior caso, são `max_entries × max_value_bytes` (10 GiB com os padrões, se todo valor tiver 1 MiB): quem guarda valores grandes baixa um dos dois.
- A chave vale para a aplicação inteira, e o SQL do cache fica fora do escopo de tenant: um valor calculado para um tenant é servido a outro se a chave não os separar. A documentação do `fetch` pede o tenant ou o usuário na chave, e nunca um dado pessoal, que iria para o log nas mensagens de erro. Aplicações diferentes no mesmo banco (ou no mesmo schema) também dividem a tabela; um prefixo na chave as separa.
- A gravação não participa da transação aberta: um valor calculado dentro de uma transação desfeita fica no cache, para todas as instâncias, até o prazo.
- Sem a migration, a aplicação sobe, e o erro só aparece na primeira operação (o `install` do boot não consulta o banco).
- O `rors-cache` passa a depender do `rors-record` quando a fachada tem `sqlite` ou `postgres`. Sem as features, o serviço `database` não existe, e pedi-lo para o boot.
- A mensagem de `RORS-CACHE-006` inclui a chave e o erro do banco. Ela é para o log e para quem chama `get`/`put`/`delete`. Numa resposta HTTP, vira um `500` pelo `AppError`, que só mostra o detalhe no corpo em builds de debug; em release, ele fica no log.

## Fora deste incremento

- O serviço `redis`.
- Juntar as chamadas simultâneas do `fetch` para a mesma chave (*single flight*) (chegou no [ADR 0464](0464-fetch-com-calculo-unico.md), dentro de cada processo).
- Um prazo curto próprio para as operações do cache (para o cache nunca custar mais que o cálculo) (chegou no [ADR 0479](0479-prazo-do-cache.md)).
- O tenant do escopo na chave automaticamente (chegou no [ADR 0477](0477-cache-separado-por-tenant.md)), e um `cache.namespace` para aplicações no mesmo banco.
- Conferir a tabela `rors_cache` no `rors doctor` ou no boot.
- Uma migration gerada pelo `rors new` quando o projeto escolhe o cache no banco.
- Métricas de acerto, falta e falha do banco no `/metrics` (chegou no [ADR 0480](0480-metricas-do-cache.md)).
