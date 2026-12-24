# 0376. O `check authz` avisa das leituras por `{id}` sem `Load`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0373](0373-escopo-de-policy.md), [ADR 0374](0374-extrator-load.md), [ADR 0375](0375-load-exige-id-na-compilacao.md)

## Contexto

O `rors check authz` do [ADR 0025](0025-policies-e-check-authz.md) só confere as actions de comando. Nas leituras, faltava a peça para resolver o IDOR, como um `GET /orders/{id}` que lê o pedido de outra pessoa. Por isso, o ADR deixou a checagem de leituras para quando essa peça existisse. O extrator `Load<R, P>` do [ADR 0374](0374-extrator-load.md) é essa peça. Ele lê o registro do `{id}` pelo escopo da policy. Agora o check consegue distinguir uma leitura por id que decide o acesso de uma que não decide.

## Decisão

1. **Um valor novo em `Authz`: `Scoped`.** O `#[action]` o grava quando a action recebe um `Load<_, _>` e não chama `authorize!`. Com `authorize!`, continua `Authorized`. O `routes --json` mostra `"scoped"`. O `Authz` já era `#[non_exhaustive]`, e a documentação pedia tratar um valor desconhecido como `unchecked`.
2. **As leituras por `{id}` sem decisão viram aviso.** O `check authz` lista as actions de leitura que têm um segmento `{id}` no caminho e não usam `Load`, `authorize!` nem `skip_authz`:
   - no texto, um bloco `⚠` com cada rota e a correção (`Load<Record, Policy>`, ou `skip_authz` se o registro é público);
   - no `--json`, `reads_unchecked` (a lista) e `reads_scoped` (quantas usam `Load`).
3. **O aviso não muda o resultado.** O `status`, o código de saída e o `rors verify` continuam dependendo só das actions de comando.
4. **Uma action de comando com `Load` e sem `authorize!` continua falhando** (`RORS-SEC-020`). O escopo decide o que se lê, não o que se muda. Um valor de `Authz` que o check não conhece continua contando como sem autorização.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Falhar pelas leituras sem decisão | Quebraria todo projeto que já tem um `show` público, inclusive os gerados pelo `scaffold` e pela `api`, que ainda não usam `Load`. O aviso vem primeiro; virar falha é planejado, junto com os geradores |
| Conferir toda leitura com parâmetro no caminho (`/pages/{slug}`) | Um slug costuma ser público, e o aviso viraria ruído. O `{id}` é a convenção do id de banco nos geradores e no `Load` |
| Contar o `Load` como autorização também nas actions de comando | O registro visível não diz quem pode alterá-lo; a action ainda precisa da regra da escrita |

## Consequências

- **Positivas:**
  - o IDOR mais comum, ler por id sem escopo, aparece no `check authz` com o arquivo e a linha;
  - o `routes --json` mostra quais leituras passam pelo escopo.
- **Negativas e riscos:**
  - o aviso confere a assinatura, não o corpo. Um `Path<Id<R>>` que usa `scoped(..).find(..)` à mão aparece no aviso; o contorno é usar o `Load`, ou o `authorize!` quando a regra não cabe no escopo;
  - uma leitura por outro nome de parâmetro (`{post_id}`) não é conferida;
  - os projetos gerados pelo `scaffold` e pela `api` passam a mostrar o aviso no `show`, sem falhar.
- **Migração e compatibilidade:**
  - aditiva no `--json` (dois campos novos) e no `Authz` (um valor novo, num enum `#[non_exhaustive]`). Quem lia `authz` do `routes --json` e tratava valores desconhecidos como `unchecked`, como a documentação pedia, vê as leituras com `Load` como não conferidas até reconhecer `"scoped"`;
  - o texto do `scope` no `--json` mudou para dizer o que o aviso cobre.
- **Fora deste incremento:**
  - transformar o aviso em falha (talvez com uma opção, ou no CI) (chegou no ADR 0416, com `security.authz.reads_by_id = "deny"`);
  - o `scaffold` e a `api` gerarem a policy com `scope` (chegou no ADR 0377, para o `--owner`) e o `show` com `Load`;
  - outros nomes de parâmetro além de `{id}`.

## Verificação

- **Teste unitário `a_load_without_authorize_is_scoped_and_authorize_still_wins`** em `rors-macros`: `Scoped` num `GET` e num `PUT` com `Load`, `Authorized` com `authorize!`, `Unchecked` com `Path<Id<_>>`.
- **Teste unitário `reads_by_id_count_the_scoped_and_list_the_ones_that_decide_nothing`** em `rors-web`. Entre leituras com `{id}` e `Scoped`, `Unchecked`, `Skipped` e `Authorized`, uma sem `{id}`, uma com `{slug}`, uma com `x{id}` e um comando, só a leitura com `{id}` e `Unchecked` é listada.
- **Teste de ponta a ponta `check_authz_lists_command_actions_without_authorization`** em `examples/hello/tests/cli.rs`. As três leituras públicas por `{id}` do exemplo aparecem em `reads_unchecked` e no texto, e o resultado continua o mesmo.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem o `Scoped` na macro;
  - qualquer parâmetro contado como `{id}`;
  - o `Scoped` contado como sem decisão;
  - o `reads_unchecked` fora do JSON.
