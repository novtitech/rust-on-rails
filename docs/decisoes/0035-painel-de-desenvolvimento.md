# 0035. Painel de desenvolvimento `/_rors`: requisições, rotas, jobs e migrations (M6.8)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.9](../10-observabilidade.md#109-saúde-erros-e-profiling), [docs/01](../01-visao-geral.md), [ADR 0028](0028-metricas-prometheus.md), [ADR 0034](0034-metricas-de-jobs-e-banco.md)

## Contexto

A visão do framework (docs/01, item 6) promete um painel local com requisições, queries com N+1, jobs, e-mails, eventos, rotas e traces "em um lugar". Hoje, para entender o que o app está fazendo no desenvolvimento, a pessoa (ou o agente) junta:
- o log do terminal, para as requisições;
- o `rors routes`, para as rotas;
- o `<app> jobs status` e o `<app> jobs failed`, para as filas;
- o `<app> db status`, para as migrations.

Um agente que depura um `404` ou um job que não roda precisa dos mesmos dados em JSON, sem ler o log do terminal.

O painel mostra dados internos: caminhos, ids de requisição, mensagens de erro de jobs e o nome das migrations. Por isso não pode existir em produção nem ser alcançável pela rede.

## Decisão

1. **Seção `[panel]`:**

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `panel.enabled` | `true` | Liga o painel. Mesmo ligado, ele só existe em `development` e `test` |
   | `panel.path` | `/_rors` | Caminho fixo, sem `/` no fim, sem conflito com `/up`, `/ready` e `/metrics` |
   | `panel.max_requests` | `200` | Requisições guardadas em memória (de 1 a 10000) |

   - Fora de `development` e `test` não há rota nem camada de gravação: o caminho cai no `404` comum. Não existe chave para ligar em produção.
   - Os caminhos do painel são reservados: uma action no mesmo caminho conflita no boot.
2. **Acesso:** só conexões diretas do loopback (`127.0.0.1`, `::1`). Sem o IP da conexão, ou com um cabeçalho de proxy (`X-Forwarded-For`, `Forwarded`, `Via`…), a resposta é `404`. Só `GET` e `HEAD`; os demais métodos também recebem `404`. As respostas levam `Cache-Control: no-store`.
3. **Caminhos:**

   | Caminho | Conteúdo |
   |---------|----------|
   | `/_rors` | Página HTML com as quatro seções abaixo |
   | `/_rors/api/requests` | `{"max", "requests": [{id, at_ms, method, path, route, status, duration_ms, request_id}]}`, da mais nova à mais antiga |
   | `/_rors/api/routes` | `{"routes": [...]}`, o mesmo formato do `rors routes --json` |
   | `/_rors/api/jobs` | `{"enabled", "queues", "failed", "error"?}`: as filas e os 20 últimos jobs que falharam |
   | `/_rors/api/migrations` | `{"enabled", "migrations", "error"?}`, o mesmo do `db status` |

4. **Gravação das requisições:** uma camada por fora de toda a pilha, como a das métricas, também grava as respostas `403` e `429` da segurança. Ela guarda:
   - o método;
   - só o caminho: a query string fica de fora, porque pode levar tokens. O caminho é cortado em 256 bytes;
   - o modelo da rota, o status, a duração e o id da requisição.
   - As requisições ao próprio painel não entram.
   - O buffer é circular, em memória e por processo.
5. **Página:**
   - HTML montado no servidor, sem JavaScript;
   - todo valor passa pelo `rors::html::escape`;
   - o `<style>` usa o nonce da CSP da requisição, então a CSP padrão não precisa mudar.
6. **Leituras do banco:**
   - jobs e migrations usam o prazo do `web.ready_timeout`;
   - num ambiente local, o motivo de uma falha aparece na página e no JSON, porque é para diagnóstico.
7. **Fora deste incremento:**
   - queries por requisição e o detector de N+1;
   - o preview de e-mails (`/_rors/mail`);
   - eventos e traces;
   - ações que mudam estado (`retry` e `discard` de jobs);
   - atualização ao vivo;
   - o `/_rors/csp-report`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Painel também em produção, protegido por token | Os dados são de diagnóstico local, e um painel em produção é superfície de ataque. Em produção, o caminho é o `/metrics` e, depois, o OTLP |
| Liberar outras redes por configuração (`allow_networks`) | Contêineres e VMs de desenvolvimento acessam por outra interface, mas qualquer rede além do loopback expõe o painel na rede local. Fica para quando houver um caso real, com ADR |
| SPA em React no `web/` | Exigiria o frontend em projetos `api` e um build a mais. O HTML do servidor funciona em todo preset, e o JSON atende quem quer outra interface |
| Guardar as requisições no banco | Escrita a cada requisição e uma tabela só para desenvolvimento. A memória basta para o que acabou de acontecer |
| Gravar a URL completa | A query string pode levar tokens (`?token=`, links de e-mail) |

## Consequências

- **Positivas:**
  - o que o app acabou de fazer, as rotas, as filas e as migrations ficam numa página e em JSON para agentes;
  - nada muda em produção: nem rota, nem camada, nem memória.
- **Negativas e riscos:**
  - em desenvolvimento, cada requisição custa um `Mutex` e uma cópia do caminho;
  - num contêiner com a porta publicada, o acesso de fora chega por outra interface e recebe `404`. É preciso abrir o painel de dentro do contêiner ou por um túnel para o loopback;
  - um proxy local que repassa tráfego externo sem cabeçalho de proxy o faria parecer vir do loopback. Por isso o painel nunca existe fora de `development` e `test`.
- **Migração e compatibilidade:**
  - novas rotas reservadas em `development` e `test` (`/_rors` e `/_rors/api/*`): uma action no mesmo caminho conflita no boot. Mude `panel.path` ou use `panel.enabled = false`;
  - nova seção `[panel]`.
