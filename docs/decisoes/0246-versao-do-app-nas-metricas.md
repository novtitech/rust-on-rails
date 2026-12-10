# 0246. Versão do app no `/metrics` e deploys anotados

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0245](0245-reinicios-anotados-nos-dashboards.md), [docs/10 §10.7](../10-observabilidade.md#107-grafana)

## Contexto

Os dashboards gerados anotam os reinícios do app (ADR 0245), mas não separam um deploy de uma queda. O `rors_build_info` traz a versão do framework (`version`), o app e o ambiente. Faltava a versão do próprio app, que só o crate do app conhece (`CARGO_PKG_VERSION` dele), não o do framework.

## Decisão

1. **`App::builder().version(..)`** recebe a versão do app. O `rors new` gera `.version(env!("CARGO_PKG_VERSION"))` logo depois do `.root(..)`.
2. **`service_version` em `rors_build_info`**, o nome do OpenTelemetry (`service.version`), só quando a versão foi informada:
   ```text
   rors_build_info{version="0.4.0",app="hello",env="test",service_version="0.4.0"} 1
   ```
   Sem `.version(..)`, a série continua como antes. Os projetos já existentes não mudam até acrescentar a linha.
3. **A versão é conferida no boot:** de 1 a 64 caracteres entre letras, dígitos, `.`, `-`, `+` e `_`, a gramática do SemVer com folga para outros esquemas. Fora disso, a aplicação não sobe (`RORS-CORE-003`), e a mensagem mostra a versão recortada.
4. **Anotação "Deploys" em todos os dashboards gerados**, ao lado da "Reinícios":
   - consulta `group by (service_version) (rors_build_info{job="<app>"}) unless group by (service_version) (rors_build_info{job="<app>"} offset 120s)`, ou seja, uma versão que não existia dois minutos antes;
   - o texto é a versão nova;
   - um reinício sem anotação de deploy é queda ou reinício manual.
5. **Fora deste incremento:**
   - o commit no `rors_build_info` (o `rors build` conhece o commit, mas o binário não o recebe; chegou no [ADR 0247](0247-commit-no-binario.md));
   - a versão no `traceparent` ou nos logs;
   - a linha `.version(..)` nos `examples/ecommerce` (chegou no [ADR 0307](0307-versao-no-exemplo-ecommerce.md)) e em projetos já gerados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O framework ler `CARGO_PKG_VERSION` sozinho | Seria a versão do `rors-web`, não a do app; só uma macro ou uma chamada no crate do app vê a dele |
| Ler a versão do `build-manifest.json` ao lado do binário | Só existe no pacote do `rors build`, não no `cargo run` nem na imagem Docker, e acopla o boot a um arquivo opcional |
| Chave de configuração `app.version` | A versão viria de um arquivo à parte do `Cargo.toml` e sairia de sincronia com ele |
| Aceitar qualquer texto como versão | Vira rótulo do Prometheus: texto longo ou com aspas pesa no scrape e confunde as consultas |

## Consequências

- **Positivas:**
  - os dashboards mostram qual versão entrou e quando, e um reinício sem deploy aponta uma queda;
  - a versão fica disponível para alertas e consultas (`rors_build_info` por `service_version`).
- **Negativas:**
  - uma versão que não muda entre deploys (sem atualizar o `Cargo.toml`) não gera anotação;
  - nos primeiros dois minutos de dados, ou depois de uma falha longa de scrape, a versão em uso aparece como deploy.
- **Verificação:**
  - teste de ponta a ponta no `examples/hello`: o `/metrics` publica `service_version` com a versão do crate, e o boot recusa versões vazias, com espaço, com aspas e longas, e aceita `1.2.3-rc.1+build_7`;
  - o teste do `rors new` confere a linha no `lib.rs`; os testes do gerador conferem a anotação em todos os dashboards;
  - os testes falham sem o rótulo, sem repassar a versão, sem a conferência, sem recortar a mensagem, sem a anotação e sem a linha no template;
  - `rors new` (com SQLite e com `--db none --preset api`) e `rors verify` passaram nos dois projetos;
  - a consulta da anotação não foi executada num Prometheus nesta mudança.
