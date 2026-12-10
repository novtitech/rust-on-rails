# 0222. `rors check crypto` e a etapa `crypto` do `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0137](0137-check-security.md), [ADR 0192](0192-etapa-security-no-verify.md), [ADR 0221](0221-crypto-inventory.md), [docs/09 §9.9](../09-seguranca.md)

## Contexto

A docs/09 §9.9 planeja que o `rors check crypto` falhe o build quando encontrar, no código do app, algoritmos depreciados (SHA-1, MD5, AES-CBC sem MAC), a geração de chaves RSA ou ECDSA novas fora do perfil `classical` ou chaves no código. O inventário do ADR 0221 mostra o que as dependências podem fazer. Faltava conferir o que o código do app de fato chama, que é o que um agente ou uma pessoa escreve.

## Decisão

1. **`rors check crypto [--json]`** lê `src/` sem compilar (o mesmo limite de arquivos e de tamanho do `check security`, sem seguir links simbólicos) e acusa:

   | Código | O quê | Como é reconhecido |
   |---|---|---|
   | `RORS-SEC-030` | algoritmo depreciado | caminho ou `use` das crates `md5`, `md-5`, `sha1`, `sha-1` e `cbc`; os itens `SHA1_FOR_LEGACY_USE_ONLY` e `HMAC_SHA1_FOR_LEGACY_USE_ONLY` (`ring`, `aws-lc-rs`) e os tipos `Md5` e `Sha1` |
   | `RORS-SEC-031` | chave RSA ou ECDSA nova | `RsaPrivateKey::new`, `RsaKeyPair::generate[_pkcs8]`, `EcdsaKeyPair::generate[_pkcs8]` e `SigningKey::random` num arquivo que usa `p256`, `p384`, `p521`, `k256` ou `ecdsa` (o `SigningKey` do Ed25519 não conta) |
   | `RORS-SEC-032` | chave privada no código | literal com um PEM de chave privada (`-----BEGIN … PRIVATE KEY-----`), também dentro de `format!` e afins, e `include_str!`/`include_bytes!` de um `.key` |

   Como o perfil `classical` do `rors-crypto` ainda não existe, a geração de chaves RSA e ECDSA é sempre acusada.
2. **Exceção revisada:** `// rors:allow-crypto: <motivo>` no fim da linha, ou numa linha de cima que seja só o comentário, aceita o achado. Ele aparece no relatório com o motivo, para a revisão no PR. Sem motivo, o comentário não vale, e o comentário no fim de uma linha não libera a seguinte.
3. **Saída:** cada achado com código, arquivo, linha e o trecho; `--json` traz `status` (`ok` ou `error`) e `findings` (com `code`, `file`, `line`, `subject` e, quando aceito, `allowed`). O código de saída é `1` com algum achado sem motivo. Pelo MCP, é a ferramenta `check` com `kind: "crypto"`.
4. **Etapa `crypto` do `rors verify`**, logo depois da `security`: um achado sem motivo é falha, também fora do CI; as exceções com motivo passam, contadas no motivo. Ela pode ser desligada por `[verify] skip`, como as demais.
5. **Fora deste incremento:** os perfis de `crypto.profile`, o `rors crypto audit` (chaves fracas e conexões sem PQ) e o código fora de `src/` (`build.rs`, `tests/`; chegou no [ADR 0243](0243-check-crypto-fora-de-src.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Procurar os nomes com expressão regular | Pegaria comentários e strings comuns; a árvore do `syn` separa caminhos, `use`, literais e macros |
| Exceção numa lista do `rors.toml` | A exceção fica longe do código que ela libera e sobrevive quando o código muda; o comentário na linha some com ela |
| Aviso em vez de falha | Uma chave privada no código já vazou para o histórico do Git; o build precisa parar |
| Acusar todo `SigningKey::random` | O do Ed25519 e outros não são ECDSA; o arquivo precisa usar uma crate de ECDSA |

## Consequências

- Um agente que escreve `md5::compute` ou cola um PEM no código vê o `rors verify` falhar com a correção, antes do PR.
- A detecção é por nome: um alias criado com `use md5 as hash` é acusado no `use`, e o código que só chama o alias depois passa sem novo achado. Uma crate de criptografia nova precisa entrar nas listas.
- O `hello` e um projeto gerado passam sem achados.
