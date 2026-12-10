# ADR 0159: aviso do `db lint` para `sql!` que cita coluna apagada

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0102 cruzou as tabelas e colunas que as migrations apagam com os Records do binário (`record_reads_removed_column`) e deixou de fora as consultas `sql!`, que "pedem conferir o texto do SQL contra o schema final". A docs/04 §4.12 mantinha esse item como planejado. O `sql!` já registra cada consulta, com arquivo, linha e o texto de cada dialeto, para o `rors check sql` (ADR 0068). O `check sql`, porém, precisa de um banco migrado, e o `db lint` roda sem banco: no `rors verify` e no `rors build`.

## Decisão

- **Mesmo cálculo do ADR 0102:** as migrations aplicadas em ordem, só pelas operações, dão as tabelas e colunas apagadas ou renomeadas sem recriar. Esse cálculo agora é uma função usada pelas duas regras.
- **Conferência do texto:** cada consulta `sql!` vira o conjunto dos identificadores do SQL, em minúsculas:
  - entram as palavras e os nomes entre aspas duplas;
  - ficam de fora os textos (`'...'`, com `''`), os comentários (`--` e `/* */`), os números e os parâmetros (`$1`);
  - a consulta que cita a tabela apagada, ou a tabela e a coluna apagada dela, gera um achado na migration que apagou, com o arquivo e a linha do `sql!`.
- **Aviso, não erro:** a regra se chama `sql_reads_removed_column`. Sem interpretar o SQL, uma coluna de mesmo nome noutra tabela da consulta também casa. Um erro bloquearia o `verify` sem saída além de mudar o SQL. O aviso aponta o lugar, e o `rors check sql` confirma contra o banco migrado.

## Alternativas consideradas

- **Interpretar o SQL** (um parser por dialeto): resolveria apelidos e tabelas, mas é uma dependência nova e grande para um aviso. A conferência por identificadores pega o caso comum, a coluna citada pelo nome.
- **Só o `check sql`:** exige o banco migrado, e o erro aparece depois do deploy da migration, quando o banco de verificação já está no schema novo.
- **Erro, como no Record:** no Record a quebra é certa. Aqui é provável, e um falso positivo sem `allow` travaria o projeto.

## Consequências

- O SQL à mão que ficou para trás num expand/contract aparece no `rors db lint`, no `verify` e no `build`, antes do deploy.
- Falsos positivos possíveis: uma coluna de mesmo nome noutra tabela citada na mesma consulta.
- Regra nova no relatório (e no `--json`), sem chave de configuração.
