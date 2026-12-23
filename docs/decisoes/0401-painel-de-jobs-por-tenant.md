# 0401. Seção de jobs do painel `/_rors` filtrada por tenant

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0035](0035-painel-de-desenvolvimento.md), [ADR 0392](0392-tenant-nos-jobs-falhos.md), [ADR 0398](0398-jobs-failed-tenant.md), [ADR 0400](0400-jobs-status-tenant.md), [docs/10](../10-observabilidade.md)

## Contexto

A CLI do app já opera a fila por tenant: `jobs status`, `failed`, `retry` e `discard` com `--tenant <id>` (ADRs [0397](0397-jobs-discard-tenant.md) a [0400](0400-jobs-status-tenant.md)). Em desenvolvimento, quem testa um app com vários tenants olha a fila no painel `/_rors`. Lá, as contagens somavam todos os tenants, e os jobs falhos de um tenant se perdiam entre os dos outros. A coluna do tenant nos falhos ([ADR 0392](0392-tenant-nos-jobs-falhos.md)) mostrava o id, mas não levava a nada.

## Decisão

1. **`?tenant=<id>` filtra a seção de jobs**, na página (`/_rors?tenant=4`) e no JSON (`/_rors/api/jobs?tenant=4`). As contagens por fila e os últimos falhos passam a ser só os do tenant, pelos mesmos métodos da CLI (`status_for_tenant` e `failed_for_tenant` da porta `JobsAdmin`). O JSON ganha o campo `tenant`, que só aparece com o filtro.
2. **Na página filtrada**, o título vira "Jobs do tenant N", com um link de volta para os de todos e a dica `jobs retry --tenant N`. Sem jobs do tenant, a seção diz "Nenhum job do tenant N nas filas.".
3. **Na tabela de falhos sem filtro, o id do tenant é um link** para `/_rors?tenant=N#jobs`.
4. **Um valor que não é um inteiro positivo** (`?tenant=abc`, `?tenant=0`) não cai na lista de todos: a seção mostra o erro, e o JSON vem com `error` e listas vazias. Mostrar todos os jobs quando se pediu um tenant seria um filtro que falha aberto.
5. As outras seções da página (requisições, rotas, migrations e logs) não mudam com o parâmetro.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um formulário com campo de tenant | A página não tem JavaScript nem formulários. O link na coluna do tenant e o parâmetro na URL bastam. |
| Ignorar um `?tenant=` inválido e mostrar todos | Quem pediu um tenant leria as contagens de todos como se fossem dele. |
| Um caminho próprio (`/_rors/jobs/<tenant>`) | Mais uma rota do painel para o mesmo conteúdo da seção. O parâmetro vale igual no HTML e no JSON. |

## Consequências

- O painel e a CLI respondem a mesma pergunta pelos mesmos métodos da porta: uma fila que não conta por tenant recusa nos dois, e a seção mostra a recusa.
- Nenhuma mudança na porta `JobsAdmin` nem no formato do JSON sem filtro.

## Fora deste incremento

- Filtrar por tenant as requisições recentes (chegou no ADR 0410) e os logs do painel.
