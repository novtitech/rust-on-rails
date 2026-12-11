# 0265. Recarga parcial calculada pela action (`PartialReload`)

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0015](0015-bridge-servidor.md), [ADR 0260](0260-props-compartilhadas.md)

## Contexto

A camada `bridge` atende a recarga parcial do Inertia (`router.reload({ only: ["products"] })`, cabeçalhos `X-Inertia-Partial-*`) desde o ADR 0015. Ela, porém, filtra as props **depois** da action: a action calcula todas, inclusive a consulta cara que a recarga não pediu, e a camada a descarta. O docs/05 planeja que "o servidor calcula só as props pedidas", com props preguiçosas, que só vêm quando o cliente as pede.

## Decisão

1. **O extrator `PartialReload`** lê os mesmos cabeçalhos que a camada (só com `X-Inertia`) e responde à action com dois métodos.
2. **`wants(pagina, prop)`:**
   - é falso só numa recarga parcial da página `pagina` que deixou `prop` de fora, porque `only` não a lista ou `except` a lista;
   - fora disso (primeira visita, navegação, recarga parcial de outra página), é verdadeiro.

   É a mesma regra do filtro da camada, então a action nunca deixa de calcular algo que iria na resposta.
3. **`requested(pagina, prop)` faz a prop preguiçosa:**
   - é verdadeiro só numa recarga parcial de `pagina` que a pede pelo nome em `only` (e não a exclui em `except`);
   - a prop fica fora da primeira visita e das navegações, e o cliente a busca com `router.reload({ only: ["prop"] })`.
4. **O nome da página é argumento,** e não lido da resposta: o extrator roda antes da action. Uma recarga parcial de outra página (o cliente mudou de página no meio) faz a action calcular tudo, como a camada também entrega tudo.
5. **A camada continua filtrando.** O extrator é uma otimização; esquecer um `wants` não muda a resposta, só o custo.
6. **O extrator nunca falha** (`Infallible`). Cabeçalhos ausentes ou de outra página valem como visita completa.

```rust
rors::axum::routing::get(move |reload: rors::PartialReload| async move {
    let mut props = serde_json::Map::new();
    props.insert("rapida".into(), 1.into());
    if reload.wants("Relatorio", "lenta") {
        computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        props.insert("lenta".into(), 2.into());
    }
    if reload.requested("Relatorio", "sob_demanda") {
        props.insert("sob_demanda".into(), 3.into());
    }
    rors::Page::new("Relatorio", props)
})
```

(copiado de `examples/hello/tests/bridge.rs`.)

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `#[bridge(lazy)]` num campo das props, como o docs/05 esboça | Pede uma macro nova e props calculadas por closures guardadas na `Page`, que a camada rodaria depois; o extrator resolve o mesmo com código comum e fica como base do atributo |
| Closures na `Page` (`.lazy("prop", async { .. })`) | A `Page` vai nas extensões da resposta, que exigem `Clone`; closures assíncronas ali complicam o tipo e escondem o custo |
| Ler o componente da própria requisição, sem argumento | O extrator não sabe qual página a action vai devolver; uma página errada daria uma resposta incompleta |

## Consequências

- **Positivas:** a recarga parcial deixa de pagar as consultas que descarta, e a prop preguiçosa sai da primeira visita.
- **Negativas:** o nome da página aparece na action e no `wants`; um nome errado faz o cálculo de sempre, sem erro.
- **Fora deste incremento:**
  - o atributo `#[bridge(lazy)]`;
  - as props adiadas (`<Deferred>`, chegaram no ADR 0266);
  - o `rors g scaffold` usar o extrator.

## Verificação

- **Teste:** `the_action_computes_only_the_props_a_partial_reload_asks_for` (`examples/hello/tests/bridge.rs`) conta quantas vezes a prop cara foi calculada. Os casos:
  - primeira visita: calculada, sem a preguiçosa;
  - recarga `only: rapida`: não calculada;
  - `except: lenta`: não calculada;
  - `only: sob_demanda`: só a preguiçosa;
  - recarga parcial de outra página: a página inteira, sem a preguiçosa.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - ignorar o `only`;
  - ignorar o `except` no `wants`;
  - liberar a preguiçosa fora da recarga parcial;
  - aceitar a recarga parcial de outra página.
