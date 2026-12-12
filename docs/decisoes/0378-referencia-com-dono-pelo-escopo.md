# 0378. A referência a um Record com dono é lida pelo escopo do alvo

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0071](0071-scaffold-com-dono.md), [ADR 0373](0373-escopo-de-policy.md), [ADR 0377](0377-scaffold-com-dono-le-pelo-escopo.md)

## Contexto

Com o [ADR 0377](0377-scaffold-com-dono-le-pelo-escopo.md), o `scaffold --owner` e a `api` com dono passaram a ler o próprio Record pelo escopo do dono. Um registro de outro usuário passou a responder `404`, como um id que não existe. Ficou de fora a referência a outro Record com dono, como um `Comment` que aponta para uma `Note`. Antes de gravar, a action carrega a nota pelo id do corpo e aplica a `manage_note`. Uma nota de outro usuário dava `403`, e uma que não existe dava `404`. Pelo corpo do cadastro, um usuário logado ainda descobria quais ids de nota existem.

## Decisão

1. **A action lê o alvo pelo escopo dele:** `Note::query().scoped::<NotePolicy>(&user).find(input.note_id, &db)`. Uma nota de outro usuário responde `404` (`RORS-DB-012`), igual a uma que não existe. O `authorize!(manage_note(..))?;` continua depois, como nas leituras do ADR 0377. Vale no cadastro e na alteração, nas páginas e na API, e também para a referência opcional (`note:references:null`).
2. **O gerador garante a `<Alvo>Policy`.** O `scaffold --owner` e a `api` acrescentam a `NotePolicy` ao `policies.rs` da fatia quando ela falta, como a `api` já fazia para o próprio Record. Isso cobre uma nota gerada antes do ADR 0377. O alvo com dono fica na mesma fatia (ADR 0071), então o `policies.rs` é o mesmo.
3. **Os testes gerados esperam `404`** para o cadastro que aponta para a nota de outro usuário, nas páginas e na API.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter o `403` da referência | É o mesmo vazamento de existência que o ADR 0377 fechou nas leituras por id |
| Responder `422` no campo `note_id` | Seria a resposta mais precisa para um corpo inválido, mas o id inexistente já responde `404` hoje; trocar os dois muda o contrato das APIs geradas sem ganho de segurança |
| Exigir que o usuário gere de novo a nota para ter a `NotePolicy` | Um gerador que quebra o projeto por falta de um item que ele mesmo sabe escrever; acrescentar é seguro, porque ele nunca sobrescreve |

## Consequências

- **Positivas:** o código gerado não distingue, em nenhuma resposta, a nota de outro usuário de uma que não existe.
- **Negativas e riscos:** a mensagem do `404` não diz qual campo apontou para o registro ausente. Quem chama a API vê "Registro não encontrado." no cadastro.
- **Migração e compatibilidade:**
  - vale para o código gerado daqui em diante. Um projeto já gerado continua com o `403` da referência até ser atualizado à mão;
  - um `policies.rs` antigo ganha a `<Alvo>Policy` e o import da tabela, sem mudar o resto.
- **Fora deste incremento:** a referência a um Record com dono em outra fatia, que o ADR 0071 já recusa.

## Verificação

- **Teste do gerador `scaffold_with_an_owner_takes_the_owner_from_the_session_and_checks_it_in_the_policy`** (`rors-cli`). Ele confere:
  - a leitura da nota pelo escopo no cadastro e na alteração do `Comment`, nas páginas e na API, com o import da `NotePolicy`;
  - um `policies.rs` sem a `NotePolicy`, que a recebe pelo `scaffold` do `Comment` e depois pela `api` dele, sem repetir.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem acrescentar o escopo do alvo no `scaffold`;
  - sem acrescentá-lo na `api`;
  - a referência lida sem o escopo.
- **Projeto gerado:** `rors new` (fullstack), `rors g auth`, `rors g scaffold Note title:string --owner`, `rors g scaffold Comment note:references text:string --owner --in notes`, `rors g api Note`, `rors g api Comment`, `npm install`, `rors db migrate`, `rors contracts` e `rors verify`. Os testes gerados `a_comment_cannot_point_to_a_note_of_another_user` e `the_v1_api_refuses_a_note_of_another_user` conferem o `404`.
