# 0235. CBOM no pacote do `rors build`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0221](0221-crypto-inventory.md), [ADR 0234](0234-sbom-no-rors-build.md), [docs/09 §9.9](../09-seguranca.md#99-criptografia-pós-quântica-nist)

## Contexto

O `rors crypto inventory` (ADR 0221) gera o CBOM a partir do `Cargo.lock`, que traz crates que o build não compila. Num projeto SQLite gerado, por exemplo, o `Cargo.lock` lista `md-5`, `sha1`, `hmac` e `hkdf`, que vêm do driver PostgreSQL do `sqlx`. Esse driver fica desligado. O inventário então aponta MD5 e SHA-1 que não estão no binário.

O ADR 0234 passou a gravar o SBOM no pacote, com as crates que o `cargo tree` diz que o build compila, e deixou o CBOM para depois. A docs/11 coloca SBOM e CBOM juntos no passo de build do pipeline.

## Decisão

1. **O `rors build` grava `cbom.cdx.json` no pacote, ao lado do `sbom.cdx.json`.** É o mesmo CycloneDX 1.6 do `rors crypto inventory`: cada crate de criptografia conhecida vira um componente `library`, ligado pelo `provides` aos algoritmos e protocolos que ela oferece. O arquivo entra no `build-manifest.json` com tamanho e SHA-256.
2. **As crates são as do SBOM.** Saem do mesmo `cargo tree --edges normal,build`, sem o próprio app. Assim, os dois documentos descrevem o mesmo binário. Para marcar essa diferença em relação ao inventário:
   - `metadata.timestamp` traz o horário do build;
   - `rors:origem` vale `cargo tree`;
   - `rors:escopo` diz que são as crates compiladas no binário.
3. **`--no-sbom` desliga os dois documentos.** Uma falha ao montá-los faz o build falhar, como no ADR 0234.
4. **O `rors crypto inventory` não muda.** Ele continua lendo o `Cargo.lock`, porque funciona sem compilar e serve para revisar o projeto antes do build.
5. **Fora deste incremento:**
   - o uso de criptografia no código do app;
   - a conferência do CBOM pelo deploy (por exemplo, recusar MD5 em produção);
   - a assinatura do pacote.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Copiar a saída do `rors crypto inventory` para o pacote | Listaria algoritmos que o binário não tem, como o MD5 do exemplo |
| Mudar o `rors crypto inventory` para usar o `cargo tree` | Ele passaria a depender da resolução do cargo e a demorar mais. O inventário do `Cargo.lock` continua útil antes do build |
| Juntar o CBOM ao SBOM num documento só | O CycloneDX permite, mas os consumidores de SBOM (scanners de vulnerabilidade) e os de CBOM são ferramentas diferentes; arquivos separados são mais fáceis de entregar a cada um |

## Consequências

- **Positivas:**
  - o pacote em produção diz quais algoritmos o binário pode usar, sem os falsos positivos do `Cargo.lock`;
  - o SBOM e o CBOM saem da mesma lista de crates.
- **Negativas:** há duas visões do CBOM, a do `Cargo.lock` (comando) e a do binário (pacote). O escopo e a origem de cada uma estão no próprio documento.
- **Verificação:**
  - num projeto SQLite gerado, o CBOM do pacote listou `argon2`, `blake2`, `getrandom`, `ring`, `rustls` e `sha2`;
  - o do `Cargo.lock` tinha também `hkdf`, `hmac`, `md-5` e `sha1`.
