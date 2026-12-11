# 0212. Métricas da aplicação com `rors::metrics::Counter`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0112](0112-contadores-de-jobs.md), [ADR 0165](0165-metricas-de-runtime.md), [docs/10 §10.3](../10-observabilidade.md#103-métricas)

## Contexto

O `/metrics` publica só as séries do framework (HTTP, banco, jobs, runtime). A linha "Negócio" da docs/10 planeja métricas da própria aplicação, como `orders_placed_total{payment_method}`, com limite de cardinalidade e excedente em `__other__`. Sem isso, o time cria um segundo endpoint ou adiciona uma crate de métricas, e perde o controle de acesso do `/metrics` (token ou rede interna).

## Decisão

1. **`rors::metrics::Counter<N>`**, um contador declarado como `static`, com `N` rótulos fixos:
   ```rust
   pub static CATEGORIES_CREATED: rors::metrics::Counter<0> =
       rors::metrics::Counter::new("hello_categories_created_total", "Categorias criadas.", []);
   ```
   `inc([valores])` e `add([valores], n)` somam e `get([valores])` lê. O contador entra no `/metrics` na primeira vez que é usado, depois das séries do framework e com o mesmo controle de acesso.
2. **Declaração conferida na compilação:** `Counter::new` é `const fn` e, num `static`, um nome inválido não compila (`RORS-OBS-001`). As regras:
   - nome em snake_case terminado em `_total`, até 100 caracteres, fora dos prefixos do framework (`rors_`, `http_`, `db_`, `tokio_`, `process_`, `jobs_`);
   - ajuda de 1 a 200 bytes sem quebra de linha;
   - até 5 rótulos (`MAX_LABELS`), únicos, em snake_case, sem começar com `__`.
3. **Cardinalidade limitada:** até 1000 séries por contador (`MAX_SERIES`) e valores de rótulo até 128 bytes (`MAX_LABEL_VALUE`). O excedente soma na série com todos os rótulos `__other__`, com um aviso `RORS-OBS-003` no log uma vez por contador. A memória fica limitada mesmo com um valor vindo do usuário.
4. **Nomes repetidos:** dois contadores com o mesmo nome não aparecem duas vezes; vale o primeiro usado, e o segundo gera o aviso `RORS-OBS-002`.
5. **Sem dependência nova:** o registro é um `Mutex` no `rors-core`, e a renderização segue o formato de texto do Prometheus já usado pelo framework, com escape dos valores.

Os gauges, os histogramas e o `#[metric]` em eventos de domínio continuam planejados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Crate `metrics` ou `prometheus` | Dependência nova e um segundo formato de registro ao lado do do framework |
| Validar o nome só em tempo de execução | Um erro de digitação apareceria só no primeiro uso, em produção; o `const fn` acusa na compilação |
| Rótulos livres, sem limite | Um valor vindo do usuário (e-mail, id) faria a memória e o scrape crescerem sem fim |
| Registrar no boot por `linkme` | Exigiria uma macro; o registro no primeiro uso basta, e um contador nunca usado não tem o que publicar |

## Consequências

- O time mede o negócio com uma linha e vê o número no mesmo `/metrics`, sem nova rota nem novo segredo.
- Um contador só aparece depois do primeiro uso; um painel que precise da série com zero desde o início chama `add([..], 0)` no boot.
- Os valores vivem na memória do processo: cada instância publica os seus, e o Prometheus soma.
