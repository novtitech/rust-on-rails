# 0259. Orçamentos de tamanho nas crates do workspace

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0124](0124-orcamento-de-tamanho-de-arquivo.md), [ADR 0125](0125-orcamento-de-tamanho-de-funcao.md), [ADR 0257](0257-check-crypto-no-workspace.md), [ADR 0258](0258-check-security-no-workspace.md)

## Contexto

A etapa `budgets` do `rors verify` mede o tamanho dos arquivos, o tamanho das funções e a complexidade ciclomática dos `.rs` de `src/`, contra os limites de `[ai.budgets]`. Ela lia só o `src/` da raiz. Uma fatia extraída para `crates/` ficava sem os avisos `RORS-AI-015`, `RORS-AI-016` e `RORS-AI-018`, e é justamente o código que cresce o bastante para virar crate que mais precisa deles.

## Decisão

1. **A etapa `budgets` mede também o `src/` de cada crate de `[workspace] members`,** pela mesma leitura dos ADRs 0257 e 0258:
   - caminhos relativos e o glob de um nível `pasta/*`, sem os de `exclude`;
   - nada fora da raiz do projeto, sem seguir links simbólicos.
2. **Os limites são os mesmos,** lidos do `rors.toml` da raiz. Uma crate não tem orçamento próprio.
3. **Um `src/` que é link simbólico não é seguido,** também na raiz, como as pastas de dentro já não eram.
4. **Os limites de leitura são somados entre as crates** (até 5.000 arquivos). Ao passar do limite, a etapa avisa e para de reunir arquivos, como antes.
5. **Continua só aviso:** a etapa nunca falha o `rors verify`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Orçamento por crate, em `[package.metadata]` | Abre um segundo lugar para a mesma configuração; o `rors.toml` é a fonte única (docs/17) |

## Consequências

- **Positivas:** todo o código do projeto passa pelos mesmos orçamentos, e a etapa lê os mesmos membros que o `rors check crypto` e o `rors check security`.
- **Negativas:** um projeto com muitas crates gasta mais do limite de arquivos lidos.

## Verificação

- O teste `the_crates_of_a_workspace_are_measured_too` (`rors-cli/src/budgets.rs`) confere um arquivo grande em `crates/core/src/`.
- No projeto gerado com `members = [".", "crates/*"]` e um arquivo de 450 linhas em `crates/legado/src/`, a etapa `budgets` do `rors verify --json` saiu como:
  ```text
  warning | [RORS-AI-015] 1 arquivo(s) acima de 400 linhas (maior: crates/legado/src/grande.rs, 450 linhas); divida-os por responsabilidade ou ajuste `[ai.budgets] max_file_lines` no rors.toml
  ```
