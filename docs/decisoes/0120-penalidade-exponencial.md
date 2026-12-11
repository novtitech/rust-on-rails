# 0120. Penalidade exponencial no limite de requisições

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0013](0013-limite-de-requisicoes.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/09 §9.6](../09-seguranca.md#96-rate-limiting)

## Contexto

O limite de requisições ([ADR 0013](0013-limite-de-requisicoes.md)) usa GCRA: quem estoura espera só a próxima célula. Numa regra de login de `5/min`, um atacante faz uma tentativa a cada 12 s para sempre, sem custo adicional. A docs/09 prevê `penalty = "exponential"`: o bloqueio cresce enquanto os estouros continuam, como recomenda a OWASP contra força bruta (ASVS V6).

## Decisão

1. **`penalty`** em cada regra: `none` (padrão) ou `exponential`. Outro valor impede o boot (`RORS-SEC-004`).
2. **Bloqueio:** o primeiro estouro bloqueia a chave por uma janela do `limit` (60 s em `5/min`). Cada estouro seguinte dobra o bloqueio, até 24 h. O `Retry-After` e o `RateLimit` trazem o tempo que falta.
3. **Durante o bloqueio,** as requisições da chave são recusadas sem contar estouro novo. Contar cada tentativa faria um cliente que insiste por engano ficar preso por 24 h em segundos.
4. **A contagem zera** depois de um período sem estouros do tamanho do último bloqueio, contado a partir do fim dele. Quem volta ao ritmo normal volta ao primeiro nível.
5. **Memória limitada:** os bloqueios ficam numa tabela por regra, com o mesmo teto `max_keys` das cotas. Cheia, ela descarta primeiro os bloqueios já esquecidos e, se ainda faltar espaço, um qualquer. As regras sem penalidade não usam essa tabela, e o caminho comum não aloca nada a mais (o teto do [ADR 0062](0062-alocacoes-por-requisicao.md) continua).
6. **Só por regra:** a penalidade vale para a chave da regra que a declara. Uma recusa por penalidade não consome a cota das outras regras, como qualquer recusa.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Contar como estouro toda requisição feita durante o bloqueio | Um cliente com nova tentativa automática chegaria ao teto em segundos |
| Bloqueio fixo (sem dobrar) | Um atacante paciente ajusta o ritmo ao bloqueio |
| Penalidade global, para todas as regras | Bloquearia páginas comuns por um estouro no login |

## Consequências

- **Positivas:**
  - força bruta lenta fica cara: em `5/min`, depois de 10 estouros o bloqueio passa de 8 h.
- **Negativas e riscos:**
  - com chave por `ip`, vários usuários atrás do mesmo NAT compartilham o bloqueio. Combine `ip` com outra parte quando fizer sentido;
  - a tabela é local ao processo; o armazenamento compartilhado continua planejado.
- **Migração e compatibilidade:**
  - campo novo, com padrão `none`; nada muda sem ele.
