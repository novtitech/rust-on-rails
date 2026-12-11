# 0307. Versão do app no exemplo `ecommerce`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0246](0246-versao-do-app-nas-metricas.md), [docs/10](../10-observabilidade.md)

## Contexto

O `rors new` gera `App::builder().version(env!("CARGO_PKG_VERSION"))`, e a versão vai para o `service_version` do `rors_build_info`, dos eventos de início e de toda linha de log `json` (ADRs 0246, 0250 e 0283). O `hello` declara a versão, mas o `examples/ecommerce` não: quem o usava como referência via um app completo sem a linha. Ele também não exercitava a versão nas métricas. O ADR 0246 deixou a linha no `ecommerce` de fora.

## Decisão

1. **O `examples/ecommerce` declara `.version(env!("CARGO_PKG_VERSION"))`,** logo depois do `.root(..)`, na mesma posição do projeto gerado.
2. **Um teste de fumaça do exemplo confere a versão do pacote no `rors_build_info`** do `/metrics`.
3. **Fora deste incremento:** os projetos já gerados. O `rors new` não reescreve arquivos, e a linha é uma só, que o projeto acrescenta à mão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o `ecommerce` sem a versão | O exemplo completo divergiria do projeto gerado, e o agente que copia dele perderia a versão nas métricas e nos logs |
| Um comando que acrescente a linha nos projetos já gerados | Uma linha não justifica um gerador que edita o `src/lib.rs` do app |

## Consequências

- **Positivas:**
  - os dois exemplos seguem o projeto gerado;
  - a versão nas métricas tem teste também num app com banco, jobs e e-mail.
- **Negativas:**
  - nenhuma.

## Verificação

- **Teste:** `the_build_info_carries_the_version_of_the_package` (`examples/ecommerce/tests/smoke.rs`) confere `service_version="0.1.0"`, a versão do `Cargo.toml` do exemplo.
- **No `ecommerce serve`,** o `/metrics` com o token respondeu:
  ```text
  rors_build_info{version="0.4.0",app="ecommerce",env="development",service_version="0.1.0"} 1
  ```
- **Prova de falha:** sem a linha `.version(..)`, o teste quebra; a linha sai como `rors_build_info{version="0.4.0",app="ecommerce",env="test"} 1`.
