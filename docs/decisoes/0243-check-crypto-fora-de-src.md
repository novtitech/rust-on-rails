# 0243. `rors check crypto` fora de `src/`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0222](0222-check-crypto.md), [ADR 0223](0223-security-scan.md), [docs/09 §9.9](../09-seguranca.md)

## Contexto

O `rors check crypto` (ADR 0222) lê só `src/`. O ADR deixou de fora o código do pacote que fica fora dessa pasta, como o `build.rs` e os testes.

Esse código também importa:
- o `build.rs` roda em toda compilação, na máquina de quem compila e no CI;
- uma chave privada em `tests/` ou `examples/` vai para o repositório do mesmo jeito que uma em `src/`, e quem lê o exemplo copia o algoritmo depreciado.

## Decisão

1. **O exame lê também o `build.rs`, `tests/`, `benches/` e `examples/`** do projeto, com as mesmas regras (`RORS-SEC-030`, `031` e `032`), a mesma exceção revisada (`// rors:allow-crypto: <motivo>`) e o mesmo limite de arquivos e de tamanho.
2. **Links simbólicos continuam sem ser seguidos**, inclusive um `build.rs` que seja link.
3. **As demais pastas ficam de fora:** `target/`, `vendor/`, `web/` e as crates de um workspace em outras pastas. O código de terceiros é coberto pelo inventário (`rors crypto inventory`) e pelo `cargo deny`.
4. **Os efeitos chegam a todos os pontos que usam o exame:** o `rors verify` (etapa `crypto`), o `rors security scan` e o MCP (`check` com `kind: "crypto"`). A mensagem de sucesso deixa de dizer `src/` e passa a dizer "no código".
5. **Fora deste incremento:** as crates de um workspace (chegaram no ADR 0257) e os perfis de `crypto.profile`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler os testes só como aviso | Uma chave privada num teste vaza do mesmo jeito; quem precisa de uma fixture documenta a exceção com o motivo |
| Ler o projeto inteiro | Entrariam `target/` (código gerado) e `vendor/` (terceiros), com achados que o projeto não controla |
| Ler as crates do workspace pelo `cargo metadata` | Exige o `cargo` e a resolução do projeto, e o exame é sem compilar e sem rede |

## Consequências

- **Positivas:**
  - fixtures com chave privada e exemplos com MD5 ou SHA-1 aparecem no PR;
  - o `build.rs`, que executa na compilação, passa pela mesma regra do código do app.
- **Negativas:**
  - um projeto que já tem esse uso em `tests/` passa a falhar no `rors verify` até corrigir ou documentar a exceção.
- **Verificação:**
  - testes unitários: o `build.rs`, `tests/`, `benches/` e `examples/` são lidos, `target/` e `vendor/` não, e um `build.rs` que é link simbólico é ignorado; os testes falham sem as pastas novas, sem o `build.rs` e seguindo o link;
  - o comando real acusou um `md5::compute` em `tests/` de um projeto gerado, com saída `1`;
  - nenhum projeto gerado nesta máquina (com e sem autenticação, tokens de API e páginas) nem os exemplos `hello` e `ecommerce` passaram a ter achados.
