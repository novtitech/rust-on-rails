# 0261. Flash na sessão

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0018](0018-sessoes-e-token-csrf.md), [ADR 0260](0260-props-compartilhadas.md)

## Contexto

O docs/08 planeja o equivalente ao `flash[:notice]` do Rails, e o docs/06 põe o flash nos dados do layout. Depois de um comando (`POST` que cria um produto), a action redireciona com `303`, e a página seguinte precisa mostrar "Produto criado." uma vez só. As sessões (ADR 0018) e as props compartilhadas (ADR 0260) já existem. Faltava o par gravar e consumir, com um formato fixo que o frontend conheça.

## Decisão

1. **O extrator `Flash` grava:** `flash.notice(msg)?` para sucesso ou informação e `flash.alert(msg)?` para erro ou aviso. A mensagem fica na sessão, na chave `rors.flash`. Gravar de novo o mesmo tipo troca a mensagem anterior ainda não lida, e os dois tipos convivem.
2. **O extrator `FlashMessages` lê e consome:** ao ser extraído, tira as mensagens da sessão. Cada uma aparece uma vez só. Ler um flash vazio não cria sessão nem grava nada, então um visitante anônimo não ganha cookie.
3. **Dois tipos fixos (`notice` e `alert`)** em vez de chaves livres. O formato é estável e tipado dos dois lados.
   - JSON: `{ "notice": "…", "alert": "…" }`, sem os ausentes.
   - TypeScript: `{ notice?: string; alert?: string }`, pelo `TsType`. Um `struct` com `#[derive(Contract)]` e um campo `FlashMessages` sai certo no `contracts.ts`.
4. **O limite é o da sessão:** com os outros valores, até 4 KiB. Passar disso dá `RORS-AUTH-007` na gravação, sem código novo.
5. **O lugar de leitura são as props compartilhadas:** um campo `flash: FlashMessages` no `struct` de `shared_props`. Como as compartilhadas só rodam nas páginas (ADR 0260), uma resposta JSON no meio do caminho não consome a mensagem.

```rust
async fn salvar(flash: Flash) -> Result<Redirect, AppError> {
    flash.notice("Produto criado.")?;
    flash.alert("Estoque baixo.")?;
    Ok(Redirect::to("/painel"))
}
```

(copiado de `examples/hello/tests/flash.rs`.)

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `.notice(..)` como método da resposta (`Redirect::to(..).notice(..)`), como o docs/08 esboçava | O `Redirect` é o do Axum. Um método nele exigiria um tipo próprio ou um trait de extensão, e a gravação ainda dependeria da sessão. O extrator usa a sessão que já existe e mostra o erro de tamanho no `?` |
| Chaves livres (`flash.set("info", ..)`) | Sem tipo no frontend; cada projeto inventaria nomes. Mais tipos podem entrar depois sem quebrar o formato |
| Flash num cookie próprio | Mais um cookie para proteger e limitar; a sessão já tem `HttpOnly`, `Secure`, `__Host-` e limite de tamanho |

## Consequências

- **Positivas:** o "salvo com sucesso" depois do `303` sai em poucas linhas. O formato é tipado no servidor e no cliente, e quem não usa o flash não paga nada.
- **Negativas:** a mensagem ocupa a cota de 4 KiB da sessão. Sem sessão na rota (fora da pilha padrão), os dois extratores respondem `RORS-AUTH-006`, como o `Session`.
- **Fora deste incremento:** o `rors g scaffold` (chegou no ADR 0263) e o `rors g auth` gravarem flash nas suas actions; um layout gerado que mostre as mensagens (chegou no ADR 0262); o flash "agora" (na mesma resposta, sem redirecionamento).

## Verificação

- Testes em `examples/hello/tests/flash.rs`:
  - `the_flash_shows_once_on_the_next_page`: `POST` grava as duas mensagens e redireciona com `303`; a página seguinte as mostra em `props.shared.flash`, e a próxima visita mostra `{}`;
  - `reading_an_empty_flash_does_not_create_a_session`: sem flash, nem a página nem um `GET` que extrai `FlashMessages` gravam o cookie da sessão;
  - `a_flash_over_the_session_limit_is_a_coded_error`: uma mensagem de 5000 bytes dá `500` com `RORS-AUTH-007`;
  - `the_flash_has_its_typescript_type_in_the_contract`: o `#[derive(Contract)]` declara `flash: { notice?: string; alert?: string }`.
- Cada teste falha com um defeito injetado em `flash.rs`:
  - não tirar a mensagem da sessão;
  - outro tipo TypeScript;
  - gravar sem ler as mensagens anteriores;
  - gravar um flash vazio ao ler;
  - ignorar o erro da sessão.
