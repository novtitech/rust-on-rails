# 0377. O `scaffold --owner` e a `api` com dono leem pelo escopo da policy

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0071](0071-scaffold-com-dono.md), [ADR 0373](0373-escopo-de-policy.md), [ADR 0374](0374-extrator-load.md), [ADR 0376](0376-check-authz-confere-leituras.md)

## Contexto

O `rors generate scaffold --owner` do [ADR 0071](0071-scaffold-com-dono.md) gera, para cada Record com dono, a policy `manage_<record>(user, registro)`. As actions de detalhe, edição, alteração e remoção carregam o registro por id e aplicam essa policy. Um registro de outro usuário responde `403`, e um id que não existe responde `404`. A diferença conta a qualquer usuário logado quais ids existem. O ADR 0071 aceitou isso por falta de outra ferramenta: a alternativa com `404` "foge da convenção das policies". O [ADR 0373](0373-escopo-de-policy.md) trouxe essa ferramenta, o `scope` da `Policy<R>`, que lê o registro de outro dono como um id que não existe.

## Decisão

1. **O `policies.rs` do `scaffold --owner` ganha a `<Record>Policy`**, ao lado da `manage_<record>`:
   ```rust
   pub struct NotePolicy;

   impl Policy<Note> for NotePolicy {
       type Subject = User;

       fn scope(user: &User, query: QueryOf<Note>) -> QueryOf<Note> {
           query.filter(notes::user_id.eq(user.id))
       }
   }
   ```
2. **As actions leem pelo escopo**, nas páginas e na API:
   - a lista usa `Note::query().scoped::<NotePolicy>(&user)` no lugar do filtro escrito na action;
   - o detalhe, a edição, a alteração e a remoção usam `Note::query().scoped::<NotePolicy>(&user).find(id, &db)`. O registro de outro usuário responde `404` (`RORS-DB-012`), igual a um id que não existe.
3. **O `authorize!(manage_<record>(..))?;` continua nas quatro actions.** Ele é a regra da escrita, que o `rors check authz` exige nas actions de comando. Também deixa a regra explícita se o escopo mudar, por exemplo para incluir registros compartilhados.
4. **A `api` com dono acrescenta a `<Record>Policy` se ela faltar.** Isso cobre o `policies.rs` de um `scaffold --owner` anterior a este ADR, porque a API o reaproveita. Um gerador que encontra a `<Record>Policy` não a repete.
5. **Os testes gerados esperam `404`** para a Bia ver, editar, alterar e apagar o registro da Ana, nas páginas e na API.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O `show` e o `edit` com `Load<Note, NotePolicy>` | O `Load` resolve o usuário pelo `Current<User>`, e as actions do scaffold pelo `current_user(&ctx, &session)`. Misturar os dois nas mesmas actions confunde quem lê o código gerado, e o `scoped(..).find(..)` dá a mesma resposta |
| Tirar o `authorize!` das leituras, já que o escopo decide | O escopo e a decisão só coincidem enquanto a regra for "só o dono". Com o `authorize!`, quem troca o escopo por um mais largo não abre a escrita sem perceber |
| Manter o `403` | É o vazamento de existência que o ADR 0373 resolveu; não há uso legítimo do `403` aqui |

## Consequências

- **Positivas:**
  - um usuário logado não descobre quais ids existem nos Records de outros;
  - a regra do dono fica num lugar só, o `scope`, que a lista e as leituras por id usam.
- **Negativas e riscos:**
  - o código gerado chama a policy duas vezes por action (o escopo e a decisão), uma no SQL e outra em memória;
  - uma referência a outro Record com dono continua respondendo `403` quando aponta para um registro de outro usuário: a action carrega o alvo e aplica a `manage_<alvo>`, como no ADR 0071.
- **Migração e compatibilidade:**
  - vale para o código gerado daqui em diante. Um projeto já gerado continua com o `403` até ser atualizado à mão;
  - a `api` gerada sobre um `scaffold --owner` antigo acrescenta a `<Record>Policy` ao `policies.rs` (e o import da tabela), sem mexer na `manage_<record>`.
- **Fora deste incremento:**
  - a referência a um Record com dono também pelo escopo do alvo (`404` em vez de `403`) (chegou no ADR 0378);
  - o `Load` nas actions geradas, quando o scaffold passar a usar o `Current<User>`.

## Verificação

- **Teste do gerador `scaffold_with_an_owner_takes_the_owner_from_the_session_and_checks_it_in_the_policy`** (`rors-cli`). Ele confere:
  - a `NotePolicy` no `policies.rs`, com o filtro do dono e o import `{Note, notes}`;
  - a lista com `scoped` e as quatro leituras por id pelo escopo, sem `Note::find(`;
  - a API com as mesmas leituras e o import da `NotePolicy`;
  - um `policies.rs` antigo, sem o escopo, que o recebe pela `api`;
  - uma segunda versão da API, que não repete a `NotePolicy`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem acrescentar o escopo;
  - sem a conferência de que ele já existe;
  - a alteração pela API lendo sem o escopo;
  - a lista com o filtro antigo.
- **Projeto gerado:** `rors new` (fullstack), `rors g auth`, `rors g scaffold Note title:string --owner`, `rors g api Note`, `npm install`, `rors db migrate`, `rors contracts` e `rors verify`. Os testes gerados (`tests/notes.rs` e `tests/api_v1_notes.rs`) conferem o `404` para o registro da Ana visto pela Bia.
