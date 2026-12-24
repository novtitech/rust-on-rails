# 0416. `security.authz.reads_by_id`: as leituras por `{id}` sem decisão podem falhar o `check authz`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0374](0374-extrator-load.md), [ADR 0376](0376-check-authz-confere-leituras.md), [docs/09](../09-seguranca.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O [ADR 0376](0376-check-authz-confere-leituras.md) fez o `rors check authz` listar as leituras (`GET`) com `{id}` no caminho que não decidem acesso: sem `Load<R, P>`, `authorize!(..)?;` nem `skip_authz`. São as candidatas a IDOR (OWASP A01). A lista sai como aviso e não muda o código de saída, porque um catálogo público lê por `{id}` sem policy. O ADR deixou de fora "transformar o aviso em falha (talvez com uma opção, ou no CI)", e o docs/09 registrou isso como planejado.

Um app que já leu cada `{id}` pelo escopo de uma policy quer que uma leitura nova sem decisão quebre o CI, como já quebra uma action de comando sem `authorize!`.

## Decisão

1. **A chave `security.authz.reads_by_id` aceita `warn` (padrão) ou `deny`.**
   - `warn` mantém o comportamento do ADR 0376: a lista sai como aviso.
   - `deny` faz o `check authz` falhar com `RORS-SEC-022`. A lista sai no stderr com `✗`, como a dos comandos. A dica de correção é usar `Load<R, P>` ou `authorize!` e, para um registro público, `skip_authz = "motivo"`.

   Um valor desconhecido é erro de configuração.
2. **Os comandos vêm antes.** Com comandos sem autorização e leituras negadas, o `code` do JSON continua `RORS-SEC-020`, e o texto mostra as duas listas. O JSON ganhou o campo `reads_by_id`, com o valor em vigor.
3. **O `rors verify` segue a regra da etapa `authz`.** Uma falha `RORS-SEC-022` é aviso localmente e falha no CI (`CI` definida), como `RORS-SEC-020`. O motivo diz quantas leituras faltam.
4. **No modo `warn`, o aviso diz como falhar:** `security.authz.reads_by_id = "deny"`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `deny` como padrão | Quebraria o CI de todo app com páginas públicas por `{id}` (o catálogo do `examples/hello`, por exemplo). O app teria de declarar `skip_authz` em cada uma de uma vez. Por isso o padrão continua o aviso, e o app liga a falha quando seu código já decide acesso. |
| Uma flag `--strict` no `check authz` | O `rors verify` chama o `check authz` sem argumentos. A configuração vale para os dois e fica versionada com o app. |
| Falhar só no CI, sem chave | Mudaria o resultado de todo app no CI sem que ele pedisse. É o mesmo problema do padrão `deny`. |

## Consequências

- Código novo: `RORS-SEC-022`.
- O app que ligar `deny` precisa declarar `skip_authz = "motivo"` nas leituras públicas por `{id}`. Esse motivo fica revisado, como o dos comandos.

## Verificação

- **Teste unitário `reads_by_id_fail_the_check_only_when_denied_and_commands_come_first`** (`rors-web`): `warn` não falha, `deny` falha com `RORS-SEC-022`, e os comandos sem autorização mantêm `RORS-SEC-020`.
- **Teste de configuração `reads_by_id_only_warn_by_default_and_can_be_denied`** (`rors-core`): padrão, arquivo, variável de ambiente e valor inválido.
- **`check_authz_lists_command_actions_without_authorization`** (`examples/hello`): com `RORS__SECURITY__AUTHZ__READS_BY_ID=deny`, o JSON traz `reads_by_id: "deny"`, e o stderr lista `✗ [RORS-SEC-022] 3 leitura(s)`. Sem a chave, o aviso diz como ligar a falha.
- **`authz_without_authorization_is_a_warning_and_a_broken_build_fails`** (`rors-cli`): no `verify`, a falha `RORS-SEC-022` é aviso localmente e falha no CI.
