# 0029. Readiness em `/ready`: banco, migrations e desligamento (M6.2)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.9](../10-observabilidade.md#109-saúde-erros-e-profiling), [docs/11](../11-deploy.md), [ADR 0028](0028-metricas-prometheus.md)

## Contexto

O `/up` (liveness) diz só que o processo está vivo e, de propósito, não depende do banco. Um orquestrador (Kubernetes, o `rors deploy`, um balanceador) precisa de outra pergunta: esta instância deve receber tráfego agora?

O docs/10 responde: banco, migrations aplicadas e fora do desligamento. Sem isso, uma instância nova recebe requisições antes de o schema existir, e uma instância que está desligando continua recebendo.

## Decisão

1. **`GET /ready`** (`web.ready_path`) responde `200` quando a instância está pronta e `503` quando não está. O corpo é JSON:

   ```json
   {"status":"not_ready","checks":[{"name":"database","status":"ok"},{"name":"migrations","status":"pending"}]}
   ```

2. **Verificações:**

   | Nome | Quando entra | Estados |
   |------|--------------|---------|
   | `database` | Com `.database()` | `ok`, `fail` ou `timeout` (consulta trivial) |
   | `migrations` | Com o banco `ok` | `ok` ou `pending`; `fail` ou `timeout` se não deu para ler |
   | `shutdown` | Depois do sinal de desligamento | `shutting_down`, sozinho e sem consultar o banco |

   - Só `Pending` deixa a instância fora. Uma migration que está no banco e não no código (`MissingFromCode`) é o binário antigo de um deploy em andamento, que ainda deve servir até ser trocado.
   - Cada verificação tem o prazo `web.ready_timeout` (padrão 3 s).
   - O resultado vale por 1 s, então sondas seguidas ou uma enxurrada de requisições ao `/ready` não viram consultas ao banco.
3. **Sem detalhes na resposta.** Ela traz o nome e o estado de cada verificação; o erro (que pode citar host, usuário ou SQL) vai para o log `rors.ready`. Por isso o `/ready` é público, como o `/up`, e fica isento do limite de requisições.
4. **Desligamento.** Com o sinal, o `/ready` passa a `503` para as conexões mantidas abertas, enquanto as requisições em andamento terminam.
5. **Fora deste incremento:**
   - verificações registradas pela aplicação (cache, broker, APIs externas);
   - atraso configurável entre o `503` e o fim do accept, para dar tempo ao balanceador;
   - um `/ready` detalhado para operadores, com token.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Banco no `/up` | Um banco fora do ar reiniciaria todas as instâncias em sequência (liveness falhando), sem resolver nada |
| Mensagem de erro na resposta | Expõe host, usuário e SQL a quem acessa a rota pública |
| `MissingFromCode` também como "não pronta" | Num deploy contínuo, as instâncias antigas sairiam do ar assim que a nova migrasse |
| Sem cache | Cada sonda (e cada requisição de um atacante) abriria uma consulta ao banco |

## Consequências

- **Positivas:**
  - instâncias só recebem tráfego com o schema certo;
  - pronto para `readinessProbe` do Kubernetes e para o health check de balanceadores.
- **Negativas e riscos:**
  - um banco lento por mais de `web.ready_timeout` tira todas as instâncias do balanceador ao mesmo tempo, como em qualquer readiness que depende do banco;
  - o `/ready` revela que há banco e se há migrations pendentes, sem nomes nem versões.
- **Migração e compatibilidade:**
  - rota reservada nova `GET /ready`: uma action no mesmo caminho conflita no boot; mude `web.ready_path`;
  - `WebSection` ganhou `ready_path` e `ready_timeout`; quem a montava com a sintaxe literal precisa de `..Default::default()`.
