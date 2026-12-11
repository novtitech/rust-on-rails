# 0374. Extrator `Load<R, P>`: o registro do `{id}` da rota lido pelo escopo da policy

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0373](0373-escopo-de-policy.md), [ADR 0025](0025-policies-e-check-authz.md), [ADR 0201](0201-current-user.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O [ADR 0373](0373-escopo-de-policy.md) trouxe a `Policy<R>` com `scope` e o `QueryOf::find`. Com eles, um `GET /posts/{id}` autorizado leva três peças na action: o `Current<User>`, o `Path<Id<Post>>` e a chamada `Post::query().scoped::<PostPolicy>(&user).find(id, &db)`. Se uma delas for esquecida, a action lê o registro de outra pessoa sem erro de compilação (IDOR, A01 do OWASP Top 10). O ADR 0373 deixou para depois um extrator que fizesse as três de uma vez.

## Decisão

1. **`rors::policy::Load<R, P>`**, também no `prelude` dos apps com banco, é um extrator. `R` é o Record e `P` é uma `Policy<R>` cujo `Subject` implementa `Authenticated`. Antes da action, ele faz três passos, nesta ordem:
   1. resolve o `Current<P::Subject>`. Sem login, responde `401`, a resposta do `sign_in_required`, antes de olhar o id. Assim, quem não está logado não distingue um id que existe de um que não existe;
   2. lê o parâmetro `{id}` da rota como `Id<R>`. Um valor que não é número, ou nem é UTF-8 válido (`%FF`), responde `404` (`RORS-WEB-404`), como o `Path`: vem do cliente, não é erro do programa;
   3. busca com `scoped::<P>(&subject).find(id, &db)`. Um registro fora do escopo dá o mesmo `404` (`RORS-DB-012`) de um id que não existe.
2. **A action usa o registro** com `load.into_inner()` ou pelo `Deref` (`post.title`):
   ```rust
   #[action(GET "/posts/{id}", name = "posts.show")]
   pub async fn show(post: Load<Post, PostPolicy>) -> Json<Post> {
       Json(post.into_inner())
   }
   ```
3. **Uma rota sem `{id}` é erro do programa.** Ela responde `500` (`RORS-WEB-500`), e em produção o corpo não traz detalhes.
4. **`Load` só decide a leitura.** Para alterar ou apagar, a action continua chamando `authorize!(..)?;` com a regra da escrita (ADR 0025): poder ver não implica poder mudar.
5. **O extrator fica no crate `rors`**, a fachada, que já depende de `axum`, do `rors-web` e do `rors-record`. Assim, nenhum crate ganha dependência nova.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `Load<T>` com a policy deduzida do Record (uma trait `HasPolicy`) | Um Record pode ter mais de uma policy (leitor e moderação); o tipo da policy na assinatura deixa explícito quem decide |
| Pôr o extrator no `rors-web` ou no `rors-auth` | O `rors-web` não depende do `rors-record`, e o `rors-auth` não depende do `axum`; a fachada já tem os três |
| Ler o `{id}` antes do login | Sem login, um id inexistente daria `404` e um existente `401`, e a resposta diria quais ids existem |
| Responder `400` ao id que não é número | O `Path` já responde `404`: para quem pede, o recurso não existe |
| Nome diferente de `Load`, porque `rors::record::Load` é o trait dos preloads | `Load<T>` é o nome planejado desde o ADR 0025 e o docs/09. Os dois ficam em módulos diferentes (`rors::policy` e `rors::record`), e só o extrator entra no `prelude` |

## Consequências

- **Positivas:**
  - uma leitura por id autorizada cabe na assinatura da action;
  - um registro fora do escopo responde como um id que não existe;
  - um anônimo recebe `401` sem descobrir quais ids existem.
- **Negativas e riscos:**
  - o `Load` vale onde a action o usa: o `rors check authz` ainda não confere as leituras (`GET`), e um `Path<Id<R>>` com `R::find` continua sem escopo;
  - os limites do escopo valem também aqui: ele não alcança o lado ligado de joins, o `with` nem a navegação por associação (ADR 0373);
  - `Load` exige login. Uma leitura pública com escopo, sem `Current`, usa o `scoped` com `MaybeCurrent` na action;
  - o nome igual ao do trait `rors::record::Load` pode confundir. Quem importa `rors::prelude::*` e `rors::record::*` juntos tem um `Load` ambíguo e precisa escrever o caminho; o rustdoc de cada um aponta o outro;
  - o registro é lido fora de transação. Uma escrita por id depois dele não reaplica o escopo: para isso, a action usa `scoped::<P>(..).update_all(..)` ou lê numa `Tx` com trava (está no rustdoc).
- **Migração e compatibilidade:**
  - aditiva: um tipo novo em `rors::policy` e no `prelude`. Um app que já tinha um tipo `Load` seu continua compilando, porque o item local tem prioridade sobre o importado do `prelude` por `*`.
- **Fora deste incremento:**
  - a checagem de leituras no `rors check authz` (aceitar o `Load` como autorização de um `GET` com `{id}`) (chegou no ADR 0376);
  - o `scaffold` e a `api` gerarem a policy com `scope` (chegou no ADR 0377, para o `--owner`, ainda sem o `Load`) e usarem o `Load` no `show`;
  - um nome de parâmetro diferente de `{id}` (rotas aninhadas, como `/posts/{post_id}/comments/{id}`);
  - o `#[action]` recusar na compilação um `Load` numa rota sem `{id}`. Hoje o erro só aparece na primeira requisição logada (chegou no ADR 0375).

## Revisão de segurança

O agente `auditor-seguranca` revisou a mudança antes do commit. Ele não achou oráculo de existência nem contorno do escopo: o `detail` do `RORS-DB-012` não traz id nem tabela, e o soft delete continua no `WHERE`. Dois achados foram corrigidos neste incremento:
- um `%FF` no caminho respondia `500` com o diagnóstico de rota sem `{id}`. Era entrada do cliente registrada como erro do programa; agora responde `404`;
- o teste comparava só o `detail`. Agora compara o corpo inteiro do problem+json.

Os demais achados ficaram no rustdoc e nos riscos acima: o `Load` não autoriza escrita, o nome do parâmetro é conferido só em execução, o nome coincide com o do trait dos preloads e a leitura ocorre fora de transação.

## Verificação

- **Teste de ponta a ponta em `examples/hello/tests/load.rs`:** `load_reads_the_route_id_through_the_policy_scope`, com a `Category` do exemplo e uma policy que mostra só as categorias de topo a um leitor. Ele confere:
  - o `401` sem login, tanto para um id que existe quanto para um que não existe;
  - a leitura dentro do escopo;
  - o `404` com `RORS-DB-012` e o mesmo corpo de problem+json para o registro fora do escopo e para o inexistente;
  - o `404` com `RORS-WEB-404` para o id que não é número e para o que nem é UTF-8 válido;
  - o `500` com `RORS-WEB-500` numa rota sem `{id}`. Esse caso saiu do teste no ADR 0375: a rota não compila mais.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a busca sem o escopo;
  - o id inválido respondido com `400`;
  - a rota sem `{id}` respondida com `404`;
  - o `%FF` tratado como rota sem `{id}` (`500`);
  - a busca pelo id antes da autenticação.
