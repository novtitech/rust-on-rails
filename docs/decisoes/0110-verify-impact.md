# 0110. `rors verify --impact`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0052](0052-rors-test.md), [ADR 0083](0083-rors-impact.md), [docs/07](../07-cli.md#rors-impact)

## Contexto

O `rors impact` e o `rors test --impact` ([ADR 0083](0083-rors-impact.md)) rodam só os testes que uma mudança alcança. O `rors verify`, a definição de pronto usada por agentes e pelo CI, continua rodando a suíte inteira na etapa `test`, a mais lenta. Num projeto grande, um agente que verifica cada passo espera minutos por testes que a mudança não toca. A docs/07 dizia que a etapa no `verify` era planejada.

## Decisão

1. **`rors verify --impact[=ref]`** (`HEAD` por padrão) troca a etapa `test` pelo plano do `rors test --impact`: os testes unitários das fatias afetadas e os arquivos de integração delas e os alterados. Um arquivo compartilhado (`src/lib.rs`, `config/`, `Cargo.toml`) roda a suíte inteira, como no `rors test`.
2. **As outras etapas não mudam.** `fmt`, `clippy`, `config`, autorização, fronteiras, migrations, frontend e memória continuam inteiras, porque são baratas perto dos testes ou porque olham o projeto todo de qualquer forma.
3. **O `npm test` fica de fora**, como no `verify` sem impacto. O frontend continua coberto pelas etapas `contracts` e `typecheck`.
4. **O relatório diz o que rodou.** O `reason` da etapa lista os comandos. Sem nenhum teste afetado, a etapa fica `skipped`, com o motivo, e não `passed`, para não parecer que algo foi testado. Uma referência inválida, ou um projeto fora do Git, faz a etapa falhar com a mensagem do `rors impact`, nunca uma passagem vazia. A referência passa pela mesma validação do `rors impact`: uma que comece com `-` é recusada antes de chegar ao `git`.
5. **No MCP,** a ferramenta `verify` ganha o argumento opcional `impact`, com a referência.
6. **O `rors build` continua com o `verify` completo.** Um pacote de release não é lugar para atalho.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ligar o impacto por padrão no `verify` | O CI e o `rors build` precisam da suíte inteira; o atalho tem de ser pedido |
| Marcar a etapa como `passed` sem nenhum teste afetado | Esconderia que nada rodou; `skipped` com o motivo é o que aconteceu |
| Filtrar também o `clippy` pelas fatias afetadas | O `clippy` compila o crate inteiro de qualquer forma; o ganho seria pequeno |

## Consequências

- **Positivas:**
  - verificação rápida a cada passo de um agente, com a mesma regra do `rors test --impact`.
- **Negativas e riscos:**
  - um teste que depende de algo fora do grafo das fatias (um arquivo lido em tempo de execução) pode não rodar; o CI deve rodar o `verify` sem `--impact`.
- **Migração e compatibilidade:**
  - opção nova; sem ela, o `verify` é o mesmo de antes.
