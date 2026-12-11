# 0383. `#[action(.., sensitive)]`: a decisão que permite também vai para a auditoria

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0379](0379-permissoes-do-rbac.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O `authorize!` registra toda negação no alvo `rors.policy` ([ADR 0025](0025-policies-e-check-authz.md)). As garantias do docs/09 §9.8 pedem mais: "permissões concedidas a ações sensíveis (`#[sensitive]`) também". Num estorno, numa troca de papel ou numa exportação de dados, a auditoria precisa saber quem conseguiu fazer, e não só quem foi barrado. Registrar todo "permitido" de toda action encheria o log com as leituras comuns.

## Decisão

1. **`#[action(POST "/orders/{id}/refund", sensitive)]`** marca a action como sensível. O argumento não tem valor.
2. Numa action sensível, o `#[action]` troca cada instrução `authorize!(..)?;` do corpo (as mesmas que o `rors check authz` conta) por `::rors::__authorize_sensitive!("<nome da rota>", ..)?;`. Os tokens da decisão passam como vieram, então o campo `policy` do log é o mesmo do `authorize!` comum.
3. **A função `rors::__private::authorize_sensitive`** registra:
   - a decisão que permite: evento `info` no alvo `rors.policy`, com a mensagem "acesso permitido a uma ação sensível" e os campos `policy`, `action` (o nome da rota), `decision = "allow"` e `reason`;
   - a que nega: o mesmo evento do `authorize!`, com o campo `action` a mais. A resposta continua sendo o `403` genérico (`RORS-SEC-021`).

   O `request_id` vem do span da requisição, como nos demais eventos.
4. **Recusas na compilação:**
   - uma action `sensitive` sem nenhum `authorize!(..)?;`, porque não haveria decisão para auditar;
   - `sensitive` junto de `skip_authz`;
   - `sensitive` repetido ou com valor.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Atributo separado `#[sensitive]` na função, como no docs/09 | Ele precisaria ser lido pelo `#[action]` de qualquer forma, e a ordem dos atributos passaria a importar; um argumento a mais junto de `skip_authz` mantém tudo num lugar só |
| Uma task-local com o nome da action, lida pelo `authorize` | Exige envolver o corpo num `async` a mais, com riscos de inferência de tipos no `?`, e esconde no tempo de execução o que a macro sabe na compilação |
| `authorize!(sensitive, ..)` escrito à mão em cada chamada | Fácil de esquecer numa das decisões da action; a marca na action cobre todas |
| Registrar o "permitido" de toda action | O volume esconderia o que importa; a escolha fica com quem sabe quais ações são sensíveis |
| Gravar os eventos numa tabela | A auditoria em banco é planejada à parte; o evento estruturado já chega a qualquer coletor de logs |

## Consequências

- **Positivas:** marcar uma action como sensível põe na trilha de auditoria todas as decisões dela, inclusive as que permitem, sem mudar o corpo.
- **Negativas e riscos:**
  - o evento não traz o id de quem pediu, porque o `authorize!` não o conhece; a correlação é pelo `request_id`;
  - um `authorize!` dentro de closure ou função interna continua proibido nas actions (erro de compilação desde o ADR 0025), então nenhuma decisão escapa da troca.
- **Migração e compatibilidade:** aditiva. Uma action sem `sensitive` não muda, nem o evento de negação dela.
- **Fora deste incremento:**
  - a auditoria das decisões em banco;
  - a marca de ações sensíveis no `rors routes` e no `check authz` (chegou no ADR 0384);
  - o id do sujeito no evento (chegou no ADR 0385).

## Verificação

- **`a_sensitive_action_logs_the_allow_too_and_a_plain_one_only_the_deny`** (`rors-web`): confere os campos exatos dos eventos de permitir e negar e o `403` `RORS-SEC-021`.
- **`a_sensitive_action_audits_every_authorize_statement`** (`rors-macros`): confere
  - a troca das três instruções, inclusive dentro de `if`/`else` e de `match`, com `rors::authorize!` e com vírgula final;
  - que a action comum não é trocada;
  - as recusas.

  O teste falha sem a troca.
- **`a_sensitive_action_audits_the_allow_and_a_plain_one_only_the_deny`** (`examples/hello/tests/permissions.rs`): captura os eventos do alvo `rors.policy` nas requisições. A action comum não registra o permitido; a sensível registra o permitido e o negado, com `policy` e `action`. Sem o `sensitive`, o teste falha.
