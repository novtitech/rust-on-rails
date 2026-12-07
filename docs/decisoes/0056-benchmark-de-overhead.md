# 0056. `rors-bench`: overhead do framework medido contra o Axum puro

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/01 (O4)](../01-visao-geral.md), [docs/12](../12-comparativo.md), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0012](0012-protecoes-http-padrao.md)

## Contexto

O objetivo O4 (docs/01) promete overhead "próximo ao do Axum puro". Um dos critérios de saída do MVP (docs/13 §13.3) é um benchmark público e reproduzível que compare esse overhead. O docs/12 diz que a performance do RoRs "precisa ser provada". Até aqui não havia nenhuma medição: a promessa não tinha número.

## Decisão

1. **Crate `rors-bench`** no workspace (`publish = false`), com um binário:

   ```text
   cargo run --release -p rors-bench -- [--iterations N] [--json]
   ```

2. **O que é medido.** As mesmas duas rotas, `GET /ping` (texto) e `GET /json` (um objeto pequeno), rodam em três roteadores:
   - `axum`: o `Router` do Axum com os handlers, sem middleware;
   - `rors`: a aplicação RoRs em `production` com a pilha padrão inteira (request id, trace, segurança com CSP e nonce, limite de requisições, prazo, sessão, catch panic e Bridge);
   - `rors-minimo`: a mesma aplicação sem o limite de requisições e sem os cabeçalhos de segurança. Os motivos ficam registrados no código (`security.allow_insecure.*`), como exige o `RORS-SEC-003`.
3. **Como é medido.**
   - As requisições entram em processo (`tower::ServiceExt::oneshot`), sem rede: o número isola o custo do framework do custo do kernel e do cliente HTTP.
   - Roda numa thread (`current_thread`), em sequência, com 10% de aquecimento (mínimo de 100).
   - O relatório traz média, p50, p99 e requisições por segundo, além da diferença média `rors − axum` por rota.
   - A configuração vem só dos padrões do framework e do código do benchmark: `root` vazio e nenhuma variável `RORS_*` do processo. Assim, o ambiente de quem mede não muda a pilha.
4. **Resultados conferidos.** Toda resposta precisa ser `200` com corpo legível, conferido fora do tempo medido. Um benchmark que mede `429` ou `500` não mede nada.
5. **Clientes simulados.**
   - O limite padrão (`300/min` por IP) recusaria um cliente único depois de algumas centenas de requisições, como em produção.
   - Por isso cada requisição leva o `ConnectInfo` de um de 4 096 endereços em rodízio, com uma faixa por rota, porque as rotas de uma pilha dividem o limitador. O Axum puro recebe o mesmo `ConnectInfo`, pelo mesmo custo.
   - Assim o limitador faz o trabalho real em toda requisição: monta a chave, procura na tabela e grava o TAT.
   - `--iterations` vai de 100 a 930 900, para que nenhum cliente passe da cota.
6. **`--json`** devolve `{tool, profile, rors_version, measures: [{stack, route, iterations, mean_ns, p50_ns, p99_ns, rps}], overhead_ns: [[rota, ns]]}`.
7. **Testes.** `crates/rors-bench/tests/smoke.rs` roda o binário com poucas iterações no `cargo test --workspace`. Ele confere o formato do JSON, a presença das seis medições e que argumentos inválidos saem com `2`. O teste não compara números: tempo de CI não é determinístico.

## Linha de base

Primeira medição, com Intel Core i5-9400F, Linux, `rustc 1.100.1`, perfil `release` e 20 000 requisições por caso:

```text
rors-bench 0.4.0 · release · 20000 requisições por caso, em processo, uma thread

PILHA        ROTA     MÉDIA µs     P50 µs     P99 µs      REQ/S
axum         /ping        0.61       0.60       0.74    1626016
rors         /ping       10.63      10.39      14.45      94082
rors-minimo  /ping        6.65       6.57       7.72     150375
axum         /json        0.76       0.74       0.97    1315789
rors         /json       10.85      10.71      14.79      92157
rors-minimo  /json        6.80       6.72       7.85     146950

overhead da pilha padrão em /ping: +10.01 µs por requisição
overhead da pilha padrão em /json: +10.09 µs por requisição
```

Como ler esses números:

- **Overhead.** A pilha padrão custa cerca de 10 µs por requisição numa thread, ou cerca de 93 mil requisições por segundo por núcleo só no framework.
- **Distância do O4.** O custo ainda está longe do Axum puro em termos relativos (cerca de 17 vezes numa rota vazia).
- **Onde está o custo.** Ele se distribui pelas camadas, sem um ponto único dominante:
  - as proteções (limite e cabeçalhos) somam cerca de 4 µs, a diferença entre `rors` e `rors-minimo`;
  - o resto se divide entre request id (UUID v7), trace, prazo, sessão, catch panic, Bridge e o roteamento com `Ctx`.
- **Alocações.** O objetivo "sem alocação por requisição nos caminhos internos" (O4) ainda não é cumprido. A chave do limite, o request id e o nonce da CSP, por exemplo, são `String` novas a cada requisição.

### Primeira otimização

Com a linha de base, três alocações por requisição saíram do caminho quente:

- o nonce da CSP é montado numa única alocação e compartilhado por `Arc<str>` entre a segurança, o Bridge e a action (antes eram 16 `format!` e uma cópia por leitor);
- o Bridge só monta a URL quando há página ou conflito de versão;
- o limitador monta a chave numa única `String` e atualiza uma chave conhecida no lugar, sem alocar uma cópia dela.

A mesma máquina, depois disso:

```text
rors-bench 0.4.0 · release · 20000 requisições por caso, em processo, uma thread

PILHA        ROTA     MÉDIA µs     P50 µs     P99 µs      REQ/S
axum         /ping        0.63       0.62       0.73    1597444
rors         /ping        8.75       8.66      10.98     114324
rors-minimo  /ping        6.31       6.25       7.01     158428
axum         /json        0.78       0.77       0.85    1283697
rors         /json        8.94       8.84      10.84     111906
rors-minimo  /json        6.55       6.50       7.11     152671

overhead da pilha padrão em /ping: +8.12 µs por requisição
overhead da pilha padrão em /json: +8.16 µs por requisição
```

A pilha padrão passou de cerca de 10 µs para cerca de 8 µs sobre o Axum puro. O que resta se divide entre as camadas `middleware::from_fn` (uma caixa e um clone do serviço interno por camada), o request id (UUID v7 em `String`), a sessão e o roteamento com `Ctx`.

### Segunda otimização: uma caixa para a pilha inteira

Medindo camada por camada num roteador do Axum, o custo maior não estava nas camadas em si. Cada `Router::layer` encaixa as rotas numa nova caixa (`Route`): sete `middleware::from_fn` aplicados em sete `Router::layer` custavam cerca de 3,1 µs por requisição, e os mesmos sete num único `tower::ServiceBuilder`, cerca de 1,4 µs.

A pilha padrão e as camadas opcionais (métricas, consultas e painel) passaram a entrar num único `ServiceBuilder` e num único `Router::layer`. A ordem não mudou, e dois testes a conferem de ponta a ponta no `examples/hello`:

- a recusa `429` é medida no `/metrics` e leva o request id;
- a sessão gravada antes de um pânico é salva, e o `500` leva o cookie.

A mesma máquina, depois disso:

```text
rors-bench 0.4.0 · release · 20000 requisições por caso, em processo, uma thread

PILHA        ROTA     MÉDIA µs     P50 µs     P99 µs      REQ/S
axum         /ping        0.72       0.62       0.87    1383125
rors         /ping        5.95       5.78       7.32     168010
rors-minimo  /ping        4.12       3.96       4.67     242836
axum         /json        0.81       0.77       0.97    1239157
rors         /json        6.11       6.01       7.11     163800
rors-minimo  /json        4.28       4.21       5.00     233699

overhead da pilha padrão em /ping: +5.23 µs por requisição
overhead da pilha padrão em /json: +5.30 µs por requisição
```

A pilha padrão passou de cerca de 8 µs para cerca de 5 µs sobre o Axum puro, e o tempo médio por requisição caiu cerca de 31%. O que resta está nas próprias camadas `from_fn`, que alocam uma caixa e clonam o serviço interno a cada requisição, e no trabalho delas: o request id (UUID v7 em `String`, cerca de 0,1 µs), a sessão, a CSP com nonce e o roteamento com `Ctx`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Medir por rede, com `wrk` ou `oha` | Mede também o kernel, o cliente e a placa de rede, e exige ferramenta externa. Fica como complemento futuro: o número em processo isola o framework e roda com `cargo` só |
| `criterion` | Dependência pesada a mais para uma comparação entre pilhas; a média, o p50 e o p99 com aquecimento bastam. Pode entrar quando houver regressão automática no CI |
| Contar alocações com um `GlobalAlloc` próprio | Exige `unsafe`, proibido no workspace. A contagem chegou no [ADR 0062](0062-alocacoes-por-requisicao.md), com o `dhat` num binário separado |
| Medir com um único cliente | O limite padrão recusaria a maior parte das requisições: o número seria o da resposta `429` |
| Desligar o limite no `rors` | Esconderia o custo de uma proteção que vem ligada por padrão. O `rors-minimo` mostra o custo dela separado |

## Consequências

- **Positivas:**
  - a promessa O4 passa a ter número, reproduzível com um comando;
  - o custo de cada proteção padrão fica visível;
  - a linha de base orienta as otimizações (alocações no limitador, no request id e no nonce).
- **Negativas e riscos:**
  - o número em processo não inclui o hyper nem a rede, e não substitui um teste de carga;
  - os números variam com a máquina: compare só medições feitas na mesma máquina.
- **Fora deste incremento:**
  - a regressão automática no CI, que exige uma máquina estável;
  - a medição por rede;
  - a contagem de alocações;
  - a linha de base do RoRs-Bench de produtividade com agentes (docs/14 §14.11), que é outro critério de saída.
- **Migração e compatibilidade:** crate nova, sem publicação, sem mudança de API.
