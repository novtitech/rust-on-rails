# 0371. Chave do limitador na pilha, e camadas encadeadas sem caixa descartadas

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0062](0062-alocacoes-por-requisicao.md), [ADR 0056](0056-benchmark-de-overhead.md), [docs/01 (O4)](../01-visao-geral.md)

## Contexto

A meta O4 pede a pilha padrão perto do Axum puro, em tempo e em alocações. O `rors-bench-allocs` ([ADR 0062](0062-alocacoes-por-requisicao.md)) media 35 alocações por requisição acima do Axum puro, exatamente no teto do teste de fumaça.

O perfil do `dhat` mostrava, entre outras, duas fontes:
- **o limitador de taxa:** no caminho de uma regra só, o padrão, a chave era montada numa `String` nova em toda requisição. A tabela já era atualizada sem alocar quando a chave existia;
- **as caixas dos futuros:** cada camada do RoRs põe o próprio futuro numa caixa, porque o tipo de um `async fn` não tem nome em Rust estável (`impl Trait` em tipo associado não está estabilizado no Rust 1.100).

O teste de fumaça rodava com o limitador desligado e não media o primeiro ponto.

## Decisão

1. **A chave do limitador é escrita num `std::fmt::Write`** (`Rule::write_key`). No caminho de uma regra só, ela vai para um buffer de 128 bytes na pilha. Cabem o IPv6 com o prefixo e dois hashes de 32 caracteres. Uma chave que não cabe é montada inteira numa `String`, sem cortar, como antes. O caminho de várias regras continua com `Rule::key_for`.
2. **O teste de fumaça liga o limitador,** como no padrão, e o teto cai de 35 para 34.
3. **Encadear as camadas sem caixa foi medido e descartado.** Nesse experimento, o `Next::run` aguardava o futuro da camada seguinte dentro do futuro da camada de fora, e só sobrava caixa onde um serviço de fora (`Trace`, `CatchPanic`, a rota do Axum) fica no meio. As alocações caíram de 35 para 27. Mas os bytes por requisição subiram de cerca de 26 para 32 KB, e o overhead de tempo piorou cerca de 1,2 µs: de 7,0 a 7,3 µs para 8,2 a 8,5 µs, em rodadas alternadas na mesma máquina. Copiar o futuro único, bem maior, custa mais que as 8 alocações. A meta O4 trata de tempo e de alocações, e trocar um pelo outro não a aproxima.

   Em 2026-12-24 o experimento foi repetido sem querer, com outro desenho: trechos de camadas próprias seguidas viravam um par (`(a, (b, c))`) num único `MiddlewareLayer`, e as camadas opcionais entravam no trecho sem o `Either` do `tower`. Deu o mesmo resultado. As alocações acima do Axum puro caíram de 33 para 25. Os bytes por requisição subiram de 31,9 para 42,6 KB, e o overhead piorou cerca de 1,8 µs: de 7,4 a 7,8 µs para 9,3 a 9,9 µs em `/ping`, em três rodadas alternadas na mesma máquina. O trecho da segurança, da sessão e do prazo sozinho passou a ter 21 KB, contra cerca de 15 KB das caixas que ele substituía: cada nível aninhado guarda de novo a requisição e a continuação. O comentário do `Next` em `rors_web::middleware` aponta para este item, para que a tentativa não se repita.

## Medição

Intel Core i5-9400F, Linux, `rustc 1.100.1`, `release`:

```text
PILHA        ROTA    ALOCAÇÕES/REQ      BYTES/REQ
axum         /ping           13.00           1283
rors         /ping           47.00          26390
rors-minimo  /ping           40.00          22445
axum         /json           15.00           1436
rors         /json           49.00          26543
rors-minimo  /json           42.00          22598
alocações da pilha padrão em /ping: +34.00 por requisição em relação ao Axum puro
alocações da pilha padrão em /json: +34.00 por requisição em relação ao Axum puro
```

No `rors-bench` de tempo, com o código antigo e o novo alternados em três rodadas, a média do overhead ficou em 7,25 µs antes e 7,28 µs depois, dentro do ruído.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Encadear as camadas sem caixa | Medido: 8 alocações a menos, mas cerca de 1,2 µs a mais por requisição (item 3) |
| Futuros escritos à mão, sem `async fn` | Uma máquina de estados por camada, difícil de manter, para um ganho que o item 3 indica ser pequeno ou negativo |
| `impl Trait` em tipo associado | Não está estabilizado |
| Caminho só para a chave `ip` | Cobriria o padrão, mas não as regras com cabeçalho ou token, que cabem no mesmo buffer |

## Consequências

- **Positivas:**
  - uma alocação a menos por requisição com o limitador ligado, sem custo de tempo medido;
  - o teste de fumaça passa a medir o limitador.
- **Negativas e riscos:**
  - o buffer de 128 bytes fica na pilha do futuro da camada do limitador.
- **Migração e compatibilidade:**
  - nenhuma. A chave é a mesma, letra por letra.
- **Fora deste incremento:**
  - a sessão preguiçosa (o `Arc` do `Handle` e a inserção da `Session` nas extensões);
  - juntar o request id, o nonce e a sessão numa extensão só, já que cada inserção nas extensões aloca;
  - o `Trace` do `tower-http` trocado por uma camada própria.

## Verificação

- **Teste unitário em `crates/rors-web/src/rate_limit.rs`:** `the_key_on_the_stack_is_the_same_and_a_longer_one_is_kept_whole` confere:
  - a chave escrita na pilha é igual à do `key_for`;
  - uma chave maior que o buffer é recusada pela pilha;
  - duas chaves longas que só diferem no fim contam separadas, e a repetida estoura a cota.
- **Teste de fumaça em `crates/rors-bench/tests/smoke.rs`:** `allocations_per_request_stay_under_the_ceiling`, com o limitador ligado e o teto em 34.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a chave de volta à `String` no caminho comum (o teste de fumaça mede 35);
  - a chave longa trocada por uma constante;
  - a chave cortada no fim do buffer.
