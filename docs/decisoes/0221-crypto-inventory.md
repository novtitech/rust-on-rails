# 0221. `rors crypto inventory`: CBOM das dependências

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0027](0027-https-hibrido.md), [docs/09 §9.9](../09-seguranca.md), [docs/07](../07-cli.md)

## Contexto

A docs/09 planeja o `rors crypto inventory` com o CBOM (Cryptographic Bill of Materials, CycloneDX) de todo uso de criptografia no app e nas dependências. Ele é o primeiro passo de uma migração para a criptografia pós-quântica: saber onde estão os algoritmos vulneráveis a um computador quântico. O módulo `rors-crypto`, que concentraria o uso no app, ainda não existe. Sem ele, o que dá para inventariar com confiança são as crates de criptografia que o `Cargo.lock` resolve.

## Decisão

1. **`rors crypto inventory [--json]`** lê o `Cargo.lock` do projeto, sem compilar e sem rede, e reconhece as crates de um catálogo: `rustls`, `aws-lc-rs`, `ring`, as crates RustCrypto (`sha2`, `hmac`, `argon2`, `aes-gcm`, `ml-kem`, `ml-dsa`, `slh-dsa`…), `getrandom` e outras.
2. **Saída legível:** cada algoritmo ou protocolo, o estado e as crates que o proveem, e um resumo com quantos são pós-quânticos, vulneráveis a quântico e depreciados. Uma crate PQ da RustCrypto ganha um aviso de que ainda não tem auditoria formal ampla.
3. **`--json`:** um documento CycloneDX 1.6:
   - um componente `library` por crate e versão, com o `purl` `pkg:cargo/<nome>@<versão>`;
   - um `cryptographic-asset` por algoritmo (`assetType: algorithm`, com `primitive` e `nistQuantumSecurityLevel` quando há um valor consensual: 0 para chave pública clássica, 1, 3 e 5 para ML-KEM-512, 768 e 1024) ou protocolo (`assetType: protocol`, TLS 1.2 e 1.3);
   - `dependencies[].provides` ligando cada crate aos algoritmos que ela implementa;
   - a propriedade `rors:estado`, com um destes valores: `pos-quantico`, `vulneravel-quantico`, `simetrico`, `depreciado` ou `protocolo`.
4. **Honestidade sobre o escopo:** o inventário diz o que as dependências **podem** fazer, não o que o app usa. O documento declara isso em `metadata.properties` (`rors:escopo`), e a saída legível também. O `rustls` provê só os protocolos: os algoritmos vêm do provedor, e só o `aws-lc-rs` provê o X25519MLKEM768. Com o `ring`, o inventário não afirma proteção pós-quântica.
5. **Entrada conferida:** o `Cargo.lock` é recusado se não existir (o erro diz para rodar `cargo generate-lockfile`), se for um link simbólico, se passar de 16 MiB ou se for TOML inválido. A mesma crate e versão vindas de duas fontes viram um só componente, e o `bom-ref` continua único.
6. **Fora deste incremento:**
   - o uso de criptografia no código do app (depende do `rors-crypto`);
   - as chaves e conexões, que ficam para o `rors crypto audit`;
   - o `rors check crypto` e o `rors crypto rotate` e `migrate`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `cargo metadata` com as features ativas | Exige o `cargo` e pode baixar índices; o `Cargo.lock` basta para listar as crates, e o escopo fica declarado |
| Analisar o código-fonte das dependências | Lento e frágil; o catálogo de crates conhecidas cobre as bibliotecas de criptografia do ecossistema |
| Marcar o `rustls` com todos os algoritmos do TLS | Afirmaria o X25519MLKEM768 num projeto que usa o `ring`, que não tem ML-KEM |
| Nível quântico do NIST para todo algoritmo | Não há valor consensual para SLH-DSA, BLAKE ou as KDFs de senha; o campo fica ausente em vez de inventado |

## Consequências

- Um time vê, sem compilar, quais dependências trazem algoritmos vulneráveis a quântico ou depreciados (o MD5 e o SHA-1 aparecem no `Cargo.lock` de um projeto gerado, trazidos por dependências).
- Uma crate de criptografia fora do catálogo não aparece; o catálogo cresce com novos itens, e um teste confere que cada crate só aponta algoritmos catalogados.
- O documento segue o CycloneDX 1.6, mas não foi validado por uma ferramenta externa do CycloneDX no ambiente desta mudança.
