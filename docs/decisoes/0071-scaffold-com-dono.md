# 0071. `rors generate scaffold --owner`: registros do usuário logado

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0042](0042-generate-scaffold.md), [ADR 0066](0066-e-commerce-de-referencia.md) (lacuna 7), [ADR 0070](0070-body-depois-da-autorizacao.md), [docs/07](../07-cli.md)

## Contexto

O `rors g model` gera o changeset com todos os campos, inclusive `user_id`, e o `scaffold` recebe esse changeset no corpo. Para dados que pertencem a quem está logado (carrinho, notas, pedidos), isso deixa o cliente escolher o dono. No e-commerce de referência, o corpo precisou de structs próprias, e o dono passou a vir da sessão à mão (lacuna 7 do ADR 0066).

O caso é comum o bastante para o gerador saber fazer: "cada registro é do usuário logado" tem uma única forma certa, e errá-la vaza dados de terceiros (OWASP A01).

## Decisão

1. **`rors g scaffold <Record> campos… --owner`** (e `"owner": true` na ferramenta `generate` do MCP) exige a fatia `accounts` do `rors g auth`. O campo `user:references` entra no Record se não estiver nos argumentos; um `user` de outro tipo, ou opcional, é recusado.
2. **O dono vem da sessão.** As escritas recebem `Body<<Record>Input>`, um struct sem o `user_id`, com `deny_unknown_fields`: um `user_id` no corpo é `422`. A action monta o changeset com `input.into_form(user_id)`: no cadastro, o id do usuário logado; na alteração, o dono atual do registro. Assim, uma policy ampliada depois (um administrador que também altera) não transfere o registro para quem o alterou.
3. **A lista é só do usuário.** O `index` exige login e filtra por `user_id`.
4. **Policy pelo dono.** A policy gerada é `manage_<record>(user, registro)`, com `Decision::from(registro.user_id == user.id).with_reason("owner_only")`, já escrita. Sem a função `local_development` e sem o aviso de policy pendente do `rors verify`. `show`, `edit`, `update` e `delete` exigem login, carregam o registro e chamam `authorize!` antes de ler o corpo (ADR 0070). O `create` declara `skip_authz = "o dono é o usuário logado"`. A página `new` continua pública: é só o formulário.
5. **Referências a Records com dono.** Se um campo `x:references` aponta para um Record cuja policy é `manage_<x>(user, x)` (também gerado com `--owner`), o cadastro e a alteração carregam o alvo e aplicam essa policy antes de gravar: apontar para o registro de outro usuário é `403`, e um id inexistente, `404`. Sem isso, outro usuário poderia ligar um registro seu ao de terceiros e, pela chave estrangeira com `RESTRICT`, impedir o dono de apagá-lo. O cadastro deixa de ter `skip_authz`, porque passa a decidir acesso. Um alvo com dono em outra fatia é recusado, com a sugestão de `--in <fatia>`: a policy dele só é visível na fatia dela. Uma referência a um Record público (um produto do catálogo) é aceita, e o aviso da CLI lembra que ela impede apagar o registro apontado.
6. **Formulário e testes.** O formulário React usa o tipo `<Record>Input` e não tem o campo do dono. O teste gerado cobre:
   - `401` sem login;
   - o `422` para um `user_id` no corpo;
   - a lista vazia, `403` no detalhe, na edição, na alteração e na remoção para outro usuário;
   - o CRUD do dono, com o `user_id` igual depois da alteração;
   - `403` ao apontar para um registro com dono de outro usuário.

   As referências obrigatórias são criadas pelas factories (ADR 0067) dos alvos; quando um alvo não tem factory com só `n` (e o dono), o teste do CRUD não é gerado e fica o de referência inexistente.
7. **A API com dono.** O `rors g api <Record>` de um Record com dono (a policy `manage_<record>` recebe o registro) gera as cinco actions com as mesmas regras:
   - a lista exige login e filtra por `user_id`;
   - `show`, `update` e `delete` carregam o registro e chamam `authorize!` com ele antes de ler o corpo;
   - as escritas recebem o `Body<<Record>Input>` de `actions.rs`, com o dono vindo da sessão no cadastro e mantido na alteração;
   - as referências a Records com dono são conferidas como no item 5.

   O teste `tests/api_<versão>_<tabela>.rs` cobre o `401`, o `422` para um `user_id` no corpo, o isolamento entre usuários e, quando há, o `403` ao apontar para o registro de outro usuário. O aviso da CLI deixa de dizer que as leituras são públicas. Um Record cuja policy recebe o registro, mas sem o `user_id` no changeset ou sem o `<Record>Input` em `actions.rs` (escrito à mão, fora do `--owner`), é recusado com mensagem.
8. **Fora deste incremento:** um dono que não seja `User` (`--owner team`).

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| `#[serde(skip_deserializing)]` no `user_id` do changeset | Exige `Default` para o id e deixa o changeset com dois papéis (corpo e gravação); um `into_form` explícito mostra de onde vem o dono |
| Deduzir o dono de um campo `user:references` sem flag | Um `user_id` pode ser só uma referência (o autor de um comentário moderado por outros); "pertence ao usuário" precisa ser uma decisão explícita |
| Policy de dono com `404` em vez de `403` | Esconderia a existência do registro, mas foge da convenção das policies (ADR 0025), que respondem `403` (o ADR 0377 passou a ler pelo escopo da `Policy<R>`, com `404`) |

## Consequências

- Um CRUD de dados do usuário sai seguro do gerador, sem structs escritas à mão.
- O `rors verify` passa num projeto novo com `auth` e dois scaffolds com dono, um deles com outra referência, e com a API `v1` de cada um.
- A lacuna 7 do ADR 0066 fica corrigida para o `scaffold` e para a API.
- A revisão de segurança do incremento encontrou as referências a registros de terceiros, o dono trocado numa alteração com a policy ampliada e a falta do teste de isolamento com referências; os três estão corrigidos acima, com testes gerados que falhariam sem a correção.
