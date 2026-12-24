# 0462. Cache de valores em memória

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [docs/03](../03-arquitetura-interna.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O roadmap da 1.0 lista o cache como produto, e o docs/03 planeja o crate `rors-cache` como o equivalente do Active Support Cache: memória, Redis, banco, fragmentos e consultas. Até aqui não havia nada. Uma action que repete uma consulta cara (um total, um resumo da página inicial) não tinha onde guardar o resultado sem escrever o próprio cache, com prazo, limite de memória e chaves soltas.

O plano citava o `moka` para a memória. Uma dependência nova pede aprovação, e o primeiro passo cabe em pouco código próprio.

## Decisão

1. **Um crate novo, `rors-cache` (`rors::cache`), ligado como o storage.**
   - `.cache()` no `App::builder()` confere `[cache]` no boot e registra o `Cache`.
   - `ctx.cache()` devolve o cache nas actions e nos jobs. Sem `.cache()`, `RORS-CACHE-005`.
   - O prelude traz os dois traits.

2. **O `fetch` é a forma de usar.**
   - `fetch(chave, prazo, || async { … })` devolve o valor guardado ou calcula, guarda por `prazo` e devolve.
   - Um erro do cálculo volta para quem chamou e não guarda nada.
   - `get`, `put` e `delete` existem para o que o `fetch` não cobre (invalidar depois de uma escrita, guardar o que já se tem).

3. **Valores em JSON, chaves de texto conferidas.**
   - O valor é qualquer `Serialize + DeserializeOwned`, guardado em JSON. O mesmo formato serve para os serviços futuros (Redis, banco), que guardam bytes.
   - A chave tem de 1 a 250 bytes, sem caracteres de controle (`RORS-CACHE-002`). Uma entrada longa do usuário entra na chave como hash, não como texto.
   - Um valor guardado de outro tipo: o `get` dá `RORS-CACHE-004`, e o `fetch` o trata como ausente e calcula de novo. Assim um deploy que muda o formato não quebra as páginas, e o valor antigo é trocado.

4. **O prazo é obrigatório em cada escrita.** Não há prazo padrão na configuração: quem guarda sabe quanto o dado pode envelhecer. O prazo vai até um ano (`MAX_TTL`), e um prazo zero não guarda nada.

5. **Dois serviços em `cache.store`.**
   - **`memory` (padrão):** um mapa na memória do processo, com um índice por vencimento. Cada instância tem o seu, e reiniciar esvazia.
     - `cache.max_entries` (padrão 10 000) limita a quantidade. Cheio, saem primeiro os vencidos e depois os que venceriam antes.
     - `cache.max_value_bytes` (padrão 1 MiB, medido no JSON) limita cada valor. O `put` de um valor maior dá `RORS-CACHE-003`, e o `fetch` o devolve sem guardar.
     - A memória fica limitada aos dois tetos. O relógio é o do tokio, monotônico.
   - **`null`:** não guarda nada, e todo `fetch` calcula. Serve para desligar o cache sem mudar o código, ou para descobrir se um problema vem dele.

6. **Padrão seguro.** O cache só existe com `.cache()`. A configuração fora da faixa impede o boot (`RORS-CACHE-001`). As mensagens de erro dizem a chave, nunca o valor.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `moka` | Dependência nova, que precisa de aprovação. Ela traz LRU e TinyLFU, mas o primeiro passo não precisa disso. Pode substituir o `memory` depois sem mudar a API |
| Expulsar o menos usado (LRU) | Exige atualizar a ordem a cada leitura, com a trava de escrita. Expulsar pelo vencimento é previsível, e numa aplicação com prazos curtos dá resultado parecido |
| Valores como `Box<dyn Any>`, sem JSON | Não funcionaria no Redis nem no banco, e a mesma chave poderia ter tipos diferentes sem nenhum aviso. O JSON custa uma conversão, aceitável para o que vale a pena guardar |
| Prazo padrão em `[cache]` | Duas formas de dizer o prazo, e um padrão escolhido longe do código que sabe quanto o dado pode envelhecer |
| `fetch` que junta as chamadas simultâneas da mesma chave | Precisa de uma trava por chave e de cuidado com o cancelamento. Fica para um próximo passo; hoje, duas chamadas simultâneas com a chave vazia calculam as duas |

## Consequências

- Uma action pode guardar o resultado de uma consulta cara com uma linha, e o `rors-cache` tem a forma que os próximos serviços seguem.
- Com várias instâncias, cada uma tem o seu cache em memória. Um `delete` numa instância não limpa as outras, então só vale guardar dados que podem ficar até o prazo desatualizados.
- `[cache]` entra nas seções do framework: uma chave desconhecida nela é recusada (`RORS-CFG-001`).

## Fora deste incremento

- Os serviços `redis` e `database` (tabela `rors_cache`), compartilhados entre as instâncias (o `database` chegou no [ADR 0463](0463-cache-no-banco.md)).
- Juntar as chamadas simultâneas do `fetch` para a mesma chave (*single flight*) (chegou no [ADR 0464](0464-fetch-com-calculo-unico.md)).
- Cache de fragmentos de página e de consultas do `rors-record`.
- Métricas de acerto e falta no `/metrics`.
