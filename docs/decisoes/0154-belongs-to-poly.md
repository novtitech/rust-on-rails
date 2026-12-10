# ADR 0154: `belongs_to_poly` com enum gerado dos alvos

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0006 e o docs/04 §4.7 previam a associação polimórfica `belongs_to_poly(commentable: [Product, Order])`, com um enum gerado para que o `match` seja exaustivo. Até aqui a declaração dava erro de compilação dizendo que estava planejada. No Rails, `belongs_to :commentable, polymorphic: true` guarda o nome da classe e devolve um objeto de tipo dinâmico; em Rust, sem reflexão, o tipo de retorno precisa ser conhecido na compilação.

## Decisão

- **Declaração:** `#[record(belongs_to_poly(nome: [A, B, ..]))]`, com pelo menos um alvo e sem repetidos. O struct tem `<nome>_type: String` e `<nome>_id: i64`; a macro confere os tipos dos dois campos.
- **Valor do tipo:** a coluna `<nome>_type` guarda a `TABLE` do alvo (`"authors"`), não o nome do struct. A tabela já é um identificador estável do banco, e renomear o struct não invalida os dados.
- **Enum gerado:** `<Nome>` em CamelCase, com a visibilidade do Record, `Debug` e `Clone`, uma variante por alvo (`Subject::Author(Author)`) e `key() -> (&'static str, i64)`.
- **Navegação:** `async fn <nome>(&self, exec) -> Result<<Nome>, DbError>` casa o tipo com as tabelas dos alvos e busca pelo id. Tipo desconhecido ou alvo ausente devolvem `RORS-DB-012` (`404`), o mesmo do `belongs_to` sem a linha.
- **Descritor** `tabela::nome` (`BelongsToPoly`):
  - `is(id)`: filtro `<nome>_type = tabela AND <nome>_id = id`. O alvo precisa implementar `PolyTarget`, que a macro gera só para os alvos listados, então um id de tipo fora da lista não compila;
  - `of_type::<T>()`: só o tipo;
  - `key(&alvo)`: o par `(String, i64)` para o changeset.
- **Sem chave estrangeira** e sem `with` (pré-carregamento) nesta versão.

## Alternativas consideradas

- **Guardar o nome do struct (como o Rails):** quebra os dados quando o struct muda de nome, e dois módulos podem ter structs com o mesmo nome.
- **Devolver `Box<dyn Any>` ou um trait objeto:** perde o `match` exaustivo, que é o motivo do desenho.
- **Pré-carregamento no `with`:** exigiria uma consulta por alvo e agrupar pelo tipo. Fica para quando houver uso real; a navegação já resolve o caso de um registro.

## Consequências

- Comentários, anexos e notas sobre vários Records cabem numa tabela, com o `match` exaustivo: adicionar um alvo faz o compilador apontar os `match` que precisam do caso novo.
- A integridade referencial fica com a aplicação: o banco não impede um `<nome>_id` que não existe. A navegação devolve `404` nesse caso.
- Nova API pública: `BelongsToPoly` e `PolyTarget`.
