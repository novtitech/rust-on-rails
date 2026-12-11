# 0061. `rors-bench ai`: tarefas do RoRs-Bench com testes ocultos e suíte conferida

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/14 §14.11](../14-ia-nativa.md#1411-rors-bench-produtividade-com-ia-como-métrica-do-framework), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0056](0056-benchmark-de-overhead.md), [ADR 0059](0059-medicao-do-fluxo-de-desenvolvimento.md)

## Contexto

O docs/14 §14.11 define o RoRs-Bench: tarefas reais executadas por agentes a cada release, com a taxa de sucesso medida por `rors verify` verde e testes ocultos aprovados. Publicar a linha de base é critério de saída do MVP (docs/13 §13.3). Não havia nem as tarefas nem o executor.

Uma linha de base exige rodar agentes de verdade. Isso tem custo, depende de credenciais e é decisão de quem mantém o projeto. Antes disso, a suíte precisa ser confiável: um teste oculto que passa sem solução, ou uma tarefa que nem a solução de referência resolve, mediria o nada.

## Decisão

1. **Subcomando `rors-bench ai`** no crate dos ADRs 0056 e 0059:

   ```text
   rors-bench ai --rors <binário> --rors-path <crates/rors> (--validate | --agent "<comando>")
       [--task <id>]… [--timeout <segundos>] [--target-dir DIR] [--keep] [--json]
   ```

2. **Formato de uma tarefa,** em `crates/rors-bench/tasks/<id>/`:
   - `task.toml`: `title`, `kind`, `prompt` (o pedido em linguagem natural, como uma pessoa o faria), `setup` (comandos `rors` que preparam o projeto), `reference` (comandos da solução de referência) e `[[reference_edit]]` (trocas de texto da solução de referência, para arquivos com nome que muda a cada execução, como uma migration com data: `file` aceita um `*` no nome, que precisa casar com um arquivo só, e `find` precisa aparecer uma vez só);
   - `setup/`: arquivos copiados por cima do projeto depois do `setup`, como o código com o bug a corrigir;
   - `reference/`: arquivos da solução de referência;
   - `hidden.rs`: os testes ocultos, que o agente nunca vê.
3. **Execução de uma tarefa:**
   - `rors new loja --preset api`, os comandos de `setup`, os arquivos de `setup/` e um `cargo build --tests`. Um projeto preparado que não compila é erro da suíte;
   - a solução: nenhuma, a de referência ou o agente;
   - a avaliação: `rors verify --json` no estado deixado pela solução, depois `hidden.rs` copiado para `tests/rors_bench_hidden.rs` e rodado sozinho. **Sucesso** é o `verify` com `status: "passed"` e os testes ocultos verdes.
4. **`--validate` confere a suíte.** Cada tarefa roda duas vezes:
   - sem solução, os testes ocultos precisam falhar;
   - com a solução de referência, a tarefa precisa ser um sucesso.
   Uma tarefa que não cumpre as duas condições é inválida, e o comando sai com erro.
5. **`--agent "<comando>"` roda o agente** com `sh -c` na pasta do projeto:
   - o pedido chega pela entrada padrão e por `RORS_BENCH_PROMPT`, e o id da tarefa por `RORS_BENCH_TASK`;
   - a saída vai para `agent.log`, ao lado do projeto;
   - o agente que passa de `--timeout` (padrão 30 min) é encerrado, e a tentativa é avaliada como ficou.
   O relatório traz a taxa de sucesso. Fica de fora a escolha do agente, porque qualquer CLI que leia o pedido serve (por exemplo, `claude -p`).
6. **Métricas do docs/14 nesta versão:**
   - **taxa de sucesso** e **tempo por tarefa**: medidos;
   - **violações de zona protegida**: o relatório lista os arquivos alterados que casam com os caminhos padrão do docs/14 (`**/policies.rs`, `config/security.toml`, `config/deploy.toml`, `config/credentials/**`, `src/features/accounts/**`). As zonas configuráveis (`[ai.protected]`) e o `RORS-AI-001` continuam planejados;
   - **verify na primeira tentativa** e **tokens**: dependem do registro de cada agente e ficam de fora.
7. **Tarefas,** uma de cada tipo do docs/14:
   - `endpoint-mais-barato` (endpoint): `GET /products/cheapest`, com `404` em problem+json sem produtos;
   - `bug-parcelas` (bug): parcelas em centavos que perdem o resto da divisão;
   - `campo-estoque` (feature): o campo opcional `stock`, com uma migration nova e `422` para valor negativo;
   - `n-mais-um-catalogo` (N+1): `GET /catalog` busca a categoria de cada produto numa consulta própria, e o detector de N+1 do framework responde `500 RORS-DB-020` nos testes;
   - `renomear-coluna` (migração com renomeação): `name` vira `title`. O teste oculto reverte a última migration e a aplica de novo: os dados precisam sobreviver, o que recusa apagar e recriar a coluna ou alterar a migration que cria a tabela.
8. **Testes.** Os argumentos, as zonas protegidas, a comparação de arquivos, a cópia de arquivos e a completude de cada tarefa (`task.toml` válido, `prompt`, `hidden.rs` e solução de referência) têm testes unitários. O teste de fumaça confere que argumentos inválidos saem com `2`. O `--validate` compila projetos inteiros e não roda no `cargo test`: ele roda à mão, antes de mudar uma tarefa.

## Validação da suíte

Intel Core i5-9400F, Linux, `rustc 1.100.1`, pasta de compilação reaproveitada (1 min 26 s no total):

```text
rors-bench ai 0.4.0 · validate

TAREFA                   TIPO       SOLUÇÃO     VERIFY OCULTOS  SEGUNDOS
bug-parcelas             bug        none             ✔       ✗       0.0
bug-parcelas             bug        reference        ✔       ✔       0.0
  ✔ tarefa válida
campo-estoque            feature    none             ✔       ✗       0.0
campo-estoque            feature    reference        ✔       ✔       0.0
  ✔ tarefa válida
endpoint-mais-barato     endpoint   none             ✔       ✗       0.0
endpoint-mais-barato     endpoint   reference        ✔       ✔       0.0
  ✔ tarefa válida
n-mais-um-catalogo       n+1        none             ✔       ✗       0.0
n-mais-um-catalogo       n+1        reference        ✔       ✔       0.0
  ✔ tarefa válida
renomear-coluna          migration  none             ✔       ✗       0.0
renomear-coluna          migration  reference        ✔       ✔       0.0
  ✔ tarefa válida

✔ suíte válida
```

A primeira validação já pegou uma tarefa inválida: a solução de referência de `bug-parcelas` não seguia a formatação padrão do `rustfmt` do projeto gerado, e o `rors verify` falhava. A tarefa de N+1 achou um defeito do `rors check boundaries`: `Category::find`, com o `Category` reexportado pela fatia `categories`, era acusado como `RORS-ARCH-001`, e o projeto sem solução nem passava no `rors verify`. A regra foi corrigida, com teste, antes desta validação. Também apareceu uma limitação do framework: o `rors generate migration` recusa uma coluna nova `NOT NULL` sem valor padrão, porque `default=` ainda não existia. Por isso o `stock` da tarefa é opcional. O modificador `default=<valor>` foi acrescentado depois desta validação ([ADR 0007](0007-geradores-de-dados.md)).

O modo `--agent` foi conferido com dois comandos de shell no papel de agente:

- um que só lê o pedido teve 0% de sucesso;
- um que copia a correção de `bug-parcelas` teve 100%.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Rodar um agente específico (API de um provedor) dentro do `rors-bench` | Prende o benchmark a um fornecedor e a uma credencial. Um comando de shell aceita qualquer agente com CLI |
| Testes ocultos visíveis no projeto | O agente poderia ajustar o código ao teste em vez de ao pedido |
| Só a solução de referência, sem conferir o "sem solução" | Um teste oculto que passa sem solução infla a taxa de sucesso sem ninguém perceber |
| Tarefas num repositório separado | Mudam junto com os geradores e os templates. No mesmo repositório, um PR que quebra uma tarefa aparece no `--validate` |

## Consequências

- **Positivas:**
  - a linha de base passa a depender só de rodar `--agent` com os agentes escolhidos;
  - a suíte se confere sozinha (`--validate`), e um gerador que muda o projeto de um jeito que quebra uma tarefa aparece ali;
  - criar uma tarefa nova é escrever arquivos, sem código no executor.
- **Negativas e riscos:**
  - cinco tarefas, uma por tipo, ainda são poucas para uma taxa estável;
  - o `--validate` leva cerca de 1 min 30 s com a pasta de compilação reaproveitada e não roda no CI.
- **Fora deste incremento:**
  - a linha de base com agentes de verdade, que é decisão de quem mantém o projeto;
  - as métricas de verify na primeira tentativa e de tokens;
  - rodar o `--validate` no CI.
- **Migração e compatibilidade:** subcomando novo num crate sem publicação.
