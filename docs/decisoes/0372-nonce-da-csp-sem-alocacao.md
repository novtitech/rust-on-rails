# 0372. Nonce da CSP no próprio valor, sem alocação

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0062](0062-alocacoes-por-requisicao.md), [ADR 0371](0371-chave-do-limitador-na-pilha.md), [docs/01 (O4)](../01-visao-geral.md), [docs/09](../09-seguranca.md)

## Contexto

A camada de segurança gera, a cada requisição, um nonce de 128 bits para a CSP. Ela o guarda nas extensões da requisição como `CspNonce`, que a action, o Bridge e o painel leem. O `CspNonce` guardava o texto num `Arc<str>`, uma alocação por requisição, para que as cópias não copiassem a string. O nonce tem sempre 32 caracteres hexadecimais, e copiar 32 bytes custa menos que alocar.

## Decisão

1. **O `CspNonce` guarda o nonce num `[u8; 32]`** e passa a ser `Copy`. `as_str()` continua devolvendo o texto. O campo era privado, então a API pública só ganha o `Copy`.
2. **O nonce continua vindo do CSPRNG do sistema** (`getrandom`), com 128 bits e a mesma falha fechada: sem aleatoriedade, a requisição recebe `500`.
3. **O teto do teste de fumaça do `rors-bench` cai de 34 para 33.**

## Medição

Intel Core i5-9400F, Linux, `rustc 1.100.1`, `release`:

```text
PILHA        ROTA    ALOCAÇÕES/REQ      BYTES/REQ
axum         /ping           13.00           1283
rors         /ping           46.00          26422
rors-minimo  /ping           40.00          22509
axum         /json           15.00           1436
rors         /json           48.00          26575
rors-minimo  /json           42.00          22662
alocações da pilha padrão em /ping: +33.00 por requisição em relação ao Axum puro
alocações da pilha padrão em /json: +33.00 por requisição em relação ao Axum puro
```

No `rors-bench` de tempo, com o código antigo e o novo alternados em três rodadas, a média do overhead ficou em 7,21 µs antes e 7,03 µs depois, dentro do ruído.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter o `Arc<str>` | Uma alocação por requisição para evitar copiar 32 bytes |
| O mesmo para o `RequestId` | O campo é público (`RequestId(pub String)`); trocá-lo é mudança incompatível, que fica para uma versão que as aceite |

## Consequências

- **Positivas:**
  - uma alocação a menos por requisição com os cabeçalhos de segurança ligados, o padrão.
- **Negativas e riscos:**
  - nenhum conhecido. O nonce é o mesmo, com a mesma fonte de aleatoriedade.
- **Migração e compatibilidade:**
  - aditiva: o `CspNonce` ganha `Copy`.
- **Fora deste incremento:**
  - o `RequestId` sem `String`, que muda a API pública;
  - a inserção do nonce nas extensões, que ainda aloca a caixa do valor.

## Verificação

- **Testes em `crates/rors-web/src/security.rs`:**
  - `nonces_are_random_hex` confere 32 dígitos hexadecimais e dois nonces diferentes;
  - `headers_carry_the_nonce_and_hsts_only_in_production` confere o nonce na CSP.
- **Testes de ponta a ponta em `examples/hello`:** os do nonce na página e na CSP continuam passando.
- **Teste de fumaça em `crates/rors-bench/tests/smoke.rs`:** `allocations_per_request_stay_under_the_ceiling`, com o teto em 33. Com o `security.rs` anterior, ele mede 34 e falha.
