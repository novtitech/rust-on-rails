# 0070. `Body<T>`: o corpo JSON lido depois da autorização

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0066](0066-e-commerce-de-referencia.md) (lacuna 4), [docs/08](../08-sistema-web.md), [docs/09](../09-seguranca.md)

## Contexto

O extrator `Json<T>` desserializa o corpo antes de a action começar. A instrução `authorize!` vem no corpo da action, depois disso. Um cliente sem permissão que manda um corpo incompleto recebe `422` com o nome do campo que falta, e não `403`. Quem não pode alterar um recurso descobre o formato do corpo pelos erros. O e-commerce de referência encontrou isso no `PATCH /cart/items/{id}` (lacuna 4 do ADR 0066).

O ADR 0066 deixou a lacuna "a decidir", supondo que autorizar antes de ler o corpo exigiria outra forma de declarar a policy. Não exige: basta adiar a interpretação do corpo.

## Decisão

1. **`rors::Body<T>`**, no prelude, é um extrator que lê o corpo sem interpretá-lo. Na extração, ele confere só o que não revela o formato esperado:
   - o `Content-Type` JSON (`415`, `RORS-WEB-415`);
   - o limite de tamanho do corpo (`413`).
2. **`body.parse()?`** desserializa o corpo com os mesmos erros do `Json<T>` (`400` e `422`, códigos `RORS-WEB-400` e `RORS-WEB-422`). A action chama `parse` depois do `authorize!`:

   ```rust
   let user = current_user(&ctx, &session).await?;
   let mut item = CartItem::find(id, &db).await?;
   authorize!(manage_item(&user, &item))?;
   let body = body.parse()?; // 422 só para quem pode alterar
   ```

3. **A ordem das respostas** passa a ser: `401` sem login, `403` sem permissão e só então `422` para corpo inválido.
4. **Os geradores** `scaffold` e `api` passam a gerar `body: Body<RecordForm>` e `let form = body.parse()?;` logo depois do `authorize!` no `create` e no `update`. O `resource`, que gera actions públicas sem `authorize!`, continua com `Json<T>`.
5. **`Json<T>` continua** para entrada de quem não precisa de autorização (login, cadastro, formulário de contato) e para respostas.

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| Policy declarada no `#[action(.., authorize = ..)]`, rodada antes dos extratores | A policy costuma precisar do recurso carregado do banco (o item é do usuário?), que só existe dentro da action. Seria outra forma de declarar policies, com dois caminhos para o mesmo fim |
| `Json<T>` que adia os erros até a action | Mudaria o comportamento de todas as actions existentes, inclusive as públicas, sem que o código mostre a diferença |
| Esconder o corpo do `422` (mensagem genérica) | Pioraria a experiência de quem tem permissão e erra o corpo, sem resolver a ordem |

## Consequências

- Uma action que recebe `Body<T>` e nunca chama `parse` gera o aviso `unused_variables`, que o `rors verify` (clippy com `-D warnings`) recusa. Um `parse` antes do `authorize!` volta ao comportamento do `Json<T>`: a ordem fica visível no código.
- O `rors check authz` não confere a ordem entre `parse` e `authorize!`; fica como possível regra futura.
- O exemplo `hello` ganha `PATCH /products/{id}/stock`, com teste do contrato (`401`, `403` com corpo inválido, `422` só para o admin, `415`). O e-commerce passa a usar `Body<T>` no carrinho e no catálogo.
