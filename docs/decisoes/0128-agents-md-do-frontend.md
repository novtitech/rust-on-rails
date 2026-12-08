# 0128. `web/AGENTS.md` gerado das páginas e componentes

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0017](0017-frontend-no-rors-new.md), [ADR 0126](0126-agents-md-da-fatia.md), [docs/14 §14.4](../14-ia-nativa.md#144-contexto-agentsmd-hierárquico-e-sincronização-multi-ferramenta)

## Contexto

A docs/14 §14.4 prevê um `web/AGENTS.md` com o design system, os componentes disponíveis e os padrões de página, parte gerado e parte escrito pelo time de design. O [ADR 0126](0126-agents-md-da-fatia.md) trouxe o mecanismo para as fatias (bloco entre marcadores, `rors ai sync`, etapa `context`); faltava o frontend. Sem esse arquivo, o agente cria um componente que já existe porque não sabe que ele existe.

## Decisão

1. **Bloco entre `<!-- rors:begin web -->` e `<!-- rors:end web -->`,** gerado de `web/src`: as páginas (`.tsx` de `web/src/pages/`, com subpastas, como `accounts/SignIn`), os componentes (`.tsx` de `web/src/components/`), os tipos gerados que não se editam e o `@rors/react`. A seção "Design system do time" fica livre.
2. **Mesmo ciclo do `AGENTS.md` da fatia:** o `rors new` com `web/` o cria, o `rors ai sync` atualiza só o bloco, e a etapa `context` do `rors verify` avisa com `RORS-AI-010` quando uma página ou um componente novo deixou o bloco para trás. Só vale para projetos com `web/package.json`.
3. **Limites:** links simbólicos não são seguidos, até 8 níveis de pasta e 200 nomes por lista (o resto vira "e outros").

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler as props de cada página do `contracts.ts` | O `contracts.ts` já é a fonte dos tipos e o agente o lê quando precisa; o bloco aponta para ele |
| Atualizar o bloco em cada gerador que cria página (`g auth`) | O plano do gerador grava depois; o aviso do `verify` e um `rors ai sync` resolvem sem acoplar os geradores |

## Consequências

- **Positivas:**
  - o agente vê as páginas e os componentes que existem antes de criar outros.
- **Negativas e riscos:**
  - toda página ou componente novo pede um `rors ai sync` (o `rors g auth` em projeto com `web/` também), lembrado pelo `verify`.
- **Migração e compatibilidade:**
  - projetos com `web/` recebem o aviso `RORS-AI-010` até rodar `rors ai sync`, que cria o arquivo.
