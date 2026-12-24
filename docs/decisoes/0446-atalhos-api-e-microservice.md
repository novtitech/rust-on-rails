# 0446. Atalhos `--api` e `--microservice` e o preset `microservice`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0017](0017-frontend-no-rors-new.md), [ADR 0050](0050-generate-job.md), [ADR 0022](0022-jobs-no-banco.md), [ADR 0445](0445-docker-no-rors-new.md)

## Contexto

O `rors new` escolhia o tipo de projeto só por `--preset` (`fullstack`, `api` ou `minimal`). O [docs/07](../07-cli.md) já previa o atalho `--api`, e o [docs/17](../17-configuracao-e-modularidade.md) previa o preset `microservice`. Quem cria um serviço pequeno quer dizer isso na criação, sem decorar o nome do preset.

O preset `microservice` do docs/17 tem quatro partes:
- API sem frontend;
- jobs;
- autenticação por JWT como *resource server*;
- mensageria.

Hoje só existem as duas primeiras. O JWT e o `rors-messaging` ainda são planejados.

## Decisão

1. **`--api` e `--microservice` são atalhos** para `--preset api` e `--preset microservice`.
   - Um atalho junto com `--preset`, ou os dois atalhos juntos, é recusado pela própria CLI, antes de criar qualquer arquivo.
   - O `--preset` continua valendo para todos os presets, inclusive os de organização (`@org/nome`).
2. **O preset `microservice`, nesta versão, traz:**
   - a API sem `web/`, como o `api`;
   - a fila de jobs ligada: a migration `create_rors_jobs` e `.jobs()` no `src/lib.rs`, pelo mesmo código do `rors generate job` (agora em `data::job_queue`);
   - o `Dockerfile` e, com `--db postgres`, o compose ([ADR 0445](0445-docker-no-rors-new.md));
   - um aviso no fim do `rors new`: em produção, rode também o worker (`<app> worker`).
3. **`--microservice` com `--db none` é recusado** antes de criar qualquer arquivo, porque a fila de jobs mora no banco ([ADR 0022](0022-jobs-no-banco.md)).
4. **O que o docs/17 prevê e ainda não existe fica de fora**, e a tabela de presets do docs/17 diz isso:
   - a autenticação JWT de *resource server*;
   - a mensageria;
   - desligar o i18n.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Esperar o JWT e a mensageria para criar o preset | O tipo de projeto já é útil hoje: API, fila de jobs e contêiner. Quando o JWT e o `rors-messaging` chegarem, eles entram no mesmo preset sem mudar o comando. |
| `--microservice` sem banco, sem jobs | Um serviço sem trabalho em segundo plano é o preset `api`. Os jobs no banco são o que permite processar eventos e reprocessar falhas. |
| Os atalhos sobrescreverem o `--preset` em silêncio | `--api --preset fullstack` é ambíguo. Recusar diz o erro na hora, em vez de criar o projeto errado. |
| Um subcomando por tipo (`rors new-api`) | Multiplica comandos para a mesma operação. Os atalhos são flags do mesmo `rors new`. |

## Consequências

- `rors new pagamentos --microservice` cria uma API com a fila de jobs pronta. `rors generate job` funciona sem acrescentar migration nem `.jobs()`, porque os dois já estão lá.
- O preset fica registrado no `rors.toml` (`preset = "microservice"`), no `README.md` e no `AGENTS.md` do projeto.
- Testes:
  - um teste unitário confere a fila, a migration, a ausência de `web/` e a recusa sem banco;
  - os testes de integração rodam o binário com os dois atalhos e com o conflito com `--preset`.

## Fora deste incremento

- Autenticação por JWT como *resource server* no preset `microservice`.
- Mensageria (`rors-messaging`) e o inbox idempotente.
- Os presets `enterprise` e `worker`.
- Desligar o i18n nos presets em que o docs/17 o marca como desligado.
