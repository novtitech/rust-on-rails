# 0014. Senhas com Argon2id no crate `rors-auth` (M4.3)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09 §9.7](../09-seguranca.md#97-autenticação-sessões-jwt-oauth2-e-openid-connect), [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0013](0013-limite-de-requisicoes.md)

## Contexto

O documento 09 define Argon2id para senhas. Sessões, login e `rors g auth` dependem de um jeito seguro de guardar e conferir senhas, e esse jeito precisa existir antes deles. Sem uma API do framework, cada aplicação escolheria algoritmo e parâmetros por conta própria. Os erros mais comuns são conhecidos:
- hash rápido (SHA-256) ou parâmetros fracos;
- comparação que vaza tempo;
- resposta mais rápida para usuário inexistente, que revela quais contas existem;
- senha em texto puro no log, via `Debug`;
- hash calculado dentro da thread assíncrona, que trava o servidor sob carga.

## Decisão

1. **Crate novo `rors-auth`, reexportado como `rors::auth`.** Por enquanto ele contém só senhas. Sessões, login e autorização entram nele nos próximos marcos. A dependência é a crate `argon2` 0.6 (RustCrypto, auditada), com a feature `zeroize`. Nenhuma primitiva criptográfica é escrita no framework.
2. **Configuração em `[security.password]`:**

   ```toml
   [security.password]
   memory_kib = 19456   # 19 MiB
   iterations = 2
   parallelism = 1
   max_concurrent = 0   # hashes simultâneos; 0 = número de CPUs
   ```

   - **Padrão:** a primeira configuração recomendada pela OWASP (m=19456, t=2, p=1).
   - **Faixa aceita em qualquer ambiente:** `parallelism` de 1 a 16, `iterations` de 1 a 64, `memory_kib` de `8 × parallelism` a 4 GiB, `max_concurrent` de 0 a 1024. Fora dela, o boot falha com `RORS-SEC-004`.
   - **Mínimo da OWASP fora de `development` e `test`:** `memory_kib` ≥ 7168 e `memory_kib × iterations` ≥ 35840. Abaixo disso, o boot falha com `RORS-SEC-006`. Não existe `allow_insecure` para senhas: parâmetros fracos não têm uso legítimo em produção. Os testes podem usar parâmetros baixos (o `examples/hello` usa m=64, t=1 em `config/test.toml`).
3. **Serviço montado uma vez.** `App::builder().passwords()` monta o `Passwords` no boot e o registra, e a action o obtém com `ctx.passwords()`. Sem o `.passwords()`, `ctx.passwords()` entra em pânico com `RORS-AUTH-004`. `Passwords::from_config` continua público, para testes e ferramentas, mas cada instância calcula o próprio hash de referência e tem o próprio limite de concorrência.
4. **API:**
   - `Password`: senha em texto puro. O `Debug` não mostra o valor, ela não serializa e é apagada da memória (`Zeroizing`) quando sai de escopo. Desserializa de string com limite de `MAX_PASSWORD_BYTES` (1024).
   - `PasswordHash`: string PHC (`$argon2id$v=19$m=…,t=…,p=…$sal$hash`) para uma coluna de texto. O `Debug` mostra só o algoritmo, e `parse` recusa o que não é PHC.
   - `Passwords::from_config(config)` e `Passwords::new(section)`:
     - `hash` usa sal aleatório de 16 bytes do CSPRNG do sistema;
     - `verify` compara em tempo constante e devolve `Verification`;
     - `verify_unknown_user` gasta o tempo de uma verificação contra um hash de referência e devolve sempre `Invalid`. O hash de referência é calculado na construção, com os parâmetros atuais, e não na primeira chamada: nenhuma chamada paga um hash a mais, que denunciaria a conta inexistente pelo tempo.
   - Versões `*_async` de `hash`, `verify` e `verify_unknown_user` rodam em `spawn_blocking`, no máximo `max_concurrent` ao mesmo tempo. Os demais esperam a vez, e a vaga só volta quando o cálculo termina, mesmo que a requisição seja cancelada. Numa action, use sempre a versão assíncrona.
5. **O hash guardado não é confiável.** `verify` usa os parâmetros do próprio PHC, e o argon2 aceita `t` e `m` até `u32::MAX`. Um hash adulterado na base prenderia uma thread por horas ou esgotaria a memória. Por isso, antes de calcular, `verify` recusa (`Invalid`, com log `RORS-AUTH-003`):
   - algoritmo fora de `argon2id` e `argon2i` (o `argon2d` não resiste a ataques de canal lateral);
   - memória ou iterações acima de 4 vezes as atuais, ou mais de 16 vias. O fator 4 ainda verifica hashes feitos antes de uma redução de parâmetros.
6. **Rehash transparente.** `Verification` tem três valores:
   - `Valid`;
   - `ValidNeedsRehash`: a senha confere, mas o hash usa outro algoritmo Argon2, outra versão, outros parâmetros, saída diferente de 32 bytes, sal menor que 16 bytes ou `keyid`/`data`. A aplicação calcula e grava o hash novo enquanto tem a senha em mãos, e assim subir os parâmetros não exige reset de senhas;
   - `Invalid`: a senha não confere ou o hash guardado é inválido. Não há distinção entre os dois, para que o chamador não vaze o motivo.
7. **Erros com código estável:**
   - `RORS-AUTH-001`: parâmetros fora da faixa em `Passwords::new`;
   - `RORS-AUTH-002`: senha vazia ou maior que 1024 bytes, respondida como `422`;
   - `RORS-AUTH-003`: hash guardado inválido, recusado por custo ou falha no cálculo;
   - `RORS-AUTH-004`: `ctx.passwords()` sem `.passwords()` no boot.
8. **Fora deste incremento:**
   - sessões, login e `rors g auth`;
   - política de força da senha e consulta a senhas vazadas;
   - *pepper* com chave do servidor;
   - verificação de hashes legados (bcrypt, scrypt), hoje tratados como `Invalid`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Senhas dentro do `rors-web` | O código de autenticação cresce (sessões, OAuth) e não pertence ao servidor HTTP; um crate próprio mantém a superfície criptográfica isolada e auditável |
| bcrypt ou scrypt | O docs/09 escolhe Argon2id, recomendado pela OWASP; o bcrypt trunca em 72 bytes e não é *memory-hard* |
| Parâmetros fixos no código | Hardware e recomendações mudam; com o rehash transparente, subir os parâmetros é só mudar a configuração |
| `allow_insecure.password` | Não existe caso legítimo para senhas fracas em produção, e os testes já rodam em `test` |
| Retornar `bool` em `verify` | Esconderia a necessidade de rehash e tornaria a migração de parâmetros manual |

## Consequências

- **Positivas:**
  - a aplicação ganha uma forma óbvia e segura de guardar senhas, com parâmetros da OWASP;
  - o tempo de resposta não revela contas existentes, se a aplicação usar `verify_unknown_user`;
  - subir os parâmetros não exige reset de senhas.
- **Negativas e riscos:**
  - cada verificação ocupa cerca de 19 MiB e dezenas de milissegundos de CPU. O `max_concurrent` limita o pico (com 8 CPUs, cerca de 150 MiB), mas logins em excesso fazem fila e chegam ao timeout da requisição. O limite por IP (ADR 0013) não segura origens distribuídas, e a rota de login deve ter regra própria;
  - `Password::expose` entrega o texto puro, e o chamador pode registrá-lo em log. A documentação avisa;
  - o apagamento da memória é parcial. `Password` apaga o próprio texto, mas a memória de trabalho do Argon2 (os `memory_kib`) é liberada sem ser zerada pela crate `argon2`, e o corpo da requisição e os buffers do `serde_json` guardam cópias fora do controle do framework. Quem lê a memória do processo pode testar senhas candidatas mais barato. Zerar a memória de trabalho exige `hash_password_into_with_memory` e fica planejado.
- **Migração e compatibilidade:**
  - a seção `[security]` ganha `password`. Aplicações que não a definem ficam com o padrão da OWASP, e nada muda para quem não usa `rors::auth`.
