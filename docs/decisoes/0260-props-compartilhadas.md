# 0260. Props compartilhadas do Bridge

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0015](0015-bridge-servidor.md), [ADR 0021](0021-rors-react-no-projeto.md), [ADR 0201](0201-current-user.md)

## Contexto

O docs/05 planeja `useShared<SharedProps>()`: dados que toda página recebe (usuário atual, locale, flash), lidos pelo layout sem que cada action os repita. Até aqui, cada action que quisesse mostrar o usuário no cabeçalho precisava pôr o usuário nas próprias props, e o layout não tinha um lugar fixo para lê-lo. Os ADRs 0015 e 0021 deixaram as props compartilhadas para depois.

O framework já tem os extratores que produzem esses dados (`Current<T>`, `MaybeCurrent<T>`, `Locale`, `Session`). O que faltava era um jeito de rodá-los em toda página e um lugar no JSON da página.

## Decisão

1. **`App::builder().shared_props::<T>()`,** em que `T` é um extrator do Axum (`FromRequestParts<Ctx>`) que serializa para um objeto JSON. A aplicação compõe os extratores que já existem: `MaybeCurrent<User>`, `Locale`, etc. Chamar de novo troca o tipo anterior.
2. **Rodam só nas páginas, depois da action.** A camada `bridge` guarda uma cópia das partes da requisição (método, URI, cabeçalhos e extensões, só com `shared_props` ligado) e roda o extrator apenas quando a resposta traz uma `Page`. Uma resposta JSON, um redirecionamento ou um erro não pagam a consulta do usuário. Rodar depois da action também mostra o estado já alterado por ela (a sessão de um login, por exemplo).
3. **Ficam em `props.shared`,** e não misturadas às props da página. O nome não colide com as props da action, e o cliente sabe onde ler.
4. **Também nas recargas parciais:** `only` e `except` filtram só as props da página. O layout persiste entre navegações e lê as compartilhadas em toda visita.
5. **A rejeição do extrator vira a resposta** (um `401` de `Current<T>`, por exemplo), e nada da página vaza. Falha fechada: a página não sai sem as compartilhadas.
6. **Uma página com a prop `shared` dá `500` com `RORS-VIEW-005`** quando `shared_props` está ligado. Sem `shared_props`, `shared` é uma prop qualquer. Se as compartilhadas não serializarem para um objeto JSON, a resposta é `500` com `RORS-VIEW-004`, o mesmo código das props da página.
7. **Sem frontend (`frontend.kind = "none"`), nada roda,** e nenhuma cópia da requisição é feita.
8. **No cliente, `useShared<T>()`** (`web/src/rors/shared.ts`, exportado por `@rors/react`) lê `usePage().props.shared` e devolve `{}` quando a prop não existe. O tipo `T` espelha o `struct` do servidor. Gerá-lo pelo `#[derive(Contract)]` é o caminho natural, e o projeto já faz isso com as props das páginas.

```rust
#[derive(serde::Serialize)]
struct Compartilhadas {
    env: String,
    caminho: String,
}

impl rors::axum::extract::FromRequestParts<rors::Ctx> for Compartilhadas {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut rors::axum::http::request::Parts,
        ctx: &rors::Ctx,
    ) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key("x-bloqueia") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(Self { env: ctx.env().to_owned(), caminho: parts.uri.path().to_owned() })
    }
}
```

(copiado de `examples/hello/tests/bridge.rs`.)

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma closure `Fn(&Parts, &Ctx) -> Map` | Síncrona: não consulta o banco (usuário atual) nem reaproveita os extratores que já existem |
| Juntar as compartilhadas no nível de cima das props, como o Inertia faz | Uma prop da página com o mesmo nome sobrescreveria (ou seria sobrescrita) em silêncio; `props.shared` tem um só ponto de conflito, recusado com código |
| Rodar o extrator antes da action, em toda requisição | Toda resposta JSON pagaria a consulta; e a página mostraria o estado de antes da action |
| `shared/layouts.rs` gerado pelo `rors new` já com usuário e flash | O projeto gerado não tem usuário até o `rors g auth`, e o framework ainda não tem flash; fica para um próximo incremento (chegou no ADR 0262, só com o flash) |

## Consequências

- **Positivas:** o layout lê usuário e locale de um lugar só, tipado pelos dois lados. As respostas que não são página não mudam, e quem não usa `shared_props` não paga nada.
- **Negativas:** com `shared_props` ligado, toda requisição copia os cabeçalhos e as extensões, mesmo quando a resposta não é página. O extrator roda de novo em toda navegação, inclusive nas recargas parciais.
- **Fora deste incremento:** o flash (chegou no ADR 0261) e as permissões no cliente (`can(...)`); o `rors g auth` registrar o usuário atual nas compartilhadas (chegou no ADR 0264); props compartilhadas preguiçosas.

## Verificação

- Testes em `examples/hello/tests/bridge.rs`:
  - `every_page_carries_the_shared_props_even_on_partial_reloads`: primeira visita, navegação e recarga parcial; sem `shared_props`, a página não ganha a prop;
  - `the_shared_props_only_run_for_pages_and_their_rejection_is_the_response`: a rejeição vira `401` numa página e não alcança uma resposta que não é página;
  - `a_page_prop_named_shared_is_a_coded_error_when_shared_props_are_on`: `RORS-VIEW-005` com `shared_props` ligado e `200` sem ele.
- Cada teste falha com o defeito injetado: a prop não é inserida, a rejeição é ignorada, o conflito não é conferido ou a recarga parcial é aplicada depois da inserção.
- O teste `fullstack_project_has_the_web_frontend` (`rors-cli/src/generate.rs`) confere `shared.ts` e a exportação no `index.ts`, e falha sem o arquivo na lista de templates.
- No projeto gerado por `rors new --preset fullstack`, com uma página que chama `useShared<{ env: string }>()`:
  - `npm run typecheck` e `npm run build` passaram, e o `rors verify` terminou com `✔ verify passou` (etapa `web` verde);
  - trocar `env.toUpperCase()` por `env.toFixed(2)` faz o `tsc` recusar: `error TS2551: Property 'toFixed' does not exist on type 'string'`.
