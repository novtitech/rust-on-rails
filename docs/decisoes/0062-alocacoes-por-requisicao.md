# 0062. `rors-bench-allocs`: alocações por requisição medidas, com teto no teste

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/01 (O4)](../01-visao-geral.md), [ADR 0056](0056-benchmark-de-overhead.md), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses)

## Contexto

O objetivo O4 do docs/01 pede o overhead do framework próximo ao do Axum puro, "sem alocação por requisição nos caminhos internos do framework". O ADR 0056 mede o tempo, mas não as alocações. Ele deixou a contagem para depois porque um `GlobalAlloc` próprio exige `unsafe`, que é proibido no workspace.

Sem número, não há como saber a distância até a meta nem perceber uma mudança que passe a alocar mais em toda requisição.

## Decisão

1. **Binário `rors-bench-allocs`** no crate `rors-bench`:

   ```text
   cargo run --release -p rors-bench --bin rors-bench-allocs -- [--requests N] [--profile ARQUIVO] [--json]
   ```

   Ele mede as mesmas pilhas (`axum`, `rors`, `rors-minimo`) e rotas (`/ping`, `/json`) do ADR 0056. As pilhas e as requisições passam a ficar em `src/lib.rs`, usado pelos dois binários.
2. **O contador é o `dhat`** como alocador global (`#[global_allocator] static ALLOC: dhat::Alloc`), sem `unsafe` neste crate. O `dhat` trava um mutex a cada alocação. Por isso ele fica num binário separado, e o `rors-bench` de tempo continua com o alocador do sistema.
3. **Regime estável:**
   - 64 clientes em rodízio passam todos pelo limitador num aquecimento antes da contagem, e o limitador só atualiza chaves que já existem;
   - as requisições são montadas antes da contagem;
   - o corpo da resposta é lido inteiro, nas três pilhas;
   - toda resposta precisa ser `200`.
4. **Relatório:**
   - alocações e bytes por requisição, por pilha e rota;
   - `overhead_allocs`: as alocações da pilha padrão menos as do Axum puro, por rota. É o número da meta O4.
   - `--profile ARQUIVO` grava o perfil do `dhat` (cada ponto de alocação com a pilha de chamadas), que abre no `dh_view.html` do Valgrind. `--requests` vai de 100 a 10 000 (padrão 1 000).
5. **Teto no teste.** O teste de fumaça do `rors-bench` roda o binário em depuração, porque a contagem é a mesma da `release`. Ele falha se `overhead_allocs` passar de `MAX_OVERHEAD_ALLOCS`. Uma mudança que reduz alocações baixa o teto no mesmo PR.

## Linha de base

Intel Core i5-9400F, Linux, `rustc 1.100.1`, `release`:

```text
rors-bench-allocs 0.4.0 · release · 1000 requisições por caso, regime estável

PILHA        ROTA    ALOCAÇÕES/REQ      BYTES/REQ
axum         /ping           13.00           1283
rors         /ping           68.84          13464
rors-minimo  /ping           53.00          10405
axum         /json           15.00           1436
rors         /json           70.84          13608
rors-minimo  /json           55.00          10549

alocações da pilha padrão em /ping: +55.84 por requisição em relação ao Axum puro
alocações da pilha padrão em /json: +55.84 por requisição em relação ao Axum puro
```

O perfil (`--profile`) mostra de onde vêm as cerca de 56 alocações:

- cada camada feita com `axum::middleware::from_fn` põe o futuro numa caixa e o próximo serviço noutra. Em `production`, a pilha padrão tem sete dessas camadas: métricas, request id, segurança, limite, prazo, sessão e Bridge;
- a rota com o tipo apagado (ADR 0060) e o `Router::layer` põem a requisição em caixas de `BoxCloneSyncService`;
- o request id (o UUID em `String` e o `RequestId` nas extensões), a sessão (`Session` e `Handle` em `Arc`) e o nonce da CSP alocam o próprio estado. O span do `TraceLayer` não aloca nesta medição, porque não há assinante do `tracing`.

A meta O4 continua longe. Este ADR a torna mensurável, e cada redução baixa o teto no mesmo PR.

### Primeira redução

Mesma máquina, `release`:

```text
rors-bench-allocs 0.4.0 · release · 1000 requisições por caso, regime estável

PILHA        ROTA    ALOCAÇÕES/REQ      BYTES/REQ
axum         /ping           13.00           1283
rors         /ping           47.00          20213
rors-minimo  /ping           38.00          16407
axum         /json           15.00           1436
rors         /json           49.00          20366
rors-minimo  /json           40.00          16560

alocações da pilha padrão em /ping: +34.00 por requisição em relação ao Axum puro
alocações da pilha padrão em /json: +34.00 por requisição em relação ao Axum puro
```

De cerca de 56 para 34 alocações por requisição acima do Axum puro, com o teto do teste em 34:

- **Camadas sem `from_fn`** (14 a menos). A pilha padrão usa um adaptador próprio, `MiddlewareLayer`, em `rors_web::middleware`. A camada recebe um `Next<S>` com o serviço interno no tipo concreto, sem caixa, e o `Next::run` confere a prontidão do serviço e o chama sem pôr o futuro numa caixa. Sobra uma alocação por camada: a do futuro da própria camada. O `from_fn` do Axum fazia três.
- **Limitador com uma regra só,** o caso padrão: a chave do IP é escrita num buffer na pilha, e as listas do caso com várias regras não são montadas.
- **Métricas:** a rota vem do `MatchedPath`, que é clonado sem copiar o texto, e a série existente é achada por uma rota já guardada, sem montar um `Arc<str>` novo a cada requisição.
- **Sessão:** reconhecer uma página pelo `Content-Type` não copia mais o cabeçalho para minúsculas.

Os bytes por requisição subiram de cerca de 13 para 20 KB. O futuro de cada camada agora guarda o serviço interno no próprio tipo, em vez de ponteiros para caixas. No `rors-bench` de tempo, o overhead da pilha padrão ficou entre 4,94 e 5,19 µs em três execuções. Antes da mudança, na mesma sessão, foram de 5,33 a 5,75 µs em duas execuções. A máquina estava carregada por outros processos (carga média de 4 a 9), e essa diferença fica perto do ruído.

Depois, mais duas a menos, e o teto foi para 32:

- **Request id:** o UUID é escrito num buffer na pilha. O texto não é mais copiado só para montar o cabeçalho, e um id recebido é devolvido com o mesmo `HeaderValue`;
- **CSP:** o texto com o nonce, montado com o tamanho exato, vira o cabeçalho sem cópia.

```text
PILHA        ROTA    ALOCAÇÕES/REQ      BYTES/REQ
axum         /ping           13.00           1283
rors         /ping           45.00          19982
rors-minimo  /ping           37.00          16403
axum         /json           15.00           1436
rors         /json           47.00          20135
rors-minimo  /json           39.00          16556

alocações da pilha padrão em /ping: +32.00 por requisição em relação ao Axum puro
alocações da pilha padrão em /json: +32.00 por requisição em relação ao Axum puro
```

Depois, o `ETag` ligado por padrão ([ADR 0163](0163-etag.md)) somou 3 alocações nas respostas `200` de `GET`, e o teto foi para 35; com `web.etag = false`, a contagem volta a 32.

Depois, a chave do limitador passou a ser montada na pilha, e o teste de fumaça passou a ligar o limitador, como no padrão: o teto foi para 34 ([ADR 0371](0371-chave-do-limitador-na-pilha.md)). O mesmo ADR registra a tentativa de encadear as camadas sem caixa, descartada porque piorava o tempo. Depois, o nonce da CSP passou a viver no próprio `CspNonce`, sem `Arc`, e o teto foi para 33 ([ADR 0372](0372-nonce-da-csp-sem-alocacao.md)).

Depois, em 2026-12-24, a sessão passou a pôr numa caixa os dois caminhos raros dela: a leitura do token de CSRF no corpo do formulário (`POST` de formulário sem o cabeçalho) e o tenant, que só roda quando configurado. O futuro da sessão, a maior caixa da pilha, caiu de 9 000 para 4 744 bytes, e a requisição de 31,9 para 27,7 KB em `/ping`, sem alocação a mais no caminho comum. A alocação extra só acontece quando um desses caminhos roda. No `rors-bench` de tempo, em cinco rodadas alternadas com a máquina carregada (carga média de 14), o overhead ficou em 8,35 µs contra 8,49 µs antes em `/ping`, dentro do ruído.

Depois, o `ETag` passou a ler o corpo sem o `axum::body::to_bytes`, que junta os pedaços num `Collected` e aloca a fila dele em toda resposta. Um corpo de um pedaço só, o caso comum, volta como veio; vários pedaços são juntados num `Vec`. A pilha padrão foi para 32 alocações acima do Axum puro, e o teto também.

Ficaram de fora, medidos ou conferidos:

- juntar `RequestId`, `CspNonce` e `Session` numa extensão só tiraria duas caixas por requisição, mas o código das aplicações lê a `Session` pelo tipo (`parts.extensions.get::<Session>()`, como no resolvedor de tenant e no `rors-i18n`);
- reservar espaço no `HeaderMap` antes dos cabeçalhos de segurança não evita a única realocação dele, porque quem cria o mapa é o handler.

O que sobra, pelo perfil:

- do Axum: o roteador de fora e o de cada rota (as caixas da `Route`), as extensões que ele insere (`MatchedPath`, `OriginalUri`, `UrlParams`) e a conversão dos corpos;
- do RoRs: o request id (o texto do `RequestId`, a extensão e o cabeçalho), a sessão (`Session` e `Handle`), o nonce e a CSP, a chave do limitador e uma caixa por camada.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `GlobalAlloc` próprio com contadores atômicos | Exige `unsafe` (`unsafe impl GlobalAlloc`), proibido no workspace |
| `stats_alloc` | Sem manutenção desde 2021 e sem perfil por ponto de alocação, que é o que mostra onde reduzir |
| Contar com `valgrind --tool=dhat` ou `heaptrack` fora do Rust | Ferramenta externa, só Linux e sem teste automático: a contagem não viraria teto no CI |
| O `dhat` como alocador do `rors-bench` de tempo | O mutex a cada alocação mudaria os tempos do ADR 0056 |

## Consequências

- **Positivas:**
  - a meta O4 tem número, e o teste falha se a pilha padrão passar a alocar mais em toda requisição;
  - o perfil por ponto de alocação aponta o que reduzir primeiro.
- **Negativas e riscos:**
  - dependência nova, o `dhat` (MIT ou Apache-2.0, de Nicholas Nethercote), só no crate sem publicação. Ela traz cerca de 30 crates, quase todos já no grafo, entre eles `backtrace` e `parking_lot`. Nenhum crate publicado do RoRs depende dele;
  - a contagem inclui o que o Axum e o `http` alocam dentro da pilha do RoRs, por exemplo as extensões da requisição. O `overhead_allocs` mede a pilha inteira, não só o código do RoRs.
- **Fora deste incremento:** o que sobra pelo perfil (request id sem `String`, sessão preguiçosa, menos caixas no roteamento). Zerar as alocações da pilha padrão exigiria trocar o roteador e as extensões do Axum, e a meta O4 precisa dizer até onde ir.
- **Migração e compatibilidade:** binário novo num crate sem publicação. O `rors-bench` não muda.
