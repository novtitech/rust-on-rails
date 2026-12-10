# 0267. Contexto dos agentes para props compartilhadas, flash e props adiadas

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0260](0260-props-compartilhadas.md), [ADR 0261](0261-flash.md), [ADR 0265](0265-partial-reload.md), [ADR 0266](0266-props-adiadas.md)

## Contexto

Os ADRs 0260 a 0266 trouxeram as props compartilhadas, o flash, o `PartialReload` e as props adiadas. O projeto gerado é escrito em boa parte por agentes de IA, que seguem a skill `rors-page` e o `AGENTS.md`. Nenhum dos dois citava esses recursos. Um agente pediria o usuário logado em cada action, repetiria a consulta cara numa recarga parcial ou seguraria o primeiro paint com um relatório lento.

## Decisão

1. **A skill `rors-page` ganha a seção "Dados de toda página, flash e dados lentos",** antes da de testes. A seção ensina quatro coisas:
   - o `SharedProps` de `src/shared/layouts.rs`, com `useShared` e nada que o usuário não possa ver;
   - o `flash.notice(..)?` depois de um comando;
   - o `reload.wants(..)` para a consulta cara;
   - o `.defer(..)` com `reload.requested(..)` e o `<Deferred>`.
2. **O exemplo de prop adiada usa `rors::serde_json`.** O `serde_json` do projeto gerado é só dependência de desenvolvimento, e o exemplo com `serde_json::Map` não compilava numa action (`E0433`). O erro foi achado compilando o exemplo num projeto gerado.
3. **O `AGENTS.md` do preset `fullstack`** ganha uma linha sobre `PartialReload::wants`, `Page::defer`, `PartialReload::requested` e `<Deferred>`, depois da linha das props compartilhadas.
4. **Os projetos existentes recebem a skill nova pelo `rors ai sync`,** que troca a cópia que o projeto não editou (lock por hash).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma skill nova só para dados da página | Mais uma skill para o agente escolher; quem cria uma página já carrega a `rors-page` |
| Acrescentar `serde_json` às dependências normais do projeto gerado | Uma dependência a mais em todo projeto só pelo exemplo; a fachada já reexporta `rors::serde_json` |

## Consequências

- **Positivas:** o agente que cria uma página já sabe onde ficam os dados comuns, como confirmar um comando e como tirar dado lento do primeiro paint. O exemplo compila.
- **Negativas:** a skill fica mais longa (cerca de 25 linhas).

## Verificação

- **Teste:** `fullstack_project_has_the_web_frontend` (`rors-cli/src/generate.rs`) confere:
  - a linha nova do `AGENTS.md`;
  - que a skill instalada em `.claude/skills/rors-page/SKILL.md` cita `useShared<SharedProps>()`, `flash.notice(`, `reload.wants(`, `.defer("relatorio")`, `<Deferred data=` e `rors::serde_json::Map::new()`, e não usa `serde_json::Map` solto.
- **Provas de falha:** o teste quebra sem o parágrafo do `PartialReload` na skill, sem a linha do `AGENTS.md` e com o exemplo voltando a `serde_json::Map`.
- **Projeto gerado:** o exemplo da skill virou uma action `GET /painel` num projeto gerado, com um teste de duas visitas:
  ```text
  VISITA: deferredProps={"default":["relatorio"]} props={"errors":{},"shared":{"flash":{}}}
  RECARGA: deferredProps=null props={"errors":{},"relatorio":[],"shared":{"flash":{}}}
  ```
  Depois de `rors contracts` e `rors ai sync`, que instalou a skill nova, o `rors verify` terminou com `✔ verify passou`.
