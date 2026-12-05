---
paths:
  - "docs/**/*.md"
  - "*.md"
  - "crates/*/README.md"
---
# Documentação

- Idioma: **português do Brasil**, tom técnico e direto. Identificadores, comandos e nomes de crates ficam em inglês e em `código`.
- `docs/` é a fonte da verdade do design. Mudou comportamento, API pública, configuração ou decisão? Atualize o documento correspondente **no mesmo PR**.
- O estado de implementação vive só em `docs/13-roadmap.md` (seção "Estado da implementação"); README resume e aponta para lá.
- Exemplos de código precisam refletir a API real: copie de código que compila (testes, `examples/hello`). Saídas de comando são copiadas de execuções reais, nunca inventadas.
- Links relativos entre documentos; confira que a âncora existe (títulos com acento geram âncoras com acento no GitHub).
- Não registre como existente o que ainda é plano: use "planejado", "próximo marco" ou a versão-alvo.
- Documentos longos (> 100 linhas) começam com sumário.
- Toda decisão arquitetural relevante vira um registro em `docs/decisoes/` (skill `registrando-decisao`).
